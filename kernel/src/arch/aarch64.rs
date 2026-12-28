//! QEMU virt, GICv2, PL011 and the architected virtual timer.
use crate::Trap;
use core::arch::{asm, global_asm};

global_asm!(include_str!("aarch64/entry.S"));

pub const ELF_MACHINE: usize = 183;

extern "C" {
    fn arm_enter(ctx: *mut Context) -> usize;
    static __text_start: u8;
    static __text_end: u8;
    static __ro_end: u8;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Context {
    x: [usize; 31],
    sp: usize,
    pc: usize,
    pstate: usize,
    tls: usize,
    // All fields before this one are saved/restored by entry.S.
    synced: bool,
}

impl Context {
    pub const fn empty() -> Self {
        Self {
            x: [0; 31],
            sp: 0,
            pc: 0,
            pstate: 0,
            tls: 0,
            synced: false,
        }
    }

    pub fn new(entry: usize, sp: usize, argc: usize, argv: usize) -> Self {
        let mut ctx = Self::empty();
        ctx.pc = entry;
        ctx.sp = sp;
        ctx.pstate = 0x340; // EL0t, unmask only IRQ
        ctx.x[0] = argc;
        ctx.x[1] = argv;
        ctx
    }

    pub fn set_ret(&mut self, v: isize) {
        self.x[0] = v as usize;
    }
}

const UART: usize = 0x0900_0000;
const GICD: usize = 0x0800_0000;
const GICC: usize = 0x0801_0000;
const TIMER_IRQ: usize = 27;

fn read(reg: usize) -> u32 {
    unsafe { (reg as *const u32).read_volatile() }
}

fn write(reg: usize, val: u32) {
    unsafe { (reg as *mut u32).write_volatile(val) }
}

pub fn putchar(b: u8) {
    while read(UART + 0x18) & (1 << 5) != 0 {
        core::hint::spin_loop();
    }
    write(UART, b.into());
}

pub fn getchar() -> Option<u8> {
    (read(UART + 0x18) & (1 << 4) == 0).then(|| read(UART) as u8)
}

pub fn shutdown() -> ! {
    // PSCI 0.2 SYSTEM_OFF.
    unsafe { asm!("hvc #0", "2: wfi", "b 2b", in("x0") 0x8400_0008usize, options(noreturn)) }
}

fn frequency() -> usize {
    let hz;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) hz) }
    hz
}

pub fn millis() -> usize {
    let count: usize;
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) count) }
    count / (frequency() / 1000)
}

fn rearm() {
    unsafe {
        asm!(
            "msr cntv_tval_el0, {}",
            "msr cntv_ctl_el0, {}",
            "isb",
            in(reg) frequency() / 100,
            in(reg) 1usize,
        );
    }
}

fn finish_irq() {
    let irq = read(GICC + 0x0c);
    let id = irq as usize & 1023;
    if id == TIMER_IRQ {
        rearm();
    }
    if id < 1020 {
        write(GICC + 0x10, irq);
    }
}

pub fn idle() {
    // The GIC still wakes WFI with PSTATE.I set. Keeping the IRQ masked
    // lets us acknowledge it here without an exception on the kernel stack.
    unsafe { asm!("dsb sy", "wfi") }
    finish_irq();
}

// 39-bit VA, 4 KiB granules. The kernel sees an identity mapping of
// RAM and devices. Only the L3 leaves under USER_SLOT grant EL0 access.
#[repr(C, align(4096))]
struct Table([usize; 512]);

static mut ROOT: Table = Table([0; 512]);
static mut LOW: Table = Table([0; 512]);
static mut RAM: Table = Table([0; 512]);
static mut IMAGE: Table = Table([0; 512]);
static mut USER: Table = Table([0; 512]);

const USER_SLOT: usize = crate::abi::BASE >> 21;
const AF: usize = 1 << 10;
const NORMAL: usize = AF | (3 << 8); // inner shareable, AttrIndx 0
const USER_ACCESS: usize = 1 << 6;
const READ_ONLY: usize = 1 << 7;
const PXN: usize = 1 << 53;
const UXN: usize = 1 << 54;
const BLOCK: usize = 1;
const TABLE: usize = 3;
const PAGE: usize = 3;

pub fn init() {
    // Only the boot CPU calls init. No kernel interrupts are unmasked.
    unsafe {
        ROOT.0[0] = (&raw const LOW) as usize | TABLE;
        ROOT.0[1] = (&raw const RAM) as usize | TABLE;
        for pa in [GICD, UART, 0x0a00_0000] {
            LOW.0[pa >> 21] = pa | BLOCK | AF | (1 << 2) | PXN | UXN; // Device-nGnRnE
        }
        // The first 2 MiB include the kernel image. Give it page-level
        // protections. All other RAM is writable and non-executable.
        RAM.0[0] = (&raw const IMAGE) as usize | TABLE;
        for i in 0..512 {
            let pa = 0x4000_0000 + (i << 12);
            let attrs = if pa < (&raw const __text_start) as usize {
                continue;
            } else if pa < (&raw const __text_end) as usize {
                READ_ONLY
            } else if pa < (&raw const __ro_end) as usize {
                READ_ONLY | PXN
            } else {
                PXN
            };
            IMAGE.0[i] = pa | PAGE | NORMAL | UXN | attrs;
        }
        for i in 1..64 {
            RAM.0[i] = (0x4000_0000 + (i << 21)) | BLOCK | NORMAL | UXN | PXN;
        }
        // T0SZ=25, inner-shareable WBWA walks, TTBR1 disabled.
        let tcr = 25usize | (1 << 8) | (1 << 10) | (3 << 12) | (1 << 23);
        asm!(
            "dsb sy",
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {root}",
            "isb",
            "tlbi vmalle1",
            "dsb sy",
            "isb",
            "mrs x9, sctlr_el1",
            "orr x9, x9, #1",
            "orr x9, x9, #4",
            "orr x9, x9, #0x1000",
            "msr sctlr_el1, x9",
            "isb",
            mair = in(reg) 0xffusize,
            tcr = in(reg) tcr,
            root = in(reg) &raw const ROOT,
            out("x9") _,
        );
    }
    write(UART + 0x2c, 0x70); // eight data bits, FIFO on
    write(UART + 0x30, 0x301); // UART, TX, RX enabled
    write(GICD + 0x100, 1 << TIMER_IRQ);
    write(GICD, 1);
    write(GICC + 4, 0xff);
    write(GICC, 1);
    rearm();
}

unsafe fn map_user(ctx: &mut Context, frames: &[usize; 512], perms: &[u8; 512]) {
    // Break before make. ASID zero is shared by all processes.
    LOW.0[USER_SLOT] = 0;
    asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb");
    // exec creates a fresh context. fork shares the parent's read-only
    // executable pages, so no additional cache maintenance is needed.
    let ctr: usize;
    asm!("mrs {}, ctr_el0", out(reg) ctr);
    let line = 4 << ((ctr >> 16) & 15);
    for (i, (&perm, &page)) in perms.iter().zip(frames).enumerate() {
        if perm == 0 || page == 0 {
            USER.0[i] = 0;
            continue;
        }
        if !ctx.synced && perm & 4 != 0 {
            for addr in (page..page + 4096).step_by(line) {
                asm!("dc cvau, {}", in(reg) addr);
            }
        }
        let ro = if perm & 2 == 0 { READ_ONLY } else { 0 };
        let xn = if perm & 4 == 0 { UXN } else { 0 };
        USER.0[i] = page | PAGE | USER_ACCESS | NORMAL | PXN | ro | xn;
    }
    asm!("dsb ishst");
    LOW.0[USER_SLOT] = (&raw const USER) as usize | TABLE;
    asm!("dsb ish");
    if !ctx.synced {
        asm!("ic iallu", "dsb ish");
        ctx.synced = true;
    }
    asm!("isb");
}

pub fn run(ctx: &mut Context, frames: &[usize; 512], perms: &[u8; 512]) -> Trap {
    unsafe {
        map_user(ctx, frames, perms);
        if arm_enter(ctx) != 0 {
            finish_irq();
            return Trap::Timer;
        }
        let esr: usize;
        let far: usize;
        asm!("mrs {}, esr_el1", "mrs {}, far_el1", out(reg) esr, out(reg) far);
        if esr >> 26 == 0x15 {
            // SVC already advanced ELR_EL1 to the following instruction.
            Trap::Syscall(ctx.x[8], ctx.x[..6].try_into().unwrap())
        } else {
            Trap::Fault(esr, far)
        }
    }
}

#[no_mangle]
extern "C" fn arm_kernel_fault(esr: usize, far: usize, pc: usize) -> ! {
    panic!("EL1 exception: esr={esr:#x} far={far:#x} pc={pc:#x}")
}
pub(super) const BUS: (usize, usize, usize) = (0x0a000000, 0x200, 32);
