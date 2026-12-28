//! A small shell. Words borrow the line buffer after in-place quote removal.
use crate::{abi::*, sys::*};

#[derive(Clone, Copy, PartialEq)]
enum Token<'a> {
    Word(&'a [u8]),
    Input,
    Output,
    Append,
    Pipe,
    End,
    Background,
}
use Token::*;

type Result<T> = core::result::Result<T, &'static [u8]>;
const SYNTAX: &[u8] = b"syntax error";

fn lex<'a>(mut line: &'a mut [u8], tokens: &mut [Token<'a>]) -> Result<usize> {
    let mut count = 0;
    while let Some(&ch) = line.first() {
        if ch.is_ascii_whitespace() {
            line = &mut line[1..];
            continue;
        }
        let slot = tokens.get_mut(count).ok_or(b"too many tokens" as &[u8])?;
        count += 1;
        *slot = match ch {
            b'<' => Input,
            b'>' if line.get(1) == Some(&b'>') => {
                line = &mut line[1..];
                Append
            }
            b'>' => Output,
            b'|' => Pipe,
            b';' => End,
            b'&' => Background,
            _ => {
                let (mut i, mut n, mut quote) = (0, 0, 0);
                while i < line.len() {
                    let c = line[i];
                    if quote == 0 && (c.is_ascii_whitespace() || b"<>|;&".contains(&c)) {
                        break;
                    }
                    i += 1;
                    if quote == 0 && (c == b'\'' || c == b'"') {
                        quote = c;
                    } else if quote != 0 && c == quote {
                        quote = 0;
                    } else {
                        if c == b'\\' && quote != b'\'' {
                            i += 1;
                        }
                        line[n] = *line.get(i - 1).ok_or(SYNTAX)?;
                        n += 1;
                    }
                }
                if quote != 0 {
                    return Err(b"unclosed quote");
                }
                let (word, rest) = line.split_at_mut(i);
                *slot = Word(&word[..n]);
                line = rest;
                continue;
            }
        };
        line = &mut line[1..];
    }
    Ok(count)
}

#[derive(Default)]
struct Command<'a> {
    args: [&'a [u8]; MAXARG],
    argc: usize,
    input: Option<&'a [u8]>,
    output: Option<(&'a [u8], usize)>,
}

fn parse<'a>(tokens: &[Token<'a>]) -> Result<Command<'a>> {
    let mut cmd = Command::default();
    let mut iter = tokens.iter().copied();
    while let Some(token) = iter.next() {
        if let Word(arg) = token {
            if cmd.argc == MAXARG {
                return Err(b"too many arguments");
            }
            cmd.args[cmd.argc] = arg;
            cmd.argc += 1;
            continue;
        }
        let Some(Word(path)) = iter.next() else {
            return Err(SYNTAX);
        };
        match token {
            Input if cmd.input.is_none() => cmd.input = Some(path),
            Output | Append if cmd.output.is_none() => {
                let mode = if token == Append { APPEND } else { TRUNC };
                cmd.output = Some((path, CREATE | WRONLY | mode));
            }
            _ => return Err(SYNTAX),
        }
    }
    if cmd.argc == 0 || cmd.args[0].is_empty() {
        return Err(SYNTAX);
    }
    Ok(cmd)
}

fn error(msg: &[u8]) {
    write(2, b"sh: ");
    write(2, msg);
    write(2, b"\n");
}

fn builtin(cmd: &Command) -> Option<i32> {
    match cmd.args[0] {
        b"exit" => exit(0),
        b"cd" => {
            if cmd.argc > 2 || chdir(if cmd.argc == 1 { b"/" } else { cmd.args[1] }) < 0 {
                error(b"cannot change directory");
                Some(1)
            } else {
                Some(0)
            }
        }
        _ => None,
    }
}

fn connect(fd: usize, target: usize) {
    close(target);
    if dup(fd) != target as isize {
        error(b"dup failed");
        exit(1);
    }
    close(fd);
}

fn redirect(path: &[u8], mode: usize, fd: usize) {
    close(fd);
    if open(path, mode) != fd as isize {
        error(path);
        exit(1);
    }
}

fn child(cmd: &Command, input: Option<usize>, output: Option<[usize; 2]>) -> ! {
    if let Some(fd) = input {
        connect(fd, 0);
    }
    if let Some([r, w]) = output {
        close(r);
        connect(w, 1);
    }
    if let Some(path) = cmd.input {
        redirect(path, 0, 0);
    }
    if let Some((path, mode)) = cmd.output {
        redirect(path, mode, 1);
    }
    if let Some(status) = builtin(cmd) {
        exit(status);
    }
    let args = &cmd.args[..cmd.argc];
    let name = args[0];
    exec(name, args);
    if !name.contains(&b'/') && name.len() + 1 < PATH {
        let mut path = [b'/'; PATH];
        path[1..=name.len()].copy_from_slice(name);
        exec(&path[..=name.len()], args);
    }
    write(2, b"sh: cannot execute ");
    write(2, name);
    write(2, b"\n");
    exit(127)
}

// The parent retains only the next read end. Start all stages before waiting
// so a producer can write more than the capacity of its pipe.
fn launch(tokens: &[Token], background: bool) -> Result<()> {
    let mut stages = tokens.split(|t| *t == Pipe).peekable();
    let mut input = None;
    let mut count = 0;
    let mut failure = None;
    while let Some(stage) = stages.next() {
        let cmd = parse(stage)?;
        let output = if stages.peek().is_some() {
            let Some(fds) = pipe() else {
                failure = Some(b"pipe failed" as &[u8]);
                break;
            };
            Some(fds)
        } else {
            None
        };
        let pid = fork();
        if pid == 0 {
            child(&cmd, input, output);
        }
        if let Some(fd) = input.take() {
            close(fd);
        }
        if let Some([r, w]) = output {
            close(w);
            input = Some(r);
        }
        if pid < 0 {
            failure = Some(b"fork failed");
            break;
        }
        count += 1;
    }
    if let Some(fd) = input {
        close(fd);
    }
    if !background {
        for _ in 0..count {
            wait(&mut 0);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn pipeline(tokens: &[Token], background: bool) -> Result<()> {
    // Validate all stages before starting any children.
    for stage in tokens.split(|t| *t == Pipe) {
        parse(stage)?;
    }
    if background {
        // Use a temporary parent for the pipeline. When it exits, init
        // adopts the children and our next foreground wait stays isolated.
        let pid = fork();
        if pid < 0 {
            return Err(b"fork failed");
        }
        if pid == 0 {
            if let Err(msg) = launch(tokens, true) {
                error(msg);
                exit(1);
            }
            exit(0);
        }
        wait(&mut 0);
        return Ok(());
    }
    if !tokens.contains(&Pipe) {
        let cmd = parse(tokens)?;
        if cmd.input.is_none() && cmd.output.is_none() && builtin(&cmd).is_some() {
            return Ok(());
        }
    }
    launch(tokens, false)
}

fn line(buf: &mut [u8]) -> Result<()> {
    let mut tokens = [End; 64];
    let n = lex(buf, &mut tokens)?;
    let mut start = 0;
    for (i, t) in tokens[..n].iter().enumerate() {
        if matches!(t, End | Background) {
            pipeline(&tokens[start..i], *t == Background)?;
            start = i + 1;
        }
    }
    if start < n {
        pipeline(&tokens[start..n], false)?;
    }
    Ok(())
}

pub fn run() -> i32 {
    let mut buf = [0; 256];
    loop {
        print(b"nexus$ ");
        let n = read(0, &mut buf);
        if n <= 0 {
            return (n < 0) as i32;
        }
        if let Err(msg) = line(&mut buf[..n as usize]) {
            error(msg);
        }
    }
}
