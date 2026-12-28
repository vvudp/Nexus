//! Regression suite executed entirely in user mode, through the public ABI.
use crate::{abi::*, sys::*};

type Test = Result<(), u32>;

macro_rules! check {
    ($condition:expr) => {
        if !$condition {
            return Err(line!());
        }
    };
}

fn reaped(pid: isize, expected: i32) -> bool {
    let mut status = 123;
    wait(&mut status) == pid && status == expected
}

fn processes() -> Test {
    let me = call(GETPID, 0, 0, 0);
    check!(me > 0);
    let mut private = 11u8;
    let p = &raw mut private;
    let pid = fork();
    check!(pid >= 0);
    if pid == 0 {
        unsafe { p.write_volatile(37) };
        if call(GETPID, 0, 0, 0) == me {
            exit(1);
        }
        exit(37);
    }
    check!(reaped(pid, 37));
    check!(unsafe { p.read_volatile() } == 11);
    check!(wait(&mut 0) < 0);
    check!(call(KILL, pid as usize, 0, 0) < 0);
    Ok(())
}

fn preemption() -> Test {
    let pid = fork();
    check!(pid >= 0);
    if pid == 0 {
        // No system call or yield. The parent can resume only on a timer IRQ.
        loop {
            core::hint::spin_loop();
        }
    }
    let start = call(UPTIME, 0, 0, 0);
    let slept = call(SLEEP, 30, 0, 0);
    let elapsed = call(UPTIME, 0, 0, 0) - start;
    check!(call(KILL, pid as usize, 0, 0) == 0);
    check!(reaped(pid, -1));
    check!(slept == 0 && elapsed >= 30);
    Ok(())
}

fn heap() -> Test {
    const N: usize = 8193;
    let old = call(SBRK, 0, 0, 0);
    check!(old >= BASE as isize);
    check!(call(SBRK, N, 0, 0) == old);
    let end = old + N as isize;
    check!(call(SBRK, 0, 0, 0) == end);
    // Each probe lies in the region returned by sbrk, including its last byte.
    for off in [0, 4095, 4096, N - 1] {
        let p = (old as usize + off) as *mut u8;
        unsafe {
            check!(p.read_volatile() == 0);
            p.write_volatile(0x5a);
            check!(p.read_volatile() == 0x5a);
        }
    }
    // Exercise copyin and copyout across two different page boundaries.
    // The virtual neighbors need not be adjacent physical frames.
    let [r, w] = pipe().ok_or(line!())?;
    unsafe { ((old as usize + 4096) as *mut u8).write_volatile(0xa5) };
    check!(call(WRITE, w, old as usize + 4095, 2) == 2);
    check!(call(READ, r, old as usize + 8191, 2) == 2);
    for (off, expected) in [(8191, 0x5a), (8192, 0xa5)] {
        let p = (old as usize + off) as *const u8;
        check!(unsafe { p.read_volatile() } == expected);
    }
    close(r);
    close(w);
    check!(call(SBRK, END - BASE, 0, 0) < 0);
    check!(call(SBRK, N.wrapping_neg(), 0, 0) == end);
    check!(call(SBRK, 0, 0, 0) == old);
    check!(call(SBRK, N, 0, 0) == old);
    check!(unsafe { (old as *const u8).read_volatile() } == 0);
    check!(call(SBRK, N.wrapping_neg(), 0, 0) == end);
    Ok(())
}

fn invalid_arguments() -> Test {
    check!(call(usize::MAX, 0, 0, 0) < 0);
    check!(dup(usize::MAX) < 0);
    check!(call(WRITE, 1, END, 1) < 0);
    check!(call(WRITE, 1, usize::MAX - 1, 4) < 0);
    let fd = open(b"/echo", 0);
    check!(fd >= 0);
    check!(call(READ, fd as usize, END, 1) < 0);
    check!(call(READ, fd as usize, BASE, 1) < 0); // read-only text
    check!(write(fd as usize, b"x") < 0);
    close(fd as usize);
    Ok(())
}

fn protection() -> Test {
    let pid = fork();
    check!(pid >= 0);
    if pid == 0 {
        // Issue a real load outside the user window. Using asm avoids asking
        // the Rust optimizer to reason about an invalid pointer dereference.
        unsafe {
            #[cfg(target_arch = "x86_64")]
            core::arch::asm!("mov {0}, [{1}]", out(reg) _, in(reg) END, options(nostack));
            #[cfg(target_arch = "riscv64")]
            core::arch::asm!("ld zero, 0({})", in(reg) END, options(nostack));
            #[cfg(target_arch = "aarch64")]
            core::arch::asm!("ldr xzr, [{}]", in(reg) END, options(nostack));
        }
        exit(2);
    }
    check!(reaped(pid, -1));
    Ok(())
}

fn pipes() -> Test {
    let [r, w] = pipe().ok_or(line!())?;
    let mut bytes = [0u8; 2049];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }
    let pid = fork();
    check!(pid >= 0);
    if pid == 0 {
        close(r);
        let mut sent = 0;
        while sent < bytes.len() {
            let n = write(w, &bytes[sent..]);
            if n <= 0 {
                exit(1);
            }
            sent += n as usize;
        }
        exit(0); // closing the last writer wakes the reader at EOF
    }
    close(w);
    let mut buf = [0u8; 73];
    let mut got = 0;
    loop {
        let n = read(r, &mut buf);
        check!(n >= 0);
        if n == 0 {
            break;
        }
        let next = got + n as usize;
        check!(next <= bytes.len() && bytes[got..next] == buf[..n as usize]);
        got = next;
    }
    close(r);
    check!(reaped(pid, 0) && got == bytes.len());

    let [r, w] = pipe().ok_or(line!())?;
    close(r);
    check!(write(w, b"x") < 0);
    close(w);
    Ok(())
}

fn execute() -> Test {
    check!(exec(b"/", &[b"bad"]) < 0);
    let [r, w] = pipe().ok_or(line!())?;
    let pid = fork();
    check!(pid >= 0);
    if pid == 0 {
        close(r);
        close(1);
        if dup(w) != 1 {
            exit(1);
        }
        close(w);
        exec(b"/echo", &[b"echo", b"exec", b"ok"]);
        exit(2);
    }
    close(w);
    let mut output = [0; 32];
    let mut used = 0;
    while used < output.len() {
        let n = read(r, &mut output[used..]);
        check!(n >= 0);
        if n == 0 {
            break;
        }
        used += n as usize;
    }
    close(r);
    check!(reaped(pid, 0));
    check!(&output[..used] == b"exec ok\n");
    Ok(())
}

fn multiblock() -> Test {
    let path = b"data";
    let fd = open(path, CREATE | WRONLY);
    check!(fd >= 0);
    let mut expected = [0u8; 1031];
    for (i, b) in expected.iter_mut().enumerate() {
        *b = (i ^ (i >> 8)) as u8;
    }
    check!(write(fd as usize, &expected[..511]) == 511);
    close(fd as usize);
    let fd = open(path, WRONLY | APPEND);
    check!(fd >= 0);
    check!(write(fd as usize, &expected[511..]) == 520);
    close(fd as usize);

    check!(exec(path, &[b"data"]) < 0); // malformed ELF preserves the caller
    let fd = open(path, 0);
    check!(fd >= 0);
    let mut actual = [0; 1031];
    let mut n = 0;
    while n < actual.len() {
        let len = read(fd as usize, &mut actual[n..]);
        check!(len > 0);
        n += len as usize;
    }
    close(fd as usize);
    check!(actual == expected);
    let fd = open(path, WRONLY | TRUNC);
    check!(fd >= 0);
    check!(fstat(fd as usize).ok_or(line!())?.size == 0);
    close(fd as usize);
    check!(unlink(path) == 0);
    Ok(())
}

fn files() -> Test {
    // Refuse to reuse a preexisting path so a test never truncates user data.
    let dir = b"/.nexus-test";
    check!(mkdir(dir) == 0);
    check!(mkdir(dir) < 0);
    check!(chdir(dir) == 0);
    multiblock()?;
    let dev = b"tty\0";
    check!(call(MKNOD, dev.as_ptr() as _, 1, 0) == 0);
    let tty = open(b"tty", RDWR);
    check!(tty >= 0 && fstat(tty as usize).ok_or(line!())?.kind == DEVICE);
    close(tty as usize);
    check!(unlink(b"tty") == 0);
    check!(mkdir(b"sub") == 0);
    check!(link(b"sub", b"other") < 0);
    check!(chdir(b"sub") == 0);
    let fd = open(b"first", CREATE | RDWR);
    check!(fd >= 0);
    let fd = fd as usize;
    check!(write(fd, b"abc") == 3);
    check!(link(b"first", b"second") == 0);
    check!(link(b"first", b"second") < 0);
    check!(fstat(fd).ok_or(line!())?.nlink == 2);
    check!(chdir(b"..") == 0);
    check!(unlink(b"sub") < 0);
    check!(unlink(b"sub/first") == 0);
    check!(open(b"sub/first", 0) < 0);
    let rd = open(b"sub/second", 0);
    check!(rd >= 0);
    let rd = rd as usize;
    check!(unlink(b"sub/second") == 0);
    check!(fstat(fd).ok_or(line!())?.nlink == 0);
    check!(write(fd, b"def") == 3);
    close(fd);
    let alias = dup(rd);
    check!(alias >= 0);
    let mut buf = [0; 3];
    check!(read(rd, &mut buf) == 3 && &buf == b"abc");
    close(rd);
    check!(read(alias as usize, &mut buf) == 3 && &buf == b"def");
    check!(read(alias as usize, &mut buf) == 0);
    close(alias as usize);
    check!(unlink(b"sub") == 0);
    check!(chdir(b"/") == 0);
    check!(unlink(dir) == 0);
    Ok(())
}

fn recycling() -> Test {
    // Exercise more successful forks than the process table can hold.
    for _ in 0..70 {
        let pid = fork();
        check!(pid >= 0);
        if pid == 0 {
            exit(0);
        }
        check!(reaped(pid, 0));
    }

    // A pipe allocation needs two free descriptor slots and must be atomic.
    let mut ids = [0; 16];
    let mut n = 0;
    while n < ids.len() {
        let fd = dup(1);
        if fd < 0 {
            break;
        }
        ids[n] = fd as usize;
        n += 1;
    }
    check!(n >= 2 && dup(1) < 0);
    close(ids[n - 1]);
    check!(pipe().is_none());
    close(ids[n - 2]);
    let [r, w] = pipe().ok_or(line!())?;
    close(r);
    close(w);
    for fd in &ids[..n - 2] {
        close(*fd)
    }
    Ok(())
}

type Case = (&'static [u8], fn() -> Test);

pub fn run() -> i32 {
    let cases: &[Case] = &[
        (b"fork/wait", processes),
        (b"preemption/kill", preemption),
        (b"sbrk", heap),
        (b"bad arguments", invalid_arguments),
        (b"protection", protection),
        (b"pipe", pipes),
        (b"exec", execute),
        (b"directory/link/dup", files),
        (b"resource recycling", recycling),
    ];
    for &(name, test) in cases {
        print(b"test ");
        print(name);
        print(b" ... ");
        if let Err(line) = test() {
            print(b"FAILED at user/src/tests.rs line ");
            number(line as usize);
            print(b"\n");
            return 1;
        }
        print(b"ok\n");
    }
    print(b"ALL TESTS PASSED\n");
    0
}
