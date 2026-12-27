//! Starting the helper programs Winter asks things of (`ssh`, `curl`, `ps`),
//! without a console window flashing up for each one on Windows, and
//! stopping one of them, or a group at once.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;

// ========================================================================
// Constants
// ========================================================================

/// Starts a console program on Windows without a console window of its
/// own (`CREATE_NO_WINDOW`).
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// The programs that open a file or a URL in the desktop's choice of
/// program, each with the arguments before the target, tried in turn until
/// one is there.
#[cfg(all(unix, not(target_os = "macos")))]
const OPENERS: [&[&str]; 2] = [&["xdg-open"], &["gio", "open"]];

/// The program that opens a file or a URL in the desktop's choice of
/// program.
#[cfg(target_os = "macos")]
const OPENERS: [&[&str]; 1] = [&["/usr/bin/open"]];

/// The highest value `ShellExecuteW` answers a failure with.
#[cfg(windows)]
const SHELL_EXECUTE_FAILED_MAX: isize = 32;

/// The most parents [`ancestors`] climbs: more than any real chain, so a
/// loop in what the system says cannot hang it.
const MAX_ANCESTORS: usize = 64;

// ========================================================================
// Functions
// ========================================================================

/// `program`, ready to be given arguments, started without a window of
/// its own on Windows.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(NO_WINDOW);
    }
    command
}

/// Opens `target`, a file, a folder, or a URL, in the program the desktop
/// picks for it, without waiting for that program: `xdg-open` (or `gio
/// open`) on Linux and the BSDs, `open` on macOS, the shell on Windows.
pub fn open_externally(target: impl AsRef<OsStr>) -> io::Result<()> {
    open_with_desktop(target.as_ref())
}

/// Starts the first of [`OPENERS`] there is on `target`.
#[cfg(unix)]
fn open_with_desktop(target: &OsStr) -> io::Result<()> {
    let mut missing = io::Error::from(io::ErrorKind::NotFound);
    for opener in OPENERS {
        let mut argv: Vec<&OsStr> = opener.iter().map(OsStr::new).collect();
        argv.push(target);
        match start_detached(&argv) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing = error,
            Err(error) => return Err(error),
        }
    }
    Err(missing)
}

/// Starts the program `argv` names with the rest of `argv` as its
/// arguments, without waiting for it: its output thrown away, in a process
/// group of its own, so what it opens outlives a signal to Winter's.
#[cfg(unix)]
pub fn start_detached<S: AsRef<OsStr>>(argv: &[S]) -> io::Result<()> {
    use std::os::unix::process::CommandExt;

    let Some((program, args)) = argv.split_first() else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // Waited on, so it leaves no zombie behind.
    thread::spawn(move || child.wait());
    Ok(())
}

/// Asks the shell to open `target`, as a double click in Explorer does.
#[cfg(windows)]
#[allow(unsafe_code)]
fn open_with_desktop(target: &OsStr) -> io::Result<()> {
    // TODO(windows): compile-checked only; untested on Windows.
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |text: &OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let (verb, target) = (wide(OsStr::new("open")), wide(target));
    // SAFETY: both strings are NUL-terminated and outlive the call, and the
    // null window, parameters, and folder are allowed.
    let answer = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    match answer as isize > SHELL_EXECUTE_FAILED_MAX {
        true => Ok(()),
        false => Err(io::Error::last_os_error()),
    }
}

/// Send `signal` to every process in the group `group` leads: a job's
/// children and theirs, which a signal to the leader alone would leave
/// running.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn signal_group(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: `kill` takes no pointers and touches no memory of ours; a
    // negative pid names the group.
    unsafe { libc::kill(-group, signal) };
}

/// Send `signal` to the one process `pid`, such as a server started in
/// Winter's own group, which [`signal_group`] would miss.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn signal_process(pid: libc::pid_t, signal: libc::c_int) {
    // SAFETY: as in `signal_group`; a positive pid names the one process.
    unsafe { libc::kill(pid, signal) };
}

/// Whether a process `pid` exists, another user's too, or one that ended
/// and was not reaped.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn exists(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only asks whether the process could be signalled.
    let asked = unsafe { libc::kill(pid, 0) };
    asked == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The processes this one started that are still its children, read from
/// `/proc`; empty where the system does not say.
pub fn child_pids() -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
            return Vec::new();
        };
        let mut pids: Vec<u32> = tasks
            .flatten()
            .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
            .flat_map(|text| {
                text.split_whitespace()
                    .filter_map(|pid| pid.parse().ok())
                    .collect::<Vec<u32>>()
            })
            .collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// The process ids from this process's parent up toward the first process,
/// nearest first: what a program run deep under a terminal's shell (a hook
/// an agent runs) tells the window by, which knows its shells' ids. Empty
/// where the system says nothing of parents.
pub fn ancestors() -> Vec<u32> {
    let mut found = Vec::new();
    let mut pid = std::process::id();
    while found.len() < MAX_ANCESTORS {
        match parent_of(pid) {
            Some(parent) if parent > 1 && !found.contains(&parent) => {
                found.push(parent);
                pid = parent;
            }
            _ => break,
        }
    }
    found
}

/// The parent of process `pid`, as `/proc` says.
#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, in parentheses, may hold spaces and parentheses of
    // its own: the fields after its last `)` are the state, then the parent.
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

/// The parent of process `pid`, as `ps` says.
#[cfg(all(unix, not(target_os = "linux")))]
fn parent_of(pid: u32) -> Option<u32> {
    let output = command("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// No parents known here.
#[cfg(not(unix))]
fn parent_of(_pid: u32) -> Option<u32> {
    None
}

/// Reap the child `pid` if it has ended, without waiting. Says whether it
/// is gone: reaped now, or no child of this process any more.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn reap_if_ended(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    let mut status = 0;
    // SAFETY: `waitpid` writes only to `status`, a local that outlives the
    // call; `WNOHANG` makes it return at once.
    let reaped = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    reaped != 0
}

/// Let go of a program a reload handed over that no tab took: close its
/// terminal, which nothing in this process has taken, and hang it up, as
/// closing its tab would, rather than leave it running with no one reading.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn abandon_program(fd: std::os::fd::RawFd, pid: u32) {
    // SAFETY: `close` takes a descriptor this process inherited and nothing
    // in it has taken, so no owner closes it again.
    unsafe { libc::close(fd) };
    hang_up(pid);
}

/// Hang up the program `pid`, as closing its terminal does.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn hang_up(pid: u32) {
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        // SAFETY: `kill` takes no pointers and touches no memory of ours.
        unsafe { libc::kill(pid, libc::SIGHUP) };
    }
}

/// Hand `writer`, a PTY's input, to a thread of its own, and return the
/// channel that feeds it. A program that stops reading blocks writes once the
/// kernel's buffer fills; on its own thread that blocks nobody else. The
/// thread ends when the sender is dropped, or when the PTY refuses a write
/// because the program is gone.
pub fn spawn_pty_writer(
    mut writer: Box<dyn Write + Send>,
) -> std::io::Result<mpsc::Sender<Vec<u8>>> {
    let (input, queued) = mpsc::channel::<Vec<u8>>();
    thread::Builder::new()
        .name("winter pty write".into())
        .spawn(move || {
            for bytes in queued {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
    Ok(input)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn test_a_process_s_ancestors_start_from_its_parent() {
        let mine = ancestors();
        let parent = std::os::unix::process::parent_id();
        if parent > 1 {
            assert_eq!(mine.first(), Some(&parent), "{mine:?}");
        }
        assert!(!mine.contains(&std::process::id()), "not itself");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_a_child_whose_handle_was_lost_is_listed_and_reaped_when_it_ends() {
        // After a reload's exec, a child's reaper thread is gone with the old
        // image: unless it is reaped by pid, it stays a zombie.
        let child = Command::new("true").spawn().expect("spawns");
        let pid = child.id();
        std::mem::forget(child);
        assert!(child_pids().contains(&pid));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !reap_if_ended(pid) {
            assert!(std::time::Instant::now() < deadline, "never reaped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!child_pids().contains(&pid), "gone, not a zombie");
    }
}
