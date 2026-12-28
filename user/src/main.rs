#![no_std]
#![no_main]
use nexus_user::{abi, sys};
mod shell;

mod tests;
mod tools;
use abi::*;
use sys::*;

// PID 1 reaps orphans while the interactive shell is running.
fn init() -> ! {
    if open(b"/console", RDWR) != 0 || dup(0) != 1 || dup(0) != 2 {
        exit(1)
    }
    print(b"Nexus shell ready. Type help for commands.\n");
    loop {
        let sh = fork();
        if sh < 0 {
            exit(2)
        }
        if sh == 0 {
            exec(b"/sh", &[b"sh"]);
            exit(127)
        }
        let mut status = 0;
        loop {
            let child = wait(&mut status);
            if child == sh || child < 0 {
                break;
            }
        }
        if status == 127 {
            exit(status)
        }
    }
}

#[no_mangle]
extern "C" fn _start(argc: usize, argv: *const *const u8) -> ! {
    if argc == 0 || argc > MAXARG {
        exit(1)
    }
    let mut args: [&[u8]; MAXARG] = [b""; MAXARG];
    // The ELF loader created argc bounded, NUL-terminated strings on our stack.
    for (i, s) in args[..argc].iter_mut().enumerate() {
        unsafe {
            let p = *argv.add(i);
            let mut n = 0;
            while n < PATH && *p.add(n) != 0 {
                n += 1
            }
            *s = core::slice::from_raw_parts(p, n);
        }
    }
    args[0] = args[0].rsplit(|&b| b == b'/').next().unwrap();
    exit(match args[0] {
        b"init" if call(GETPID, 0, 0, 0) == 1 => init(),
        b"sh" => shell::run(),
        b"shutdown" => shutdown(),
        b"usertests" => tests::run(),
        _ => tools::run(&args[..argc]),
    })
}
