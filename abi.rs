//! Shared native-endian, 64-bit system call interface.
#![allow(dead_code)]
pub const FORK: usize = 1;
pub const EXIT: usize = 2;
pub const WAIT: usize = 3;
pub const PIPE: usize = 4;
pub const READ: usize = 5;
pub const KILL: usize = 6;
pub const EXEC: usize = 7;
pub const FSTAT: usize = 8;
pub const CHDIR: usize = 9;
pub const DUP: usize = 10;
pub const GETPID: usize = 11;
pub const SBRK: usize = 12;
pub const SLEEP: usize = 13;
pub const UPTIME: usize = 14;
pub const OPEN: usize = 15;
pub const WRITE: usize = 16;
pub const MKNOD: usize = 17;
pub const UNLINK: usize = 18;
pub const LINK: usize = 19;
pub const MKDIR: usize = 20;
pub const CLOSE: usize = 21;
pub const YIELD: usize = 22;
pub const PS: usize = 23;
pub const SHUTDOWN: usize = 24;

pub const WRONLY: usize = 1;
pub const RDWR: usize = 2;
pub const CREATE: usize = 0x200;
pub const TRUNC: usize = 0x400;
pub const APPEND: usize = 0x800;
pub const DIR: u16 = 1;
pub const FILE: u16 = 2;
pub const DEVICE: u16 = 3;
pub const ENTRY: usize = 32;
pub const NAMELEN: usize = ENTRY - 2;
pub const MAXARG: usize = 16;
pub const PATH: usize = 128;
pub const BASE: usize = 0x2000_0000;
pub const END: usize = BASE + 2 * 1024 * 1024;
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Stat {
    pub ino: u16,
    pub kind: u16,
    pub nlink: u16,
    pub major: u16,
    pub size: usize,
}
