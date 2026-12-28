//! Compile-time HAL. The scheduler owns one opaque Context per task and lends
//! the active user map to the backend only for the duration of run(). See
//! docs/PORTING.md for the complete trap, mapping and device contracts.
#[cfg(target_arch = "aarch64")]
#[path = "aarch64.rs"]
mod platform;
#[cfg(target_arch = "riscv64")]
#[path = "riscv64.rs"]
mod platform;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64.rs"]
mod platform;
pub use platform::*;

#[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
#[path = "virtio.rs"]
pub mod disk;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64/ata.rs"]
pub mod disk;
