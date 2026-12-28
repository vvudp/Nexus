//! Per-process descriptors refer to shared open descriptions. Only the last
//! reference closes a pipe endpoint or releases an unlinked file.
use crate::{abi::*, arch, fs::Fs, put};
pub const NFD: usize = 16;
const NFILE: usize = 96;
const NPIPE: usize = 16;
const CAP: usize = 512;

#[derive(Clone, Copy)]
pub struct Fds([Option<usize>; NFD]);
impl Fds {
    pub const fn empty() -> Self {
        Self([None; NFD])
    }
    fn vacant(&self) -> Option<usize> {
        self.0.iter().position(Option::is_none)
    }
    fn get(&self, fd: usize) -> Option<usize> {
        *self.0.get(fd)?
    }
}
#[derive(Clone, Copy)]
enum Node {
    Inode(usize),
    Pipe(usize),
}
#[derive(Clone, Copy)]
struct File {
    node: Node,
    offset: usize,
    flags: usize,
    refs: usize,
}
impl File {
    const fn new(node: Node, flags: usize) -> Self {
        Self {
            node,
            flags,
            offset: 0,
            refs: 1,
        }
    }
}
#[derive(Clone, Copy)]
struct Pipe {
    buf: [u8; CAP],
    head: usize,
    len: usize,
    reader: bool,
    writer: bool,
}
impl Pipe {
    const fn empty() -> Self {
        Self {
            buf: [0; CAP],
            head: 0,
            len: 0,
            reader: false,
            writer: false,
        }
    }
    fn read(&mut self, out: &mut [u8]) -> Io {
        if self.len == 0 && self.writer {
            return Io::Block;
        }
        let n = out.len().min(self.len);
        for b in &mut out[..n] {
            *b = self.buf[self.head];
            self.head = (self.head + 1) % CAP;
        }
        self.len -= n;
        Io::Done(n)
    }
    fn write(&mut self, src: &[u8]) -> Io {
        if !self.reader {
            return Io::Error;
        }
        let n = src.len().min(CAP - self.len);
        if n == 0 {
            return Io::Block;
        }
        for &b in &src[..n] {
            self.buf[(self.head + self.len) % CAP] = b;
            self.len += 1;
        }
        Io::Done(n)
    }
}
struct Line {
    data: [u8; 256],
    len: usize,
    ready: bool,
}
impl Line {
    fn read(&mut self, out: &mut [u8]) -> Io {
        while !self.ready {
            let Some(b) = arch::getchar() else {
                return Io::Block;
            };
            match b {
                4 => self.ready = true,
                8 | 127 | 21 => {
                    while self.len > 0 {
                        self.len -= 1;
                        for c in [8, 32, 8] {
                            put(c)
                        }
                        if b != 21 {
                            break;
                        }
                    }
                }
                3 => {
                    self.len = 0;
                    put(b'^');
                    put(b'C');
                    put(b'\n');
                    self.data[0] = 10;
                    self.len = 1;
                    self.ready = true
                }
                b'\r' | b'\n' | b'\t' | 32..=126 | 128..=255 => {
                    let ch = if b == 13 { 10 } else { b };
                    put(ch);
                    self.data[self.len] = ch;
                    self.len += 1;
                    self.ready = ch == 10 || self.len == self.data.len();
                }
                _ => (),
            }
        }
        let n = self.len.min(out.len());
        out[..n].copy_from_slice(&self.data[..n]);
        self.data.copy_within(n..self.len, 0);
        self.len -= n;
        self.ready = self.len != 0;
        Io::Done(n)
    }
}
pub enum Io {
    Done(usize),
    Block,
    Error,
}
pub struct Files {
    open: [File; NFILE],
    pipes: [Pipe; NPIPE],
    console: Line,
}
impl Files {
    pub const fn empty() -> Self {
        Self {
            open: [File {
                refs: 0,
                ..File::new(Node::Inode(0), 0)
            }; NFILE],
            pipes: [Pipe::empty(); NPIPE],
            console: Line {
                data: [0; 256],
                len: 0,
                ready: false,
            },
        }
    }
    pub fn inherited(&mut self, fds: Fds) {
        for &id in fds.0.iter().flatten() {
            self.open[id].refs += 1
        }
    }
    pub fn holds(&self, ino: usize) -> bool {
        self.open
            .iter()
            .any(|f| f.refs > 0 && matches!(f.node,Node::Inode(i) if i==ino))
    }
    pub fn dup(&mut self, fds: &mut Fds, fd: usize) -> Option<isize> {
        let id = fds.get(fd)?;
        let dst = fds.vacant()?;
        fds.0[dst] = Some(id);
        self.open[id].refs += 1;
        Some(dst as _)
    }
    pub fn open(
        &mut self,
        fds: &mut Fds,
        fs: &mut Fs,
        cwd: usize,
        path: &[u8],
        flags: usize,
    ) -> Option<isize> {
        let fd = fds.vacant()?;
        let id = self.open.iter().position(|f| f.refs == 0)?;
        let writable = flags & 3 != 0;
        if flags & 3 == 3 || (flags & TRUNC != 0 && !writable) {
            return None;
        }
        let i = match fs.resolve(cwd, path) {
            Some(i) => i,
            None if flags & CREATE != 0 => fs.create(cwd, path, FILE, 0)?,
            None => return None,
        };
        let st = fs.stat(i);
        if (st.kind == DIR && flags != 0)
            || (st.kind == FILE && fs.protected(i) && writable)
            || (st.kind == DEVICE && st.major != 1)
        {
            return None;
        }
        if flags & TRUNC != 0 && st.kind == FILE {
            fs.truncate(i)
        }
        self.open[id] = File::new(Node::Inode(i), flags);
        fds.0[fd] = Some(id);
        Some(fd as _)
    }
    pub fn pipe(&mut self, fds: &mut Fds) -> Option<[usize; 2]> {
        let index = self.pipes.iter().position(|p| !p.reader && !p.writer)?;
        let mut slots = fds
            .0
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_none())
            .map(|(i, _)| i);
        let pair = [slots.next()?, slots.next()?];
        let mut vacant = self
            .open
            .iter()
            .enumerate()
            .filter(|(_, f)| f.refs == 0)
            .map(|(i, _)| i);
        let ids = [vacant.next()?, vacant.next()?];
        for j in 0..2 {
            fds.0[pair[j]] = Some(ids[j]);
            self.open[ids[j]] = File::new(Node::Pipe(index), j);
        }
        self.pipes[index] = Pipe {
            reader: true,
            writer: true,
            ..Pipe::empty()
        };
        Some(pair)
    }
    pub fn close(&mut self, fds: &mut Fds, fd: usize) -> Option<usize> {
        let id = fds.0.get_mut(fd)?.take()?;
        let f = &mut self.open[id];
        f.refs -= 1;
        if f.refs == 0 {
            match f.node {
                Node::Inode(i) => return Some(i),
                Node::Pipe(i) if f.flags == WRONLY => self.pipes[i].writer = false,
                Node::Pipe(i) => self.pipes[i].reader = false,
            }
        }
        Some(0)
    }
    pub fn stat(&self, fds: &Fds, fd: usize, fs: &Fs) -> Option<Stat> {
        match self.open[fds.get(fd)?].node {
            Node::Inode(i) => Some(fs.stat(i)),
            _ => None,
        }
    }
    pub fn read(&mut self, fds: &Fds, fd: usize, fs: &Fs, out: &mut [u8]) -> Io {
        let Some(id) = fds.get(fd) else {
            return Io::Error;
        };
        let f = &mut self.open[id];
        if f.flags & 3 == WRONLY {
            return Io::Error;
        }
        if out.is_empty() {
            return Io::Done(0);
        }
        match f.node {
            Node::Pipe(i) => self.pipes[i].read(out),
            Node::Inode(i) if fs.stat(i).kind == DEVICE => self.console.read(out),
            Node::Inode(i) => {
                let Some(n) = fs.read(i, f.offset, out) else {
                    return Io::Error;
                };
                f.offset += n;
                Io::Done(n)
            }
        }
    }
    pub fn write(&mut self, fds: &Fds, fd: usize, fs: &mut Fs, src: &[u8]) -> Io {
        let Some(id) = fds.get(fd) else {
            return Io::Error;
        };
        let f = &mut self.open[id];
        if f.flags & 3 == 0 {
            return Io::Error;
        }
        if src.is_empty() {
            return Io::Done(0);
        }
        match f.node {
            Node::Pipe(i) => self.pipes[i].write(src),
            Node::Inode(i) if fs.stat(i).kind == DEVICE => {
                for &c in src {
                    put(c)
                }
                Io::Done(src.len())
            }
            Node::Inode(i) => {
                let off = if f.flags & APPEND != 0 {
                    fs.stat(i).size
                } else {
                    f.offset
                };
                let Some(n) = fs.write(i, off, src) else {
                    return Io::Error;
                };
                f.offset = off + n;
                Io::Done(n)
            }
        }
    }
}
