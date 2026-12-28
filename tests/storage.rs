//! Run the real filesystem against a sector store that records write order.
//! Reboot from every possible prefix of a transaction, including the journal
//! payload, commit marker, partial checkpoint and final journal clear.
#[path = "../abi.rs"]
mod abi;
macro_rules! log {
    ($($arg:tt)*) => {};
}
#[path = "../kernel/src/fs.rs"]
mod fs;
use abi::*;
use fs::{Fs, MAXFILE, ROOT};

mod disk {
    use std::cell::RefCell;
    type Block = [u8; 512];
    #[derive(Default)]
    pub struct Disk {
        pub blocks: Vec<Block>,
        pub writes: Vec<(usize, Block)>,
    }
    thread_local! {
        pub static DEV:RefCell<Disk>=RefCell::new(Disk{blocks:vec![[0;512];8192],writes:vec![]});
    }
    pub fn transfer(i: usize, b: &mut Block, write: bool) -> bool {
        DEV.with_borrow_mut(|d| {
            if write {
                d.blocks[i] = *b;
                d.writes.push((i, *b));
            } else {
                *b = d.blocks[i]
            }
        });
        true
    }
}
fn mount() -> Box<Fs> {
    let mut fs = Box::new(Fs::empty());
    fs.mount(b"init");
    fs
}

#[test]
fn crash_at_every_write() {
    let mut disk = mount();
    let mut snapshot = disk::DEV.with_borrow_mut(|d| {
        d.writes.clear();
        d.blocks.clone()
    });
    let dir = disk.create(ROOT, b"state", DIR, 0).unwrap();
    let i = disk.create(dir, b"record", FILE, 0).unwrap();
    disk.link(ROOT, b"state/record", b"alias").unwrap();
    let bytes = [42; 1100];
    assert_eq!(disk.write(i, 0, &bytes), Some(bytes.len()));
    disk.commit();
    let writes = disk::DEV.with_borrow_mut(|d| std::mem::take(&mut d.writes));
    assert!(writes.len() > 10);
    let mut committed = false;
    for (sector, block) in writes {
        snapshot[sector] = block;
        if sector == 4096 && &block[504..] == b"NXCOMMIT" {
            committed = true
        }
        disk::DEV.with_borrow_mut(|d| d.blocks.clone_from(&snapshot));
        let recovered = mount();
        assert_eq!(recovered.resolve(ROOT, b"state").is_some(), committed);
        assert_eq!(recovered.resolve(ROOT, b"alias").is_some(), committed);
        if committed {
            assert_eq!(recovered.resolve(ROOT, b"state/record"), Some(i));
            assert_eq!(recovered.stat(i).nlink, 2);
            let mut buf = [0; 1100];
            assert_eq!(recovered.read(i, 0, &mut buf), Some(bytes.len()));
            assert_eq!(buf, bytes);
        }
        disk::DEV.with_borrow(|d| assert_eq!(d.blocks[4096], [0; 512]));
    }
    assert!(committed);
}

#[test]
fn exhausted_disk_recovers_after_unlink() {
    let mut disk = mount();
    let buf = [1; MAXFILE];
    let mut full = false;
    for i in 0..32 {
        let ino = disk
            .create(ROOT, format!("f{i}").as_bytes(), FILE, 0)
            .unwrap();
        if disk.write(ino, 0, &buf) != Some(MAXFILE) {
            full = true;
            break;
        }
    }
    assert!(full);
    assert!(disk.create(ROOT, b"newdir", DIR, 0).is_none());
    assert!(disk.resolve(ROOT, b"newdir").is_none());
    // Simulate losing the last open descriptor on reset.
    let orphan = disk.unlink(ROOT, b"f0").unwrap();
    disk.commit();
    let mut recovered = mount();
    assert_eq!(recovered.stat(orphan).kind, 0);
    let i = recovered.create(ROOT, b"again", FILE, 0).unwrap();
    assert_eq!(recovered.write(i, 0, &buf), Some(MAXFILE));
}

#[test]
fn upgrade_preserves_user_files() {
    let mut disk = mount();
    let i = disk.create(ROOT, b"local", FILE, 0).unwrap();
    disk.write(i, 0, b"mine").unwrap();
    disk.commit();
    disk.install(b"local", b"foreign");
    disk.install(b"sample", b"one");
    disk.install(b"sample", b"two");
    let mut recovered = mount();
    let mut buf = [0; 4];
    assert_eq!(recovered.read(i, 0, &mut buf), Some(4));
    assert_eq!(&buf, b"mine");
    let j = recovered.resolve(ROOT, b"sample").unwrap();
    assert_eq!(recovered.read(j, 0, &mut buf), Some(3));
    assert_eq!(&buf[..3], b"two");
    assert!(recovered.unlink(ROOT, b"sample").is_none());
}
