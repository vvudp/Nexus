//! Register bindings for the native trap instruction.
#[inline(always)]
pub fn call(n: usize, a: usize, b: usize, c: usize) -> isize {
    let result: isize;
    unsafe {
        #[cfg(target_arch = "riscv64")]
        core::arch::asm!("ecall", in("a7") n, inlateout("a0") a=>result, in("a1") b, in("a2") c, options(nostack));
        #[cfg(target_arch = "aarch64")]
        core::arch::asm!("svc 0", in("x8") n, inlateout("x0") a=>result, in("x1") b, in("x2") c, options(nostack));
        #[cfg(target_arch = "x86_64")]
        core::arch::asm!("int 0x80", inlateout("rax") n=>result, in("rdi") a, in("rsi") b, in("rdx") c, options(nostack));
    }
    result
}
