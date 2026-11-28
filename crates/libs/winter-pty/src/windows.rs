//! Windows' pseudo console (ConPTY): two pipes, the console between them,
//! and the program started with the console as its terminal. The console's
//! functions come from a `conpty.dll` beside Winter's own executable where
//! one is deployed, else from the system's `kernel32.dll`; never from a
//! `conpty.dll` found on `PATH`, since another application's private build
//! there (WezTerm's, for one) deadlocks closing a console whose reader is
//! still reading, which hung Winter on every launch.

// TODO: run on real Windows. All of this is compile-checked from Linux only:
// ConPTY, the pipes, the quoting, and the `PATHEXT` lookup have never run.
// CI's manual windows job (`gh workflow run ci.yml`) or a Wine runner would.

use std::ffi::{OsStr, OsString, c_void};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, anyhow, bail};
use windows_sys::Win32::Foundation::{HANDLE, STILL_ACTIVE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, HPCON};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, GetProcessId, INFINITE,
    InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};

use crate::{
    Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtyPair, PtySize, SlavePty,
};

// ========================================================================
// Constants
// ========================================================================

/// The console's options: it starts where the cursor is, takes resizes as
/// Windows Terminal does, and passes keys through as win32 input sequences.
const INHERIT_CURSOR: u32 = 0x1;
const RESIZE_QUIRK: u32 = 0x2;
const WIN32_INPUT_MODE: u32 = 0x4;

/// The private ConPTY build an application may deploy beside itself.
const SIDELOADED_CONPTY: &str = "conpty.dll";

/// The library the system's ConPTY is part of.
const KERNEL32: &str = "kernel32.dll";

/// The shell started where `ComSpec` names none.
const FALLBACK_SHELL: &str = "cmd.exe";

/// The extensions a program may have where `PATHEXT` lists none.
const FALLBACK_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The exit code a killed program is given.
const KILLED_CODE: u32 = 1;

// ========================================================================
// Data Structures
// ========================================================================

/// ConPTY's three functions, as one library exports them.
struct ConPty {
    close: unsafe extern "system" fn(HPCON),
    create: unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32,
    resize: unsafe extern "system" fn(HPCON, COORD) -> i32,
}

/// A pseudo console, closed when dropped.
struct PseudoConsole(HPCON);

/// What a terminal's two ends share: the console, the pipe the program's
/// output comes out of, and the one what is typed goes into.
struct Shared {
    console: PseudoConsole,
    output: PipeReader,
    input: Option<PipeWriter>,
}

/// The end of a terminal Winter keeps.
struct WinMaster(Arc<Mutex<Shared>>);

/// The end of a terminal a program runs on.
struct WinSlave(Arc<Mutex<Shared>>);

/// A program started on a terminal, by its process handle.
#[derive(Debug)]
struct WinChild(OwnedHandle);

// ========================================================================
// PseudoConsole
// ========================================================================

// SAFETY: a pseudo console handle may be used from any thread; Winter's
// own use of it is behind the shared mutex.
unsafe impl Send for PseudoConsole {}

impl Drop for PseudoConsole {
    fn drop(&mut self) {
        if let Ok(conpty) = conpty() {
            // SAFETY: the console is open, and closed only here.
            unsafe { (conpty.close)(self.0) };
        }
    }
}

// ========================================================================
// WinMaster
// ========================================================================

impl MasterPty for WinMaster {
    fn resize(&self, size: PtySize) -> anyhow::Result<()> {
        let shared = self.0.lock().map_err(|_| anyhow!("the terminal is gone"))?;
        // SAFETY: the console is open while `shared` holds it.
        let result = unsafe { (conpty()?.resize)(shared.console.0, coord(size)) };
        match result {
            0 => Ok(()),
            error => bail!("failed to resize the terminal: HRESULT {error:#x}"),
        }
    }

    fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
        let shared = self.0.lock().map_err(|_| anyhow!("the terminal is gone"))?;
        Ok(Box::new(shared.output.try_clone()?))
    }

    fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>> {
        let mut shared = self.0.lock().map_err(|_| anyhow!("the terminal is gone"))?;
        let input = shared
            .input
            .take()
            .ok_or_else(|| anyhow!("the terminal's writer is taken already"))?;
        Ok(Box::new(input))
    }
}

// ========================================================================
// WinSlave
// ========================================================================

impl SlavePty for WinSlave {
    fn spawn_command(
        &self,
        command: CommandBuilder,
    ) -> anyhow::Result<Box<dyn Child + Send + Sync>> {
        let shared = self.0.lock().map_err(|_| anyhow!("the terminal is gone"))?;
        spawn(&command, shared.console.0)
            .map(|child| Box::new(child) as Box<dyn Child + Send + Sync>)
    }
}

// ========================================================================
// WinChild
// ========================================================================

impl WinChild {
    /// Its exit code, or `None` while it runs.
    fn exit_code(&self) -> io::Result<Option<u32>> {
        let mut code = 0u32;
        // SAFETY: the handle is open, and `code` outlives the call.
        if unsafe { GetExitCodeProcess(self.0.as_raw_handle() as HANDLE, &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((code != STILL_ACTIVE as u32).then_some(code))
    }
}

impl Child for WinChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        // A program can exit with STILL_ACTIVE's own value; only a signalled
        // handle says for sure it has ended.
        // SAFETY: the handle is open.
        let ended =
            unsafe { WaitForSingleObject(self.0.as_raw_handle() as HANDLE, 0) } == WAIT_OBJECT_0;
        if !ended {
            return Ok(None);
        }
        Ok(Some(ExitStatus::with_exit_code(
            self.exit_code()?.unwrap_or(STILL_ACTIVE as u32),
        )))
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(self.0.as_raw_handle() as HANDLE, INFINITE) };
        Ok(ExitStatus::with_exit_code(
            self.exit_code()?.unwrap_or(STILL_ACTIVE as u32),
        ))
    }

    fn process_id(&self) -> Option<u32> {
        // SAFETY: the handle is open.
        match unsafe { GetProcessId(self.0.as_raw_handle() as HANDLE) } {
            0 => None,
            pid => Some(pid),
        }
    }
}

impl ChildKiller for WinChild {
    fn kill(&mut self) -> io::Result<()> {
        // SAFETY: the handle is open.
        match unsafe { TerminateProcess(self.0.as_raw_handle() as HANDLE, KILLED_CODE) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        match self.0.try_clone() {
            Ok(handle) => Box::new(WinChild(handle)),
            // Without a handle of its own it cannot end the program.
            Err(_) => Box::new(Unkillable),
        }
    }
}

/// A killer that cannot reach its program.
#[derive(Debug)]
struct Unkillable;

impl ChildKiller for Unkillable {
    fn kill(&mut self) -> io::Result<()> {
        Err(io::Error::other("the program's handle could not be copied"))
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Unkillable)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A terminal of `size`: a pseudo console between two pipes.
pub(crate) fn openpty(size: PtySize) -> anyhow::Result<PtyPair> {
    let (typed_read, typed_write) = io::pipe()?;
    let (printed_read, printed_write) = io::pipe()?;
    let mut console: HPCON = 0;
    // SAFETY: both pipe ends are open for the call, and `console` outlives
    // it; the console takes its own copies of the ends it is handed.
    let result = unsafe {
        (conpty()?.create)(
            coord(size),
            typed_read.as_raw_handle() as HANDLE,
            printed_write.as_raw_handle() as HANDLE,
            INHERIT_CURSOR | RESIZE_QUIRK | WIN32_INPUT_MODE,
            &mut console,
        )
    };
    if result != 0 {
        bail!("failed to create a pseudo console: HRESULT {result:#x}");
    }
    // The console holds these now; this process keeps only the other ends.
    drop(typed_read);
    drop(printed_write);
    let shared = Arc::new(Mutex::new(Shared {
        console: PseudoConsole(console),
        input: Some(typed_write),
        output: printed_read,
    }));
    Ok(PtyPair {
        master: Box::new(WinMaster(Arc::clone(&shared))),
        slave: Box::new(WinSlave(shared)),
    })
}

/// Start `command` on the pseudo console `console`.
fn spawn(command: &CommandBuilder, console: HPCON) -> anyhow::Result<WinChild> {
    let attributes = AttributeList::with_console(console)?;
    // SAFETY: `STARTUPINFOEXW` is plain data, zeroed before it is filled.
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Invalid handles, so the program never inherits this process's own
    // standard handles over the console's.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = invalid_handle();
    startup.StartupInfo.hStdOutput = invalid_handle();
    startup.StartupInfo.hStdError = invalid_handle();
    startup.lpAttributeList = attributes.as_ptr();

    let (program, mut line) = command_line(command)?;
    let program = wide(&program);
    let mut environment = environment_block(command);
    let dir = wide(start_dir(command).as_os_str());
    // SAFETY: `PROCESS_INFORMATION` is plain data the call fills.
    let mut started: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: every buffer handed over is ended by a zero and outlives the
    // call; `line` is mutable, as `CreateProcessW` may write into it.
    let created = unsafe {
        CreateProcessW(
            program.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            environment.as_mut_ptr().cast::<c_void>(),
            dir.as_ptr(),
            &startup.StartupInfo,
            &mut started,
        )
    };
    if created == 0 {
        let error = io::Error::last_os_error();
        bail!(
            "failed to start {}: {error}",
            OsString::from_wide(&line[..line.len() - 1]).to_string_lossy()
        );
    }
    // SAFETY: both handles were just opened for this process, and are owned
    // from here on; the thread's is closed at once, as nothing uses it.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(started.hProcess as _),
            OwnedHandle::from_raw_handle(started.hThread as _),
        )
    };
    drop(thread);
    Ok(WinChild(process))
}

/// The program `command` starts, found on its `PATH`, and the whole command
/// line, quoted as programs built with Microsoft's runtime read it: the
/// user's shell (`ComSpec`, else `cmd.exe`) where it names none.
fn command_line(command: &CommandBuilder) -> anyhow::Result<(OsString, Vec<u16>)> {
    let shell;
    let args: &[OsString] = match command.args.is_empty() {
        true => {
            shell = [command
                .get_env("ComSpec")
                .map_or_else(|| OsString::from(FALLBACK_SHELL), OsStr::to_owned)];
            &shell
        }
        false => &command.args,
    };
    let program = search_path(command, &args[0])
        .with_context(|| format!("cannot run {}", args[0].to_string_lossy()))?;
    let mut line: Vec<u16> = Vec::new();
    for (at, arg) in args.iter().enumerate() {
        if at > 0 {
            line.push(u16::from(b' '));
        }
        quote_arg(arg, &mut line);
    }
    line.push(0);
    Ok((program.into_os_string(), line))
}

/// `arg` added to `line` as Microsoft's runtime reads arguments back:
/// quoted where it is empty or holds a space, a tab, or a quote, with the
/// backslashes before a quote doubled.
fn quote_arg(arg: &OsStr, line: &mut Vec<u16>) {
    let units: Vec<u16> = arg.encode_wide().collect();
    let plain = !units.is_empty()
        && !units
            .iter()
            .any(|unit| [b' ', b'\t', b'"'].map(u16::from).contains(unit));
    if plain {
        line.extend(units);
        return;
    }
    let (quote, backslash) = (u16::from(b'"'), u16::from(b'\\'));
    line.push(quote);
    let mut backslashes = 0;
    for unit in units {
        if unit == backslash {
            backslashes += 1;
            continue;
        }
        // Backslashes count as escapes only before a quote.
        let escapes = match unit == quote {
            true => backslashes * 2 + 1,
            false => backslashes,
        };
        line.extend(std::iter::repeat_n(backslash, escapes));
        line.push(unit);
        backslashes = 0;
    }
    // Backslashes before the closing quote are doubled, so it stays a quote.
    line.extend(std::iter::repeat_n(backslash, backslashes * 2));
    line.push(quote);
}

/// Where `program` is: itself where it names a path, else the first match
/// on `command`'s `PATH`, as named or with each of `PATHEXT`'s extensions.
fn search_path(command: &CommandBuilder, program: &OsStr) -> anyhow::Result<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 || path.is_absolute() {
        return match path.is_file() {
            true => Ok(path.to_path_buf()),
            false => bail!("{} does not exist", path.display()),
        };
    }
    let extensions: Vec<String> = command
        .get_env("PATHEXT")
        .and_then(OsStr::to_str)
        .unwrap_or(FALLBACK_PATHEXT)
        .split(';')
        .filter(|extension| !extension.is_empty())
        .map(str::to_string)
        .collect();
    let folders = command
        .get_env("PATH")
        .into_iter()
        .flat_map(std::env::split_paths);
    for folder in folders {
        let named = folder.join(path);
        if named.is_file() {
            return Ok(named);
        }
        for extension in &extensions {
            let mut with = named.clone().into_os_string();
            with.push(extension);
            let with = PathBuf::from(with);
            if with.is_file() {
                return Ok(with);
            }
        }
    }
    bail!("no program of that name on PATH")
}

/// `command`'s environment as `CreateProcessW` takes it: each `NAME=value`
/// ended by a zero, sorted by name without case, then one more zero.
fn environment_block(command: &CommandBuilder) -> Vec<u16> {
    let mut block = Vec::new();
    for (key, value) in command.environment() {
        block.extend(key.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// Where `command` starts: its folder where that is one, else the home
/// folder, else this process's own.
fn start_dir(command: &CommandBuilder) -> PathBuf {
    command
        .cwd
        .as_ref()
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .or_else(|| command.get_env("USERPROFILE").map(PathBuf::from))
        .filter(|dir| dir.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// ConPTY's functions, loaded once: from a `conpty.dll` beside the running
/// executable where there is one, else from `kernel32.dll`.
fn conpty() -> anyhow::Result<&'static ConPty> {
    static LOADED: OnceLock<Option<ConPty>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            let beside = std::env::current_exe()
                .ok()
                .and_then(|exe| Some(exe.parent()?.join(SIDELOADED_CONPTY)))
                .filter(|path| path.is_file());
            beside
                .and_then(|path| load_conpty(&path, true))
                .or_else(|| load_conpty(Path::new(KERNEL32), false))
        })
        .as_ref()
        .ok_or_else(|| anyhow!("this Windows has no ConPTY: Windows 10 1809 or newer is needed"))
}

/// ConPTY's functions from the library `path`: loaded from that exact file
/// where `load`, else from the copy this process has loaded already.
fn load_conpty(path: &Path, load: bool) -> Option<ConPty> {
    let name = wide(path.as_os_str());
    // SAFETY: `name` is ended by a zero and outlives the call.
    let library = unsafe {
        match load {
            true => LoadLibraryW(name.as_ptr()),
            false => GetModuleHandleW(name.as_ptr()),
        }
    };
    if library.is_null() {
        return None;
    }
    let find = |symbol: &[u8]| {
        // SAFETY: `symbol` is a name ended by a zero byte.
        unsafe { GetProcAddress(library, symbol.as_ptr()) }
    };
    let (create, resize, close) = (
        find(b"CreatePseudoConsole\0")?,
        find(b"ResizePseudoConsole\0")?,
        find(b"ClosePseudoConsole\0")?,
    );
    // SAFETY: each address is the function of that name, which has the
    // signature Microsoft documents for it.
    unsafe {
        Some(ConPty {
            close: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(HPCON),
            >(close),
            create: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32,
            >(create),
            resize: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(HPCON, COORD) -> i32,
            >(resize),
        })
    }
}

/// The attribute list naming the pseudo console a program starts on.
struct AttributeList(Vec<u8>);

impl AttributeList {
    /// A list holding `console`.
    fn with_console(console: HPCON) -> anyhow::Result<Self> {
        let mut size = 0usize;
        // SAFETY: asking the size of a one-attribute list, with no list.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        let list = Self(vec![0u8; size]);
        // SAFETY: the buffer is as big as the system asked for.
        if unsafe { InitializeProcThreadAttributeList(list.as_ptr(), 1, 0, &mut size) } == 0 {
            bail!(
                "failed to start an attribute list: {}",
                io::Error::last_os_error()
            );
        }
        // SAFETY: the pseudo console attribute takes the console handle
        // itself as its value, and the handle's size.
        let updated = unsafe {
            UpdateProcThreadAttribute(
                list.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const c_void,
                size_of::<HPCON>(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if updated == 0 {
            bail!(
                "failed to name the pseudo console: {}",
                io::Error::last_os_error()
            );
        }
        Ok(list)
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr() as *mut c_void
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the list was started, and is dropped only here.
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// `text` as a wide string ended by a zero.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// `size` as ConPTY's `COORD`: its columns across and rows down.
fn coord(size: PtySize) -> COORD {
    COORD {
        X: size.cols as i16,
        Y: size.rows as i16,
    }
}

/// The handle value that stands for no handle.
fn invalid_handle() -> HANDLE {
    -1isize as HANDLE
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(arg: &str) -> String {
        let mut line = Vec::new();
        quote_arg(OsStr::new(arg), &mut line);
        String::from_utf16(&line).expect("utf-16")
    }

    #[test]
    fn test_an_argument_is_quoted_as_microsoft_s_runtime_reads_it() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted("two words"), "\"two words\"");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(
            quoted("C:\\a dir\\"),
            "\"C:\\a dir\\\\\"",
            "a trailing backslash doubled"
        );
    }
}
