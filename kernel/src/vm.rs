//! User memory is disjoint from the kernel. The kernel never dereferences a
//! user virtual address, even when the corresponding process is running.
use crate::{abi::*, arch::Context};

const PAGE: usize = 4096;
const STACK: usize = END - 256 * 1024;
const LIMIT: usize = STACK - PAGE;
const COUNT: usize = 16384;
#[repr(C, align(4096))]
struct Frame([u8; PAGE]);

/// Physical memory is identity-mapped by the architecture. A frame is either
/// on the free stack or referenced by one or more immutable mappings, or by
/// exactly one writable mapping.
pub struct Memory {
    frames: [Frame; COUNT],
    refs: [u16; COUNT],
    free: [u16; COUNT],
    available: usize,
}

#[derive(Clone, Copy)]
pub struct Space {
    ids: [u16; 512],
    perms: [u8; 512],
    heap: usize,
    brk: usize,
}
impl Space {
    pub const fn empty() -> Self {
        Self {
            ids: [0; 512],
            perms: [0; 512],
            heap: 0,
            brk: 0,
        }
    }
    pub fn check(&self, addr: usize, len: usize, access: u8) -> Option<core::ops::Range<usize>> {
        let lo = addr.checked_sub(BASE)?;
        let hi = lo.checked_add(len)?;
        if hi > END - BASE
            || self.perms[lo / PAGE..hi.div_ceil(PAGE)]
                .iter()
                .any(|p| p & access == 0)
        {
            return None;
        }
        Some(lo..hi)
    }
    pub fn grow(&mut self, mem: &mut Memory, delta: isize) -> Option<isize> {
        let old = self.brk;
        let new = old.checked_add_signed(delta)?;
        if new < self.heap || new > LIMIT {
            return None;
        }
        let a = (old - BASE).div_ceil(PAGE);
        let b = (new - BASE).div_ceil(PAGE);
        if new > old {
            if b - a > mem.available {
                return None;
            }
            if old % PAGE != 0 {
                mem.frames[self.ids[a - 1] as usize].0[old % PAGE..].fill(0);
            }
            for j in a..b {
                self.ids[j] = mem.alloc();
                self.perms[j] = 3;
            }
        } else {
            for j in b..a {
                mem.put(self.ids[j]);
                self.perms[j] = 0;
            }
        }
        self.brk = new;
        Some(old as isize)
    }
}
pub type Str = [u8; PATH];
pub fn bytes(s: &Str) -> &[u8] {
    s.split(|&b| b == 0).next().unwrap()
}
pub struct Args {
    pub strings: [Str; MAXARG],
    pub count: usize,
}
impl Args {
    pub fn init() -> Self {
        let mut a = Self {
            strings: [[0; PATH]; MAXARG],
            count: 1,
        };
        a.strings[0][..4].copy_from_slice(b"init");
        a
    }
}
impl Memory {
    pub const fn empty() -> Self {
        Self {
            frames: [const { Frame([0; PAGE]) }; COUNT],
            refs: [0; COUNT],
            free: [0; COUNT],
            available: 0,
        }
    }
    pub fn init(&mut self) {
        for i in 0..COUNT {
            self.free[i] = (COUNT - 1 - i) as u16;
        }
        self.available = COUNT;
    }
    // Reserve the total number of required frames before starting a mutation.
    fn alloc(&mut self) -> u16 {
        self.available -= 1;
        let id = self.free[self.available];
        self.refs[id as usize] = 1;
        self.frames[id as usize].0.fill(0);
        id
    }
    fn put(&mut self, id: u16) {
        let count = &mut self.refs[id as usize];
        *count -= 1;
        if *count == 0 {
            self.free[self.available] = id;
            self.available += 1;
        }
    }
    pub fn release(&mut self, vm: &mut Space) {
        for (j, perm) in vm.perms.iter_mut().enumerate() {
            if *perm != 0 {
                self.put(vm.ids[j]);
                *perm = 0;
            }
        }
    }
    pub fn run(&mut self, vm: &Space, ctx: &mut Context) -> crate::Trap {
        let mut frames = [0usize; 512];
        let base = self.frames.as_mut_ptr() as usize;
        for (j, dst) in frames.iter_mut().enumerate() {
            if vm.perms[j] != 0 {
                *dst = base + vm.ids[j] as usize * PAGE
            }
        }
        crate::arch::run(ctx, &frames, &vm.perms)
    }
    pub fn duplicate(&mut self, child: &mut Space) -> Option<()> {
        if child.perms.iter().filter(|&&p| p & 2 != 0).count() > self.available {
            return None;
        }
        for (j, &p) in child.perms.iter().enumerate() {
            if p == 0 {
                continue;
            }
            let src = child.ids[j] as usize;
            if p & 2 == 0 {
                self.refs[src] += 1;
            } else {
                let dst = self.alloc();
                self.frames[dst as usize].0 = self.frames[src].0;
                child.ids[j] = dst;
            }
        }
        Some(())
    }
    pub fn read(&self, vm: &Space, va: usize, out: &mut [u8]) -> Option<()> {
        let range = vm.check(va, out.len(), 1)?;
        let mut n = 0;
        while n < out.len() {
            let pos = range.start + n;
            let k = (PAGE - pos % PAGE).min(out.len() - n);
            let page = &self.frames[vm.ids[pos / PAGE] as usize].0;
            out[n..n + k].copy_from_slice(&page[pos % PAGE..pos % PAGE + k]);
            n += k;
        }
        Some(())
    }
    pub fn copyout(&mut self, vm: &Space, va: usize, data: &[u8]) -> Option<()> {
        vm.check(va, data.len(), 2)?;
        self.populate(vm, va, data);
        Some(())
    }
    // The loader may also populate read-only pages before userspace sees them.
    fn populate(&mut self, vm: &Space, va: usize, data: &[u8]) {
        let mut n = 0;
        while n < data.len() {
            let pos = va - BASE + n;
            let k = (PAGE - pos % PAGE).min(data.len() - n);
            let page = &mut self.frames[vm.ids[pos / PAGE] as usize].0;
            page[pos % PAGE..pos % PAGE + k].copy_from_slice(&data[n..n + k]);
            n += k;
        }
    }
    pub fn string(&self, vm: &Space, va: usize) -> Option<Str> {
        let mut s = [0; PATH];
        for (i, b) in s.iter_mut().enumerate() {
            self.read(vm, va + i, core::slice::from_mut(b))?;
            if *b == 0 {
                return Some(s);
            }
        }
        None
    }
    pub fn args(&self, vm: &Space, argv: usize) -> Option<Args> {
        let mut a = Args {
            strings: [[0; PATH]; MAXARG],
            count: 0,
        };
        for i in 0..=MAXARG {
            let mut slot = [0; 8];
            self.read(vm, argv + i * 8, &mut slot)?;
            let addr = usize::from_ne_bytes(slot);
            if addr == 0 {
                return Some(a);
            }
            *a.strings.get_mut(i)? = self.string(vm, addr)?;
            a.count += 1;
        }
        None
    }
    /// Validate all headers before replacing any byte of the caller's image.
    pub fn load(&mut self, file: &[u8], args: &Args) -> Option<(Space, Context)> {
        let word = |s: &[u8], i| usize::from_le_bytes(s[i..i + 8].try_into().unwrap());
        let half = |s: &[u8], i| u16::from_le_bytes(s[i..i + 2].try_into().unwrap()) as usize;
        if file.len() < 64
            || &file[..7] != b"\x7fELF\x02\x01\x01"
            || half(file, 16) != 2
            || half(file, 18) != crate::arch::ELF_MACHINE
            || half(file, 54) != 56
        {
            return None;
        }
        let pc = word(file, 24);
        let ph = word(file, 32);
        let table = file.get(ph..ph.checked_add(half(file, 56) * 56)?)?;
        let mut vm = Space::empty();
        let mut segments = [(0, 0, 0); 16];
        let mut n = 0;
        for h in table.chunks_exact(56) {
            if h[..4] != [1, 0, 0, 0] {
                continue;
            }
            let (off, va, filesz, memsz) = (word(h, 8), word(h, 16), word(h, 32), word(h, 40));
            if memsz == 0 && filesz == 0 {
                continue;
            }
            let end = va.checked_add(memsz)?;
            let flags = h[4];
            if filesz > memsz
                || off.checked_add(filesz)? > file.len()
                || va < BASE
                || end > LIMIT
                || !matches!(flags, 4 | 5 | 6)
            {
                return None;
            }
            let start = (va - BASE) / PAGE;
            let stop = (end - BASE).div_ceil(PAGE);
            let pages = &mut vm.perms[start..stop];
            if pages.iter().any(|p| *p != 0) {
                return None;
            }
            pages.fill(1 | (flags & 2) | ((flags & 1) << 2));
            *segments.get_mut(n)? = (va, off, filesz);
            n += 1;
            vm.heap = vm.heap.max(BASE + stop * PAGE);
        }
        vm.check(pc, 1, 4)?;
        vm.brk = vm.heap;
        vm.perms[(STACK - BASE) / PAGE..].fill(3);
        if vm.perms.iter().filter(|&&p| p != 0).count() > self.available {
            return None;
        }
        for (j, &p) in vm.perms.iter().enumerate() {
            if p != 0 {
                vm.ids[j] = self.alloc()
            }
        }
        for &(dst, off, len) in &segments[..n] {
            self.populate(&vm, dst, &file[off..off + len]);
        }
        let argv = END - MAXARG * PATH - (MAXARG + 2) * 8;
        for (i, s) in args.strings[..args.count].iter().enumerate() {
            let ptr = END - (i + 1) * PATH;
            self.populate(&vm, ptr, s);
            self.populate(&vm, argv + i * 8, &ptr.to_ne_bytes());
        }
        Some((vm, Context::new(pc, argv, args.count, argv)))
    }
}
