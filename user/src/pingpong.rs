//! An independent ELF. The two directions of the exchange use separate pipes.
#![no_std]
#![no_main]
use nexus_user::{abi::GETPID, sys::*};

fn receive(fd: usize, expected: u8, message: &[u8]) {
    let mut buf = [0];
    assert!(read(fd, &mut buf) == 1 && buf[0] == expected);
    close(fd);
    number(call(GETPID, 0, 0, 0) as usize);
    print(message);
}

#[no_mangle]
extern "C" fn _start(_argc: usize, _argv: usize) -> ! {
    let [ping_in, ping_out] = pipe().unwrap();
    let [pong_in, pong_out] = pipe().unwrap();
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        close(ping_out);
        close(pong_in);
        receive(ping_in, b'P', b" received ping\n");
        assert!(write(pong_out, b"Q") == 1);
        close(pong_out);
        exit(0)
    }
    close(ping_in);
    close(pong_out);
    assert!(write(ping_out, b"P") == 1);
    close(ping_out);
    receive(pong_in, b'Q', b" received pong\n");
    let mut status = 0;
    assert!(wait(&mut status) == child);
    exit(status)
}
