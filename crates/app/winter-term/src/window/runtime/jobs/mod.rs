//! Slow work off the event-loop thread: an editor asks for it, a worker thread
//! does it, and the answer is collected on the next poll.

pub(crate) mod command;
pub(crate) mod search;

use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winter_dir::ops;
use winter_model::editor::{
    CommandOutput, FileOps, FileOpsStep, JobReply, JobRequest, SearchResult,
};
use winter_model::guard::{describe_panic, install_panic_hook};
use winter_model::input::{Key, KeyCode};
use winter_model::layout::TabId;
use winter_model::monitor::{MonitorAnswer, MonitorQuery, ProcessDetails};
use winter_model::units::format_size;

use crate::watchdog;
use crate::window::App;
use winter_base::wake::Waker;

use self::command::run_command;
use self::search::{search_tree, walk_size};
use crate::window::EditorHost;
use crate::window::editor::buffers::Owner;
use crate::window::notice::{InternalError, WindowNotice};
use crate::worklog::Stage;

// ========================================================================
// Constants
// ========================================================================

/// The key that stops the running tasks of the editor tab it is pressed in,
/// while it has some. `C-g`, Emacs' and magit's quit: an editor tab has no shell
/// to send it to, and a terminal tab never sees it taken.
pub(in crate::window) const STOP_TASKS_KEY: Key = Key {
    alt: false,
    code: KeyCode::Char('g'),
    ctrl: true,
    shift: false,
    sup: false,
};

/// How long a command runs before the status bar offers to stop it. Most
/// finish inside this, and flashing a hint for each would only flicker.
const PROGRESS_DELAY: Duration = Duration::from_millis(400);

/// Longest command line the status bar shows before it is cut short.
const PROGRESS_LABEL_MAX_CHARS: usize = 60;

/// What a request answers with when no thread could be started to run it.
const NO_WORKER: &str = "could not start a worker thread";

/// What a request whose work panicked answers with.
const FAILED_INSIDE: &str = "it failed inside Winter";

/// Why work no enabled tool answers was not run: the tool that asks for it
/// was disabled since.
const NO_TOOL_ANSWERS: &str = "the tool that answers it is disabled";

// ========================================================================
// Data Structures
// ========================================================================

/// The jobs currently running, and the channel their answers arrive on.
pub(in crate::window) struct Jobs {
    next_id: u64,
    /// What the panics of the jobs drained since said, for the window to
    /// tell: many kinds of answer have no room for why there is none.
    panics: Vec<String>,
    /// Answers given without running anything: requests whose worker could
    /// not start. Each still answers the editor that asked, which would
    /// otherwise wait for ever on a reply.
    refused: Vec<(Owner, JobReply)>,
    /// The jobs whose answers are still wanted. A cancelled job leaves this
    /// map, so its answer is discarded when it eventually arrives.
    running: HashMap<u64, RunningJob>,
    rx: mpsc::Receiver<Finished>,
    tx: mpsc::Sender<Finished>,
    /// Wakes the event loop as each answer is sent, so it is delivered at
    /// once rather than on the next poll.
    waker: Waker,
}

/// A job in flight: who asked, and the flag that asks it to stop.
struct RunningJob {
    cancel: Arc<AtomicBool>,
    /// The command line, for a job that runs a program; `None` for the rest,
    /// which are not worth announcing.
    label: Option<String>,
    /// Who asked: a buffer, whichever tab shows it, buried or not, or a
    /// page.
    owner: Owner,
    /// The latest step of its progress, for work that reports it: written
    /// by its worker as each step comes.
    progress: Arc<Mutex<Progress>>,
    started: Instant,
    /// The paths file work changes, told to every page once it is done.
    touched: Vec<PathBuf>,
}

/// How far a job under way has come, as its worker last said.
#[derive(Default)]
struct Progress {
    /// How much of it is done, for work that can count it.
    fraction: Option<f32>,
    /// What it is on.
    step: Option<String>,
}

/// An answer from a job: which job it was, and what came back. Who it goes
/// to is the running job's owner.
struct Finished {
    id: u64,
    /// Whether it is the job's answer, rather than a step on the way to it.
    last: bool,
    /// What its work panicked with, where it did.
    panic: Option<String>,
    reply: JobReply,
}

// ========================================================================
// Jobs
// ========================================================================

impl Jobs {
    /// An idle runner.
    pub(in crate::window) fn new(waker: Waker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            next_id: 0,
            panics: Vec::new(),
            refused: Vec::new(),
            running: HashMap::new(),
            rx,
            tx,
            waker,
        }
    }

    /// The buffers and pages with a job running for them, whatever the job
    /// is.
    pub(in crate::window) fn busy_owners(&self) -> HashSet<Owner> {
        self.running.values().map(|job| job.owner).collect()
    }

    /// Whether `owner` has a job running for it.
    pub(in crate::window) fn is_busy_for(&self, owner: Owner) -> bool {
        self.running.values().any(|job| job.owner == owner)
    }

    /// Ask every job started for `owner` to stop, keeping their answers: a
    /// stopped command still answers (as stopped), so the editor that asked
    /// hears how it ended. Returns the command lines stopped.
    pub(in crate::window) fn stop_for(&mut self, owner: Owner) -> Vec<String> {
        self.running
            .values()
            .filter(|job| job.owner == owner)
            .filter_map(|job| {
                job.cancel.store(true, Ordering::Relaxed);
                job.label.clone()
            })
            .collect()
    }

    /// The command lines of every program running, for an editor or not.
    pub(in crate::window) fn labels(&self) -> Vec<String> {
        self.running
            .values()
            .filter_map(|job| job.label.clone())
            .collect()
    }

    /// Each buffer or page with a program running for it long enough to be
    /// worth mentioning, with that program's command line: the first such
    /// program of each.
    pub(in crate::window) fn long_jobs(&self) -> Vec<(Owner, String)> {
        let mut long: Vec<(Owner, String)> = Vec::new();
        for job in self.running.values() {
            let Some(label) = &job.label else {
                continue;
            };
            let is_long = job.started.elapsed() >= PROGRESS_DELAY;
            if is_long && !long.iter().any(|(owner, _)| *owner == job.owner) {
                long.push((job.owner, label.clone()));
            }
        }
        long
    }

    /// When the next labelled job still running turns long enough for
    /// [`long_jobs`](Self::long_jobs) to list it, if one has yet to.
    pub(in crate::window) fn next_long_at(&self) -> Option<Instant> {
        let now = Instant::now();
        self.running
            .values()
            .filter(|job| job.label.is_some())
            .map(|job| job.started + PROGRESS_DELAY)
            .filter(|at| *at > now)
            .min()
    }

    /// The latest step of progress a program running long for `owner` has
    /// reported, if it reports any.
    pub(in crate::window) fn progress_for(&self, owner: Owner) -> Option<String> {
        self.long_for(owner)
            .find_map(|job| job.progress.lock().ok()?.step.clone())
    }

    /// How much of the work running long for `owner` is done, for work
    /// that can count it.
    pub(in crate::window) fn fraction_for(&self, owner: Owner) -> Option<f32> {
        self.long_for(owner)
            .find_map(|job| job.progress.lock().ok()?.fraction)
    }

    /// The jobs running for `owner` long enough to mention.
    fn long_for(&self, owner: Owner) -> impl Iterator<Item = &RunningJob> {
        self.running
            .values()
            .filter(move |job| job.owner == owner && job.started.elapsed() >= PROGRESS_DELAY)
    }

    /// Start `request` on behalf of `owner`, however many jobs run already.
    pub(in crate::window) fn spawn(&mut self, owner: Owner, request: JobRequest) {
        let id = self.next_id;
        self.next_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        self.running.insert(
            id,
            RunningJob {
                cancel: Arc::clone(&cancel),
                label: progress_label(&request),
                owner,
                progress: Arc::clone(&progress),
                started: Instant::now(),
                touched: touched_paths(&request),
            },
        );

        let tx = self.tx.clone();
        let waker = self.waker.clone();
        // Kept to answer with if the worker cannot start, since the request
        // itself goes with the closure that fails to run.
        let fallback = refusal(&request, NO_WORKER);
        let failed = refusal(&request, FAILED_INSIDE);
        // A detached worker: nothing joins it, and a cancelled job is left to
        // notice the flag and exit on its own rather than being killed.
        let spawned = thread::Builder::new()
            .name("winter job".into())
            .spawn(move || {
                // Each step shown as it comes, so the status bar follows it.
                let report = |step: &str| {
                    if let Ok(mut latest) = progress.lock() {
                        latest.step = Some(step.to_string());
                    }
                    waker.wake();
                };
                // File work's steps go to the status bar, and to the page
                // that asked, which marks the entry under way.
                let file_step = |step: &FileOpsStep| {
                    if let Ok(mut latest) = progress.lock() {
                        latest.step = Some(file_step_text(step));
                        latest.fraction = Some(step.done as f32 / step.total.max(1) as f32);
                    }
                    let reply = JobReply::FileOpsStep(step.clone());
                    let _ = tx.send(Finished {
                        id,
                        last: false,
                        panic: None,
                        reply,
                    });
                    waker.wake();
                };
                // A panic answers too: a job that never does would read as
                // running for ever.
                let (panic, reply) =
                    guard_work(failed, || run(request, &cancel, &report, &file_step));
                let _ = tx.send(Finished {
                    id,
                    last: true,
                    panic,
                    reply,
                });
                waker.wake();
            });
        if spawned.is_err() {
            // A job with no worker would read as running for ever.
            self.running.remove(&id);
            self.refused.push((owner, fallback));
        }
    }

    /// Ask every job started for `owner` to stop, and discard their answers.
    pub(in crate::window) fn cancel_for(&mut self, owner: Owner) {
        self.running.retain(|_, job| {
            if job.owner != owner {
                return true;
            }
            job.cancel.store(true, Ordering::Relaxed);
            false
        });
    }

    /// Every answer that has arrived since the last call, each with the
    /// paths its file work changed.
    pub(in crate::window) fn drain(&mut self) -> Vec<(Owner, JobReply, Vec<PathBuf>)> {
        let mut done: Vec<_> = std::mem::take(&mut self.refused)
            .into_iter()
            .map(|(owner, reply)| (owner, reply, Vec::new()))
            .collect();
        while let Ok(finished) = self.rx.try_recv() {
            self.panics.extend(finished.panic);
            if !finished.last {
                if let Some(job) = self.running.get(&finished.id) {
                    done.push((job.owner, finished.reply, Vec::new()));
                }
                continue;
            }
            // A job cancelled while it ran is no longer in the map, and its
            // answer is to a question nobody is asking any more.
            let Some(job) = self.running.remove(&finished.id) else {
                continue;
            };
            done.push((job.owner, finished.reply, job.touched));
        }
        done
    }
}

// ========================================================================
// App: editor jobs
// ========================================================================

impl App {
    /// Stop every task running for `owner`, saying what is being stopped.
    /// Each still answers its editor, as stopped, once it has ended.
    pub(in crate::window) fn stop_tasks(&mut self, owner: Owner) {
        let stopped = self.host.jobs.stop_for(owner);
        match stopped.is_empty() {
            true => self.notify(WindowNotice::NothingRunning),
            false => self.notify(WindowNotice::Stopping(stopped)),
        }
    }

    /// Hand each finished job's answer to the editor that asked for it,
    /// every page first told the paths its file work changed. A buffer
    /// buried since it asked hears its answer too.
    pub(in crate::window) fn deliver_finished_jobs(&mut self) -> bool {
        let finished = self.host.jobs.drain();
        let mut any = false;
        for why in std::mem::take(&mut self.host.jobs.panics) {
            self.notify(WindowNotice::InternalError(InternalError {
                log: winter_base::crash_log::path(),
                why,
            }));
            any = true;
        }
        for (owner, reply, touched) in finished {
            if !touched.is_empty() {
                self.tell_paths_changed(&touched);
            }
            let Some(slot) = self.open_tabs.owner_page_mut(owner) else {
                continue;
            };
            let stage = Stage::for_page("job reply", slot.page.type_name());
            let outcome = watchdog::within(stage, || slot.page.on_job(reply));
            self.act_on_owner_outcome(owner, outcome);
            any = true;
        }
        any
    }

    /// Start `request` for whatever tab `tab` shows: its buffer, which
    /// hears the answer whichever tab shows it then, or its page. A tab
    /// gone has nobody to answer, and starts nothing.
    pub(in crate::window) fn spawn_job(&mut self, tab: TabId, request: JobRequest) {
        if let Some(owner) = self.open_tabs.owner_of(&tab) {
            self.host.jobs.spawn(owner, request);
        }
    }

    /// Tell every page and editor that Winter's file work changed `paths`.
    fn tell_paths_changed(&mut self, paths: &[PathBuf]) {
        for page in self.open_tabs.own_pages_mut() {
            page.paths_changed(paths);
        }
        for buffer in self.open_tabs.buffers_mut() {
            buffer.editor.get_mut().paths_changed(paths);
        }
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `work` answers, or `failed` and what it panicked with, which the
/// crash log then has whole.
fn guard_work(failed: JobReply, work: impl FnOnce() -> JobReply) -> (Option<String>, JobReply) {
    install_panic_hook();
    match panic::catch_unwind(AssertUnwindSafe(work)) {
        Ok(reply) => (None, reply),
        Err(payload) => (Some(describe_panic(payload.as_ref())), failed),
    }
}

/// The paths file work `request` changes: what it deletes or trashes,
/// both ends of a move, and where a copy lands. None for other work.
fn touched_paths(request: &JobRequest) -> Vec<PathBuf> {
    let JobRequest::FileOps(work) = request else {
        return Vec::new();
    };
    match work {
        FileOps::Copy(pairs) => pairs.iter().map(|(_, to)| to.clone()).collect(),
        FileOps::Move(pairs) => pairs
            .iter()
            .flat_map(|(from, to)| [from.clone(), to.clone()])
            .collect(),
        FileOps::Delete(paths) | FileOps::Trash(paths) => paths.clone(),
    }
}

/// The answer a request gets when it is not run at all, saying `why` where
/// the reply has room for it. Every kind gets one, so no editor is left waiting
/// on a reply that will never come.
fn refusal(request: &JobRequest, why: &str) -> JobReply {
    match request {
        JobRequest::Command(command) => JobReply::Command(CommandOutput {
            code: None,
            id: command.id,
            stderr: why.to_string(),
            stdout: String::new(),
            tag: command.tag,
        }),
        JobRequest::DirSize(path) => JobReply::DirSize {
            bytes: 0,
            inner: Vec::new(),
            path: path.clone(),
        },
        JobRequest::FileOps(_) => JobReply::FileOps(Err(why.to_string())),
        JobRequest::Monitor(query) => JobReply::Monitor(match query {
            MonitorQuery::Details(pid) => MonitorAnswer::Details(ProcessDetails::unread(*pid, why)),
            MonitorQuery::Ports => MonitorAnswer::Ports(Err(why.to_string())),
            MonitorQuery::Startup => MonitorAnswer::Startup(Err(why.to_string())),
        }),
        JobRequest::Processes => JobReply::Processes(Err(why.to_string())),
        JobRequest::ReadFiles(_) => JobReply::Files(Vec::new()),
        JobRequest::Search(_) => JobReply::Search(SearchResult::default()),
        JobRequest::System => JobReply::System(Err(why.to_string())),
    }
}

/// The command line a program-running request shows while it runs, cut to fit
/// the status bar. `None` for requests that run no program.
fn progress_label(request: &JobRequest) -> Option<String> {
    if let JobRequest::FileOps(work) = request {
        return Some(file_ops_label(work));
    }
    let JobRequest::Command(command) = request else {
        return None;
    };
    let line = std::iter::once(command.program.as_str())
        .chain(command.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    if line.chars().count() <= PROGRESS_LABEL_MAX_CHARS {
        return Some(line);
    }
    let kept: String = line.chars().take(PROGRESS_LABEL_MAX_CHARS).collect();
    Some(format!("{kept}\u{2026}"))
}

/// What the status bar says while `work` runs: `copying 3 items`.
fn file_ops_label(work: &FileOps) -> String {
    let (verb, count) = match work {
        FileOps::Copy(pairs) => ("copying", pairs.len()),
        FileOps::Move(pairs) => ("moving", pairs.len()),
        FileOps::Delete(paths) => ("deleting", paths.len()),
        FileOps::Trash(paths) => ("trashing", paths.len()),
    };
    let items = if count == 1 { "item" } else { "items" };
    format!("{verb} {count} {items}")
}

/// What a step of file work shows under its task: the entry it is on, how
/// many of all it is, and the bytes copied so far, if any.
fn file_step_text(step: &FileOpsStep) -> String {
    let name = step.at.file_name().map_or_else(
        || step.at.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let place = format!("{name}, {} of {}", step.done + 1, step.total);
    match step.bytes {
        0 => place,
        bytes => format!("{place}, {} copied", format_size(bytes)),
    }
}

/// Do the work a request asks for, checking `cancel` often enough that a
/// cancelled job stops within a directory or two rather than at the end.
/// A command that reports its progress gives each step to `report`; file
/// work gives each of its steps to `file_step`.
fn run(
    request: JobRequest,
    cancel: &AtomicBool,
    report: &dyn Fn(&str),
    file_step: &dyn Fn(&FileOpsStep),
) -> JobReply {
    match request {
        JobRequest::Command(request) => JobReply::Command(run_command(request, cancel, report)),
        JobRequest::DirSize(path) => {
            let mut inner = Vec::new();
            let bytes = walk_size(&path, cancel, 0, &mut inner);
            JobReply::DirSize { bytes, inner, path }
        }
        JobRequest::Monitor(_) | JobRequest::Processes | JobRequest::System => {
            crate::built_ins::run_job(&request, cancel)
                .unwrap_or_else(|| refusal(&request, NO_TOOL_ANSWERS))
        }
        JobRequest::ReadFiles(paths) => JobReply::Files(read_files(&paths)),
        JobRequest::Search(request) => JobReply::Search(search_tree(&request, cancel)),
        JobRequest::FileOps(work) => JobReply::FileOps(ops::run_file_ops(work, cancel, file_step)),
    }
}

/// Read what each of `paths` holds, dropping the ones that are not there or
/// do not read as text. A caller asking for a program's state files expects
/// most of them to be missing most of the time, so a missing file is left out
/// rather than reported.
fn read_files(paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
    paths
        .iter()
        .filter_map(|path| {
            std::fs::read_to_string(path)
                .ok()
                .map(|text| (path.clone(), text))
        })
        .collect()
}

// ========================================================================
// EditorHost
// ========================================================================

impl Jobs {
    /// Every buffer or page a job in flight, or an answer not yet given,
    /// is for.
    #[cfg(test)]
    pub(in crate::window) fn owners(&self) -> Vec<Owner> {
        let running = self.running.values().map(|job| job.owner);
        running
            .chain(self.refused.iter().map(|(owner, _)| *owner))
            .collect()
    }
}

impl EditorHost {}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use winter_model::editor::{CommandRequest, SearchRequest};

    use super::command::{
        Capture, STOPPED, STREAM_DRAIN_GRACE, await_captures, run_command, run_until_stopped,
    };
    use super::search::search_with_ripgrep;
    use super::*;

    /// The page of tab `n`, as what asks for a job.
    fn page(n: u64) -> Owner {
        Owner::Page(TabId(n))
    }

    /// What git answers `job` with, run as the window runs it.
    fn git(job: JobRequest) -> winter_model::editor::CommandOutput {
        let JobRequest::Command(request) = job else {
            panic!("not a command: {job:?}");
        };
        run_command(request, &AtomicBool::new(false), &|_| {})
    }

    /// A repository at `dir` with `file` committed holding `bytes`, or
    /// `None` where git cannot be run.
    fn repository(dir: &std::path::Path, file: &[u8], bytes: &[u8]) -> Option<()> {
        use std::os::unix::ffi::OsStrExt;
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).ok()?;
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(dir)
                .output()
                .ok()
                .filter(|out| out.status.success())
        };
        run(&["init", "-q"])?;
        std::fs::write(dir.join(std::ffi::OsStr::from_bytes(file)), bytes).ok()?;
        run(&["add", "-A"])?;
        run(&["commit", "-q", "-m", "one"])?;
        Some(())
    }

    #[cfg(unix)]
    #[test]
    fn test_a_hunk_of_a_file_that_is_not_utf8_stages_as_it_reads() {
        // Read lossily, the Latin-1 `é` came back as U+FFFD, and the patch
        // built from it matched no line of the file.
        use winter_vcs::exec::{self, ApplyTarget, Pathspec};
        let dir = std::env::temp_dir().join(format!("winter-bytes-patch-{}", std::process::id()));
        if repository(&dir, b"a.txt", b"caf\xe9\n").is_none() {
            return;
        }
        std::fs::write(dir.join("a.txt"), b"caf\xe9 au lait\n").expect("edit");
        let diff = git(exec::diff_file(&dir, &Pathspec::new("a.txt"), false));
        assert!(diff.succeeded(), "{diff:?}");
        let applied = git(exec::apply_patch(
            &dir,
            diff.stdout.clone(),
            ApplyTarget::Index,
        ));
        assert!(applied.succeeded(), "the patch applies: {}", applied.stderr);
        let staged = std::process::Command::new("git")
            .args(["show", ":a.txt"])
            .current_dir(&dir)
            .output()
            .expect("git");
        assert_eq!(staged.stdout, b"caf\xe9 au lait\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_a_file_whose_name_is_not_utf8_is_staged_by_the_name_status_gave() {
        // The name came back from status as U+FFFD, which named no file.
        use winter_vcs::{
            exec::{self, Pathspec},
            parse,
        };
        let dir = std::env::temp_dir().join(format!("winter-bytes-name-{}", std::process::id()));
        if repository(&dir, b"a.txt", b"a\n").is_none() {
            return;
        }
        use std::os::unix::ffi::OsStrExt;
        if std::fs::write(dir.join(std::ffi::OsStr::from_bytes(b"n\xe9.txt")), b"x\n").is_err() {
            return;
        }
        let status = parse::parse_status(&git(exec::status(&dir)).stdout);
        let name = status
            .files
            .iter()
            .map(|file| file.path.clone())
            .find(|path| path != "a.txt")
            .expect("listed");
        assert!(
            winter_base::bytes_text::to_path(&name)
                .as_os_str()
                .as_bytes()
                == b"n\xe9.txt"
        );
        let staged = git(exec::stage(&dir, &[Pathspec::new(name)]));
        assert!(staged.succeeded(), "{}", staged.stderr);
        let listed = std::process::Command::new("git")
            .args(["ls-files", "-z"])
            .current_dir(&dir)
            .output()
            .expect("git");
        assert!(
            listed
                .stdout
                .split(|byte| *byte == 0)
                .any(|name| name == b"n\xe9.txt")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_a_tracked_file_in_an_ignored_folder_stages_without_any_ignored_one() {
        // git staged the file but failed over its ignored folder, so the
        // window reported an error for a change that had gone in. Forcing it
        // took in the ignored files of a folder that had replaced a file.
        use winter_vcs::{
            exec::{self, Pathspec},
            parse,
        };
        let dir = std::env::temp_dir().join(format!("winter-ignored-dir-{}", std::process::id()));
        if repository(&dir, b"top.txt", b"one\n").is_none() {
            return;
        }
        let folder = dir.join("hidden");
        std::fs::create_dir(&folder).expect("folder");
        std::fs::write(folder.join("kept.txt"), b"one\n").expect("write");
        assert!(git(exec::stage(&dir, &[])).succeeded());
        std::fs::write(dir.join(".gitignore"), b"hidden\nsecret.txt\n").expect("ignore");
        std::fs::write(folder.join("kept.txt"), b"two\n").expect("edit");
        std::fs::write(folder.join("secret.txt"), b"x\n").expect("write");
        std::fs::remove_file(dir.join("top.txt")).expect("remove");
        std::fs::create_dir(dir.join("top.txt")).expect("folder");
        std::fs::write(dir.join("top.txt/secret.txt"), b"x\n").expect("write");

        let status = parse::parse_status(&git(exec::status(&dir)).stdout);
        let listed: Vec<Pathspec> = status
            .files
            .iter()
            .filter(|file| file.section == parse::Section::Unstaged)
            .map(|file| Pathspec::new(file.path.clone()))
            .collect();
        let staged = git(exec::stage_tracked(&dir, &listed));
        assert!(staged.succeeded(), "{}", staged.stderr);

        let show = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("git");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert_eq!(show(&["show", ":hidden/kept.txt"]), "two\n");
        assert_eq!(
            show(&["ls-files"]),
            "hidden/kept.txt\n",
            "the replaced file goes, and nothing ignored comes in"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Poll until `count` answers arrive or `timeout` passes. A test expecting
    /// nothing passes a short timeout, since it can only ever wait it out.
    fn wait_for_replies(
        jobs: &mut Jobs,
        count: usize,
        timeout: Duration,
    ) -> Vec<(Owner, JobReply)> {
        let deadline = Instant::now() + timeout;
        let mut collected = Vec::new();
        while collected.len() < count && Instant::now() < deadline {
            collected.extend(jobs.drain().into_iter().map(|(tab, reply, _)| (tab, reply)));
            std::thread::sleep(POLL_STEP);
        }
        collected
    }

    fn command(program: &str, args: &[&str]) -> JobRequest {
        JobRequest::Command(CommandRequest {
            id: 0,
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: PathBuf::from("."),
            env: Vec::new(),
            program: program.to_string(),
            stdin: None,
            tag: "test",
        })
    }

    #[test]
    fn test_progress_label_joins_the_program_and_its_arguments() {
        let label = progress_label(&command("git", &["push", "origin", "main"]));
        assert_eq!(label.as_deref(), Some("git push origin main"));
    }

    #[test]
    fn test_progress_label_cuts_a_long_command_line() {
        let long = "x".repeat(PROGRESS_LABEL_MAX_CHARS * 2);
        let label = progress_label(&command("git", &[&long])).expect("a command has a label");
        assert_eq!(label.chars().count(), PROGRESS_LABEL_MAX_CHARS + 1);
        assert!(
            label.ends_with('\u{2026}'),
            "one ellipsis character, not three dots"
        );
    }

    #[test]
    fn test_progress_label_ignores_jobs_that_run_no_program() {
        assert_eq!(
            progress_label(&JobRequest::DirSize(PathBuf::from("."))),
            None
        );
    }

    #[test]
    fn test_a_long_job_is_mentioned_only_for_its_own_tab() {
        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), command("sleep", &["5"]));
        assert!(
            jobs.long_jobs().is_empty(),
            "a command that just started is not announced"
        );
        let started = jobs.running.values().map(|job| job.started).max();
        assert_eq!(
            jobs.next_long_at(),
            started.map(|at| at + PROGRESS_DELAY),
            "the loop wakes when it turns long"
        );

        for job in jobs.running.values_mut() {
            job.started = Instant::now() - PROGRESS_DELAY;
        }
        let tabs: Vec<Owner> = jobs.long_jobs().into_iter().map(|(tab, _)| tab).collect();
        assert_eq!(tabs, [page(1)], "its own tab alone");
        assert_eq!(
            jobs.next_long_at(),
            None,
            "announced, so nothing left to wake for"
        );
        jobs.cancel_for(page(1));
        assert!(
            jobs.long_jobs().is_empty(),
            "a cancelled job is no longer reported"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_a_command_s_progress_is_reported_as_it_comes_and_left_out_of_its_answer() {
        // A stand-in for git writing over each step with a carriage return
        // on standard error, then failing: its `$0` is the flag asking for
        // progress.
        let script = "{ printf 'Counting objects: 100%% (2/2), done.\\nWriting objects:  50%% (1/2)\\r'; \
                      sleep 0.3; \
                      printf 'Writing objects: 100%% (2/2), done.\\nerror: failed to push some refs\\n'; } >&2; \
                      exit 1";
        let JobRequest::Command(request) =
            command("sh", &["-c", script, winter_vcs::exec::PROGRESS])
        else {
            unreachable!("a command");
        };
        let steps = Mutex::new(Vec::new());
        let out = run_command(request, &AtomicBool::new(false), &|step| {
            steps.lock().expect("steps").push(step.to_string())
        });
        let steps = steps.into_inner().expect("steps");
        assert!(
            steps.contains(&"Writing objects: 50% (1/2)".to_string()),
            "the step as it came: {steps:?}"
        );
        assert_eq!(
            out.failure(),
            "error: failed to push some refs",
            "the failure, not a step"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_git_s_own_progress_is_left_out_of_a_push_s_answer() {
        // Read wrong, git's lines stayed in the answer, and a failed push
        // reported "Enumerating objects" as its failure.
        let dir = std::env::temp_dir().join(format!("winter-push-progress-{}", std::process::id()));
        let bare = dir.with_extension("git");
        if repository(&dir, b"a.txt", b"a\n").is_none() {
            return;
        }
        let _ = std::fs::remove_dir_all(&bare);
        let made = Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(&bare)
            .status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let remote = bare.to_string_lossy().into_owned();
        let out = git(winter_vcs::exec::push_to(&dir, &[], &remote, "HEAD:main"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bare);
        assert!(out.succeeded(), "pushed: {}", out.stderr);
        assert!(
            !out.stderr.contains("objects"),
            "no step left: {:?}",
            out.stderr
        );
        assert!(
            out.stderr.contains("HEAD -> main"),
            "what was pushed stays: {:?}",
            out.stderr
        );
    }

    #[test]
    fn test_a_long_job_s_progress_is_shown_only_for_its_own_tab() {
        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), command("sleep", &["5"]));
        let job = jobs.running.values_mut().next().expect("running");
        job.progress.lock().expect("progress").step =
            Some("Writing objects: 50% (1/2)".to_string());
        assert_eq!(
            jobs.progress_for(page(1)),
            None,
            "not yet long enough to announce"
        );
        jobs.running
            .values_mut()
            .for_each(|job| job.started = Instant::now() - PROGRESS_DELAY);
        assert_eq!(
            jobs.progress_for(page(1)).as_deref(),
            Some("Writing objects: 50% (1/2)")
        );
        assert_eq!(jobs.progress_for(page(2)), None, "another tab's job");
        jobs.cancel_for(page(1));
    }

    /// A program's command, as the runner takes it.
    fn command_request(program: &str, args: &[&str]) -> CommandRequest {
        match command(program, args) {
            JobRequest::Command(request) => request,
            other => panic!("expected a command, got {other:?}"),
        }
    }

    /// Whether a process `pid` is still alive.
    #[cfg(unix)]
    fn is_alive(pid: &str) -> bool {
        Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn test_a_command_runs_until_it_ends_and_answers_with_what_it_wrote() {
        let echo = CommandRequest {
            stdin: Some("in".to_string()),
            ..command_request("sh", &["-c", "cat; echo err >&2"])
        };
        let out = run_until_stopped(&echo, &AtomicBool::new(false), &|_| {})
            .expect("runs")
            .expect("ends on its own");
        assert_eq!(out.stdout, b"in");
        assert_eq!(out.stderr, b"err\n");
    }

    #[test]
    fn test_a_command_s_answer_carries_the_id_it_was_asked_under() {
        // The id is how an editor finds what it asked a request for; an
        // answer with any other would be read as some other request's.
        let asked = CommandRequest {
            id: 42,
            ..command_request("true", &[])
        };
        assert_eq!(
            run_command(asked.clone(), &AtomicBool::new(false), &|_| {}).id,
            42
        );
        let JobReply::Command(refused) = refusal(&JobRequest::Command(asked), "busy") else {
            panic!("a command's refusal");
        };
        assert_eq!(refused.id, 42, "a refusal too");
    }

    #[cfg(unix)]
    #[test]
    fn test_stopping_a_command_ends_it_and_everything_it_started() {
        // A command that starts a long sleep of its own, as a push starts
        // ssh, and writes down the sleep's pid.
        let dir = std::env::temp_dir().join(format!("winter-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let pid_file = dir.join("pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pid_file.display());
        let request = command_request("sh", &["-c", &script]);
        let cancel = Arc::new(AtomicBool::new(false));
        let stopper = {
            let cancel = Arc::clone(&cancel);
            let pid_file = pid_file.clone();
            thread::spawn(move || {
                while !pid_file.exists() {
                    thread::sleep(POLL_STEP);
                }
                cancel.store(true, Ordering::Relaxed);
            })
        };
        let started = Instant::now();
        let out = run_until_stopped(&request, &cancel, &|_| {}).expect("runs");
        stopper.join().expect("stopper");
        assert!(out.is_none(), "stopped, not finished");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "stopped promptly"
        );
        let pid = std::fs::read_to_string(&pid_file).expect("pid written");
        assert!(!is_alive(pid.trim()), "the sleep it started went with it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_stopped_command_answers_its_editor_as_stopped() {
        let mut jobs = Jobs::new(Waker::default());
        let tab = page(1);
        jobs.spawn(tab, command("sleep", &["30"]));
        assert!(jobs.is_busy_for(tab));
        assert_eq!(jobs.stop_for(tab), vec!["sleep 30".to_string()]);
        let answers = wait_for_replies(&mut jobs, 1, ARRIVES);
        match answers.as_slice() {
            [(answered, JobReply::Command(output))] => {
                assert_eq!(*answered, tab);
                assert_eq!(output.stderr, STOPPED);
            }
            other => panic!("expected one stopped answer, got {other:?}"),
        }
        assert!(!jobs.is_busy_for(tab));
    }

    /// How long to sleep between polls, so waiting does not spin a core.
    const POLL_STEP: Duration = Duration::from_millis(5);

    /// Long enough for a walk of a handful of files on a loaded machine.
    const ARRIVES: Duration = Duration::from_secs(5);

    /// Long enough to show nothing is coming, short enough not to pad the run.
    const NOTHING_COMING: Duration = Duration::from_millis(300);

    /// A search under `root` for `words`.
    fn words(root: &std::path::Path, words: &[&str]) -> SearchRequest {
        SearchRequest {
            root: root.to_path_buf(),
            words: words.iter().map(ToString::to_string).collect(),
            todos: false,
        }
    }

    /// A temporary tree that removes itself on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("winter-jobs-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn test_a_directory_walk_totals_what_is_under_it() {
        let tree = TempTree::new("walk");
        std::fs::write(tree.0.join("a.bin"), vec![0u8; 100]).expect("a");
        std::fs::create_dir_all(tree.0.join("sub")).expect("sub");
        std::fs::write(tree.0.join("sub").join("b.bin"), vec![0u8; 50]).expect("b");

        let mut jobs = Jobs::new(Waker::default());
        let tab = page(7);
        jobs.spawn(tab, JobRequest::DirSize(tree.0.clone()));
        assert!(!jobs.running.is_empty());

        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        assert_eq!(replies.len(), 1, "the walk reported back");
        let (got_pane, reply) = &replies[0];
        assert_eq!(*got_pane, tab, "answers go to whoever asked");
        let JobReply::DirSize { bytes, .. } = reply else {
            panic!("expected a directory total");
        };
        assert_eq!(*bytes, 150, "nested files count toward the total");
        assert!(jobs.running.is_empty(), "and the job is no longer running");
    }

    #[test]
    fn test_a_directory_walk_reports_the_totals_two_levels_under_it() {
        // Entering a child or a grandchild shows its sizes from the walk
        // already made; deeper ones would fill the reply for no step taken.
        let tree = TempTree::new("walk-inner");
        let child = tree.0.join("child");
        let grandchild = child.join("grandchild");
        let deeper = grandchild.join("deeper");
        std::fs::create_dir_all(&deeper).expect("dirs");
        std::fs::write(child.join("a.bin"), vec![0u8; 10]).expect("a");
        std::fs::write(deeper.join("b.bin"), vec![0u8; 5]).expect("b");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::DirSize(tree.0.clone()));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::DirSize { inner, .. } = &replies[0].1 else {
            panic!("expected a directory total");
        };
        let total = |path: &PathBuf| {
            inner
                .iter()
                .find(|total| total.path == *path)
                .map(|total| total.bytes)
        };
        assert_eq!(total(&child), Some(15));
        assert_eq!(total(&grandchild), Some(5));
        assert_eq!(total(&deeper), None, "three levels down is not reported");
    }

    #[test]
    fn test_a_cancelled_job_is_not_reported_back() {
        // The worker may already be finishing when cancel arrives, so the
        // answer has to be discarded on arrival, not merely asked to stop.
        let tree = TempTree::new("cancel");
        let mut jobs = Jobs::new(Waker::default());
        let tab = page(1);
        jobs.spawn(tab, JobRequest::DirSize(tree.0.clone()));
        jobs.cancel_for(tab);

        assert!(
            jobs.running.is_empty(),
            "a cancelled job is no longer waited on"
        );
        let replies = wait_for_replies(&mut jobs, 1, NOTHING_COMING);
        assert!(replies.is_empty(), "its answer is dropped");
    }

    #[test]
    fn test_cancelling_one_pane_leaves_another_pane_running() {
        let tree = TempTree::new("cancel-one");
        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::DirSize(tree.0.clone()));
        jobs.spawn(page(2), JobRequest::DirSize(tree.0.clone()));

        jobs.cancel_for(page(1));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0, page(2));
    }

    /// Regression: past sixteen jobs a request was refused, which a Git
    /// buffer showed as git having failed.
    #[test]
    fn test_no_request_is_refused_however_many_run() {
        const MANY: usize = 40;
        let mut jobs = Jobs::new(Waker::default());
        for _ in 0..MANY {
            jobs.spawn(page(1), JobRequest::ReadFiles(Vec::new()));
        }
        assert_eq!(jobs.running.len(), MANY);
        assert!(jobs.refused.is_empty());
    }

    /// Regression: a search whose work panicked never answered, so it read
    /// as running for ever.
    #[test]
    fn test_work_that_panics_answers_as_failed_and_says_why() {
        let failed = JobReply::Processes(Err(FAILED_INSIDE.to_string()));
        let (panic, reply) = guard_work(failed, || panic!("the work broke"));
        assert!(panic.is_some_and(|why| why.contains("the work broke")));
        assert!(matches!(reply, JobReply::Processes(Err(why)) if why == FAILED_INSIDE));

        let mut app = App::new();
        let id = app.host.jobs.next_id;
        app.host.jobs.running.insert(
            id,
            RunningJob {
                cancel: Arc::new(AtomicBool::new(false)),
                label: None,
                owner: page(9),
                progress: Arc::default(),
                started: Instant::now(),
                touched: Vec::new(),
            },
        );
        let _ = app.host.jobs.tx.send(Finished {
            id,
            last: true,
            panic: Some("the work broke".to_string()),
            reply: JobReply::Files(Vec::new()),
        });
        app.deliver_finished_jobs();
        assert!(app.host.jobs.running.is_empty(), "it runs no longer");
        let told = app
            .parts
            .notifier
            .log()
            .iter()
            .any(|entry| entry.text().contains("the work broke"));
        assert!(told, "and the user hears of it");
    }

    #[test]
    fn test_file_work_tells_its_page_each_entry_before_its_answer() {
        let dir = std::env::temp_dir().join(format!("winter-file-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("into")).expect("dir");
        let (one, two) = (dir.join("one.txt"), dir.join("two.txt"));
        std::fs::write(&one, "1234").expect("file");
        std::fs::write(&two, "56").expect("file");
        let pairs = vec![
            (one.clone(), dir.join("into/one.txt")),
            (two.clone(), dir.join("into/two.txt")),
        ];
        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::FileOps(FileOps::Copy(pairs)));
        // A slow disk may add a step for the bytes, so wait for the answer.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut replies = Vec::new();
        while !matches!(replies.last(), Some((_, JobReply::FileOps(_))))
            && Instant::now() < deadline
        {
            replies.extend(wait_for_replies(&mut jobs, 1, Duration::from_secs(1)));
        }
        let mut steps: Vec<(PathBuf, usize, usize)> = replies
            .iter()
            .filter_map(|(owner, reply)| match reply {
                JobReply::FileOpsStep(step) if *owner == page(1) => {
                    Some((step.at.clone(), step.done, step.total))
                }
                _ => None,
            })
            .collect();
        steps.dedup();
        assert_eq!(steps, [(one, 0, 2), (two, 1, 2)], "each entry as it starts");
        assert!(
            matches!(replies.last(), Some((_, JobReply::FileOps(Ok(_))))),
            "the answer last: {replies:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_file_work_step_names_its_entry_its_place_and_the_bytes() {
        let step = FileOpsStep {
            at: PathBuf::from("/w/photos"),
            bytes: 0,
            done: 1,
            total: 5,
        };
        assert_eq!(file_step_text(&step), "photos, 2 of 5");
        let copying = FileOpsStep {
            bytes: 2048,
            ..step
        };
        assert_eq!(
            file_step_text(&copying),
            format!("photos, 2 of 5, {} copied", format_size(2048))
        );
    }

    #[test]
    fn test_file_work_names_the_paths_it_changes() {
        let path = |name: &str| PathBuf::from("/w").join(name);
        let moved = JobRequest::FileOps(FileOps::Move(vec![(path("a"), path("b/a"))]));
        assert_eq!(touched_paths(&moved), [path("a"), path("b/a")], "both ends");
        let copied = JobRequest::FileOps(FileOps::Copy(vec![(path("a"), path("b/a"))]));
        assert_eq!(touched_paths(&copied), [path("b/a")], "where it lands");
        let trashed = JobRequest::FileOps(FileOps::Trash(vec![path("old")]));
        assert_eq!(touched_paths(&trashed), [path("old")]);
        assert!(touched_paths(&command("git", &["status"])).is_empty());
    }

    #[test]
    fn test_a_request_not_run_answers_under_the_tag_it_asked_with() {
        // Regression: a dropped git read left the editor waiting on a reply
        // that never came, its view stuck as "watching".
        let JobReply::Command(output) = refusal(&command("git", &["status"]), NO_WORKER) else {
            panic!("expected a command's answer");
        };
        assert_eq!(output.stderr, NO_WORKER);
        assert_eq!(output.tag, "test");
        assert!(!output.succeeded());
    }

    #[cfg(unix)]
    #[test]
    fn test_a_command_answers_once_it_ends_though_what_it_left_holds_its_output() {
        // Regression: an ssh kept running for reuse holds the pipes open, and
        // waiting for their end kept the job running for ever.
        let request = command_request("sh", &["-c", "sleep 4 & echo done"]);
        let started = Instant::now();
        let out = run_until_stopped(&request, &AtomicBool::new(false), &|_| {})
            .expect("runs")
            .expect("ends on its own");
        assert_eq!(out.stdout, b"done\n");
        assert!(out.status.success());
        assert!(
            started.elapsed() < STREAM_DRAIN_GRACE + Duration::from_secs(2),
            "answered within the grace, not when the sleep ends"
        );
    }

    #[test]
    fn test_waiting_on_a_held_stream_still_stops_on_the_stop_key() {
        let (reader, _held_open) = std::io::pipe().expect("pipe");
        let capture = Capture::spawn(Some(Box::new(reader)));
        let cancel = Arc::new(AtomicBool::new(false));
        let stopper = {
            let cancel = Arc::clone(&cancel);
            thread::spawn(move || {
                thread::sleep(NOTHING_COMING);
                cancel.store(true, Ordering::Relaxed);
            })
        };
        let started = Instant::now();
        let wanted = await_captures(&[&capture], ARRIVES * 4, &cancel);
        stopper.join().expect("stopper");
        assert!(!wanted, "a stopped job's answer is not wanted");
        assert!(
            started.elapsed() < ARRIVES,
            "stopped without waiting out the grace"
        );
    }
    #[test]
    fn test_a_search_reports_the_lines_that_hold_a_word() {
        let tree = TempTree::new("search");
        std::fs::write(tree.0.join("a.txt"), "first line\nholds NEEDLE here\n").expect("write");
        std::fs::write(tree.0.join("b.txt"), "nothing\n").expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::Search(words(&tree.0, &["NEEDLE"])));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer, got {:?}", replies[0].1);
        };
        assert_eq!(found.hits.len(), 1, "one line matched: {:?}", found.hits);
        assert_eq!(found.hits[0].line, 2, "line numbers count from one");
        assert_eq!(found.hits[0].text, "holds NEEDLE here");
    }

    #[test]
    fn test_a_search_stays_out_of_build_output_and_repository_internals() {
        // A hit inside `.git` or `target` answers a question nobody asked, and
        // walking them is what makes a search feel broken on a real checkout.
        let tree = TempTree::new("search-skip");
        for skipped in [".git", ".jj", "target"] {
            let dir = tree.0.join(skipped);
            std::fs::create_dir_all(&dir).expect("temp subdir");
            std::fs::write(dir.join("c.txt"), "needle\n").expect("write");
        }
        std::fs::write(tree.0.join("d.txt"), "needle\n").expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::Search(words(&tree.0, &["needle"])));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        let paths: Vec<String> = found
            .hits
            .iter()
            .map(|hit| hit.path.to_string_lossy().to_string())
            .collect();
        assert_eq!(paths.len(), 1, "only the tracked file matched: {paths:?}");
        assert!(paths[0].ends_with("d.txt"), "{paths:?}");
    }

    #[test]
    fn test_a_search_leaves_out_what_gitignore_names_when_ripgrep_runs_it() {
        let tree = TempTree::new("search-ignore");
        std::fs::write(tree.0.join(".gitignore"), "generated.txt\n").expect("write");
        std::fs::write(tree.0.join("generated.txt"), "needle\n").expect("write");
        std::fs::write(tree.0.join("kept.txt"), "needle\n").expect("write");
        let request = words(&tree.0, &["needle"]);
        let Some(found) = search_with_ripgrep(&request, &AtomicBool::new(false)) else {
            // No ripgrep here: the walk that runs instead knows no ignore files.
            return;
        };
        let names: Vec<String> = found
            .hits
            .iter()
            .filter_map(|hit| {
                hit.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
            })
            .collect();
        assert_eq!(names, ["kept.txt"]);
    }

    /// Regression: a file past the size a search reads was left out unsaid.
    #[test]
    fn test_a_large_file_holding_a_word_is_counted_not_listed() {
        const LARGE: usize = 2 << 20;
        let tree = TempTree::new("search-large");
        let filler = "nothing here\n".repeat(LARGE / 13 + 1);
        let holding = format!("needle\n{filler}needle\n");
        std::fs::write(tree.0.join("large.txt"), holding).expect("write");
        std::fs::write(tree.0.join("other.txt"), &filler).expect("write");
        std::fs::write(tree.0.join("small.txt"), "needle\n").expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::Search(words(&tree.0, &["needle"])));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        assert_eq!(found.too_large, 1, "one file, however many lines in it");
        assert_eq!(found.hits.len(), 1);
        assert!(found.hits[0].path.ends_with("small.txt"));
    }

    #[test]
    fn test_a_search_keeps_every_match_however_many() {
        // More than the 500 a search once stopped at.
        const MANY: usize = 2_000;
        let tree = TempTree::new("search-many");
        let lines = "needle\n".repeat(MANY);
        std::fs::write(tree.0.join("many.txt"), lines).expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::Search(words(&tree.0, &["needle"])));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        assert_eq!(found.hits.len(), MANY);
    }

    #[test]
    fn test_a_words_search_finds_whole_words_in_their_own_case() {
        let tree = TempTree::new("search-words");
        std::fs::write(
            tree.0.join("a.rs"),
            "// TODO: one\nlet todos = 1;\n// TODOS\n// todo lower\n/* FIXME(me) */\n",
        )
        .expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(
            page(1),
            JobRequest::Search(words(&tree.0, &["TODO", "FIXME"])),
        );
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        let lines: Vec<usize> = found.hits.iter().map(|hit| hit.line).collect();
        assert_eq!(lines, [1, 5], "{:?}", found.hits);
    }

    #[test]
    fn test_a_todos_search_keeps_only_the_todos_block_comments_too() {
        let tree = TempTree::new("search-todos");
        std::fs::write(
            tree.0.join("a.rs"),
            "// TODO: one\nlet s = \"// TODO\";\n/*\n   FIXME two\n   the TODO list\n*/\n// x; TODO: three\n",
        )
        .expect("write");

        let mut jobs = Jobs::new(Waker::default());
        let mut request = words(&tree.0, &["TODO", "FIXME"]);
        request.todos = true;
        jobs.spawn(page(1), JobRequest::Search(request));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        let lines: Vec<usize> = found.hits.iter().map(|hit| hit.line).collect();
        assert_eq!(lines, [1, 4, 7], "{:?}", found.hits);
    }

    #[test]
    fn test_no_words_find_nothing_rather_than_everything() {
        let tree = TempTree::new("search-empty");
        std::fs::write(tree.0.join("a.txt"), "anything\n").expect("write");

        let mut jobs = Jobs::new(Waker::default());
        jobs.spawn(page(1), JobRequest::Search(words(&tree.0, &[])));
        let replies = wait_for_replies(&mut jobs, 1, ARRIVES);
        let JobReply::Search(found) = &replies[0].1 else {
            panic!("expected a search answer");
        };
        assert!(found.hits.is_empty());
    }
}
