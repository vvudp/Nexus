//! RV64 / QEMU virt: M-mode timer shim, S-mode kernel and U-mode processes.
//! Only hart 0 runs Rust. S interrupts stay masked until `sret` to a process.

use crate::Trap;
use core::arch::{asm, global_asm};

global_asm!(include_str!("riscv64/boot.S"));
global_asm!(include_str!("riscv64/trap.S"));

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Context {
    x: [usize; 32],
    pc: usize,
}

const _: () = assert!(core::mem::offset_of!(Context, pc) == 256);

impl Context {
    pub const fn empty() -> Self {
        Self { x: [0; 32], pc: 0 }
    }

    pub fn new(entry: usize, sp: usize, argc: usize, argv: usize) -> Self {
        let mut ctx = Self::empty();
        ctx.pc = entry;
        ctx.x[2] = sp;
        ctx.x[10] = argc;
        ctx.x[11] = argv;
        ctx
    }

    pub fn set_ret(&mut self, v: isize) {
        self.x[10] = v as usize;
    }
}

#[repr(C)]
struct Cause {
    scause: usize,
    stval: usize,
}

extern "C" {
    fn rv_enter(ctx: *mut Context) -> Cause;
    static __text_end: u8;
    static __rodata_end: u8;
}

#[no_mangle]
extern "C" fn rv_kernel_fault(cause: usize, addr: usize, pc: usize) -> ! {
    panic!("S-mode trap {cause:#x} at pc={pc:#x}, stval={addr:#x}");
}

const RAM: usize = 0x8000_0000;
const USER: usize = crate::abi::BASE;
const UART: usize = 0x1000_0000;
const MTIME: usize = 0x0200_bff8;
const FINISHER: usize = 0x0010_0000;
const PAGE: usize = 4096;
const LARGE: usize = PAGE * 512;
const _: () = assert!(USER % LARGE == 0 && USER < (1 << 30));

const V: usize = 1;
const R: usize = 2;
const W: usize = 4;
const X: usize = 8;
const U: usize = 16;
const A: usize = 64;
const D: usize = 128;

#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct Table([usize; 512]);

static mut ROOT: Table = Table([0; 512]);
static mut LOW: Table = Table([0; 512]);
static mut PROCESS: Table = Table([0; 512]);
static mut HIGH: Table = Table([0; 512]);
static mut DRAM: [Table; 64] = [Table([0; 512]); 64];

fn pte(addr: usize, flags: usize) -> usize {
    // PPN starts in bit 10 in Sv39, bit 12 in a physical address.
    (addr >> 2) | V | flags
}

pub fn init() {
    // Boot has parked the other harts. Only this hart modifies these tables.
    unsafe {
        ROOT.0[0] = pte(&raw const LOW as usize, 0);
        ROOT.0[RAM >> 30] = pte(&raw const HIGH as usize, 0);
        for addr in [UART, MTIME, FINISHER] {
            let region = addr / LARGE;
            LOW.0[region] = pte(region * LARGE, R | W | A | D);
        }
        LOW.0[USER / LARGE] = pte(&raw const PROCESS as usize, 0);
        // Direct map, with separate RX, R and RW sections for the kernel.
        for region in 0..64 {
            let table = &mut DRAM[region];
            HIGH.0[region] = pte(table as *const Table as usize, 0);
            for (i, slot) in table.0.iter_mut().enumerate() {
                let addr = RAM + region * LARGE + i * PAGE;
                let flags = if addr < &raw const __text_end as usize {
                    R | X
                } else if addr < &raw const __rodata_end as usize {
                    R
                } else {
                    R | W | D
                };
                *slot = pte(addr, flags | A);
            }
        }
        let satp = (8usize << 60) | ((&raw const ROOT as usize) >> 12);
        asm!("csrw satp, {}", "sfence.vma", in(reg) satp);
    }
}

pub fn run(ctx: &mut Context, frames: &[usize; 512], perms: &[u8; 512]) -> Trap {
    let cause = unsafe {
        // A single replaceable subtree. No old translations or cached code
        // may survive switching to another process or executing a new image.
        for (i, &perm) in perms.iter().enumerate() {
            PROCESS.0[i] = if frames[i] == 0 || perm == 0 {
                0
            } else {
                pte(frames[i], ((perm as usize) << 1) | U | A | D)
            };
        }
        asm!("sfence.vma", "fence.i");
        rv_enter(ctx)
    };
    const SSIP: usize = (1usize << 63) | 1;
    match cause.scause {
        8 => {
            ctx.pc += 4; // ecall is always four bytes
            Trap::Syscall(ctx.x[17], ctx.x[10..16].try_into().unwrap())
        }
        SSIP => {
            unsafe { asm!("csrci sip, 2") };
            Trap::Timer
        }
        code => Trap::Fault(code, cause.stval),
    }
}

pub fn millis() -> usize {
    unsafe { (MTIME as *const usize).read_volatile() / 10_000 }
}

pub fn idle() {
    // The M-mode timer wakes WFI even with SIE clear. Consume the pending
    // tick here so it does not immediately preempt the next user process.
    unsafe { asm!("wfi", "csrci sip, 2") };
}

pub fn putchar(b: u8) {
    unsafe {
        while ((UART + 5) as *const u8).read_volatile() & 0x20 == 0 {
            core::hint::spin_loop();
        }
        (UART as *mut u8).write_volatile(b);
    }
}

pub fn getchar() -> Option<u8> {
    unsafe {
        (((UART + 5) as *const u8).read_volatile() & 1 != 0)
            .then(|| (UART as *const u8).read_volatile())
    }
}

pub fn shutdown() -> ! {
    unsafe { (FINISHER as *mut u32).write_volatile(0x5555) };
    loop {
        unsafe { asm!("wfi") };
    }
}
pub const ELF_MACHINE: usize = 243;
pub(super) const BUS: (usize, usize, usize) = (0x10001000, 0x1000, 8);
