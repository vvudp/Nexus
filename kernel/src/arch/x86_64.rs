//! Uniprocessor QEMU PC. Interrupts run in user mode or during idle.
use crate::Trap;
use core::arch::{asm, global_asm};
use core::ptr::addr_of_mut;

pub const ELF_MACHINE: usize = 62;
const KERNEL_SLOTS: usize = 128 / 2; // 128 MiB of RAM, 2 MiB per table
const USER_SLOT: usize = crate::abi::BASE >> 21;
const _: () = assert!(USER_SLOT >= KERNEL_SLOTS && USER_SLOT < 512);
const NX: u64 = 1 << 63;

global_asm!(
    include_str!("x86_64/boot.S"),
    include_str!("x86_64/trap.S"),
    kernel_slots = const KERNEL_SLOTS,
    user_offset = const USER_SLOT * 8,
);

extern "C" {
    static __text_start: u8;
    static __rodata_start: u8;
    static __data_start: u8;
    static mut boot_pd: [u64; 512];
    static isr_table: [usize; 34];
    static mut user_pt: [u64; 512];
    fn enter_user(ctx: *mut Context);
}

#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct Table([u64; 512]);
static mut RAM: [Table; KERNEL_SLOTS] = [Table([0; 512]); KERNEL_SLOTS];

unsafe fn flush_tlb() {
    asm!("mov rax, cr3", "mov cr3, rax", out("rax") _, options(nostack));
}

/// Replace the bootstrap mappings before the first user entry. CR0.WP
/// enforces the read-only mappings even for supervisor writes.
unsafe fn protect_kernel() {
    for slot in 0..KERNEL_SLOTS {
        let table = &mut RAM[slot];
        for (page, pte) in table.0.iter_mut().enumerate() {
            let addr = (slot << 21) | (page << 12);
            let flags = if addr < &raw const __text_start as usize {
                continue; // null page and legacy PC memory
            } else if addr < &raw const __rodata_start as usize {
                1 // RX
            } else if addr < &raw const __data_start as usize {
                1 | NX // R
            } else {
                3 | NX // RW
            };
            *pte = addr as u64 | flags;
        }
        boot_pd[slot] = table as *const Table as u64 | 3;
    }
    flush_tlb();
}

/// Exact layout of the saved registers and the CPU interrupt frame in trap.S.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Context {
    rax: usize,
    rbx: usize,
    rcx: usize,
    rdx: usize,
    rbp: usize,
    rsi: usize,
    rdi: usize,
    r8: usize,
    r9: usize,
    r10: usize,
    r11: usize,
    r12: usize,
    r13: usize,
    r14: usize,
    r15: usize,
    vector: usize,
    error: usize,
    rip: usize,
    cs: usize,
    rflags: usize,
    rsp: usize,
    ss: usize,
}

const _: () = assert!(core::mem::size_of::<Context>() == 22 * 8);

impl Context {
    pub const fn empty() -> Self {
        // All fields are integers. Empty slots are never resumed.
        unsafe { core::mem::zeroed() }
    }
    pub fn new(entry: usize, sp: usize, argc: usize, argv: usize) -> Self {
        Self {
            rip: entry,
            rsp: sp - 8, // SysV entry alignment after a call
            cs: 0x23,
            ss: 0x1b,
            rflags: 0x202,
            rdi: argc,
            rsi: argv,
            ..Self::empty()
        }
    }
    pub fn set_ret(&mut self, v: isize) {
        self.rax = v as usize;
    }
}

// Internal port numbers are fixed by the PC machine model.
pub(super) fn outb(port: u16, val: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") val, options(nostack)) }
}
pub(super) fn inb(port: u16) -> u8 {
    let val;
    unsafe { asm!("in al, dx", in("dx") port, out("al") val, options(nostack)) }
    val
}

const COM1: u16 = 0x3f8;
pub fn putchar(b: u8) {
    while inb(COM1 + 5) & 0x20 == 0 {
        core::hint::spin_loop();
    }
    outb(COM1, b);
}
pub fn getchar() -> Option<u8> {
    (inb(COM1 + 5) & 1 != 0).then(|| inb(COM1))
}

#[repr(C, packed)]
struct Idtr {
    limit: u16,
    base: usize,
}

static mut IDT: [[u32; 4]; 256] = [[0; 4]; 256];
static mut START: usize = 0;
static mut TSC_PER_MS: usize = 1;

fn tsc() -> usize {
    unsafe { core::arch::x86_64::_rdtsc() as usize }
}
pub fn millis() -> usize {
    // The calibration remains constant after init.
    unsafe { tsc().wrapping_sub(START) / TSC_PER_MS }
}

pub fn init() {
    outb(COM1 + 1, 0);
    outb(COM1 + 3, 0x80);
    outb(COM1, 1);
    outb(COM1 + 1, 0);
    outb(COM1 + 3, 3);
    outb(COM1 + 2, 0xc7);
    outb(COM1 + 4, 3);

    // Only INT 0x80 is callable by software at CPL 3.
    unsafe {
        for (i, &pc) in isr_table.iter().enumerate() {
            let v = if i == 33 { 0x80 } else { i };
            let flags = if v == 0x80 { 0xee00 } else { 0x8e00 };
            IDT[v] = [
                (pc as u32 & 0xffff) | (8 << 16),
                (pc as u32 & 0xffff0000) | flags,
                (pc >> 32) as u32,
                0,
            ];
        }
        let idtr = Idtr {
            limit: 4095,
            base: addr_of_mut!(IDT) as usize,
        };
        asm!("lidt [{}]", in(reg) &idtr, options(nostack));
        protect_kernel();
    }

    // Calibrate the timestamp counter over 10 ms using PIT channel 2.
    const RELOAD: u16 = 11932;
    let gate = inb(0x61) & !3;
    outb(0x61, gate);
    outb(0x43, 0xb0);
    outb(0x42, RELOAD as u8);
    outb(0x42, (RELOAD >> 8) as u8);
    let start = tsc();
    outb(0x61, gate | 1);
    while inb(0x61) & 0x20 == 0 {}
    unsafe {
        START = tsc();
        TSC_PER_MS = ((START - start) / 10).max(1);
    }

    // Remap both 8259s away from CPU exceptions. Unmask only PIT IRQ 0.
    for (port, val) in [
        (0x20, 0x11),
        (0xa0, 0x11),
        (0x21, 32),
        (0xa1, 40),
        (0x21, 4),
        (0xa1, 2),
        (0x21, 1),
        (0xa1, 1),
        (0x21, 0xfe),
        (0xa1, 0xff),
    ] {
        outb(port, val);
    }
    outb(0x43, 0x34);
    outb(0x40, RELOAD as u8);
    outb(0x40, (RELOAD >> 8) as u8);
}

pub fn idle() {
    // STI defers recognition of interrupts until after the following HLT.
    // The only unmasked IRQ is the PIT. Its ring-0 handler sends an EOI
    // and resumes directly at CLI, without creating a user trap frame.
    unsafe { asm!("sti", "hlt", "cli") }
}

pub fn run(ctx: &mut Context, frames: &[usize; 512], perms: &[u8; 512]) -> Trap {
    // A task can change RSP without touching memory. IRETQ checks the saved
    // value while still in ring 0, so reject noncanonical values here.
    if !matches!(ctx.rsp >> 47, 0 | 0x1ffff) {
        return Trap::Fault(13, ctx.rsp);
    }
    // No other CPU or interrupt handler can observe partial table updates.
    unsafe {
        for (i, &access) in perms.iter().enumerate() {
            user_pt[i] = if access == 0 || frames[i] == 0 {
                0
            } else {
                let nx = if access & 4 == 0 { NX } else { 0 };
                let write = (access & 2) as u64;
                frames[i] as u64 | 5 | write | nx
            };
        }
        flush_tlb();
        enter_user(ctx);
    }
    match ctx.vector {
        0x80 => Trap::Syscall(
            ctx.rax,
            [ctx.rdi, ctx.rsi, ctx.rdx, ctx.r10, ctx.r8, ctx.r9],
        ),
        32 => {
            outb(0x20, 0x20);
            Trap::Timer
        }
        14 => {
            let addr;
            unsafe { asm!("mov {}, cr2", out(reg) addr, options(nostack)) };
            Trap::Fault(14, addr)
        }
        vector => Trap::Fault(vector, ctx.rip),
    }
}

#[no_mangle]
extern "C" fn x86_kernel_exception(vector: usize, error: usize, rip: usize) -> ! {
    panic!("exception {} error {:#x} rip {:#x}", vector, error, rip)
}

pub fn shutdown() -> ! {
    unsafe {
        // PIIX4 ACPI sleep control, S5.
        asm!("out dx, ax", in("dx") 0x604u16, in("ax") 0x2000u16, options(nostack));
        asm!("cli", "2: hlt", "jmp 2b", options(noreturn));
    }
}
