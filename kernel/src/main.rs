#![no_std]
#![no_main]

#[path = "../../abi.rs"]
mod abi;
mod arch;
use arch::disk;
pub enum Trap {
    Syscall(usize, [usize; 6]),
    Timer,
    Fault(usize, usize),
}
struct Console;
impl core::fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() {
            put(b)
        }
        Ok(())
    }
}
fn put(b: u8) {
    if b == b'\n' {
        arch::putchar(b'\r')
    }
    arch::putchar(b)
}
macro_rules! log {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _=writeln!(crate::Console,$($arg)*);
    }}
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    log!("kernel panic: {}", info);
    arch::shutdown()
}
#[no_mangle]
extern "C" fn kmain() -> ! {
    arch::init();
    log!("Nexus {}", env!("CARGO_PKG_VERSION"));
    disk::init();
    // Single boot CPU. Interrupt handlers never access Kernel. This is the sole
    // reference to the kernel for its entire lifetime.
    static mut KERNEL: proc::Kernel = proc::Kernel::empty();
    unsafe { (&mut *core::ptr::addr_of_mut!(KERNEL)).start() }
}
mod file;
mod fs;
mod proc;
mod vm;
