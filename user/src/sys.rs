use crate::abi::*;
pub use crate::arch::call;
pub fn write(fd: usize, s: &[u8]) -> isize {
    call(WRITE, fd, s.as_ptr() as _, s.len())
}
pub fn print(s: &[u8]) {
    write(1, s);
}
pub fn exit(status: i32) -> ! {
    call(EXIT, status as _, 0, 0);
    loop {
        core::hint::spin_loop()
    }
}
pub fn shutdown() -> ! {
    call(SHUTDOWN, 0, 0, 0);
    exit(0)
}
pub fn number(n: usize) {
    let mut buf = [0; 20];
    let mut i = buf.len();
    let mut n = n;
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    print(&buf[i..])
}
pub fn read(fd: usize, out: &mut [u8]) -> isize {
    call(READ, fd, out.as_mut_ptr() as _, out.len())
}
pub fn close(fd: usize) {
    call(CLOSE, fd, 0, 0);
}
pub fn dup(fd: usize) -> isize {
    call(DUP, fd, 0, 0)
}
pub fn fork() -> isize {
    call(FORK, 0, 0, 0)
}
pub fn wait(status: &mut i32) -> isize {
    call(WAIT, status as *mut _ as _, 0, 0)
}
pub fn pipe() -> Option<[usize; 2]> {
    let mut pair = [0usize; 2];
    (call(PIPE, pair.as_mut_ptr() as _, 0, 0) == 0).then_some(pair)
}
pub fn fstat(fd: usize) -> Option<Stat> {
    let mut st = Stat::default();
    (call(FSTAT, fd, &mut st as *mut _ as _, 0) == 0).then_some(st)
}
fn cstr(s: &[u8]) -> Option<[u8; PATH]> {
    if s.len() >= PATH {
        return None;
    }
    let mut buf = [0; PATH];
    buf[..s.len()].copy_from_slice(s);
    Some(buf)
}
fn path_call(op: usize, path: &[u8], arg: usize) -> isize {
    let Some(p) = cstr(path) else { return -1 };
    call(op, p.as_ptr() as _, arg, 0)
}
pub fn open(path: &[u8], flags: usize) -> isize {
    path_call(OPEN, path, flags)
}
pub fn mkdir(path: &[u8]) -> isize {
    path_call(MKDIR, path, 0)
}
pub fn chdir(path: &[u8]) -> isize {
    path_call(CHDIR, path, 0)
}
pub fn unlink(path: &[u8]) -> isize {
    path_call(UNLINK, path, 0)
}
pub fn link(old: &[u8], new: &[u8]) -> isize {
    let Some(p) = cstr(new) else { return -1 };
    path_call(LINK, old, p.as_ptr() as _)
}
pub fn exec(path: &[u8], args: &[&[u8]]) -> isize {
    if args.len() > MAXARG {
        return -1;
    }
    let mut strings = [[0; PATH]; MAXARG];
    let mut argv = [0usize; MAXARG + 1];
    for (i, s) in args.iter().enumerate() {
        let Some(buf) = cstr(s) else { return -1 };
        strings[i] = buf;
        argv[i] = strings[i].as_ptr() as _;
    }
    path_call(EXEC, path, argv.as_ptr() as _)
}
