//! One loaded extension: its instance, and every way Winter calls into it.
//!
//! Each call takes the instance for its length, on Winter's thread only if
//! it is free, so slow work running off that thread never holds typing up:
//! what finds it taken waits, or is passed over. What the extension asks of
//! Winter is kept while it runs and done once the call is over, so it may
//! ask Winter to call it again.

use std::collections::HashMap;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use wasmtime::component::{ResourceAny, ResourceTable};
use wasmtime::{Store, StoreLimits};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use winter_ext_api::{
    CompletionRequest, Completions, Diagnostic, Document, Event, FetchError, Fetched, Host,
    InlineAnswer, InlineKind, InlineOffer, InlineProvider, InlineRequest, Line, PickerEvent,
    PickerEvents, PickerId, Ran, Repaint, RunError, Styled, Tone, View, ViewHeader,
};

use super::bindings::Extension;
use super::bindings::winter::extension::{host, types};
use super::convert;
use super::ticks;

// ========================================================================
// Constants
// ========================================================================

/// How long a call made on Winter's thread may take: a key, a command, a
/// view drawn.
const INTERACTIVE_BUDGET: Duration = Duration::from_secs(1);

/// How long slow work, run off Winter's thread, may take.
const WORK_BUDGET: Duration = Duration::from_secs(60);

/// What is said of a command run while the extension is busy.
const BUSY: &str = "is busy with earlier work; try again in a moment";

/// What is said of a server an extension may not run.
const NOT_GRANTED: &str = "may not run";

/// What is said of a file an extension may not watch.
const NOT_READABLE: &str = "may not watch";

/// The only scheme a request goes out on.
const HTTPS: &str = "https://";

/// What is said, once, of an extension that failed.
const STOPPED: &str = "failed and was stopped";

/// What a view says once its extension has stopped.
const VIEW_STOPPED: &str = "This extension has stopped.";

// ========================================================================
// Data Structures
// ========================================================================

/// One loaded extension, shared by everything it registered.
pub(super) struct Plugin {
    /// What waits for the instance to be free, on Winter's thread.
    deferred: Mutex<Vec<Deferred>>,
    /// How many times its instance was swapped for one granted more (see
    /// [`Plugin::swap`]), so a view opened in an earlier one opens again.
    generation: AtomicU64,
    /// What it may have Winter do, swapped with its instance.
    grants: Mutex<Grants>,
    /// The extension's id.
    pub(super) id: &'static str,
    instance: Mutex<Instance>,
    /// The pickers it has open, by the number it gave each, as Winter knows
    /// them.
    pickers: Mutex<HashMap<u64, PickerId>>,
    /// Whether it has failed, and so is called no more.
    stopped: AtomicBool,
}

/// What an extension may have Winter do for it: run the program each of
/// its servers names and those it is granted, ask the hosts it is granted,
/// and watch the files it may read.
#[derive(Clone)]
pub(super) struct Grants {
    /// The hosts it may make requests of, by name.
    pub(super) net: Vec<String>,
    /// Each server's program, by the server's name.
    pub(super) programs: HashMap<String, String>,
    /// The directories it may read, its own and those it may write
    /// included.
    pub(super) readable: Vec<PathBuf>,
    /// The file names of the programs granted.
    pub(super) run: Vec<String>,
    /// The directories it may write to, where no program it names is run:
    /// it could have put one there.
    pub(super) writable: Vec<PathBuf>,
}

/// The component, running, and its store.
pub(super) struct Instance {
    bindings: Extension,
    store: Store<State>,
}

/// What a call into an extension keeps while it runs.
pub(super) struct State {
    /// What it asked of Winter, to be done once the call is over.
    actions: Vec<Action>,
    /// The file in front as the call began.
    document: Option<Document>,
    /// The header the view being drawn said it has, while it is drawn.
    header: Option<types::ViewHeader>,
    pub(super) limits: StoreLimits,
    /// How it has Winter paint again, from any thread, once it has had one.
    repaint: Option<Repaint>,
    table: ResourceTable,
    wasi: WasiCtx,
}

/// Something an extension asked of Winter.
enum Action {
    AnswerInline(AnswerInline),
    AskSecret(AskSecret),
    CopyText(String),
    Fetch(Fetch),
    InstallServer(String),
    Notify(String),
    OfferInline(OfferInline),
    OpenDatePicker(OpenDatePicker),
    OpenTextEditor(OpenTextEditor),
    OpenFile(OpenFile),
    OpenPicker(OpenPicker),
    OpenTerminal(RunProgram),
    OpenUrl(String),
    OpenView(String),
    PublishDiagnostics(PublishDiagnostics),
    PushRows(PushRows),
    Run(Run),
    RunCommand(String),
    ServerNotify(ServerNotify),
    ServerRequest(ServerRequest),
    SetStatus(SetStatus),
    SetTimer(SetTimer),
    Spawn(u32),
    StartServer(StartServer),
    WatchFile(String),
}

/// A secret to ask the user for.
struct AskSecret {
    key: String,
    label: String,
}

/// A web request, its outcome to come under `tag`.
struct Fetch {
    request: types::Request,
    tag: u64,
}

/// A program to run, what it prints to come under `tag`.
struct Run {
    program: RunProgram,
    tag: u64,
}

/// A program, and what it is run with.
struct RunProgram {
    args: Vec<String>,
    program: String,
}

/// A timer to ring once, `seconds` from now.
struct SetTimer {
    name: String,
    seconds: u64,
}

/// What an inline source offers now.
struct OfferInline {
    name: String,
    offer: InlineOffer,
}

/// The answer to the inline request `ticket`.
struct AnswerInline {
    answer: InlineAnswer,
    ticket: u64,
}

/// A server to start: by its name, its program where named.
struct StartServer {
    name: String,
    program: Option<String>,
}

/// A request for a server, its answer to come under `tag`.
struct ServerRequest {
    method: String,
    name: String,
    params: String,
    tag: u64,
}

/// A notification for a server.
struct ServerNotify {
    method: String,
    name: String,
    params: String,
}

struct OpenFile {
    line: Option<u32>,
    path: String,
}

/// A date picker to open, known to the guest by `number`: its title, and
/// the day it opens on.
struct OpenDatePicker {
    initial: Option<String>,
    number: u64,
    title: String,
}

/// A Floating Editor to open, known to the guest by `number`: its title,
/// the text it opens with, and the fields under it.
struct OpenTextEditor {
    fields: Vec<types::Field>,
    initial: String,
    number: u64,
    title: String,
}

/// A picker to open, known to the guest by `number`.
struct OpenPicker {
    number: u64,
    spec: types::PickerSpec,
}

/// Rows for the picker the guest numbers `number`.
struct PushRows {
    done: bool,
    number: u64,
    rows: Vec<types::PickerRow>,
}

struct PublishDiagnostics {
    diagnostics: Vec<types::Diagnostic>,
    path: String,
}

struct SetStatus {
    name: String,
    status: Option<types::Status>,
}

/// A call that found the instance taken, made once it is free.
enum Deferred {
    CloseView(ResourceAny),
    Event(types::Event),
    FinishWork(u32),
    PickerEvent(PickerEventCall),
}

/// What happened in the picker the guest numbers `picker`.
struct PickerEventCall {
    event: types::PickerEvent,
    picker: u64,
}

/// Why a call into an extension was not made.
enum Unavailable {
    /// Its slow work holds it.
    Busy,
    /// It failed.
    Stopped,
}

/// An inline source a component answers for.
pub(super) struct WasmInline {
    name: String,
    plugin: Arc<Plugin>,
}

/// A view an extension draws, as a tab of Winter's.
pub(super) struct WasmView {
    /// What it last drew, shown again while the extension is busy.
    drawn: Vec<Line>,
    /// The header it said it has as it was last drawn.
    header: Option<ViewHeader>,
    name: String,
    /// The view the extension made, once opened, and the generation of the
    /// instance it was made in.
    opened: Option<(ResourceAny, u64)>,
    plugin: Arc<Plugin>,
}

// ========================================================================
// Instance
// ========================================================================

impl Instance {
    pub(super) fn new(store: Store<State>, bindings: Extension) -> Self {
        Self { bindings, store }
    }
}

// ========================================================================
// Plugin
// ========================================================================

impl Plugin {
    pub(super) fn new(id: &'static str, instance: Instance, grants: Grants) -> Arc<Self> {
        Arc::new(Self {
            deferred: Mutex::new(Vec::new()),
            generation: AtomicU64::new(0),
            grants: Mutex::new(grants),
            id,
            instance: Mutex::new(instance),
            pickers: Mutex::default(),
            stopped: AtomicBool::new(false),
        })
    }

    pub(super) fn run_command(self: &Arc<Self>, host: &mut dyn Host, name: &str) {
        let ran = self.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_run_command(&mut instance.store, name)
        });
        if let Err(Unavailable::Busy) = ran {
            host.notify(&format!("{} {BUSY}", self.id));
        }
    }

    pub(super) fn handle_event(self: &Arc<Self>, host: &mut dyn Host, event: &Event) {
        let Some(event) = convert::to_wit_event(event) else {
            return;
        };
        let handled = self.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_handle_event(&mut instance.store, &event)
        });
        if let Err(Unavailable::Busy) = handled {
            self.defer(Deferred::Event(event));
        }
    }

    pub(super) fn complete(
        self: &Arc<Self>,
        name: &str,
        request: &CompletionRequest,
    ) -> Option<Completions> {
        let request = convert::to_wit_request(request);
        let offered = self.call(None, |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_complete(&mut instance.store, name, &request)
        });
        offered.ok().flatten().map(convert::to_completions)
    }

    /// Run the work numbered `work` off Winter's thread, waiting for the
    /// instance as long as it takes.
    fn run_work(self: &Arc<Self>, work: u32) {
        let Ok(mut instance) = self.lock(true) else {
            return;
        };
        instance.store.set_epoch_deadline(ticks(WORK_BUDGET));
        let ran = {
            let Instance { bindings, store } = &mut *instance;
            bindings.winter_extension_guest().call_run_work(store, work)
        };
        if let Err(error) = ran {
            self.stop(&mut instance, &error);
        }
    }

    /// Hand the work numbered `work`'s result back, on Winter's thread.
    fn finish_work(self: &Arc<Self>, host: &mut dyn Host, work: u32) {
        let finished = self.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_finish_work(&mut instance.store, work)
        });
        if let Err(Unavailable::Busy) = finished {
            self.defer(Deferred::FinishWork(work));
        }
    }

    /// A fresh id for the picker the guest numbers `number`, noted, and
    /// what tells the guest what happens in it.
    fn picker_events(self: &Arc<Self>, number: u64) -> (PickerId, PickerEvents) {
        let (plugin, id) = (Arc::clone(self), PickerId::fresh());
        self.pickers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(number, id);
        let events: PickerEvents =
            Box::new(move |host, _, event| plugin.picker_event(host, number, event));
        (id, events)
    }

    /// Tell the guest what happened in the picker it numbers `picker`, on
    /// Winter's thread; a picker done with is forgotten.
    fn picker_event(self: &Arc<Self>, host: &mut dyn Host, picker: u64, event: PickerEvent) {
        if matches!(event, PickerEvent::Chosen(_) | PickerEvent::Closed) {
            self.pickers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&picker);
        }
        let Some(event) = convert::to_wit_picker_event(event) else {
            return;
        };
        let told = self.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_tell_picker(&mut instance.store, picker, &event)
        });
        if let Err(Unavailable::Busy) = told {
            self.defer(Deferred::PickerEvent(PickerEventCall { event, picker }));
        }
    }

    /// Call into the instance with `call`, on Winter's thread, then do what
    /// the extension asked: with `host` there to do it with, or kept until
    /// a call that has one.
    fn call<R>(
        self: &Arc<Self>,
        mut host: Option<&mut dyn Host>,
        call: impl FnOnce(&mut Instance) -> wasmtime::Result<R>,
    ) -> Result<R, Unavailable> {
        let mut instance = match self.lock(false) {
            Ok(instance) => instance,
            Err(unavailable) => {
                if let (Unavailable::Stopped, Some(host)) = (&unavailable, host) {
                    self.replay(host, instance_actions(self));
                }
                return Err(unavailable);
            }
        };
        if let Some(host) = host.as_deref_mut() {
            let state = instance.store.data_mut();
            state.document = host.document();
            state.repaint.get_or_insert_with(|| host.repaint());
        }
        instance.store.set_epoch_deadline(ticks(INTERACTIVE_BUDGET));
        let result = self
            .flush_deferred(&mut instance, host.is_some())
            .and_then(|()| call(&mut instance));
        if let Err(error) = &result {
            self.stop(&mut instance, error);
        }
        // Asked for with no host to do it, it waits in the store for a
        // call that has one.
        let actions = match host.is_some() {
            true => mem::take(&mut instance.store.data_mut().actions),
            false => Vec::new(),
        };
        drop(instance);
        if let Some(host) = host {
            self.replay(host, actions);
        }
        result.map_err(|_| Unavailable::Stopped)
    }

    /// Make the calls that found the instance taken; those needing Winter's
    /// help only if `hosted`.
    fn flush_deferred(&self, instance: &mut Instance, hosted: bool) -> wasmtime::Result<()> {
        let pending = mem::take(&mut *self.deferred.lock().unwrap_or_else(|e| e.into_inner()));
        let guest = instance.bindings.winter_extension_guest();
        let store = &mut instance.store;
        let mut kept = Vec::new();
        for deferred in pending {
            match deferred {
                Deferred::CloseView(view) => view.resource_drop(&mut *store)?,
                Deferred::Event(event) if hosted => guest.call_handle_event(&mut *store, &event)?,
                Deferred::FinishWork(work) if hosted => {
                    guest.call_finish_work(&mut *store, work)?
                }
                Deferred::PickerEvent(told) if hosted => {
                    guest.call_tell_picker(&mut *store, told.picker, &told.event)?
                }
                waiting @ (Deferred::Event(_)
                | Deferred::FinishWork(_)
                | Deferred::PickerEvent(_)) => kept.push(waiting),
            }
        }
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(kept);
        Ok(())
    }

    /// Do what the extension asked of Winter, through `host`.
    fn replay(self: &Arc<Self>, host: &mut dyn Host, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::AnswerInline(answered) => {
                    host.answer_inline(answered.ticket, answered.answer)
                }
                Action::CopyText(text) => host.copy_text(&text),
                Action::OfferInline(offered) => host.offer_inline(&offered.name, offered.offer),
                Action::InstallServer(name) => host.install_server(&name),
                Action::ServerNotify(told) => {
                    host.server_notify(&told.name, &told.method, &told.params)
                }
                Action::ServerRequest(asked) => {
                    host.server_request(&asked.name, asked.tag, &asked.method, &asked.params)
                }
                Action::StartServer(start) => {
                    let program = start.program.map(PathBuf::from);
                    match self.granted().may_run(&start.name, program.as_deref()) {
                        Ok(()) => host.start_server(&start.name, program),
                        Err(program) => host.notify(&format!(
                            "the {} extension {NOT_GRANTED} {program}: grant it with \
                             `winter extension grant {} run {program}`",
                            self.id, self.id
                        )),
                    }
                }
                Action::Notify(message) => host.notify(&message),
                Action::OpenFile(open) => {
                    host.open_file(Path::new(&open.path), open.line.map(|line| line as usize))
                }
                Action::OpenUrl(url) => host.open_url(&url),
                Action::OpenView(name) => host.open_view(&name),
                Action::OpenPicker(open) => {
                    let events = self.picker_events(open.number);
                    host.open_picker(events.0, convert::to_picker_spec(open.spec), events.1);
                }
                Action::OpenDatePicker(open) => {
                    let (id, events) = self.picker_events(open.number);
                    host.open_date_picker(id, &open.title, open.initial.as_deref(), events);
                }
                Action::OpenTextEditor(open) => {
                    let (id, events) = self.picker_events(open.number);
                    let fields: Vec<_> = open.fields.into_iter().map(convert::to_field).collect();
                    host.open_text_editor(id, &open.title, &open.initial, &fields, events);
                }
                Action::PushRows(push) => {
                    let pickers = self.pickers.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(id) = pickers.get(&push.number).copied() else {
                        continue;
                    };
                    drop(pickers);
                    let rows = push.rows.into_iter().map(convert::to_picker_row).collect();
                    host.push_rows(id, rows, push.done);
                }
                Action::PublishDiagnostics(publish) => host.publish_diagnostics(
                    Path::new(&publish.path),
                    publish
                        .diagnostics
                        .into_iter()
                        .map(convert::to_diagnostic)
                        .collect::<Vec<Diagnostic>>(),
                ),
                Action::RunCommand(id) => host.run_command(&id),
                Action::SetStatus(set) => {
                    host.set_status(&set.name, set.status.map(convert::to_status))
                }
                Action::SetTimer(set) => {
                    host.set_timer(&set.name, Duration::from_secs(set.seconds))
                }
                Action::AskSecret(ask) => host.ask_secret(&ask.key, &ask.label),
                Action::Fetch(fetch) => match self.granted().may_fetch(&fetch.request.url) {
                    true => host.fetch(fetch.tag, convert::to_request(fetch.request)),
                    false => {
                        let refused = Fetched::new(fetch.tag, Err(FetchError::NotAllowed));
                        self.handle_event(host, &Event::Fetched(refused));
                    }
                },
                Action::Run(run) => match self.granted().may_run_program(&run.program.program) {
                    true => host.run(run.tag, &run.program.program, &run.program.args),
                    false => {
                        let refused = Ran::new(run.tag, Err(RunError::NotAllowed));
                        self.handle_event(host, &Event::Ran(refused));
                    }
                },
                Action::OpenTerminal(open) => match self.granted().may_run_program(&open.program) {
                    true => host.open_terminal(&open.program, &open.args),
                    false => host.notify(&format!(
                        "the {} extension {NOT_GRANTED} {}: grant it with \
                         `winter extension grant {} run {}`",
                        self.id, open.program, self.id, open.program
                    )),
                },
                Action::WatchFile(path) => match self.granted().may_read(Path::new(&path)) {
                    true => host.watch_file(Path::new(&path)),
                    false => host.notify(&format!(
                        "the {} extension {NOT_READABLE} {path}: grant it with \
                         `winter extension grant {} read <directory>`",
                        self.id, self.id
                    )),
                },
                Action::Spawn(work) => {
                    let plugin = Arc::clone(self);
                    host.spawn_work(Box::new(move || {
                        plugin.run_work(work);
                        Box::new(move |host: &mut dyn Host| plugin.finish_work(host, work))
                    }));
                }
            }
        }
    }

    /// Take the instance: waiting for it if `wait`, else only if free.
    fn lock(&self, wait: bool) -> Result<MutexGuard<'_, Instance>, Unavailable> {
        if self.stopped.load(Ordering::Relaxed) {
            return Err(Unavailable::Stopped);
        }
        match wait {
            true => self.instance.lock().map_err(|_| Unavailable::Stopped),
            false => match self.instance.try_lock() {
                Ok(instance) => Ok(instance),
                Err(TryLockError::WouldBlock) => Err(Unavailable::Busy),
                Err(TryLockError::Poisoned(_)) => Err(Unavailable::Stopped),
            },
        }
    }

    /// Stop the extension for `error`, keeping a notice of it to show.
    fn stop(&self, instance: &mut Instance, error: &wasmtime::Error) {
        if self.stopped.swap(true, Ordering::Relaxed) {
            return;
        }
        let notice = format!("the {} extension {STOPPED}: {error:#}", self.id);
        instance
            .store
            .data_mut()
            .actions
            .push(Action::Notify(notice));
    }

    /// What it may have Winter do, as now granted: a copy, so no lock is
    /// held while what it allows is done.
    fn granted(&self) -> Grants {
        self.grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Run `instance` from now on, granted `grants`, in place of the one
    /// running: the same component loaded again in a wider sandbox. What
    /// waited for the old one, and the pickers it had open, are dropped,
    /// since they name what only it knew; its views open again in the new
    /// one when next drawn.
    pub(super) fn swap(&self, instance: Instance, grants: Grants) {
        *self.instance.lock().unwrap_or_else(|e| e.into_inner()) = instance;
        *self.grants.lock().unwrap_or_else(|e| e.into_inner()) = grants;
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.pickers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// The generation of the instance running.
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    fn defer(&self, deferred: Deferred) {
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(deferred);
    }
}

// ========================================================================
// Grants
// ========================================================================

impl Grants {
    /// Whether the server `name` may be run: `program` where named, else
    /// its own, each by its file name, and a program named never one in a
    /// directory the extension may write to. One that may not is handed
    /// back by its name.
    fn may_run(&self, name: &str, program: Option<&Path>) -> Result<(), String> {
        if let Some(program) = program.filter(|program| self.is_writable(program)) {
            return Err(program.display().to_string());
        }
        let own = self.programs.get(name).map(String::as_str);
        // Granted by the name it has without Windows' `.exe`.
        let file_name = program
            .and_then(Path::file_name)
            .and_then(|file_name| file_name.to_str())
            .map(|file_name| {
                let suffix = std::env::consts::EXE_SUFFIX;
                file_name
                    .strip_suffix(suffix)
                    .filter(|_| !suffix.is_empty())
                    .unwrap_or(file_name)
            })
            .or(own)
            .unwrap_or(name);
        match own.is_some() && self.run.iter().any(|granted| granted == file_name) {
            true => Ok(()),
            false => Err(file_name.to_string()),
        }
    }
}

impl Grants {
    /// Whether a request of `url` may go out: an `https` address, of a host
    /// granted by its name exactly. One naming a user before its host is
    /// refused, its host being hard to tell at a glance.
    fn may_fetch(&self, url: &str) -> bool {
        let Some(rest) = url.strip_prefix(HTTPS) else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains('@') {
            return false;
        }
        let host = authority
            .rsplit_once(':')
            .map_or(authority, |(host, _port)| host);
        self.net
            .iter()
            .any(|granted| granted.eq_ignore_ascii_case(host))
    }

    /// Whether the program `program` may be run: named by its file name
    /// alone, so it is found on the `PATH` and never in a directory the
    /// extension may write to, and granted by that name.
    fn may_run_program(&self, program: &str) -> bool {
        !program.is_empty()
            && !program.contains(std::path::is_separator)
            && self.run.iter().any(|granted| granted == program)
    }

    /// Whether `path` lies in a directory the extension may read, with no
    /// `..` to climb out of it.
    fn may_read(&self, path: &Path) -> bool {
        let climbs = path
            .components()
            .any(|part| part == std::path::Component::ParentDir);
        !climbs && self.readable.iter().any(|dir| path.starts_with(dir))
    }

    /// Whether `program`, its links followed, lies in a directory the
    /// extension may write to. One not there to follow is not run anyway.
    fn is_writable(&self, program: &Path) -> bool {
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let program = real(program);
        self.writable
            .iter()
            .any(|dir| program.starts_with(real(dir)))
    }
}

// ========================================================================
// State
// ========================================================================

impl State {
    pub(super) fn new(wasi: WasiCtx) -> Self {
        Self {
            actions: Vec::new(),
            document: None,
            header: None,
            limits: StoreLimits::default(),
            repaint: None,
            table: ResourceTable::new(),
            wasi,
        }
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl types::Host for State {}

impl host::Host for State {
    fn set_view_header(&mut self, header: Option<types::ViewHeader>) {
        self.header = header;
    }

    fn notify(&mut self, message: String) {
        self.actions.push(Action::Notify(message));
    }

    fn open_file(&mut self, path: String, line: Option<u32>) {
        self.actions.push(Action::OpenFile(OpenFile { line, path }));
    }

    fn open_view(&mut self, name: String) {
        self.actions.push(Action::OpenView(name));
    }

    fn front_document(&mut self) -> Option<types::Document> {
        self.document.as_ref().map(convert::to_wit_document)
    }

    fn publish_diagnostics(&mut self, path: String, diagnostics: Vec<types::Diagnostic>) {
        self.actions
            .push(Action::PublishDiagnostics(PublishDiagnostics {
                diagnostics,
                path,
            }));
    }

    fn run_command(&mut self, id: String) {
        self.actions.push(Action::RunCommand(id));
    }

    fn open_url(&mut self, url: String) {
        self.actions.push(Action::OpenUrl(url));
    }

    fn copy_text(&mut self, text: String) {
        self.actions.push(Action::CopyText(text));
    }

    fn start_server(&mut self, name: String, program: Option<String>) {
        self.actions
            .push(Action::StartServer(StartServer { name, program }));
    }

    fn install_server(&mut self, name: String) {
        self.actions.push(Action::InstallServer(name));
    }

    fn server_request(&mut self, name: String, tag: u64, method: String, params: String) {
        self.actions.push(Action::ServerRequest(ServerRequest {
            method,
            name,
            params,
            tag,
        }));
    }

    fn offer_inline(&mut self, name: String, offer: types::InlineOffer) {
        self.actions.push(Action::OfferInline(OfferInline {
            name,
            offer: convert::to_inline_offer(offer),
        }));
    }

    fn answer_inline(&mut self, ticket: u64, answer: types::InlineAnswer) {
        self.actions.push(Action::AnswerInline(AnswerInline {
            answer: convert::to_inline_answer(answer),
            ticket,
        }));
    }

    fn server_notify(&mut self, name: String, method: String, params: String) {
        self.actions.push(Action::ServerNotify(ServerNotify {
            method,
            name,
            params,
        }));
    }

    fn set_status(&mut self, name: String, status: Option<types::Status>) {
        self.actions
            .push(Action::SetStatus(SetStatus { name, status }));
    }

    fn fetch(&mut self, tag: u64, request: types::Request) {
        self.actions.push(Action::Fetch(Fetch { request, tag }));
    }

    fn set_timer(&mut self, name: String, seconds: u64) {
        self.actions
            .push(Action::SetTimer(SetTimer { name, seconds }));
    }

    fn watch_file(&mut self, path: String) {
        self.actions.push(Action::WatchFile(path));
    }

    fn run(&mut self, tag: u64, program: String, args: Vec<String>) {
        let program = RunProgram { args, program };
        self.actions.push(Action::Run(Run { program, tag }));
    }

    fn open_terminal(&mut self, program: String, args: Vec<String>) {
        self.actions
            .push(Action::OpenTerminal(RunProgram { args, program }));
    }

    fn ask_secret(&mut self, key: String, label: String) {
        self.actions
            .push(Action::AskSecret(AskSecret { key, label }));
    }

    fn utc_offset(&mut self, at: i64) -> i32 {
        winter_date::local_offset(at)
    }

    fn spawn(&mut self, work: u32) {
        self.actions.push(Action::Spawn(work));
    }

    fn open_picker(&mut self, picker: u64, spec: types::PickerSpec) {
        self.actions.push(Action::OpenPicker(OpenPicker {
            number: picker,
            spec,
        }));
    }

    fn open_date_picker(&mut self, picker: u64, title: String, initial: Option<String>) {
        self.actions.push(Action::OpenDatePicker(OpenDatePicker {
            initial,
            number: picker,
            title,
        }));
    }

    fn open_text_editor(
        &mut self,
        picker: u64,
        title: String,
        initial: String,
        fields: Vec<types::Field>,
    ) {
        self.actions.push(Action::OpenTextEditor(OpenTextEditor {
            fields,
            initial,
            number: picker,
            title,
        }));
    }

    fn push_rows(&mut self, picker: u64, rows: Vec<types::PickerRow>, done: bool) {
        self.actions.push(Action::PushRows(PushRows {
            done,
            number: picker,
            rows,
        }));
    }

    fn request_repaint(&mut self) {
        if let Some(repaint) = &self.repaint {
            repaint.request();
        }
    }
}

// ========================================================================
// WasmInline
// ========================================================================

impl WasmInline {
    pub(super) fn new(plugin: Arc<Plugin>, name: String) -> Self {
        Self { name, plugin }
    }
}

impl InlineProvider for WasmInline {
    /// Asked while the extension is busy, it is not asked: typing on asks
    /// again.
    fn ask(&self, host: &mut dyn Host, request: &InlineRequest) {
        let request = convert::to_wit_inline_request(request);
        let _ = self.plugin.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_ask_inline(&mut instance.store, &self.name, &request)
        });
    }

    fn shown(&self, host: &mut dyn Host, kind: InlineKind, receipt: &str) {
        let kind = convert::to_wit_inline_kind(kind);
        let _ = self.plugin.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_inline_shown(&mut instance.store, &self.name, kind, receipt)
        });
    }

    fn taken(&self, host: &mut dyn Host, kind: InlineKind, receipt: &str) {
        let kind = convert::to_wit_inline_kind(kind);
        let _ = self.plugin.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.call_inline_taken(&mut instance.store, &self.name, kind, receipt)
        });
    }
}

// ========================================================================
// WasmView
// ========================================================================

impl WasmView {
    /// The extension's view `name`, opened as soon as the extension is free.
    pub(super) fn open(plugin: Arc<Plugin>, name: String) -> Self {
        let mut view = Self {
            drawn: Vec::new(),
            header: None,
            name,
            opened: None,
            plugin,
        };
        view.ensure_open();
        view
    }

    /// The view the extension made, opening it if it has not been yet, or
    /// was made in an instance since swapped.
    fn ensure_open(&mut self) -> Option<ResourceAny> {
        let generation = self.plugin.generation();
        if self.current().is_none() {
            let name = &self.name;
            self.opened = self
                .plugin
                .call(None, |instance| {
                    let guest = instance.bindings.winter_extension_guest();
                    guest.call_open_view(&mut instance.store, name)
                })
                .ok()
                .map(|view| (view, generation));
        }
        self.current()
    }

    /// The view the extension made, if it was made in the instance running.
    fn current(&self) -> Option<ResourceAny> {
        let (view, generation) = self.opened?;
        (generation == self.plugin.generation()).then_some(view)
    }

    /// What was last drawn, or, once the extension has stopped, a line
    /// saying so.
    fn drawn_or_stopped(&self) -> Vec<Line> {
        match self.plugin.stopped.load(Ordering::Relaxed) {
            true => vec![vec![Styled::new(Tone::Error, VIEW_STOPPED)]],
            false => self.drawn.clone(),
        }
    }
}

impl View for WasmView {
    fn render(&mut self, rows: usize, columns: usize) -> Vec<Line> {
        let Some(view) = self.ensure_open() else {
            return self.drawn_or_stopped();
        };
        let rows = u32::try_from(rows).unwrap_or(u32::MAX);
        let columns = u32::try_from(columns).unwrap_or(u32::MAX);
        let drawn = self.plugin.call(None, |instance| {
            let guest = instance.bindings.winter_extension_guest();
            instance.store.data_mut().header = None;
            let lines = guest
                .view()
                .call_render(&mut instance.store, view, rows, columns)?;
            Ok((lines, instance.store.data_mut().header.take()))
        });
        match drawn {
            Ok((lines, header)) => {
                self.header = header.map(convert::to_view_header);
                self.drawn = lines.into_iter().map(convert::to_line).collect();
                self.drawn.clone()
            }
            Err(_) => self.drawn_or_stopped(),
        }
    }

    fn on_action(&mut self, host: &mut dyn Host, action: &str) {
        let Some(view) = self.ensure_open() else {
            return;
        };
        // An action asked while the extension is busy goes unanswered.
        let _ = self.plugin.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest
                .view()
                .call_on_action(&mut instance.store, view, action)
        });
    }

    fn header(&mut self) -> Option<ViewHeader> {
        self.header.clone()
    }

    fn page(&mut self) -> Option<String> {
        let view = self.ensure_open()?;
        let page = self.plugin.call(None, |instance| {
            let guest = instance.bindings.winter_extension_guest();
            instance.store.data_mut().header = None;
            let page = guest.view().call_page(&mut instance.store, view)?;
            Ok((page, instance.store.data_mut().header.take()))
        });
        let (page, header) = page.ok()?;
        self.header = header.map(convert::to_view_header);
        page
    }

    fn cursor_line(&self) -> Option<usize> {
        let view = self.current()?;
        let line = self.plugin.call(None, |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest.view().call_cursor_line(&mut instance.store, view)
        });
        line.ok().flatten().map(|line| line as usize)
    }

    fn on_click(&mut self, host: &mut dyn Host, line: usize, column: usize) -> bool {
        let Some(view) = self.ensure_open() else {
            return false;
        };
        let line = u32::try_from(line).unwrap_or(u32::MAX);
        let column = u32::try_from(column).unwrap_or(u32::MAX);
        let taken = self.plugin.call(Some(host), |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest
                .view()
                .call_on_click(&mut instance.store, view, line, column)
        });
        taken.unwrap_or(false)
    }

    fn on_scroll(&mut self, lines: isize) -> bool {
        let Some(view) = self.ensure_open() else {
            return false;
        };
        let lines = i32::try_from(lines).unwrap_or(if lines < 0 { i32::MIN } else { i32::MAX });
        let taken = self.plugin.call(None, |instance| {
            let guest = instance.bindings.winter_extension_guest();
            guest
                .view()
                .call_on_scroll(&mut instance.store, view, lines)
        });
        taken.unwrap_or(false)
    }
}

impl Drop for WasmView {
    fn drop(&mut self) {
        let Some(view) = self.current() else {
            return;
        };
        let closed = self
            .plugin
            .call(None, |instance| view.resource_drop(&mut instance.store));
        if let Err(Unavailable::Busy) = closed {
            self.plugin.defer(Deferred::CloseView(view));
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a stopped extension asked of Winter and has not had done: the
/// notice of its failing, chiefly.
fn instance_actions(plugin: &Plugin) -> Vec<Action> {
    let mut instance = match plugin.instance.try_lock() {
        Ok(instance) => instance,
        Err(_) => return Vec::new(),
    };
    mem::take(&mut instance.store.data_mut().actions)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn grants(run: &[&str]) -> Grants {
        Grants {
            net: vec!["api.example.com".to_string()],
            programs: [("pilot".to_string(), "pilot-server".to_string())].into(),
            readable: vec![PathBuf::from("/data/pilot"), PathBuf::from("/home/u/.tool")],
            run: run.iter().map(|program| program.to_string()).collect(),
            writable: vec![PathBuf::from("/data/pilot")],
        }
    }

    #[test]
    fn test_a_request_goes_out_only_over_https_to_a_granted_host() {
        let granted = grants(&[]);
        assert!(granted.may_fetch("https://api.example.com/v1/usage"));
        assert!(granted.may_fetch("https://API.example.com:443?x=1"));
        assert!(!granted.may_fetch("http://api.example.com/v1"), "not https");
        assert!(
            !granted.may_fetch("https://api.example.com.evil.net/"),
            "a host that only starts like it"
        );
        assert!(
            !granted.may_fetch("https://api.example.com@evil.net/"),
            "a user named before another host"
        );
        assert!(!granted.may_fetch("https://example.com/"), "not granted");
    }

    #[test]
    fn test_a_program_runs_only_by_a_granted_file_name() {
        let granted = grants(&["docker"]);
        assert!(granted.may_run_program("docker"));
        assert!(!granted.may_run_program("podman"), "not granted");
        assert!(
            !granted.may_run_program("/data/pilot/docker"),
            "a path, which could be one the extension wrote"
        );
    }

    #[test]
    fn test_a_file_is_watched_only_inside_a_directory_it_may_read() {
        let granted = grants(&[]);
        assert!(granted.may_read(Path::new("/home/u/.tool/state.json")));
        assert!(!granted.may_read(Path::new("/home/u/.ssh/id_ed25519")));
        assert!(
            !granted.may_read(Path::new("/home/u/.tool/../.ssh/id_ed25519")),
            "climbing out of a granted directory"
        );
    }

    #[test]
    fn test_a_program_in_a_directory_the_extension_writes_is_never_run() {
        let planted = Path::new("/data/pilot/bin/pilot-server");
        assert!(
            grants(&["pilot-server"])
                .may_run("pilot", Some(planted))
                .is_err(),
            "granted by name, but put there by the extension"
        );
    }

    #[test]
    fn test_a_server_runs_only_where_its_program_is_granted() {
        assert_eq!(grants(&["pilot-server"]).may_run("pilot", None), Ok(()));
        assert_eq!(
            grants(&[]).may_run("pilot", None),
            Err("pilot-server".to_string()),
            "not granted"
        );
        assert!(
            grants(&["pilot-server"]).may_run("other", None).is_err(),
            "a server it never declared"
        );
    }

    #[test]
    fn test_a_program_named_in_place_of_its_own_is_granted_by_its_file_name() {
        let granted = grants(&["pilot-server"]);
        let same = Path::new("/opt/pilot/pilot-server");
        assert_eq!(granted.may_run("pilot", Some(same)), Ok(()));
        let other = Path::new("/bin/sh");
        assert_eq!(granted.may_run("pilot", Some(other)), Err("sh".to_string()));
    }
}
