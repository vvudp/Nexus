//! A single-writer inode file system. Home blocks stay cached for the whole boot.
//! All changes made during one syscall form a single redo transaction.
use crate::{abi::*, disk};

type Block = [u8; 512];
const BLOCKS: usize = 4000;
const LOG: usize = 4096;
const MAGIC: &[u8; 8] = b"NEXUSFS1";
const COMMIT: &[u8; 8] = b"NXCOMMIT";
const NINODE: usize = 128;
// 0 super, 1..5 inode records, 5..133 indirect blocks, 133 bitmap.
const BITMAP: usize = 5 + NINODE;
const DATA: usize = BITMAP + 1;
pub const ROOT: usize = 1;
pub const INIT: usize = 2;
pub const MAXFILE: usize = 256 * 512;
const COMMANDS: &[&[u8]] = &[
    b"init",
    b"sh",
    b"ls",
    b"cat",
    b"echo",
    b"mkdir",
    b"rm",
    b"ln",
    b"cp",
    b"wc",
    b"grep",
    b"head",
    b"pwd",
    b"kill",
    b"sleep",
    b"uptime",
    b"ps",
    b"touch",
    b"find",
    b"yes",
    b"help",
    b"shutdown",
    b"usertests",
];

fn io(n: usize, b: &mut Block, write: bool) {
    assert!(disk::transfer(n, b, write), "disk I/O error, sector {}", n)
}
fn bit(b: &Block, i: usize) -> bool {
    b[i / 8] & (1 << (i % 8)) != 0
}
fn set_bit(b: &mut Block, i: usize, value: bool) {
    let m = 1 << (i % 8);
    if value {
        b[i / 8] |= m
    } else {
        b[i / 8] &= !m
    }
}
fn u16at(s: &[u8], i: usize) -> usize {
    u16::from_le_bytes([s[i], s[i + 1]]) as _
}

pub struct Fs {
    blocks: [Block; BLOCKS],
    dirty: Block,
    changed: bool,
}
impl Fs {
    pub const fn empty() -> Self {
        Self {
            blocks: [[0; 512]; BLOCKS],
            dirty: [0; 512],
            changed: false,
        }
    }
    fn edit(&mut self, i: usize) -> &mut Block {
        set_bit(&mut self.dirty, i, true);
        self.changed = true;
        &mut self.blocks[i]
    }
    fn checkpoint(&mut self) {
        for i in 0..BLOCKS {
            if bit(&self.dirty, i) {
                io(i, &mut self.blocks[i], true)
            }
        }
        self.dirty.fill(0);
        io(LOG, &mut self.dirty, true);
        self.changed = false;
    }
    pub fn commit(&mut self) {
        if !self.changed {
            return;
        }
        for i in 0..BLOCKS {
            if bit(&self.dirty, i) {
                io(LOG + 1 + i, &mut self.blocks[i], true)
            }
        }
        self.dirty[504..].copy_from_slice(COMMIT);
        io(LOG, &mut self.dirty, true);
        self.checkpoint()
    }
    pub fn mount(&mut self, image: &[u8]) {
        io(LOG, &mut self.dirty, false);
        if &self.dirty[504..] == COMMIT {
            log!("fs: replaying journal");
            for i in 0..BLOCKS {
                if bit(&self.dirty, i) {
                    io(LOG + 1 + i, &mut self.blocks[i], false)
                }
            }
            self.checkpoint();
        }
        assert!(self.dirty == [0; 512], "invalid journal");
        io(0, &mut self.blocks[0], false);
        if self.blocks[0] == [0; 512] {
            self.edit(0)[..8].copy_from_slice(MAGIC);
            self.alloc_inode(ROOT, DIR, 0);
            self.insert(ROOT, b".", ROOT).unwrap();
            self.insert(ROOT, b"..", ROOT).unwrap();
            self.alloc_inode(INIT, FILE, 0);
            for name in COMMANDS {
                self.insert(ROOT, name, INIT).unwrap();
            }
            self.set_links(INIT, COMMANDS.len() as u16);
            self.create(ROOT, b"console", DEVICE, 1).unwrap();
            self.create(ROOT, b"tmp", DIR, 0).unwrap();
            self.create(ROOT, b"README", FILE, 0)
                .and_then(|ino| {
                    self.write(
                        ino,
                        0,
                        b"Nexus: a Rust teaching kernel. Type help to list commands.\n",
                    )
                })
                .unwrap();
            log!("fs: formatted");
        } else {
            assert_eq!(&self.blocks[0][..8], MAGIC, "invalid disk");
            for i in 1..BLOCKS {
                if i < DATA || bit(&self.blocks[BITMAP], i) {
                    io(i, &mut self.blocks[i], false)
                }
            }
            // Open descriptions do not survive reboot.
            for i in 3..NINODE {
                self.reclaim(i)
            }
            log!("fs: mounted");
        }
        self.upgrade(INIT, image);
        self.commit();
    }
    pub fn protected(&self, i: usize) -> bool {
        i <= 3 || self.blocks[1 + i / 32][i % 32 * 16 + 6] != 0
    }
    /// Install an additional Rust executable. Never take over a user-created path.
    pub fn install(&mut self, name: &[u8], image: &[u8]) {
        let i = match self.resolve(ROOT, name) {
            Some(i) if i > 3 && self.protected(i) => i,
            Some(_) => return,
            None => {
                let Some(i) = self.create(ROOT, name, FILE, 0) else {
                    return;
                };
                self.record(i)[6] = 1;
                i
            }
        };
        self.upgrade(i, image);
        self.commit();
    }
    fn upgrade(&mut self, ino: usize, image: &[u8]) {
        // Upgrade bundled executables without erasing user files.
        let mut buf = [0; 512];
        if self.stat(ino).size != image.len()
            || image.chunks(512).enumerate().any(|(i, s)| {
                self.read(ino, i * 512, &mut buf) != Some(s.len()) || &buf[..s.len()] != s
            })
        {
            self.truncate(ino);
            assert_eq!(
                self.write(ino, 0, image),
                Some(image.len()),
                "no space for program"
            );
        }
    }
    pub fn stat(&self, ino: usize) -> Stat {
        let b = &self.blocks[1 + ino / 32][ino % 32 * 16..];
        Stat {
            ino: ino as u16,
            kind: u16at(b, 0) as _,
            nlink: u16at(b, 2) as _,
            major: u16at(b, 4) as _,
            size: u32::from_le_bytes(b[8..12].try_into().unwrap()) as _,
        }
    }
    fn record(&mut self, i: usize) -> &mut [u8] {
        &mut self.edit(1 + i / 32)[i % 32 * 16..i % 32 * 16 + 16]
    }
    fn alloc_inode(&mut self, i: usize, kind: u16, major: u16) {
        let r = self.record(i);
        r.fill(0);
        r[..2].copy_from_slice(&kind.to_le_bytes());
        r[2] = 1;
        r[4..6].copy_from_slice(&major.to_le_bytes());
    }
    fn set_links(&mut self, i: usize, n: u16) {
        self.record(i)[2..4].copy_from_slice(&n.to_le_bytes())
    }
    fn block(&self, i: usize, index: usize) -> usize {
        u16at(&self.blocks[5 + i], index * 2)
    }
    pub fn truncate(&mut self, i: usize) {
        for index in 0..self.stat(i).size.div_ceil(512) {
            let b = self.block(i, index);
            set_bit(self.edit(BITMAP), b, false);
        }
        self.edit(5 + i).fill(0);
        self.record(i)[8..12].fill(0);
    }
    pub fn reclaim(&mut self, i: usize) {
        let st = self.stat(i);
        if st.kind != 0 && st.nlink == 0 {
            self.truncate(i);
            self.record(i).fill(0);
        }
    }
    pub fn read(&self, i: usize, off: usize, out: &mut [u8]) -> Option<usize> {
        let len = out.len().min(self.stat(i).size.saturating_sub(off));
        let mut n = 0;
        while n < len {
            let pos = off + n;
            let b = self.block(i, pos / 512);
            if !(DATA..BLOCKS).contains(&b) {
                return None;
            }
            let k = (512 - pos % 512).min(len - n);
            out[n..n + k].copy_from_slice(&self.blocks[b][pos % 512..pos % 512 + k]);
            n += k;
        }
        Some(len)
    }
    pub fn write(&mut self, i: usize, off: usize, src: &[u8]) -> Option<usize> {
        let size = self.stat(i).size;
        if off > size {
            return None;
        }
        let len = src.len().min(MAXFILE - off);
        let mut n = 0;
        while n < len {
            let pos = off + n;
            let index = pos / 512;
            let mut b = self.block(i, index);
            if b == 0 {
                let Some(free) = (DATA..BLOCKS).find(|&j| !bit(&self.blocks[BITMAP], j)) else {
                    break;
                };
                b = free;
                set_bit(self.edit(BITMAP), b, true);
                self.edit(5 + i)[2 * index..2 * index + 2]
                    .copy_from_slice(&(b as u16).to_le_bytes());
                self.edit(b).fill(0);
            }
            let k = (512 - pos % 512).min(len - n);
            self.edit(b)[pos % 512..pos % 512 + k].copy_from_slice(&src[n..n + k]);
            n += k;
        }
        if n == 0 && !src.is_empty() {
            return None;
        }
        if off + n > size {
            self.record(i)[8..12].copy_from_slice(&((off + n) as u32).to_le_bytes())
        }
        Some(n)
    }
    fn lookup(&self, dir: usize, name: &[u8]) -> Option<(usize, usize)> {
        if self.stat(dir).kind != DIR {
            return None;
        }
        let mut e = [0; ENTRY];
        for off in (0..self.stat(dir).size).step_by(ENTRY) {
            self.read(dir, off, &mut e)?;
            let i = u16at(&e, 0);
            if i > 0 && i < NINODE && e[2..].split(|&b| b == 0).next() == Some(name) {
                return Some((i, off));
            }
        }
        None
    }
    pub fn resolve(&self, cwd: usize, path: &[u8]) -> Option<usize> {
        if path.is_empty() {
            return None;
        }
        let mut i = if path.starts_with(b"/") { ROOT } else { cwd };
        for name in path.split(|&b| b == b'/').filter(|n| !n.is_empty()) {
            i = self.lookup(i, name)?.0;
        }
        Some(i)
    }
    fn parent<'a>(&self, cwd: usize, path: &'a [u8]) -> Option<(usize, &'a [u8])> {
        let end = path.iter().rposition(|&b| b != b'/')? + 1;
        let start = path[..end]
            .iter()
            .rposition(|&b| b == b'/')
            .map_or(0, |i| i + 1);
        let dir = if start == 0 {
            cwd
        } else {
            self.resolve(cwd, &path[..start])?
        };
        let name = &path[start..end];
        let st = self.stat(dir);
        (name != b"." && name != b".." && name.len() <= NAMELEN && st.kind == DIR && st.nlink > 0)
            .then_some((dir, name))
    }
    fn insert(&mut self, dir: usize, name: &[u8], ino: usize) -> Option<()> {
        let mut e = [0; ENTRY];
        let mut off = 0;
        while self.read(dir, off, &mut e)? == ENTRY && u16at(&e, 0) != 0 {
            off += ENTRY
        }
        e.fill(0);
        e[..2].copy_from_slice(&(ino as u16).to_le_bytes());
        e[2..2 + name.len()].copy_from_slice(name);
        self.write(dir, off, &e)?;
        Some(())
    }
    pub fn create(&mut self, cwd: usize, path: &[u8], kind: u16, major: u16) -> Option<usize> {
        let (dir, name) = self.parent(cwd, path)?;
        if self.lookup(dir, name).is_some() {
            return None;
        }
        let i = (3..NINODE).find(|&i| self.stat(i).kind == 0)?;
        self.alloc_inode(i, kind, major);
        if (kind == DIR
            && self
                .insert(i, b".", i)
                .and_then(|_| self.insert(i, b"..", dir))
                .is_none())
            || self.insert(dir, name, i).is_none()
        {
            self.set_links(i, 0);
            self.reclaim(i);
            return None;
        }
        Some(i)
    }
    pub fn link(&mut self, cwd: usize, old: &[u8], new: &[u8]) -> Option<()> {
        let i = self.resolve(cwd, old)?;
        let st = self.stat(i);
        let (dir, name) = self.parent(cwd, new)?;
        if self.protected(i) || st.kind == DIR || self.lookup(dir, name).is_some() {
            return None;
        }
        let n = st.nlink.checked_add(1)?;
        self.insert(dir, name, i)?;
        self.set_links(i, n);
        Some(())
    }
    pub fn unlink(&mut self, cwd: usize, path: &[u8]) -> Option<usize> {
        let (dir, name) = self.parent(cwd, path)?;
        let (i, off) = self.lookup(dir, name)?;
        if self.protected(i) {
            return None;
        }
        let st = self.stat(i);
        if st.kind == DIR {
            for pos in (ENTRY * 2..st.size).step_by(ENTRY) {
                let mut e = [0; 2];
                self.read(i, pos, &mut e)?;
                if e != [0; 2] {
                    return None;
                }
            }
        }
        self.write(dir, off, &[0; ENTRY])?;
        self.set_links(i, st.nlink - 1);
        Some(i)
    }
}
