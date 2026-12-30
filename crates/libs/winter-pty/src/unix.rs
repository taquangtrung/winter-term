//! Unix's terminals: a pair from `openpty`, the program started on its slave
//! end as the leader of a session of its own with the terminal as its
//! controlling one (so it hears `SIGWINCH` on a resize and `SIGHUP` when the
//! terminal goes), and taking a terminal over across `exec`
//! ([`adopt_master`], [`keep_across_exec`], [`AdoptedChild`]), so a window
//! can replace its own binary while the programs in its panes go on.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, bail};

use crate::{
    Child, ChildKiller, CommandBuilder, ExitStatus, HiddenInput, MasterPty, PtyPair, PtySize,
    SlavePty,
};

// ========================================================================
// Constants
// ========================================================================

/// The shell run where neither `$SHELL` nor the password database names
/// one that can run.
const FALLBACK_SHELL: &str = "/bin/sh";

/// How long a program asked to end with `SIGHUP` is given before it is
/// killed: this many looks, this far apart.
const HANGUP_LOOKS: u32 = 5;
const HANGUP_LOOK_APART: Duration = Duration::from_millis(50);

/// The signals whose handling a started program gets back as the system
/// sets it, whatever Winter set for itself.
const RESET_SIGNALS: [libc::c_int; 6] = [
    libc::SIGCHLD,
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGALRM,
];

/// Where a process lists the descriptors it has open: `/proc/self/fd` on
/// Linux, its own folder on macOS and the BSDs.
const OPEN_FDS: &str = "/dev/fd";

/// The first descriptor past standard input, output, and error.
const FIRST_INHERITED_FD: libc::c_uint = 3;

// ========================================================================
// Data Structures
// ========================================================================

/// The end of a terminal Winter keeps.
struct UnixMaster {
    fd: OwnedFd,
    /// Whether its one writer has been taken.
    took_writer: AtomicBool,
}

/// The end of a terminal a program runs on.
struct UnixSlave {
    fd: OwnedFd,
}

/// What the program prints, read from a terminal's master end.
struct PtyReader(File);

/// What is typed to the program, written to a terminal's master end; a
/// newline and the terminal's end-of-file character go when it is dropped,
/// so a program reading its input sees it end.
struct PtyWriter(File);

/// A program started on a terminal.
#[derive(Debug)]
struct UnixChild(std::process::Child);

/// What ends a program by its process id, while another thread waits for it.
#[derive(Debug)]
struct Signaller {
    pid: libc::pid_t,
}

/// A process this one's child, started by an earlier run of the program:
/// `exec` keeps the process id, so the child stays this process's to wait
/// for and signal. Adopted alongside [`adopt_master`].
#[derive(Debug)]
pub struct AdoptedChild {
    /// How it ended, once seen to: its process id may be another program's
    /// from then on, so it is neither waited for nor signalled again.
    ended: Option<ExitStatus>,
    pid: libc::pid_t,
}

// ========================================================================
// UnixMaster
// ========================================================================

impl MasterPty for UnixMaster {
    fn resize(&self, size: PtySize) -> anyhow::Result<()> {
        let size = winsize(size);
        // SAFETY: TIOCSWINSZ reads the `winsize` it is handed, which lives
        // for the call.
        match unsafe { libc::ioctl(self.fd.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } {
            0 => Ok(()),
            _ => bail!(
                "failed to resize the terminal: {}",
                io::Error::last_os_error()
            ),
        }
    }

    fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
        Ok(Box::new(PtyReader(File::from(self.fd.try_clone()?))))
    }

    fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>> {
        if self.took_writer.swap(true, Ordering::SeqCst) {
            bail!("the terminal's writer is taken already");
        }
        Ok(Box::new(PtyWriter(File::from(self.fd.try_clone()?))))
    }

    fn as_raw_fd(&self) -> Option<RawFd> {
        Some(self.fd.as_raw_fd())
    }

    fn hidden_input(&self) -> Option<HiddenInput> {
        // SAFETY: `termios` is plain data, zeroed before `tcgetattr` fills it.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `self.fd` is an open PTY master descriptor and `settings` outlives the call.
        if unsafe { libc::tcgetattr(self.fd.as_raw_fd(), &mut settings) } != 0 {
            return None;
        }
        hidden_input(settings.c_lflag)
    }
}

// ========================================================================
// UnixSlave
// ========================================================================

impl SlavePty for UnixSlave {
    fn spawn_command(
        &self,
        command: CommandBuilder,
    ) -> anyhow::Result<Box<dyn Child + Send + Sync>> {
        let mut process = to_command(&command)?;
        let stdio = || -> io::Result<Stdio> { Ok(Stdio::from(self.fd.try_clone()?)) };
        process.stdin(stdio()?).stdout(stdio()?).stderr(stdio()?);
        // SAFETY: the closure runs in the child between `fork` and `exec`,
        // calling only what POSIX allows there (signal settings, `setsid`,
        // `ioctl`, `fcntl`) bar the listing of open descriptors where the
        // system cannot mark them all at once, which reads a folder as
        // WezTerm has done for years.
        unsafe {
            process.pre_exec(prepare_child);
        }
        let mut child = process.spawn().with_context(|| {
            let program = command
                .args
                .first()
                .map(|arg| arg.to_string_lossy().into_owned());
            format!(
                "failed to start {}",
                program.unwrap_or_else(|| "the shell".to_string())
            )
        })?;
        // The child holds the slave end; this process needs only the master.
        child.stdin.take();
        child.stdout.take();
        child.stderr.take();
        Ok(Box::new(UnixChild(child)))
    }
}

// ========================================================================
// PtyReader
// ========================================================================

impl Read for PtyReader {
    /// What the program printed; `EIO`, which Linux answers once every
    /// program has closed the terminal, is the end of what it prints.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.0.read(buf) {
            Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(0),
            read => read,
        }
    }
}

// ========================================================================
// PtyWriter
// ========================================================================

impl Write for PtyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Drop for PtyWriter {
    fn drop(&mut self) {
        // SAFETY: `termios` is plain data, zeroed before `tcgetattr` fills it.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open, and `settings` outlives the call.
        if unsafe { libc::tcgetattr(self.0.as_raw_fd(), &mut settings) } != 0 {
            return;
        }
        // End-of-file counts only at the start of a line, hence the newline.
        let end = settings.c_cc[libc::VEOF];
        if end != 0 {
            let _ = self.0.write_all(&[b'\n', end]);
        }
    }
}

// ========================================================================
// UnixChild
// ========================================================================

impl Child for UnixChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Ok(self.0.try_wait()?.map(ExitStatus::from))
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        Ok(self.0.wait()?.into())
    }

    fn process_id(&self) -> Option<u32> {
        Some(self.0.id())
    }
}

impl ChildKiller for UnixChild {
    /// Ask it to end with `SIGHUP`, as a terminal closing does, and kill it
    /// if it is still running a moment later.
    fn kill(&mut self) -> io::Result<()> {
        let pid = self.0.id() as libc::pid_t;
        end_child(pid, || Ok(self.0.try_wait()?.is_some()))
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Signaller {
            pid: self.0.id() as libc::pid_t,
        })
    }
}

// ========================================================================
// Signaller
// ========================================================================

impl ChildKiller for Signaller {
    /// Ask it to end with `SIGHUP`, and see to it on a thread that it did:
    /// the program is another thread's to wait for, so whether it still runs
    /// is asked without reaping it.
    fn kill(&mut self) -> io::Result<()> {
        let pid = self.pid;
        if !is_running(pid) {
            return Ok(());
        }
        signal(pid, libc::SIGHUP)?;
        std::thread::Builder::new()
            .name("winter pty end".into())
            .spawn(move || {
                let _ = end_after_grace(pid, || Ok(!is_running(pid)));
            })?;
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Signaller { pid: self.pid })
    }
}

// ========================================================================
// AdoptedChild
// ========================================================================

impl AdoptedChild {
    /// The child whose process id is `pid`.
    pub fn new(pid: u32) -> Self {
        Self {
            ended: None,
            pid: pid as libc::pid_t,
        }
    }

    /// How it ended, waiting with `flags`: `None` while it runs.
    fn wait_with(&mut self, flags: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if self.ended.is_none() {
            self.ended = self.look(flags)?;
        }
        Ok(self.ended.clone())
    }

    /// Ask the system how it ended, waiting with `flags`.
    fn look(&self, flags: libc::c_int) -> io::Result<Option<ExitStatus>> {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` outlives the call, which only writes it.
        match unsafe { libc::waitpid(self.pid, &mut status, flags) } {
            0 => Ok(None),
            ended if ended == self.pid => {
                Ok(Some(std::process::ExitStatus::from_raw(status).into()))
            }
            _ => {
                let error = io::Error::last_os_error();
                // Reaped elsewhere already: it is gone, however it ended.
                match error.raw_os_error() {
                    Some(libc::ECHILD) => Ok(Some(ExitStatus::with_exit_code(0))),
                    _ => Err(error),
                }
            }
        }
    }
}

impl Child for AdoptedChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_with(libc::WNOHANG)
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        Ok(self
            .wait_with(0)?
            .unwrap_or_else(|| ExitStatus::with_exit_code(0)))
    }

    fn process_id(&self) -> Option<u32> {
        Some(self.pid as u32)
    }
}

impl ChildKiller for AdoptedChild {
    /// Ends it as a program started by this run is ended.
    fn kill(&mut self) -> io::Result<()> {
        end_child(self.pid, || Ok(self.try_wait()?.is_some()))
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Signaller { pid: self.pid })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A terminal of `size`, both ends closed in the programs started from here
/// but the one its slave end is handed to.
pub(crate) fn openpty(size: PtySize) -> anyhow::Result<PtyPair> {
    let (mut master, mut slave): (RawFd, RawFd) = (-1, -1);
    let mut size = winsize(size);
    // SAFETY: `openpty` writes the two descriptors and reads the size, all
    // of which outlive the call; the name and settings it may take are null.
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            // Raw: Linux's libc takes the size as `*const`, macOS's as `*mut`.
            &raw mut size,
        )
    };
    if opened != 0 {
        bail!("failed to open a terminal: {}", io::Error::last_os_error());
    }
    // SAFETY: `openpty` just opened both, and nothing else owns them.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    close_on_exec(master.as_raw_fd())?;
    close_on_exec(slave.as_raw_fd())?;
    Ok(PtyPair {
        master: Box::new(UnixMaster {
            fd: master,
            took_writer: AtomicBool::new(false),
        }),
        slave: Box::new(UnixSlave { fd: slave }),
    })
}

/// Take over the master end of a terminal this process has open already,
/// such as one kept across `exec` ([`keep_across_exec`]). The descriptor is
/// owned from here on, and closed when the master is dropped.
pub fn adopt_master(fd: RawFd) -> anyhow::Result<Box<dyn MasterPty + Send>> {
    close_on_exec(fd)?;
    // SAFETY: the caller hands over a descriptor it no longer owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    Ok(Box::new(UnixMaster {
        fd,
        took_writer: AtomicBool::new(false),
    }))
}

/// Keep `fd` open in the program this process replaces itself with.
pub fn keep_across_exec(fd: RawFd) -> anyhow::Result<()> {
    set_close_on_exec(fd, false)
}

/// Close `fd` again in the programs this process starts or becomes: taking
/// back a [`keep_across_exec`] whose `exec` did not happen.
pub fn close_on_exec(fd: RawFd) -> anyhow::Result<()> {
    set_close_on_exec(fd, true)
}

/// What a signal is called, as the system words it (`Hangup`).
pub(crate) fn signal_name(signal: libc::c_int) -> String {
    // SAFETY: `strsignal` returns null or a string it owns, read at once.
    let name = unsafe { libc::strsignal(signal) };
    match name.is_null() {
        true => format!("signal {signal}"),
        // SAFETY: not null, so a string ended by a zero byte.
        false => unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned(),
    }
}

/// `command` as the process that runs it: the user's login shell or the
/// program found on its `PATH`, in its folder or else the home folder, in
/// its environment with `SHELL` set.
fn to_command(command: &CommandBuilder) -> anyhow::Result<Command> {
    let home = home_dir(command);
    let dir = command
        .cwd
        .as_ref()
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or(home);
    let shell = shell_of(command);
    let mut process = match command.args.split_first() {
        None => {
            // A login shell, as a terminal's own shell is: its name with a
            // leading `-`.
            let name = Path::new(&shell)
                .file_name()
                .map_or_else(|| shell.clone(), OsStr::to_owned);
            let mut login = OsString::from("-");
            login.push(name);
            let mut process = Command::new(&shell);
            process.arg0(login);
            process
        }
        Some((program, args)) => {
            let mut process = Command::new(search_path(command, program, &dir)?);
            process.arg0(program).args(args);
            process
        }
    };
    process.current_dir(&dir).env_clear().env("SHELL", &shell);
    process.envs(command.environment());
    Ok(process)
}

/// The shell the user runs: `$SHELL` where it can run, else the one the
/// password database names, else `/bin/sh`.
fn shell_of(command: &CommandBuilder) -> OsString {
    let runs = |shell: &OsStr| can_run(Path::new(shell));
    if let Some(shell) = command.get_env("SHELL").filter(|shell| runs(shell)) {
        return shell.to_owned();
    }
    password_entry(|entry| entry.pw_shell)
        .filter(|shell| runs(shell))
        .unwrap_or_else(|| FALLBACK_SHELL.into())
}

/// The user's home folder: `$HOME`, else the password database's, else `/`.
fn home_dir(command: &CommandBuilder) -> PathBuf {
    command
        .get_env("HOME")
        .map(PathBuf::from)
        .or_else(|| password_entry(|entry| entry.pw_dir).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// A field of the user's entry in the password database, read by `field`.
fn password_entry(field: fn(&libc::passwd) -> *mut libc::c_char) -> Option<OsString> {
    // SAFETY: `getpwuid` returns null or an entry it owns, read at once.
    let entry = unsafe { libc::getpwuid(libc::getuid()) };
    if entry.is_null() {
        return None;
    }
    // SAFETY: not null, so a whole entry.
    let value = field(unsafe { &*entry });
    if value.is_null() {
        return None;
    }
    // SAFETY: not null, so a string ended by a zero byte.
    let value = unsafe { CStr::from_ptr(value) };
    Some(OsStr::from_bytes(value.to_bytes()).to_owned())
}

/// Where `program` is: itself where it names a path, found against `dir`
/// where it starts `./` or `../`, else the first in `command`'s `PATH` that
/// can run.
fn search_path(command: &CommandBuilder, program: &OsStr, dir: &Path) -> anyhow::Result<PathBuf> {
    let path = Path::new(program);
    let named = program.as_bytes().contains(&b'/');
    if named {
        let path = dir.join(path);
        return match can_run(&path) {
            true => Ok(path),
            false => bail!(
                "cannot run {}: it is not a program that can run",
                path.display()
            ),
        };
    }
    let found = command
        .get_env("PATH")
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|folder| dir.join(folder).join(path))
        .find(|candidate| can_run(candidate));
    match found {
        Some(found) => Ok(found),
        None => bail!(
            "cannot run {}: no program of that name on PATH",
            path.display()
        ),
    }
}

/// Whether `path` is a file this user can run.
fn can_run(path: &Path) -> bool {
    let Ok(path_c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `access` reads the string, which outlives the call.
    path.is_file() && unsafe { libc::access(path_c.as_ptr(), libc::X_OK) } == 0
}

/// Make the starting program its own: the system's signal handling back,
/// no signals blocked, a session of its own whose controlling terminal is
/// its standard input, and none of this process's other descriptors.
fn prepare_child() -> io::Result<()> {
    // SAFETY: each is safe to call between `fork` and `exec`.
    unsafe {
        for signal in RESET_SIGNALS {
            libc::signal(signal, libc::SIG_DFL);
        }
        let none: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if libc::setsid() == -1 {
            return Err(io::Error::last_os_error());
        }
        // Without a controlling terminal, a resize sends no SIGWINCH.
        if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    leave_inherited_fds();
    Ok(())
}

/// Have every descriptor past the standard three closed as the program
/// starts: desktops leak some into the programs they start (Cocoa on macOS,
/// shell extensions on GNOME), and a program in a terminal should not hold
/// them. Not closed here and now: one of them is how a program that cannot
/// be started is reported to the process starting it.
fn leave_inherited_fds() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the call takes plain values and touches no memory.
        let marked = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                FIRST_INHERITED_FD,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            )
        };
        if marked == 0 {
            return;
        }
    }
    // Another system, or a kernel without the call.
    let Ok(listed) = std::fs::read_dir(OPEN_FDS) else {
        return;
    };
    let open = listed
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::c_int>().ok())
        .filter(|fd| *fd >= FIRST_INHERITED_FD as libc::c_int);
    for fd in open {
        // SAFETY: `fcntl` on a descriptor number touches no memory.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

/// End the child `pid`: ask it to with `SIGHUP`, then kill it if `ended`
/// still says it runs a moment later. One that ended already is left alone,
/// since its process id may be another program's by now.
fn end_child(pid: libc::pid_t, mut ended: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
    if ended()? {
        return Ok(());
    }
    signal(pid, libc::SIGHUP)?;
    end_after_grace(pid, ended)
}

/// Kill the child `pid`, asked to end just now, unless `ended` says it did
/// within the time it is given.
fn end_after_grace(
    pid: libc::pid_t,
    mut ended: impl FnMut() -> io::Result<bool>,
) -> io::Result<()> {
    for look in 0..HANGUP_LOOKS {
        if look > 0 {
            std::thread::sleep(HANGUP_LOOK_APART);
        }
        if ended()? {
            return Ok(());
        }
    }
    signal(pid, libc::SIGKILL)
}

/// Whether `pid` is a child of this process that still runs, asked without
/// reaping it.
fn is_running(pid: libc::pid_t) -> bool {
    // SAFETY: `siginfo_t` is plain data, zeroed before `waitid` fills it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` outlives the call, which only writes it.
    let asked = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    // SAFETY: zeroed, or filled in by `waitid` for a child that ended.
    asked == 0 && unsafe { info.si_pid() } == 0
}

/// Send `signal` to `pid`.
fn signal(pid: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `kill` takes plain values and touches no memory.
    match unsafe { libc::kill(pid, signal) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Set or clear `fd`'s close-on-exec flag.
fn set_close_on_exec(fd: RawFd, close: bool) -> anyhow::Result<()> {
    // SAFETY: `fcntl` on a descriptor number touches no memory.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags == -1 {
        bail!(
            "failed to read descriptor flags: {}",
            io::Error::last_os_error()
        );
    }
    let flags = match close {
        true => flags | libc::FD_CLOEXEC,
        false => flags & !libc::FD_CLOEXEC,
    };
    // SAFETY: as above.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags) } == -1 {
        bail!(
            "failed to set descriptor flags: {}",
            io::Error::last_os_error()
        );
    }
    Ok(())
}

/// `size` as the system's `winsize`.
fn winsize(size: PtySize) -> libc::winsize {
    libc::winsize {
        ws_col: size.cols,
        ws_row: size.rows,
        ws_xpixel: size.pixel_width,
        ws_ypixel: size.pixel_height,
    }
}

/// How a terminal whose local modes are `lflag` reads what it does not
/// echo: line mode with echo off is a password's alone; keys unechoed with
/// signals on and the extended characters off are how `sudo` reads one,
/// where a shell's line editor keeps the extended characters on and a
/// full-screen program turns signals off.
fn hidden_input(lflag: libc::tcflag_t) -> Option<HiddenInput> {
    let on = |flag: libc::tcflag_t| lflag & flag != 0;
    match (on(libc::ECHO), on(libc::ICANON)) {
        (true, _) => None,
        (false, true) => Some(HiddenInput::Lines),
        (false, false) => (on(libc::ISIG) && !on(libc::IEXTEN)).then_some(HiddenInput::Keys),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NativePtySystem, PtySystem};

    /// What the program on `master` prints until it ends.
    fn output(master: &dyn MasterPty) -> String {
        let mut reader = master.try_clone_reader().expect("a reader");
        let mut printed = String::new();
        let _ = reader.read_to_string(&mut printed);
        printed
    }

    fn sh(line: &str) -> CommandBuilder {
        let mut command = CommandBuilder::new("sh");
        command.args(["-c", line]);
        command
    }

    #[test]
    fn test_a_program_runs_on_the_terminal_and_its_exit_is_told() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let mut child = pair
            .slave
            .spawn_command(sh("echo hello; exit 3"))
            .expect("starts");
        drop(pair.slave);
        assert!(output(&*pair.master).contains("hello"));
        assert_eq!(child.wait().expect("ends").exit_code(), 3);
    }

    #[test]
    fn test_the_terminal_is_the_program_s_controlling_one_at_its_size() {
        let size = PtySize {
            cols: 97,
            rows: 31,
            ..PtySize::default()
        };
        let pair = NativePtySystem.openpty(size).expect("a pty");
        let mut child = pair
            .slave
            .spawn_command(sh("stty size; tty"))
            .expect("starts");
        drop(pair.slave);
        let printed = output(&*pair.master);
        let _ = child.wait();
        assert!(printed.contains("31 97"), "{printed:?}");
        assert!(
            printed.contains("/dev/"),
            "a terminal, not a pipe: {printed:?}"
        );
    }

    #[test]
    fn test_a_resize_reaches_the_program() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        pair.master
            .resize(PtySize {
                cols: 120,
                rows: 40,
                ..PtySize::default()
            })
            .expect("resizes");
        let mut child = pair.slave.spawn_command(sh("stty size")).expect("starts");
        drop(pair.slave);
        let printed = output(&*pair.master);
        let _ = child.wait();
        assert!(printed.contains("40 120"), "{printed:?}");
    }

    #[test]
    fn test_a_program_reads_what_is_typed_and_the_environment_it_is_given() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let mut command = sh("read line; echo \"got $line from $WINTER_PTY_TEST\"");
        command.env("WINTER_PTY_TEST", "winter");
        let mut child = pair.slave.spawn_command(command).expect("starts");
        drop(pair.slave);
        let mut writer = pair.master.take_writer().expect("the writer");
        assert!(pair.master.take_writer().is_err(), "one writer");
        writer.write_all(b"hi\n").expect("writes");
        let printed = output(&*pair.master);
        let _ = child.wait();
        assert!(printed.contains("got hi from winter"), "{printed:?}");
    }

    #[test]
    fn test_kill_ends_a_program_with_a_hangup() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let mut child = pair.slave.spawn_command(sh("sleep 30")).expect("starts");
        drop(pair.slave);
        child.kill().expect("ends it");
        let status = child.wait().expect("ended");
        assert!(!status.success());
        assert!(status.signal().is_some(), "by a signal: {status:?}");
    }

    /// A program that ignores being asked to end, on a terminal of its own,
    /// once it does.
    fn stubborn() -> (Box<dyn MasterPty + Send>, Box<dyn Child + Send + Sync>) {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let child = pair
            .slave
            .spawn_command(sh("trap '' HUP; echo ready; while :; do sleep 0.1; done"))
            .expect("starts");
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let mut printed = [0u8; 64];
        assert!(reader.read(&mut printed).expect("prints") > 0);
        (pair.master, child)
    }

    #[test]
    fn test_a_killer_apart_from_its_program_ends_one_that_ignores_the_hangup() {
        // Regression: it was asked once and left running, with no session
        // to show it.
        let (_master, mut child) = stubborn();
        child.clone_killer().kill().expect("asked");
        assert_eq!(
            child.wait().expect("ended").signal(),
            Some(signal_name(libc::SIGKILL).as_str())
        );
        child.clone_killer().kill().expect("ended already");
    }

    #[test]
    fn test_an_adopted_program_is_asked_to_end_before_it_is_killed() {
        // Regression: after a reload every shell was killed outright, its
        // history unsaved.
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let started = pair
            .slave
            .spawn_command(sh(
                "trap 'exit 7' HUP; echo ready; while :; do sleep 0.1; done",
            ))
            .expect("starts");
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let mut printed = [0u8; 64];
        assert!(reader.read(&mut printed).expect("prints") > 0);
        let mut child = AdoptedChild::new(started.process_id().expect("a pid"));
        child.kill().expect("ends");
        assert_eq!(child.wait().expect("ended").exit_code(), 7);
        child.kill().expect("ended already: no signal goes out");
    }

    #[test]
    fn test_a_program_the_system_cannot_start_is_an_error() {
        // Regression: the child closed the descriptor its failure is told
        // on, so it looked started.
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("winter-pty-bad-{}", std::process::id()));
        std::fs::write(&path, "#!/no/such/interpreter\n").expect("a script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("runs");
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let started = pair.slave.spawn_command(CommandBuilder::new(&path));
        let _ = std::fs::remove_file(&path);
        let error = started.err().map(|error| error.to_string());
        assert!(error.is_some_and(|error| error.contains("failed to start")));
    }

    #[test]
    fn test_a_program_not_on_the_path_is_an_error_saying_so() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let missing = pair
            .slave
            .spawn_command(CommandBuilder::new("winter-pty-no-such-program"));
        let error = missing
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(error.contains("PATH"), "{error}");
    }

    #[test]
    fn test_hidden_input_tells_a_password_from_a_line_editor() {
        let pair = NativePtySystem.openpty(PtySize::default()).expect("a pty");
        let fd = pair.master.as_raw_fd().expect("master fd");
        assert_eq!(pair.master.hidden_input(), None, "echoing at first");
        let set = |on: libc::tcflag_t, off: libc::tcflag_t| {
            // SAFETY: `termios` is plain data and `fd` is an open PTY master.
            let mut settings: libc::termios = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::tcgetattr(fd, &mut settings) }, 0);
            settings.c_lflag |= on;
            settings.c_lflag &= !off;
            // SAFETY: `settings` was filled by `tcgetattr` for this open `fd`.
            assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &settings) }, 0);
            pair.master.hidden_input()
        };
        let (canon, echo, isig, iexten) = (libc::ICANON, libc::ECHO, libc::ISIG, libc::IEXTEN);
        assert_eq!(
            set(canon | isig, echo),
            Some(HiddenInput::Lines),
            "su, passwd"
        );
        assert_eq!(
            set(isig, canon | echo | iexten),
            Some(HiddenInput::Keys),
            "sudo"
        );
        assert_eq!(
            set(isig | iexten, canon | echo),
            None,
            "zsh's and bash's prompt"
        );
        assert_eq!(set(0, canon | echo | isig | iexten), None, "vim, fzf");
    }
}
