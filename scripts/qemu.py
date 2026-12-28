#!/usr/bin/env python3
"""Launch the same machine definitions for interactive and regression runs."""
import argparse
import os
from pathlib import Path
import re
import select
import shutil
import subprocess
import sys
import time


def command(arch, disk):
    out = Path('target') / arch
    exe = os.getenv('QEMU') or shutil.which('qemu-system-' + arch)
    if not exe and arch == 'aarch64':
        exe = next(Path('/opt').glob('*/**/bin/qemu-system-aarch64'), None)
    if not exe:
        sys.exit(f'Install qemu-system-{arch} or set QEMU')
    args = [str(exe), '-m', '128M', '-smp', '1', '-display', 'none',
            '-monitor', 'none', '-serial', 'stdio', '-net', 'none',
            '-no-reboot', '-kernel', str(out / 'kernel.img')]
    drive = f'file={disk},format=raw,cache=writethrough'
    if arch == 'x86_64':
        args += ['-machine', 'pc', '-cpu', 'qemu64', '-drive', drive + ',if=ide,index=0']
    else:
        args += ['-machine', 'virt', '-drive', drive + ',if=none,id=vd0',
                 '-device', 'virtio-blk-device,drive=vd0']
        args += ['-bios', 'none'] if arch == 'riscv64' else ['-cpu', 'cortex-a57']
    return args


def expect(proc, marker=b'nexus$ ', timeout=20):
    """Wait for a complete serial response with a deadline even for noisy guests."""
    deadline = time.monotonic() + timeout
    data = bytearray()
    while not data.endswith(marker):
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([proc.stdout], [], [], left)[0]:
            sys.exit(f'Timeout waiting for {marker!r}')
        chunk = os.read(proc.stdout.fileno(), 4096)
        if not chunk:
            sys.exit(f'QEMU exited before {marker!r}')
        sys.stdout.buffer.write(chunk)
        sys.stdout.buffer.flush()
        data.extend(chunk.replace(b'\r', b''))
        if len(data) > 1024 * 1024:
            sys.exit('Excessive guest output')
        if b'panic' in data or b'FAILED' in data:
            sys.exit('Guest reported a failure')
    return bytes(data[:-len(marker)])


def run(proc, line, expected=b''):
    """Check the console echo separately so it cannot satisfy an output check."""
    proc.stdin.write(line + b'\n')
    response = expect(proc)
    echo, sep, output = response.partition(b'\n')
    if not sep or echo != line:
        sys.exit(f'Incorrect echo for {line!r}')
    if expected is not None and output != expected:
        sys.exit(f'{line!r}: expected {expected!r}, got {output!r}')
    return output


def exercise(proc):
    tests = run(proc, b'usertests', None)
    if not tests.endswith(b'ALL TESTS PASSED\n'):
        sys.exit('usertests did not finish successfully')
    exchange = run(proc, b'pingpong', None)
    if not re.fullmatch(rb'\d+ received ping\n\d+ received pong\n', exchange):
        sys.exit('Independent pingpong ELF failed')
    run(proc, b'yes | head -n 300 | wc', b'300 300 600\n')
    run(proc, b'cd /tmp; pwd', b'/tmp\n')
    run(proc, b'echo "Nexus | kernel" > saved; echo second >> saved')
    run(proc, b"cat < saved | grep 'Nexus |' | wc", b'1 3 15\n')
    # The shell must return while the child is still asleep, adopted by init.
    table = run(proc, b'sleep 5000 & ps', None)
    child = re.search(rb'^(\d+) +1 +sleep +sleep$', table, re.MULTILINE)
    if not child:
        sys.exit('Background sleeper missing from ps')
    run(proc, b'kill ' + child[1])


def persistence(proc):
    run(proc, b'cat /tmp/saved', b'Nexus | kernel\nsecond\n')


def boot(args, message, checks):
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, bufsize=0) as proc:
        try:
            if message not in expect(proc):
                sys.exit(f'Missing boot message {message!r}')
            checks(proc)
            proc.stdin.write(b'shutdown\n')
            expect(proc, b'Nexus halted\n', timeout=5)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                sys.exit('QEMU did not exit after shutdown')
            if proc.returncode:
                sys.exit(f'QEMU exited with status {proc.returncode}')
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()


def interrupt_checkpoint(disk):
    """Model power loss after commit and before the data block reaches home."""
    image = bytearray(disk.read_bytes())
    payload = b'Nexus | kernel\nsecond\n'
    offset = image.find(payload, 0, 4000 * 512)
    if offset < 0 or offset % 512:
        sys.exit('Missing persisted data sector')
    sector = offset // 512
    journal = 4096 * 512
    record = journal + 512 + offset
    image[record:record + 512] = image[offset:offset + 512]
    image[offset:offset + 512] = bytes(512)
    image[journal + sector // 8] = 1 << (sector % 8)
    image[journal + 504:journal + 512] = b'NXCOMMIT'
    disk.write_bytes(image)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('arch', choices=['x86_64', 'riscv64', 'aarch64'])
    parser.add_argument('--test', action='store_true')
    opt = parser.parse_args()
    out = Path('target') / opt.arch
    if not (out / 'kernel.img').is_file():
        sys.exit(f'Missing kernel. Run make build ARCH={opt.arch}')
    live = Path('disks') / (opt.arch + '.img')
    disk = out / 'test.img' if opt.test else live
    disk.parent.mkdir(exist_ok=True)
    if opt.test:
        if live.exists() and disk.exists() and live.samefile(disk):
            sys.exit('Refusing to run tests on the interactive disk')
        # Recreate the test file instead of truncating through a stale link.
        disk.unlink(missing_ok=True)
    if not disk.exists():
        with disk.open('xb') as f:
            f.truncate(8 * 1024 * 1024)
    if disk.stat().st_size != 8 * 1024 * 1024:
        sys.exit(f'Unexpected size of {disk}, expected 8 MiB')
    args = command(opt.arch, disk)
    if opt.test:
        boot(args, b'fs: formatted', exercise)
        boot(args, b'fs: mounted', persistence)
        interrupt_checkpoint(disk)
        boot(args, b'fs: replaying journal', persistence)
        if any(disk.read_bytes()[4096 * 512:4097 * 512]):
            sys.exit('Journal still dirty after replay')
        print(f'{opt.arch}: integration tests passed')
    else:
        os.execvp(args[0], args)


if __name__ == '__main__':
    main()
