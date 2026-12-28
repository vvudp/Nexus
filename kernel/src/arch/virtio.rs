//! Synchronous block transport. There is just one CPU and one outstanding request.
//! The launcher uses write-through caching to preserve the journal write order.
use super::BUS;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
const N: usize = 8;
#[repr(C)]
#[derive(Clone, Copy)]
struct Desc {
    address: u64,
    len: u32,
    flags: u16,
    next: u16,
}
#[repr(C, align(4096))]
struct Queue {
    desc: [Desc; N],
    avail: [u16; N + 3],
    padding: [u8; 4096 - 16 * N - 2 * (N + 3)],
    used: [u16; 3 + 4 * N],
    header: [u64; 2],
    status: u8,
}
static mut QUEUE: Queue = unsafe { core::mem::zeroed() };
static mut BASE: usize = 0;
unsafe fn get(offset: usize) -> u32 {
    read_volatile((BASE + offset) as *const u32)
}
unsafe fn set(offset: usize, value: u32) {
    write_volatile((BASE + offset) as *mut u32, value)
}
pub fn init() {
    unsafe {
        for i in 0..BUS.2 {
            BASE = BUS.0 + i * BUS.1;
            if get(0) == 0x74726976 && get(8) == 2 {
                let version = get(4);
                assert!(version == 1 || version == 2);
                set(0x70, 0);
                while get(0x70) != 0 {
                    core::hint::spin_loop()
                }
                set(0x70, 1);
                set(0x70, 3);
                set(0x24, 0);
                set(0x20, 0);
                if version == 2 {
                    set(0x24, 1);
                    set(0x20, 1); // VIRTIO_F_VERSION_1
                    set(0x70, 11);
                    assert!(get(0x70) & 8 != 0);
                } else {
                    set(0x28, 4096)
                }
                set(0x30, 0);
                assert!(get(0x34) >= N as u32);
                set(0x38, N as u32);
                let p = addr_of_mut!(QUEUE) as usize;
                if version == 1 {
                    set(0x3c, 4096);
                    set(0x40, (p >> 12) as u32);
                } else {
                    for (reg, addr) in [(0x80, p), (0x90, p + 16 * N), (0xa0, p + 4096)] {
                        set(reg, addr as u32);
                        set(reg + 4, (addr >> 32) as u32);
                    }
                    set(0x44, 1);
                }
                set(0x70, get(0x70) | 4);
                return;
            }
        }
        panic!("virtio-blk missing")
    }
}
pub fn transfer(sector: usize, data: &mut [u8; 512], write: bool) -> bool {
    unsafe {
        let q = addr_of_mut!(QUEUE);
        (*q).header = [write as u64, sector as u64];
        (*q).status = 255;
        (*q).desc[0] = Desc {
            address: addr_of_mut!((*q).header) as u64,
            len: 16,
            flags: 1,
            next: 1,
        };
        (*q).desc[1] = Desc {
            address: data.as_mut_ptr() as u64,
            len: 512,
            flags: if write { 1 } else { 3 },
            next: 2,
        };
        (*q).desc[2] = Desc {
            address: addr_of_mut!((*q).status) as u64,
            len: 1,
            flags: 2,
            next: 0,
        };
        let idx = (*q).avail[1];
        (*q).avail[2 + idx as usize % N] = 0;
        (*q).avail[0] = 1; // suppress used-buffer interrupts
        fence(Ordering::SeqCst);
        write_volatile(addr_of_mut!((*q).avail[1]), idx.wrapping_add(1));
        fence(Ordering::SeqCst);
        set(0x50, 0);
        let start = crate::arch::millis();
        while read_volatile(addr_of_mut!((*q).used[1])) == idx {
            if crate::arch::millis().wrapping_sub(start) > 5000 {
                return false;
            }
            core::hint::spin_loop();
        }
        fence(Ordering::SeqCst);
        set(0x64, get(0x60));
        read_volatile(addr_of_mut!((*q).status)) == 0
    }
}
