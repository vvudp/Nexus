//! Single-core round robin with explicit continuations for blocking syscalls.
//! No kernel stack or outstanding mutable borrow spans a context switch.
use crate::{
    abi::*,
    arch::{self, Context},
    file::{Fds, Files, Io, NFD},
    fs::{Fs, INIT, MAXFILE, ROOT},
    vm::{bytes, Args, Memory, Space},
    Trap,
};
const NPROC: usize = 64;

#[derive(Clone, Copy)]
enum State {
    Free,
    Ready,
    Blocked(usize, [usize; 3]),
    Sleeping(usize),
    Zombie(i32),
}
use State::*;
#[derive(Clone, Copy)]
struct Task {
    pid: usize,
    parent: usize,
    state: State,
    ctx: Context,
    vm: Space,
    fds: Fds,
    cwd: usize,
    name: [u8; NAMELEN],
}
impl Task {
    const fn empty() -> Self {
        Self {
            pid: 0,
            parent: 0,
            state: Free,
            ctx: Context::empty(),
            vm: Space::empty(),
            fds: Fds::empty(),
            cwd: 0,
            name: [0; NAMELEN],
        }
    }
    fn live(&self) -> bool {
        !matches!(self.state, Free | Zombie(_))
    }
}
pub struct Kernel {
    tasks: [Task; NPROC],
    next_pid: usize,
    files: Files,
    fs: Fs,
    scratch: [u8; MAXFILE],
    memory: Memory,
}
impl Kernel {
    pub const fn empty() -> Self {
        Self {
            tasks: [Task::empty(); NPROC],
            next_pid: 0,
            files: Files::empty(),
            fs: Fs::empty(),
            scratch: [0; MAXFILE],
            memory: Memory::empty(),
        }
    }
    pub fn start(&mut self) -> ! {
        self.memory.init();
        self.fs
            .mount(include_bytes!(concat!(env!("NEXUS_APPS"), "/init.elf")));
        self.fs.install(
            b"pingpong",
            include_bytes!(concat!(env!("NEXUS_APPS"), "/pingpong.elf")),
        );
        self.next_pid = 2;
        self.tasks[0] = Task {
            pid: 1,
            cwd: ROOT,
            state: Ready,
            ..Task::empty()
        };
        self.exec(0, INIT, &Args::init()).expect("invalid init ELF");
        loop {
            let mut busy = false;
            for i in 0..NPROC {
                match self.tasks[i].state {
                    Free | Zombie(_) => continue,
                    Sleeping(until) if arch::millis() < until => continue,
                    Sleeping(_) => self.tasks[i].state = Ready,
                    Blocked(op, args) => {
                        self.dispatch(i, op, args);
                        if !matches!(self.tasks[i].state, Ready) {
                            continue;
                        }
                    }
                    Ready => (),
                }
                let t = &mut self.tasks[i];
                busy = true;
                match self.memory.run(&t.vm, &mut t.ctx) {
                    Trap::Timer => (),
                    Trap::Fault(cause, addr) => {
                        log!("pid {}: user fault {:#x} at {:#x}", t.pid, cause, addr);
                        self.exit(i, -1);
                        self.fs.commit();
                    }
                    Trap::Syscall(op, [a, b, c, ..]) => self.dispatch(i, op, [a, b, c]),
                }
            }
            if !busy {
                arch::idle()
            }
        }
    }
    fn exec(&mut self, i: usize, ino: usize, args: &Args) -> Option<()> {
        let st = self.fs.stat(ino);
        if st.kind != FILE || st.size > MAXFILE {
            return None;
        }
        let image = &mut self.scratch[..st.size];
        self.fs.read(ino, 0, image)?;
        let (vm, ctx) = self.memory.load(image, args)?;
        let t = &mut self.tasks[i];
        self.memory.release(&mut t.vm);
        t.vm = vm;
        t.ctx = ctx;
        t.name.copy_from_slice(&args.strings[0][..NAMELEN]);
        Some(())
    }
    fn fork(&mut self, i: usize) -> Option<isize> {
        let j = self.tasks.iter().position(|p| matches!(p.state, Free))?;
        let mut child = self.tasks[i];
        child.pid = self.next_pid;
        self.next_pid += 1;
        child.parent = self.tasks[i].pid;
        child.ctx.set_ret(0);
        self.memory.duplicate(&mut child.vm)?;
        self.files.inherited(child.fds);
        self.tasks[j] = child;
        Some(child.pid as _)
    }
    fn release(&mut self, ino: usize) {
        if ino != 0
            && !self.files.holds(ino)
            && !self.tasks.iter().any(|t| t.cwd == ino && t.live())
        {
            self.fs.reclaim(ino);
        }
    }
    fn close(&mut self, i: usize, fd: usize) -> Option<isize> {
        let ino = self.files.close(&mut self.tasks[i].fds, fd)?;
        self.release(ino);
        Some(0)
    }
    fn exit(&mut self, i: usize, status: i32) {
        if i == 0 {
            panic!("init exited with status {}", status)
        }
        for fd in 0..NFD {
            self.close(i, fd);
        }
        self.memory.release(&mut self.tasks[i].vm);
        self.tasks[i].state = Zombie(status);
        self.release(self.tasks[i].cwd);
        let pid = self.tasks[i].pid;
        for t in &mut self.tasks {
            if t.parent == pid {
                t.parent = 1
            }
        }
    }
    fn wait(&mut self, i: usize, addr: usize) -> Option<isize> {
        let mut children = false;
        let t = &self.tasks[i];
        if addr != 0 {
            t.vm.check(addr, 4, 2)?;
        }
        for j in 0..NPROC {
            if self.tasks[j].parent != t.pid {
                continue;
            }
            children = true;
            if let Zombie(code) = self.tasks[j].state {
                let pid = self.tasks[j].pid;
                if addr != 0 {
                    self.memory.copyout(&t.vm, addr, &code.to_ne_bytes())?;
                }
                self.tasks[j] = Task::empty();
                return Some(pid as _);
            }
        }
        if !children {
            return None;
        }
        self.tasks[i].state = Blocked(WAIT, [addr, 0, 0]);
        Some(0)
    }
    fn dispatch(&mut self, i: usize, op: usize, args: [usize; 3]) {
        self.tasks[i].state = Ready;
        let result = self.syscall(i, op, args);
        self.fs.commit();
        if op != EXEC || result.is_none() {
            self.tasks[i].ctx.set_ret(result.unwrap_or(-1));
        }
    }
    fn syscall(&mut self, i: usize, op: usize, [a, b, c]: [usize; 3]) -> Option<isize> {
        let t = &mut self.tasks[i];
        let m = &mut self.memory;
        let cwd = t.cwd;
        match op {
            FORK => self.fork(i),
            EXIT => {
                self.exit(i, a as i32);
                Some(0)
            }
            WAIT => self.wait(i, a),
            GETPID => Some(t.pid as _),
            YIELD => Some(0),
            SLEEP => {
                t.state = Sleeping(arch::millis().checked_add(a)?);
                Some(0)
            }
            UPTIME => Some(arch::millis() as _),
            KILL => {
                let j = self
                    .tasks
                    .iter()
                    .position(|p| p.pid == a && p.live() && p.pid != 1)?;
                self.exit(j, -1);
                Some(0)
            }
            SBRK => t.vm.grow(m, a as isize),
            EXEC => {
                let path = m.string(&t.vm, a)?;
                let ino = self.fs.resolve(cwd, bytes(&path))?;
                let args = m.args(&t.vm, b)?;
                self.exec(i, ino, &args)?;
                Some(0)
            }
            PIPE => {
                t.vm.check(a, 16, 2)?;
                let mut out = [0; 16];
                let [r, w] = self.files.pipe(&mut t.fds)?;
                out[..8].copy_from_slice(&r.to_ne_bytes());
                out[8..].copy_from_slice(&w.to_ne_bytes());
                m.copyout(&t.vm, a, &out)?;
                Some(0)
            }
            DUP => self.files.dup(&mut t.fds, a),
            CLOSE => self.close(i, a),
            OPEN => {
                let path = m.string(&t.vm, a)?;
                self.files
                    .open(&mut t.fds, &mut self.fs, cwd, bytes(&path), b)
            }
            FSTAT => {
                let st = self.files.stat(&t.fds, a, &self.fs)?;
                let mut out = [0; 16];
                for (pos, value) in [st.ino, st.kind, st.nlink, st.major]
                    .into_iter()
                    .enumerate()
                {
                    out[pos * 2..pos * 2 + 2].copy_from_slice(&value.to_ne_bytes());
                }
                out[8..].copy_from_slice(&st.size.to_ne_bytes());
                m.copyout(&t.vm, b, &out)?;
                Some(0)
            }
            READ | WRITE => {
                let buf = &mut self.scratch[..c.min(MAXFILE)];
                let result = if op == READ {
                    t.vm.check(b, c, 2)?;
                    self.files.read(&t.fds, a, &self.fs, buf)
                } else {
                    t.vm.check(b, c, 1)?;
                    m.read(&t.vm, b, buf)?;
                    self.files.write(&t.fds, a, &mut self.fs, buf)
                };
                match result {
                    Io::Done(n) => {
                        if op == READ {
                            m.copyout(&t.vm, b, &buf[..n])?;
                        }
                        Some(n as _)
                    }
                    Io::Error => None,
                    Io::Block => {
                        t.state = Blocked(op, [a, b, c]);
                        Some(0)
                    }
                }
            }
            CHDIR => {
                let path = m.string(&t.vm, a)?;
                let ino = self.fs.resolve(cwd, bytes(&path))?;
                if self.fs.stat(ino).kind != DIR {
                    return None;
                }
                t.cwd = ino;
                self.release(cwd);
                Some(0)
            }
            MKDIR | MKNOD => {
                let path = m.string(&t.vm, a)?;
                let (kind, major) = if op == MKDIR {
                    (DIR, 0)
                } else if b == 1 && c == 0 {
                    (DEVICE, 1)
                } else {
                    return None;
                };
                self.fs.create(cwd, bytes(&path), kind, major)?;
                Some(0)
            }
            LINK => {
                let old = m.string(&t.vm, a)?;
                let new = m.string(&t.vm, b)?;
                self.fs.link(cwd, bytes(&old), bytes(&new))?;
                Some(0)
            }
            UNLINK => {
                let path = m.string(&t.vm, a)?;
                let ino = self.fs.unlink(cwd, bytes(&path))?;
                self.release(ino);
                Some(0)
            }
            PS => {
                log!("PID  PPID STATE    NAME");
                for p in &self.tasks {
                    let state = match p.state {
                        Free => continue,
                        Ready => "running",
                        Sleeping(_) => "sleep",
                        Blocked(WAIT, _) => "wait",
                        Blocked(..) => "io",
                        Zombie(_) => "zombie",
                    };
                    let name = p.name.split(|&b| b == 0).next().unwrap();
                    log!(
                        "{:<4} {:<4} {:<8} {}",
                        p.pid,
                        p.parent,
                        state,
                        core::str::from_utf8(name).unwrap_or("?")
                    );
                }
                Some(0)
            }
            SHUTDOWN => {
                log!("Nexus halted");
                arch::shutdown()
            }
            _ => None,
        }
    }
}
