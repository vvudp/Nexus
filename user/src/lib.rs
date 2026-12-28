//! Minimal Rust support library for Nexus user programs.
#![no_std]
#[path = "../../abi.rs"]
pub mod abi;
mod arch;
pub mod sys;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    sys::write(2, b"user panic\n");
    sys::exit(101)
}
