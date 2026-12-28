use super::platform::{inb, outb};
use core::arch::asm;
pub fn init() {}
// Polling LBA28 PIO, primary master. Ignore stale errors before a new command.
const DATA: u16 = 0x1f0;
const STATUS: u16 = DATA + 7;
fn ata_ready(drq: bool, check_error: bool) -> bool {
    // Read alternate status four times to let the drive settle.
    for _ in 0..4 {
        inb(0x3f6);
    }
    for _ in 0..1_000_000 {
        let status = inb(STATUS);
        if status == 0 || status == 0xff {
            return false;
        }
        if status & 0x80 == 0 {
            if check_error && status & 0x21 != 0 {
                return false;
            }
            if (status & 8 != 0) == drq {
                return true;
            }
        }
    }
    false
}

pub fn transfer(sector: usize, data: &mut [u8; 512], write: bool) -> bool {
    if sector >= 1 << 28 {
        return false;
    }
    outb(DATA + 6, 0xe0 | (sector >> 24) as u8);
    if !ata_ready(false, false) {
        return false;
    }
    outb(DATA + 2, 1);
    outb(DATA + 3, sector as u8);
    outb(DATA + 4, (sector >> 8) as u8);
    outb(DATA + 5, (sector >> 16) as u8);
    outb(STATUS, if write { 0x30 } else { 0x20 });
    if !ata_ready(true, true) {
        return false;
    }
    // Exactly one sector of little-endian words, with DF clear.
    unsafe {
        if write {
            asm!("rep outsw", in("dx") DATA, inout("rsi") data.as_ptr() => _,
                 inout("rcx") 256usize => _, options(nostack));
        } else {
            asm!("rep insw", in("dx") DATA, inout("rdi") data.as_mut_ptr() => _,
                 inout("rcx") 256usize => _, options(nostack));
        }
    }
    if !ata_ready(false, true) {
        return false;
    }
    if write {
        outb(STATUS, 0xe7); // FLUSH CACHE
        return ata_ready(false, true);
    }
    true
}
