//! Small commands sharing a single executable, selected by argv[0].
use crate::{abi::*, sys::*};

type Result<T = ()> = core::result::Result<T, &'static [u8]>;
const IO: &[u8] = b"I/O error";
const USAGE: &[u8] = b"invalid arguments (see help)";
const LONG: &[u8] = b"path too long";

fn check(n: isize) -> Result<usize> {
    usize::try_from(n).map_err(|_| IO)
}

fn decimal(s: &[u8]) -> Result<usize> {
    let text = core::str::from_utf8(s).map_err(|_| USAGE)?;
    text.parse().map_err(|_| USAGE)
}

// Commands often return early on error. Close descriptors on every path.
struct File(usize);

impl File {
    fn open(path: &[u8], flags: usize) -> Result<Self> {
        check(open(path, flags)).map(Self)
    }
    fn stat(&self) -> Result<Stat> {
        fstat(self.0).ok_or(IO)
    }
    fn entry<'a>(&self, buf: &'a mut [u8; ENTRY]) -> Result<Option<(u16, &'a [u8])>> {
        loop {
            match check(read(self.0, buf))? {
                0 => return Ok(None),
                ENTRY => {
                    let ino = u16::from_le_bytes([buf[0], buf[1]]);
                    if ino != 0 {
                        let name = buf[2..].split(|&b| b == 0).next().unwrap();
                        return Ok(Some((ino, name)));
                    }
                }
                _ => return Err(IO),
            }
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        close(self.0);
    }
}

fn send(fd: usize, mut data: &[u8]) -> Result {
    while !data.is_empty() {
        let n = check(write(fd, data))?;
        if n == 0 {
            return Err(IO);
        }
        data = &data[n..];
    }
    Ok(())
}

fn words(args: &[&[u8]]) -> Result {
    for (i, s) in args.iter().enumerate() {
        if i > 0 {
            send(1, b" ")?;
        }
        send(1, s)?;
    }
    send(1, b"\n")
}

fn inputs(args: &[&[u8]], mut visit: impl FnMut(usize, &[u8]) -> Result) -> Result {
    if args.is_empty() {
        return visit(0, b"");
    }
    for &path in args {
        if path == b"-" {
            visit(0, b"")?;
        } else {
            let file = File::open(path, 0)?;
            visit(file.0, path)?;
        }
    }
    Ok(())
}

// A consumer can stop before EOF (e.g. head on a pipe).
fn chunks(fd: usize, mut visit: impl FnMut(&[u8]) -> Result<bool>) -> Result {
    let mut buf = [0; 512];
    loop {
        let n = check(read(fd, &mut buf))?;
        if n == 0 || !visit(&buf[..n])? {
            return Ok(());
        }
    }
}

fn copy(src: usize, dst: usize) -> Result {
    chunks(src, |data| {
        send(dst, data)?;
        Ok(true)
    })
}

fn cp(from: &[u8], to: &[u8]) -> Result {
    let src = File::open(from, 0)?;
    let info = src.stat()?;
    if info.kind != FILE {
        return Err(b"expected a regular file");
    }
    // Check hard links before opening with TRUNC.
    if let Ok(existing) = File::open(to, 0) {
        let target = existing.stat()?;
        if target.kind != FILE || target.ino == info.ino {
            return Err(b"invalid destination");
        }
    }
    let dst = File::open(to, WRONLY | CREATE | TRUNC)?;
    copy(src.0, dst.0)
}

fn wc(fd: usize, path: &[u8]) -> Result {
    let (mut lines, mut words, mut bytes) = (0, 0, 0);
    let mut in_word = false;
    chunks(fd, |data| {
        for &b in data {
            lines += usize::from(b == b'\n');
            let word = !b.is_ascii_whitespace();
            words += usize::from(word && !in_word);
            in_word = word;
        }
        bytes += data.len();
        Ok(true)
    })?;
    number(lines);
    print(b" ");
    number(words);
    print(b" ");
    number(bytes);
    if !path.is_empty() {
        print(b" ");
        print(path);
    }
    print(b"\n");
    Ok(())
}

fn head(args: &[&[u8]]) -> Result {
    let (count, paths) = match args {
        [b"-n", n, rest @ ..] => (decimal(n)?, rest),
        [n, rest @ ..] if n.starts_with(b"-") && n.len() > 1 => (decimal(&n[1..])?, rest),
        _ => (10, args),
    };
    inputs(paths, |fd, _| {
        let mut left = count;
        if left == 0 {
            return Ok(());
        }
        chunks(fd, |data| {
            for (i, &b) in data.iter().enumerate() {
                if b == b'\n' {
                    left -= 1;
                    if left == 0 {
                        send(1, &data[..=i])?;
                        return Ok(false);
                    }
                }
            }
            send(1, data)?;
            Ok(true)
        })
    })
}

fn grep(needle: &[u8], paths: &[&[u8]]) -> Result<bool> {
    // A line can span arbitrarily many reads. Reserve enough room for an
    // entire file, including its last line when it has no trailing newline.
    let mut line = [0; 128 * 1024];
    let mut found = false;
    let mut emit = |line: &[u8]| {
        if needle.is_empty() || line.windows(needle.len()).any(|s| s == needle) {
            found = true;
            send(1, line)?;
        }
        Ok(())
    };
    inputs(paths, |fd, _| {
        let mut n = 0;
        chunks(fd, |data| {
            for &b in data {
                if n == line.len() {
                    return Err(b"line exceeds 128 KiB");
                }
                line[n] = b;
                n += 1;
                if b == b'\n' {
                    emit(&line[..n])?;
                    n = 0;
                }
            }
            Ok(true)
        })?;
        if n != 0 {
            emit(&line[..n])?;
        }
        Ok(())
    })?;
    Ok(found)
}

fn join<'a>(buf: &'a mut [u8; PATH], parent: &[u8], name: &[u8]) -> Result<&'a [u8]> {
    let offset = parent.len() + usize::from(!parent.ends_with(b"/"));
    let end = offset + name.len();
    if end >= PATH {
        return Err(LONG);
    }
    buf[..parent.len()].copy_from_slice(parent);
    buf[offset - 1] = b'/';
    buf[offset..end].copy_from_slice(name);
    Ok(&buf[..end])
}

fn describe(name: &[u8], st: Stat) {
    print(name);
    print(match st.kind {
        DIR => b"  dir  ",
        DEVICE => b"  dev  ",
        _ => b"  file ",
    });
    number(st.ino.into());
    print(b" ");
    number(st.size);
    print(b"\n");
}

fn ls(path: &[u8]) -> Result {
    let dir = File::open(path, 0)?;
    let info = dir.stat()?;
    if info.kind != DIR {
        describe(path, info);
        return Ok(());
    }
    let mut entry = [0; ENTRY];
    while let Some((_, name)) = dir.entry(&mut entry)? {
        let mut buf = [0; PATH];
        let child = join(&mut buf, path, name)?;
        describe(name, File::open(child, 0)?.stat()?);
    }
    Ok(())
}

fn find(path: &[u8], name: Option<&[u8]>) -> Result {
    // Keep only directories pending. A descriptor per ancestor would exhaust
    // the process's file table long before reaching the path length limit.
    let root = File::open(path, 0)?.stat()?;
    let base = path.rsplit(|&b| b == b'/').find(|s| !s.is_empty());
    if name.is_none() || name == base {
        words(&[path])?;
    }
    if root.kind != DIR {
        return Ok(());
    }
    let mut pending = [([0u8; PATH], 0usize); 128];
    pending[0].0[..path.len()].copy_from_slice(path);
    pending[0].1 = path.len();
    let mut count = 1;
    while count != 0 {
        count -= 1;
        let (buf, len) = pending[count];
        let path = &buf[..len];
        let dir = File::open(path, 0)?;
        let mut entry = [0; ENTRY];
        let mut child = [0; PATH];
        while let Some((_, part)) = dir.entry(&mut entry)? {
            if part == b"." || part == b".." {
                continue;
            }
            let full = join(&mut child, path, part)?;
            if name.is_none() || name == Some(part) {
                words(&[full])?;
            }
            if File::open(full, 0)?.stat()?.kind == DIR {
                let slot = pending.get_mut(count).ok_or(IO)?;
                slot.0[..full.len()].copy_from_slice(full);
                slot.1 = full.len();
                count += 1;
            }
        }
    }
    Ok(())
}

fn pwd() -> Result {
    // Walk ".." by inode, building the answer backwards. No getcwd syscall.
    let mut answer = [0; PATH];
    let mut pos = PATH;
    let mut ino = File::open(b".", 0)?.stat()?.ino;
    loop {
        // pwd runs in its own process. Changing directories here leaves the
        // shell untouched and avoids constructing a path full of "../".
        check(chdir(b".."))?;
        let parent = File::open(b".", 0)?;
        let parent_ino = parent.stat()?.ino;
        if parent_ino == ino {
            break;
        }
        let mut entry = [0; ENTRY];
        loop {
            let (child, name) = parent.entry(&mut entry)?.ok_or(IO)?;
            if child == ino {
                pos = pos.checked_sub(name.len() + 1).ok_or(LONG)?;
                answer[pos] = b'/';
                answer[pos + 1..pos + 1 + name.len()].copy_from_slice(name);
                break;
            }
        }
        ino = parent_ino;
    }
    words(&[if pos == PATH { b"/" } else { &answer[pos..] }])
}

const HELP: &[u8] = b"\
ls [path...]  cat [file...]  echo [args...]  wc [file...]  pwd
grep text [file...]  head [-n count] [file...]  find [path [name]]
mkdir dir...  touch file...  rm path...  ln old new  cp src dst
ps  kill pid...  sleep ms  uptime  yes [args...]  pingpong  usertests
cd [dir]  exit  shutdown  help
Shell operators: ;  |  <  >  >>  &
";

fn dispatch(cmd: &[u8], args: &[&[u8]]) -> Result<i32> {
    match (cmd, args) {
        (b"help", _) => print(HELP),
        (b"echo", _) => words(args)?,
        (b"yes", _) => loop {
            if words(if args.is_empty() { &[b"y"] } else { args }).is_err() {
                break;
            }
        },
        (b"cat", _) => inputs(args, |fd, _| copy(fd, 1))?,
        (b"wc", _) => inputs(args, wc)?,
        (b"head", _) => head(args)?,
        (b"grep", [needle, files @ ..]) => return Ok(i32::from(!grep(needle, files)?)),
        (b"cp", [from, to]) => cp(from, to)?,
        (b"ln", [from, to]) => {
            check(link(from, to))?;
        }
        (b"pwd", []) => pwd()?,
        (b"find", []) => find(b".", None)?,
        (b"find", [path]) => find(path, None)?,
        (b"find", [b"-name", name]) => find(b".", Some(name))?,
        (b"find", [path, name] | [path, b"-name", name]) => find(path, Some(name))?,
        (b"ls", []) => ls(b".")?,
        (b"ps", []) => {
            check(call(PS, 0, 0, 0))?;
        }
        (b"uptime", []) => {
            number(check(call(UPTIME, 0, 0, 0))?);
            print(b" ms\n");
        }
        (b"sleep", [ms]) => {
            check(call(SLEEP, decimal(ms)?, 0, 0))?;
        }
        (b"mkdir" | b"rm" | b"touch" | b"ls" | b"kill", [_, ..]) => {
            for arg in args {
                match cmd {
                    b"ls" => ls(arg)?,
                    b"mkdir" => {
                        check(mkdir(arg))?;
                    }
                    b"rm" => {
                        check(unlink(arg))?;
                    }
                    b"touch" => {
                        File::open(arg, CREATE | WRONLY)?;
                    }
                    _ => {
                        check(call(KILL, decimal(arg)?, 0, 0))?;
                    }
                }
            }
        }
        _ => return Err(USAGE),
    }
    Ok(0)
}

pub fn run(args: &[&[u8]]) -> i32 {
    let Some((&cmd, rest)) = args.split_first() else {
        return 1;
    };
    match dispatch(cmd, rest) {
        Ok(code) => code,
        Err(reason) => {
            for text in [cmd, b": ", reason, b"\n"] {
                let _ = send(2, text);
            }
            1
        }
    }
}
