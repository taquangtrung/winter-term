//! A running debug adapter: its process, or the socket it listens on, a
//! thread writing to it, and a thread reading what it says.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use winter_base::framed;

use crate::protocol;

// ========================================================================
// Constants
// ========================================================================

/// The most messages queued for an adapter that is not reading them.
const MAX_QUEUED_MESSAGES: usize = 1024;

/// How many of the last lines an adapter wrote to its error stream are
/// kept, to say why it ended.
const STDERR_LINES: usize = 20;

/// The longest line of an adapter's error stream kept.
const STDERR_LINE_BYTES: u64 = 4096;

/// How long an adapter that listens on a port is given to do so.
const CONNECT_WAIT: Duration = Duration::from_secs(10);

/// How often a port not yet listened on is tried.
const CONNECT_POLL: Duration = Duration::from_millis(50);

/// How long an adapter told to disconnect is given to end by itself.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// How long the window quitting waits for it.
const QUIT_GRACE: Duration = Duration::from_millis(500);

/// How often an adapter told to disconnect is looked at.
const CLOSE_POLL: Duration = Duration::from_millis(20);

/// The program that carries an adapter's port here from another machine,
/// and how long it takes to say that nothing listens there.
const TUNNEL: &str = "ssh";
const DROP_WAIT: Duration = Duration::from_secs(1);

/// What stands for the port in the arguments of an adapter that listens.
pub const PORT_BLANK: &str = "{port}";

/// What stands for the port it listens at on another machine.
const PORT_THERE_BLANK: &str = "{port-there}";

// ========================================================================
// Data Structures
// ========================================================================

/// Which program being debugged a message is about.
pub type SessionId = u64;

/// How to start an adapter, or reach one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AdapterCommand {
    /// The program and its arguments; [`PORT_BLANK`] in one makes the
    /// adapter one that listens, on the port put in its place.
    pub argv: Vec<String>,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Variables set for it over Winter's own.
    pub env: Vec<(String, String)>,
}

/// Where an adapter is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Started by this.
    Start(AdapterCommand),
    /// Listening already, at this address: a program an adapter started
    /// for us to debug as well.
    Listening(SocketAddr),
}

/// What an adapter said.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// It asks something of its client.
    Asked {
        /// What.
        command: String,
        /// With what.
        arguments: Value,
        /// What the answer names it by.
        seq: u64,
    },
    /// The answer to a request.
    Answered {
        /// Which request.
        request: u64,
        /// What it returned, or why it failed.
        result: Result<Value, String>,
    },
    /// It has ended, and why.
    Closed(String),
    /// Something happened.
    Happened {
        /// What, by the protocol's name.
        event: String,
        /// The rest of it.
        body: Value,
    },
}

/// A message from an adapter, and what it is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    /// What it said.
    pub said: Said,
    /// The program it was said of.
    pub session: SessionId,
}

/// Where a session sends its messages. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Port {
    next: Arc<AtomicU64>,
    to: SyncSender<Value>,
}

/// An adapter running for one session, ended with it.
#[derive(Debug)]
pub struct Adapter {
    /// Where it listens, where it does.
    address: Option<SocketAddr>,
    child: Option<Child>,
    port: Option<Port>,
    /// Whether it is being seen out on a thread of its own.
    closed: bool,
}

/// The last lines an adapter wrote to its error stream.
type Tail = Arc<Mutex<VecDeque<String>>>;

// ========================================================================
// Port Implementations
// ========================================================================

impl Port {
    /// A port writing to `to`.
    fn new(to: SyncSender<Value>) -> Self {
        Self {
            next: Arc::new(AtomicU64::new(1)),
            to,
        }
    }

    /// A port to no adapter, and what is sent through it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fake() -> (Self, Receiver<Value>) {
        let (to, sent) = mpsc::sync_channel(MAX_QUEUED_MESSAGES);
        (Self::new(to), sent)
    }

    /// Ask the adapter to do `command`: what its answer comes back under,
    /// or `None` when it takes no more.
    pub fn request(&self, command: &str, arguments: Value) -> Option<u64> {
        let seq = self.next.fetch_add(1, Ordering::Relaxed);
        let message = json!({
            "seq": seq, "type": "request", "command": command, "arguments": arguments,
        });
        self.to.try_send(message).is_ok().then_some(seq)
    }

    /// Answer what the adapter asked as `seq`.
    pub fn answer(&self, seq: u64, command: &str, result: Result<Value, String>) {
        let own = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({
            "seq": own, "type": "response", "request_seq": seq,
            "command": command, "success": result.is_ok(),
        });
        match result {
            Ok(body) => message["body"] = body,
            Err(why) => message["message"] = why.into(),
        }
        let _ = self.to.try_send(message);
    }
}

// ========================================================================
// Adapter Implementations
// ========================================================================

impl Adapter {
    /// Reach the adapter `reach` says for `session`, what it says sent to
    /// `events`. One that listens is waited for off this thread.
    pub fn start(
        reach: &Reach,
        session: SessionId,
        events: Sender<Incoming>,
    ) -> Result<Self, String> {
        let (to, outgoing) = mpsc::sync_channel(MAX_QUEUED_MESSAGES);
        let port = Port::new(to);
        let tail = Tail::default();
        let tell = move |said| {
            let _ = events.send(Incoming { said, session });
        };
        let mut child = None;
        let listens;
        match reach {
            Reach::Listening(address) => {
                listens = Some(*address);
                converse_over(*address, false, outgoing, tail, tell);
            }
            Reach::Start(command) => {
                let (mut running, address) = spawn(command)?;
                listens = address;
                if let Some(stderr) = running.stderr.take() {
                    keep_tail(stderr, Arc::clone(&tail));
                }
                // Its input stays open for as long as it is wanted.
                let stdin = running.stdin.take_if(|_| address.is_none());
                match (address, (stdin, running.stdout.take())) {
                    (Some(address), (_, stdout)) => {
                        // What it prints is no message, and left unread
                        // would fill its pipe and stop it.
                        if let Some(stdout) = stdout {
                            keep_tail(stdout, Arc::clone(&tail));
                        }
                        let tunnelled = command.argv.first().is_some_and(|it| it == TUNNEL);
                        converse_over(address, tunnelled, outgoing, tail, tell);
                    }
                    (None, (Some(stdin), Some(stdout))) => {
                        start_writer(stdin, outgoing);
                        named("winter dap reader", move || {
                            tell(Said::Closed(listen(stdout, &tail, &tell)));
                        });
                    }
                    (None, _) => {
                        let _ = running.kill();
                        return Err("no pipes to talk through".to_string());
                    }
                }
                child = Some(running);
            }
        }
        Ok(Self {
            address: listens,
            child,
            port: Some(port),
            closed: false,
        })
    }

    /// Where it listens, for the other programs it is to debug; `None`
    /// for one spoken to over its own input and output.
    pub fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    /// Where its session sends its messages.
    pub fn port(&self) -> Option<Port> {
        self.port.clone()
    }

    /// Let it end: it has been told to disconnect, and is ended if it has
    /// not in a moment, off this thread.
    pub fn close(&mut self) {
        self.port = None;
        self.closed = true;
        if let Some(child) = self.child.take() {
            named("winter dap reaper", move || see_out(child, CLOSE_GRACE));
        }
    }
}

impl Drop for Adapter {
    /// The window quits with it running: it is told so and given a moment,
    /// so that neither it nor the program it runs outlives the window.
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        if let Some(port) = self.port.take() {
            port.request("disconnect", json!({"terminateDebuggee": true}));
        }
        if let Some(child) = self.child.take() {
            see_out(child, QUIT_GRACE);
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Start `command`, and say where it listens where it does.
fn spawn(command: &AdapterCommand) -> Result<(Child, Option<SocketAddr>), String> {
    let mut argv = command.argv.clone();
    let mut address = None;
    if argv.iter().any(|arg| arg.contains(PORT_BLANK)) {
        // Ports free now: asked of the system, then let go of for the
        // adapter to take. The other machine may be this one, so the one
        // there is not the same.
        let free = || TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
        let found = free().and_then(|here| {
            let there = free()?;
            Ok((here.local_addr()?, there.local_addr()?))
        });
        let (free, there) = found.map_err(|error| format!("no free port: {error}"))?;
        for arg in &mut argv {
            *arg = arg
                .replace(PORT_BLANK, &free.port().to_string())
                .replace(PORT_THERE_BLANK, &there.port().to_string());
        }
        address = Some(free);
    }
    let (program, args) = argv.split_first().ok_or("an empty adapter command")?;
    let mut starting = Command::new(program);
    starting
        .args(args)
        .current_dir(&command.cwd)
        // The toolchain Winter itself was run under is not the project's.
        .env_remove("RUSTUP_TOOLCHAIN")
        .envs(command.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A group of its own, so what it starts can be ended with it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut starting, 0);
    let child = starting
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    Ok((child, address))
}

/// Whether `stream` is closed by the other end within a moment.
fn is_dropped(stream: &TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(DROP_WAIT));
    let dropped = matches!(stream.peek(&mut [0]), Ok(0));
    let _ = stream.set_read_timeout(None);
    dropped
}

/// Talk with the adapter listening at `address` once it does, on threads
/// of its own.
fn converse_over(
    address: SocketAddr,
    tunnelled: bool,
    outgoing: Receiver<Value>,
    tail: Tail,
    tell: impl Fn(Said) + Send + 'static,
) {
    named("winter dap reader", move || {
        let deadline = Instant::now() + CONNECT_WAIT;
        let stream = loop {
            match TcpStream::connect_timeout(&address, CONNECT_WAIT) {
                // Through a tunnel, taken here before anything listens at
                // the other end, and dropped at once.
                Ok(stream) if tunnelled && is_dropped(&stream) && Instant::now() < deadline => {
                    thread::sleep(CONNECT_POLL);
                }
                Ok(stream) => break Ok(stream),
                Err(error) if Instant::now() >= deadline => break Err(error),
                Err(_) => thread::sleep(CONNECT_POLL),
            }
        };
        let both = stream.and_then(|stream| Ok((stream.try_clone()?, stream)));
        let why = match both {
            Ok((write, read)) => {
                start_writer(write, outgoing);
                listen(read, &tail, &tell)
            }
            Err(error) => worded("it never listened", &tail, Some(&error.to_string())),
        };
        tell(Said::Closed(why));
    });
}

/// Write what is queued to `out` until the queue closes, which closes it.
fn start_writer(out: impl Write + Send + 'static, outgoing: Receiver<Value>) {
    named("winter dap writer", move || {
        let mut out = BufWriter::new(out);
        while let Ok(message) = outgoing.recv() {
            if framed::write_message(&mut out, &message).is_err() {
                return;
            }
        }
    });
}

/// Pass on what `input` says until it ends; returns why it did.
fn listen(input: impl Read, tail: &Tail, tell: &impl Fn(Said)) -> String {
    let mut input = BufReader::new(input);
    loop {
        match framed::read_message(&mut input) {
            Ok(Some(message)) => {
                if let Some(said) = read(&message) {
                    tell(said);
                }
            }
            Ok(None) => return worded("the debugger ended", tail, None),
            Err(error) => {
                return worded("the debugger broke off", tail, Some(&error.to_string()));
            }
        }
    }
}

/// `what` happened, with the last line the adapter complained of, else
/// `why`.
fn worded(what: &str, tail: &Tail, why: Option<&str>) -> String {
    let last = tail.lock().ok().and_then(|tail| tail.back().cloned());
    match last.as_deref().or(why) {
        Some(more) => format!("{what}: {more}"),
        None => what.to_string(),
    }
}

/// What `message` says; `None` for one that is none of the protocol's.
fn read(message: &Value) -> Option<Said> {
    let text = |name: &str| Some(message.get(name)?.as_str()?.to_string());
    let part = |name: &str| message.get(name).cloned().unwrap_or(Value::Null);
    match message.get("type")?.as_str()? {
        "event" => Some(Said::Happened {
            event: text("event")?,
            body: part("body"),
        }),
        "request" => Some(Said::Asked {
            command: text("command")?,
            arguments: part("arguments"),
            seq: message.get("seq")?.as_u64()?,
        }),
        "response" => {
            let worked = message.get("success").and_then(Value::as_bool) == Some(true);
            Some(Said::Answered {
                request: message.get("request_seq")?.as_u64()?,
                result: match worked {
                    true => Ok(part("body")),
                    false => Err(protocol::failure(message)),
                },
            })
        }
        _ => None,
    }
}

/// Keep the last lines written to `stream`.
fn keep_tail(stream: impl Read + Send + 'static, tail: Tail) {
    named("winter dap stderr", move || {
        let mut stream = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = stream
                .by_ref()
                .take(STDERR_LINE_BYTES)
                .read_until(b'\n', &mut line);
            if !matches!(read, Ok(count) if count > 0) {
                return;
            }
            let said = String::from_utf8_lossy(&line).trim().to_string();
            if said.is_empty() {
                continue;
            }
            if let Ok(mut lines) = tail.lock() {
                if lines.len() == STDERR_LINES {
                    lines.pop_front();
                }
                lines.push_back(said);
            }
        }
    });
}

/// Wait for `child` to end for as long as `grace`, then end it and
/// whatever it left running in its group.
fn see_out(mut child: Child, grace: Duration) {
    drop(child.stdin.take());
    let deadline = Instant::now() + grace;
    let mut ended = false;
    while !ended && Instant::now() < deadline {
        ended = matches!(child.try_wait(), Ok(Some(_)));
        if !ended {
            thread::sleep(CLOSE_POLL);
        }
    }
    if ended {
        return;
    }
    #[cfg(unix)]
    if let Ok(group) = child.id().try_into() {
        winter_base::process::signal_group(group, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `work` on a thread named `name`.
fn named(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(name.into()).spawn(work);
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// An adapter running the shell `script`, and what it says.
    fn started(script: &str) -> (Adapter, Receiver<Incoming>) {
        let (to, said) = mpsc::channel();
        let command = AdapterCommand {
            argv: ["sh", "-c", script].map(str::to_string).to_vec(),
            cwd: std::env::temp_dir(),
            env: Vec::new(),
        };
        let adapter = Adapter::start(&Reach::Start(command), 1, to).expect("starts");
        (adapter, said)
    }

    /// The next thing said, within a moment.
    fn next(said: &Receiver<Incoming>) -> Said {
        said.recv_timeout(Duration::from_secs(10))
            .expect("said")
            .said
    }

    #[test]
    fn test_an_adapter_that_ends_says_why_in_its_own_last_words() {
        let (_adapter, said) = started("echo 'no python here' >&2; sleep 0.2");
        assert_eq!(
            next(&said),
            Said::Closed("the debugger ended: no python here".to_string())
        );
    }

    #[test]
    fn test_garbage_on_the_wire_ends_the_talk_and_not_the_window() {
        let (_adapter, said) = started("printf 'Content-Length: 5\\r\\n\\r\\nhello'; sleep 5");
        assert!(matches!(next(&said), Said::Closed(why) if why.contains("broke off")));
    }

    #[test]
    fn test_an_adapter_that_will_not_end_is_ended_with_what_it_started() {
        let (adapter, said) = started(
            "trap '' TERM; sleep 100 & p=$!; printf 'Content-Length: %d\\r\\n\\r\\n{\"type\":\"event\",\"event\":\"%s\"}' $((27 + ${#p})) $p; wait; sleep 100",
        );
        let Said::Happened { event, .. } = next(&said) else {
            panic!("the event");
        };
        let started: i32 = event.parse().expect("a process id");
        assert!(winter_base::process::exists(started));
        drop(adapter);
        // Killed, it is its new parent's to reap, which may take a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        while winter_base::process::exists(started) && Instant::now() < deadline {
            thread::sleep(CLOSE_POLL);
        }
        assert!(!winter_base::process::exists(started));
    }
}
