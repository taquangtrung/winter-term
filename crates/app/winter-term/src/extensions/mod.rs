//! The extensions compiled into Winter, and what they contribute.
//!
//! Each extension is a crate written against [`winter_ext_api`], linked
//! in behind a Cargo feature of its own and listed in [`installed`]. They
//! are activated once, the first time anything asks, into one registry the
//! whole process shares, as the spelling dictionary is: the palette lists
//! their commands, a key binding may name them, and running one hands it a
//! [`Host`](winter_ext_api::Host) to act through (see
//! `window::extension_host`). Their status bar segments join the built-in
//! ones in `status-bar { segments ... }`, their completion back-ends the
//! built-in ones a language asks, and their views open in tabs as Winter's
//! own editors do (see `editors::extension`). Extensions installed as
//! WebAssembly files join them, each standing in the registry as one
//! compiled in does (see `wasm`).

#[cfg(feature = "wasm-extensions")]
pub(crate) mod approvals;
#[cfg(feature = "wasm-extensions")]
pub mod cli;
pub(crate) mod http;
pub(crate) mod keys;
#[cfg(feature = "wasm-extensions")]
pub(crate) mod manage;
#[cfg(feature = "wasm-extensions")]
pub(crate) mod package;
pub(crate) mod secret;
pub(crate) mod switches;
#[cfg(feature = "wasm-extensions")]
mod wasm;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use winter_ext_api::{Command, Extension, Registry, Repaint, ViewKind};

use winter_base::wake::wake_window;

// ========================================================================
// Constants
// ========================================================================

/// Every extension's contributions, gathered the first time they are asked
/// for.
static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// What went wrong loading the extensions installed as files, said once a
/// window is up to show it.
static LOAD_PROBLEMS: OnceLock<Vec<LoadProblem>> = OnceLock::new();

/// The commands of the extensions that did not load, set as they are
/// tried.
static UNAVAILABLE: OnceLock<HashSet<String>> = OnceLock::new();

/// Whether the registry reads which extensions are disabled in
/// `settings.darl`: switched on by the program alone, so tests and the
/// command line run with every extension on.
static READS_DISABLED: AtomicBool = AtomicBool::new(false);

/// The extensions disabled when the registry was built, left out of it.
static DISABLED: OnceLock<HashSet<String>> = OnceLock::new();

/// The id of every extension Winter found, enabled or not.
static FOUND: OnceLock<HashSet<String>> = OnceLock::new();

/// Whether an extension has asked for a repaint since the window last
/// looked.
static REPAINT_ASKED: AtomicBool = AtomicBool::new(false);

/// The folder of the user's each extension keeping one keeps its files in,
/// by the extension's id, set as they load.
static USER_FOLDERS: OnceLock<HashMap<&'static str, UserFolder>> = OnceLock::new();

// ========================================================================
// Data Structures
// ========================================================================

/// What went wrong loading the extensions: the extension it is about,
/// where there is one, and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LoadProblem {
    /// The extension's id, or the file it is in where it names none;
    /// `None` for a problem with them all.
    pub(crate) extension: Option<String>,
    /// What went wrong, worded to follow its extension's name.
    pub(crate) why: String,
}

impl LoadProblem {
    /// `why`, about the extension `extension`.
    #[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
    pub(crate) fn of(extension: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            extension: Some(extension.into()),
            why: why.into(),
        }
    }

    /// `why`, about no one extension.
    pub(crate) fn general(why: impl Into<String>) -> Self {
        Self {
            extension: None,
            why: why.into(),
        }
    }
}

/// What lets an extension reach a folder, or says why it cannot.
type Grant = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

/// The folder an extension keeps the user's files in, chosen by the user:
/// what Winter asks for it, the extension's setting the answer is kept in,
/// and what lets the extension reach the folder once chosen.
pub(crate) struct UserFolder {
    /// The question, as the extension's package words it.
    pub(crate) ask: String,
    grant: Box<Grant>,
    /// The name of the extension's setting naming the folder.
    pub(crate) setting: String,
}

impl UserFolder {
    /// The folder the extension asks for with `ask`, kept as its setting
    /// `setting`, reached once `grant` has been given it.
    #[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
    pub(crate) fn new(
        ask: String,
        setting: String,
        grant: impl Fn(&Path) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            ask,
            grant: Box::new(grant),
            setting,
        }
    }

    /// Let the extension read and write `dir`, which must be there, from
    /// now on.
    pub(crate) fn grant(&self, dir: &Path) -> Result<(), String> {
        (self.grant)(dir)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The extensions compiled in: one line each, behind its crate's feature.
fn compiled_in() -> Vec<Box<dyn Extension>> {
    vec![
        #[cfg(feature = "example-extension")]
        Box::new(winter_simple_ext::Example),
        #[cfg(test)]
        Box::new(tests::Probe),
        #[cfg(test)]
        Box::new(tests::Keeper),
    ]
}

/// The ids of the extensions Winter ships, compiled in or as files beside
/// it, enabled or not, which the Extensions page lists apart from those the
/// user installed.
#[cfg(feature = "wasm-extensions")]
pub(crate) fn shipped_ids() -> Vec<String> {
    crate::built_ins::ids()
        .map(str::to_string)
        .chain(
            compiled_in()
                .iter()
                .map(|extension| extension.id().to_string()),
        )
        .chain(wasm::bundled_ids())
        .collect()
}

/// Every extension Winter found, enabled or not, with whether it ships it:
/// those it ships first, in their order, then the user's own, by name.
pub(crate) fn found_extensions() -> Vec<(String, bool)> {
    #[cfg(feature = "wasm-extensions")]
    let shipped = shipped_ids();
    #[cfg(not(feature = "wasm-extensions"))]
    let shipped: Vec<String> = crate::built_ins::ids()
        .map(str::to_string)
        .chain(
            compiled_in()
                .iter()
                .map(|extension| extension.id().to_string()),
        )
        .collect();
    registry();
    let mut own: Vec<String> = FOUND
        .get()
        .map(|found| {
            found
                .iter()
                .filter(|id| !shipped.contains(id))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    own.sort();
    shipped
        .into_iter()
        .map(|id| (id, true))
        .chain(own.into_iter().map(|id| (id, false)))
        .collect()
}

/// The extension Winter ships, compiled in or beside it, whose id is `id`
/// or whose namespace is `namespace`, by id.
#[cfg(feature = "wasm-extensions")]
pub(crate) fn shipped_owner(id: &str, namespace: &str) -> Option<String> {
    wasm::shipped_owner(&compiled_in(), id, namespace)
}

/// Every extension but those `off` names, those compiled in first, what
/// went wrong loading those installed as files, and the commands of those
/// that failed or are off.
#[cfg(feature = "wasm-extensions")]
fn installed(off: &HashSet<String>) -> wasm::Installed {
    wasm::with_installed(enabled_of(compiled_in(), off), off)
}

/// Every extension but those `off` names, all compiled in.
#[cfg(not(feature = "wasm-extensions"))]
fn installed(off: &HashSet<String>) -> (Vec<Box<dyn Extension>>, Vec<LoadProblem>, Vec<String>) {
    (enabled_of(compiled_in(), off), Vec::new(), Vec::new())
}

/// `extensions` but those `off` names.
fn enabled_of(
    extensions: Vec<Box<dyn Extension>>,
    off: &HashSet<String>,
) -> Vec<Box<dyn Extension>> {
    extensions
        .into_iter()
        .filter(|extension| !off.contains(extension.id()))
        .collect()
}

/// Have the registry leave out the extensions `settings.darl` disables:
/// called by the program before anything asks for the registry.
pub fn read_disabled() {
    READS_DISABLED.store(true, Ordering::Relaxed);
}

/// The extensions `settings.darl` disables, when the program reads them;
/// none otherwise.
fn disabled_list() -> HashSet<String> {
    if !READS_DISABLED.load(Ordering::Relaxed) {
        return HashSet::new();
    }
    let path = crate::paths::config_dir().join("settings.darl");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    switches::disabled_in(&text).into_iter().collect()
}

/// The extensions disabled when the registry was built.
pub(crate) fn disabled() -> &'static HashSet<String> {
    registry();
    DISABLED.get_or_init(HashSet::new)
}

/// Whether Winter found an extension `id`, enabled or not.
pub(crate) fn is_found(id: &str) -> bool {
    registry();
    FOUND.get().is_some_and(|found| found.contains(id))
}

/// Every extension's contributions, activating them the first time.
pub(crate) fn registry() -> &'static Registry {
    REGISTRY.get_or_init(|| {
        let off = disabled_list();
        let compiled: Vec<String> = crate::built_ins::ids()
            .map(str::to_string)
            .chain(
                compiled_in()
                    .iter()
                    .map(|extension| extension.id().to_string()),
            )
            .collect();
        #[cfg(feature = "wasm-extensions")]
        let wasm::Installed {
            extensions,
            folders,
            problems,
            unavailable,
            found,
        } = installed(&off);
        #[cfg(not(feature = "wasm-extensions"))]
        let (extensions, problems, unavailable) = installed(&off);
        #[cfg(not(feature = "wasm-extensions"))]
        let (folders, found) = (Vec::new(), Vec::<String>::new());
        let _ = FOUND.set(compiled.into_iter().chain(found).collect());
        let _ = DISABLED.set(off);
        #[cfg(test)]
        let folders = folders
            .into_iter()
            .chain([tests::keeper_folder()])
            .collect::<Vec<_>>();
        let _ = USER_FOLDERS.set(folders.into_iter().collect());
        let _ = LOAD_PROBLEMS.set(problems);
        let _ = UNAVAILABLE.set(unavailable.into_iter().collect());
        Registry::activate_all(extensions.iter().map(Box::as_ref))
    })
}

/// Whether `id` is a command of an extension that did not load: known, so a
/// binding to it is not reported as well as the extension's failure.
pub(crate) fn is_unavailable_command(id: &str) -> bool {
    registry();
    UNAVAILABLE
        .get()
        .is_some_and(|commands| commands.contains(id))
}

/// What went wrong loading the extensions installed as files, then the
/// keys their views were refused.
pub(crate) fn load_problems() -> impl Iterator<Item = &'static LoadProblem> {
    registry();
    let loading = LOAD_PROBLEMS.get().map_or(&[][..], Vec::as_slice);
    loading.iter().chain(keys::problems())
}

/// The extension command whose full id is `id`.
pub(crate) fn command(id: &str) -> Option<&'static Command> {
    registry().find(id)
}

/// The full id of the extension status bar segment `id` names, kept as
/// long as Winter runs.
pub(crate) fn segment(id: &str) -> Option<&'static str> {
    registry()
        .find_segment(id)
        .map(|segment| segment.id.as_str())
}

/// What an extension keeps to have the window paint again, from any thread.
pub(crate) fn repaint() -> Repaint {
    Repaint::new(|| {
        REPAINT_ASKED.store(true, Ordering::Relaxed);
        wake_window();
    })
}

/// Whether an extension has asked for a repaint since this was last asked.
pub(crate) fn take_repaint() -> bool {
    REPAINT_ASKED.swap(false, Ordering::Relaxed)
}

/// The kind of extension view whose full id is `id`.
pub(crate) fn view(id: &str) -> Option<&'static ViewKind> {
    registry().find_view(id)
}

/// The folder of the user's the extension `extension` keeps its files in,
/// if it keeps one.
pub(crate) fn user_folder(extension: &str) -> Option<&'static UserFolder> {
    registry();
    USER_FOLDERS.get()?.get(extension)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use winter_ext_api::{
        CompletionItem, Completions, Diagnostic, Event, Field, HeaderItem, HeaderPlace, Host, Icon,
        InlineAnswer, InlineEdit, InlineOffer, InlineProvider, InlineRequest, Line, PathStep,
        PickItem, PickerEvent, PickerEvents, PickerRow, PickerSpec, ServerSpec, SettingValue,
        Severity, Status, Styled, TextRange, Tone, View, ViewHeader, ViewKey, ask_date, ask_form,
        ask_text, open_picker, pick, spawn,
    };

    use super::*;

    /// An extension the tests run through Winter: `probe.ping` says
    /// "pong", `probe.flag` flags the first character of the file in front,
    /// `probe.show` has its `probe.said` segment say [`SHOWN`], and
    /// `probe.panic` panics. It says which file it saw open at once, and
    /// which it saw saved from work done off the window's thread. As the
    /// `probe.words` back-end it offers [`OFFERED`] for the word at the
    /// cursor. `probe.board` opens its [`Board`] view. `probe.choose`
    /// offers [`CHOICES`] to pick from, titled [`CHOOSE`], the first
    /// standing for a file, and says the one chosen after [`CHOSE`].
    /// `probe.ask` opens a picker hearing its query, offering it shouted,
    /// with two actions, and says the action and row chosen after [`ASKED`],
    /// or `nothing` after it when the picker is put away.
    pub(crate) struct Probe;

    /// The probe's one setting.
    pub(crate) const LOUD: &str = "loud";

    /// An extension keeping the user's files in a folder they choose:
    /// `keeper.note` says [`NOTED`], once its folder, asked for with
    /// [`WHERE`] and kept as its setting [`FOLDER`], is chosen.
    pub(crate) struct Keeper;

    pub(crate) const FOLDER: &str = "folder";
    pub(crate) const NOTED: &str = "noted";
    pub(crate) const WHERE: &str = "Where should Keeper keep its notes?";

    /// The folders the keeper was granted, newest last.
    pub(crate) static GRANTED: std::sync::Mutex<Vec<std::path::PathBuf>> =
        std::sync::Mutex::new(Vec::new());

    /// The keeper's folder, its grants kept in [`GRANTED`].
    pub(crate) fn keeper_folder() -> (&'static str, UserFolder) {
        let folder = UserFolder::new(WHERE.to_string(), FOLDER.to_string(), |dir| {
            GRANTED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(dir.to_path_buf());
            Ok(())
        });
        ("keeper", folder)
    }

    impl Extension for Keeper {
        fn id(&self) -> &'static str {
            "keeper"
        }

        fn activate(&self, registry: &mut Registry) {
            registry.command("note", "Keeper: Note", |host: &mut dyn Host| {
                host.notify(NOTED)
            });
            registry.setting(
                FOLDER,
                SettingValue::Text(String::new()),
                "Where its notes are.",
            );
        }
    }

    /// The probe's inline source, and the ghost text it offers.
    pub(crate) const GHOST: &str = "ghost";
    pub(crate) const GHOSTED: &str = "boo";

    /// The probe's inline source: ghost text at the cursor, at once.
    struct Ghostly;

    impl InlineProvider for Ghostly {
        fn ask(&self, host: &mut dyn Host, request: &InlineRequest) {
            let at = TextRange::new(request.at, request.at);
            let ghost = InlineEdit::new(at, GHOSTED, "probe ghost");
            host.answer_inline(request.ticket, InlineAnswer::Ghost(vec![ghost]));
        }
    }

    /// The probe's server, whose program is nowhere.
    pub(crate) const PILOT: &str = "pilot";

    /// What `probe.ping` says.
    pub(crate) const PONG: &str = "pong";

    /// What the probe says of a file opened, and of one saved.
    pub(crate) const OPENED: &str = "probe opened";
    pub(crate) const SAVED: &str = "probe saved";

    /// What `probe.show` has the probe's segment say, where the bar is
    /// short of room, and its tooltip.
    pub(crate) const SHOWN: &str = "probe shown";
    pub(crate) const SHOWN_SHORT: &str = "shown";
    pub(crate) const SHOWN_ABOUT: &str = "what the probe last showed";

    /// The icon the probe's `quiet` segment is drawn after.
    const QUIET_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#;

    /// The timer `probe.wait` sets.
    pub(crate) const TIMER: &str = "tea";

    /// What `probe.run` runs, which is nowhere, and the tag it runs it under.
    const MISSING_PROGRAM: &str = "winter-no-such-program";
    pub(crate) const RUN_TAG: u64 = 7;

    /// What the probe's completion back-end offers.
    pub(crate) const OFFERED: &str = "valued";

    /// What the probe's view is called, and what it says when `n` is
    /// pressed in it.
    pub(crate) const BOARD: &str = "Probe Board";
    pub(crate) const PRESSED: &str = "probe pressed";

    /// What `probe.choose` titles its list, offers in it, and says before
    /// the one chosen.
    pub(crate) const CHOOSE: &str = "Probe: Choose";
    pub(crate) const CHOICES: [&str; 2] = ["first", "second"];
    pub(crate) const CHOSE: &str = "probe chose";

    /// What `probe.date` titles its date picker, and says before the day
    /// chosen.
    pub(crate) const WHEN: &str = "Probe: When";
    pub(crate) const DATED: &str = "probe dated";

    /// What `probe.write` titles its Floating Editor, and says before the
    /// text sent.
    pub(crate) const WRITE: &str = "Probe: Write";
    pub(crate) const WROTE: &str = "probe wrote";

    /// What `probe.form` titles its Floating Editor with fields, and says
    /// before the text and the values sent.
    pub(crate) const FORM: &str = "Probe: Form";
    pub(crate) const FORMED: &str = "probe formed";

    /// What `probe.ask` titles its picker, and says before what was chosen.
    pub(crate) const ASK: &str = "Probe: Ask";
    pub(crate) const ASKED: &str = "probe asked";

    /// What the probe's view says of a click, before where it landed.
    pub(crate) const CLICKED: &str = "probe clicked";

    /// What the probe's sheet says when it is flipped.
    pub(crate) const FLIPPED: &str = "probe flipped";

    /// The probe's other view, a page: one block the pane's height, whose
    /// click flips it; its lines say the same, for a Winter without pages.
    #[derive(Default)]
    pub(crate) struct Sheet {
        flipped: bool,
    }

    impl View for Sheet {
        fn render(&mut self, _rows: usize, _columns: usize) -> Vec<Line> {
            vec![vec![Styled::new(Tone::Normal, "sheet")]]
        }

        fn page(&mut self) -> Option<String> {
            let side = if self.flipped { "flipped" } else { "sheet" };
            Some(format!(
                "<div data-action=\"flip\" style=\"height: 100vh\">{side}</div>\
                 <div data-action=\"undeclared\">not the probe's to run</div>"
            ))
        }

        fn on_action(&mut self, host: &mut dyn Host, action: &str) {
            if action == "flip" {
                self.flipped = !self.flipped;
                host.notify(FLIPPED);
            }
        }
    }

    /// The probe's view: a count of the `n`s pressed in it, said on its
    /// second line, and of the rows scrolled, on its third. `p` panics, and
    /// no other key is taken; a click is said where it landed.
    #[derive(Default)]
    pub(crate) struct Board {
        pressed: usize,
        scrolled: isize,
    }

    impl View for Board {
        fn render(&mut self, _rows: usize, _columns: usize) -> Vec<Line> {
            let line = |tone, text: String| vec![Styled::new(tone, text)];
            vec![
                line(Tone::Heading, BOARD.to_string()),
                line(Tone::Normal, format!("pressed {}", self.pressed)),
                line(Tone::Dim, format!("scrolled {}", self.scrolled)),
            ]
        }

        fn on_click(&mut self, host: &mut dyn Host, line: usize, column: usize) -> bool {
            host.notify(&format!("{CLICKED} {line}:{column}"));
            true
        }

        fn on_scroll(&mut self, lines: isize) -> bool {
            self.scrolled += lines;
            true
        }

        fn on_action(&mut self, host: &mut dyn Host, action: &str) {
            match action {
                "press" => {
                    self.pressed += 1;
                    host.notify(PRESSED);
                }
                "panic" => panic!("the probe's view panicked"),
                _ => {}
            }
        }
    }

    /// The probe's view with a header: its path `Probe > Headed`, `Probe`
    /// listing [`AWAY`] to go to; a summary saying how many presses; and a
    /// `Press` control. Each action it runs is said.
    #[derive(Default)]
    pub(crate) struct Headed {
        pressed: usize,
    }

    /// The place `Headed`'s path lists, and what choosing it says.
    pub(crate) const AWAY: &str = "Away";
    pub(crate) const WENT: &str = "probe went away";

    impl View for Headed {
        fn render(&mut self, _rows: usize, _columns: usize) -> Vec<Line> {
            vec![vec![Styled::new(Tone::Normal, "headed".to_string())]]
        }

        fn header(&mut self) -> Option<ViewHeader> {
            let places = vec![HeaderPlace::new(AWAY, "away", false)];
            let path = vec![PathStep::listing("Probe", places), PathStep::new("Headed")];
            let count = HeaderItem::label(format!("{} presses", self.pressed), Tone::Dim);
            let press = HeaderItem::button("Press", "press", "Press (n)");
            Some(ViewHeader::new(path, vec![count], vec![press]))
        }

        fn on_action(&mut self, host: &mut dyn Host, action: &str) {
            match action {
                "press" => {
                    self.pressed += 1;
                    host.notify(PRESSED);
                }
                "away" => host.notify(WENT),
                _ => {}
            }
        }
    }

    impl Extension for Probe {
        fn id(&self) -> &'static str {
            "probe"
        }

        fn activate(&self, registry: &mut Registry) {
            registry.command("ping", "Probe: Ping", |host: &mut dyn Host| {
                host.notify(PONG)
            });
            registry.command(
                "flag",
                "Probe: Flag First Character",
                |host: &mut dyn Host| {
                    if let Some(document) = host.document() {
                        let flagged = Diagnostic::new(Severity::Warning, "flagged", 0, 0..1);
                        host.publish_diagnostics(&document.path, vec![flagged]);
                    }
                },
            );
            registry.command("panic", "Probe: Panic", |_: &mut dyn Host| {
                panic!("the probe panicked")
            });
            let keys = vec![
                ViewKey::new("press", "Press", &["n"]),
                ViewKey::new("panic", "Panic", &["p"]),
            ];
            registry.view("board", BOARD, keys, || Box::new(Board::default()));
            let flip = vec![ViewKey::new("flip", "Flip", &["f"])];
            registry.view("sheet", "Probe Sheet", flip, || Box::new(Sheet::default()));
            let headed = vec![
                ViewKey::new("press", "Press", &["n"]),
                ViewKey::new("away", "Go Away", &[]),
            ];
            registry.view("headed", "Probe Headed", headed, || {
                Box::new(Headed::default())
            });
            registry.command("board", "Probe: Open Board", |host: &mut dyn Host| {
                host.open_view("board")
            });
            registry.command("choose", CHOOSE, |host: &mut dyn Host| {
                // Only the first stands for a file.
                let [first, second] = CHOICES;
                let choices = vec![
                    (
                        PickItem::new(first)
                            .with_hint("probe")
                            .with_file(format!("/notes/{first}.md")),
                        first,
                    ),
                    (PickItem::new(second).with_hint("probe"), second),
                ];
                pick(host, CHOOSE, choices, |host, choice| {
                    host.notify(&format!("{CHOSE} {choice}"))
                });
            });
            registry.command("date", WHEN, |host: &mut dyn Host| {
                ask_date(host, WHEN, Some("2026-12-08"), |host, day| {
                    host.notify(&format!("{DATED} {}", day.unwrap_or_default()))
                });
            });
            registry.command("write", WRITE, |host: &mut dyn Host| {
                ask_text(host, WRITE, "Dear", |host, text| {
                    host.notify(&format!("{WROTE} {}", text.replace('\n', "|")))
                });
            });
            registry.command("form", FORM, |host: &mut dyn Host| {
                let places = vec!["Here".to_string(), "There".to_string()];
                let fields = vec![Field::choice("Place", places, 0), Field::text("Note", "x")];
                ask_form(host, FORM, "", fields, |host, text, values| {
                    host.notify(&format!("{FORMED} {text}|{}", values.join(",")))
                });
            });
            registry.command("ask", ASK, |host: &mut dyn Host| {
                let spec = PickerSpec::new(ASK).hearing_query();
                let events: PickerEvents = Box::new(|host, picker, event| match event {
                    PickerEvent::Query(query) => {
                        let row = PickerRow::new(format!("{query}!"))
                            .with_action("shout", "Shout")
                            .with_action("whisper", "Whisper")
                            .with_preview(format!("said {query}"));
                        host.push_rows(picker, vec![row], true);
                    }
                    PickerEvent::Chosen(choice) => {
                        host.notify(&format!("{ASKED} {} {}", choice.action, choice.row))
                    }
                    PickerEvent::Closed => host.notify(&format!("{ASKED} nothing")),
                    _ => {}
                });
                open_picker(host, spec, events);
            });
            registry.setting(LOUD, SettingValue::Switch(false), "Shout.");
            registry.server(ServerSpec::new(PILOT, "winter-no-such-program"));
            registry.inline(GHOST, "Probe", Ghostly);
            registry.status_segment("said");
            registry.status_segment_with_icon("quiet", Icon::Svg(QUIET_ICON.to_string()));
            registry.command("show", "Probe: Show", |host: &mut dyn Host| {
                let status = Status::new(SHOWN)
                    .with_short(SHOWN_SHORT)
                    .with_tooltip(SHOWN_ABOUT);
                host.set_status("said", Some(status));
            });
            registry.command("wait", "Probe: Wait", |host: &mut dyn Host| {
                host.set_timer(TIMER, Duration::ZERO);
            });
            registry.command("run", "Probe: Run", |host: &mut dyn Host| {
                host.run(RUN_TAG, MISSING_PROGRAM, &[]);
            });
            registry.command("watch", "Probe: Watch", |host: &mut dyn Host| {
                if let Some(document) = host.document() {
                    host.watch_file(&document.path);
                }
            });
            registry.completion("words", |request| {
                let before: Vec<u16> = request.line.encode_utf16().collect();
                let column = request.column as usize;
                let start = before[..column]
                    .iter()
                    .rposition(|unit| {
                        !char::from_u32(u32::from(*unit))
                            .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    })
                    .map_or(0, |at| at + 1);
                Some(Completions::new(
                    start as u32,
                    vec![CompletionItem::new(OFFERED, OFFERED)],
                ))
            });
            registry.on_event(|host, event| {
                HEARD.with(|heard| heard.borrow_mut().push(event.clone()));
                hear(host, event)
            });
        }
    }

    thread_local! {
        /// Every event the probe has heard on this thread, which is the
        /// test's own: each test's window runs on it.
        static HEARD: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The events the probe has heard on this thread since last asked.
    pub(crate) fn heard() -> Vec<Event> {
        HEARD.with(|heard| heard.take())
    }

    /// What the probe does on hearing `event`.
    fn hear(host: &mut dyn Host, event: &Event) {
        match event {
            Event::Opened(path) => host.notify(&format!("{OPENED} {}", name(path))),
            Event::Saved(path) => {
                let name = name(path);
                spawn(
                    host,
                    move || format!("{SAVED} {name}"),
                    |host, said| host.notify(&said),
                );
            }
            Event::Configured(_) => host.offer_inline(GHOST, InlineOffer::new(true, false)),
            _ => {}
        }
    }

    /// `path`'s own name.
    fn name(path: &std::path::Path) -> String {
        path.file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    #[test]
    fn test_an_extension_turned_off_adds_nothing_at_all() {
        let all = Registry::activate_all(compiled_in().iter().map(Box::as_ref));
        assert!(
            all.commands()
                .iter()
                .any(|command| command.extension == "probe")
        );
        let off = HashSet::from(["probe".to_string()]);
        let on = enabled_of(compiled_in(), &off);
        let registry = Registry::activate_all(on.iter().map(Box::as_ref));
        let probe = |extension: &str| extension == "probe";
        assert!(!registry.commands().iter().any(|item| probe(item.extension)));
        assert!(!registry.segments().iter().any(|item| probe(item.extension)));
        assert!(!registry.views().iter().any(|item| probe(item.extension)));
        assert!(!registry.settings().iter().any(|item| probe(item.extension)));
        assert!(
            registry
                .commands()
                .iter()
                .any(|item| item.extension == "keeper"),
            "the others are on"
        );
    }

    #[test]
    fn test_a_repaint_asked_for_from_another_thread_is_taken_once() {
        let repaint = repaint();
        std::thread::spawn(move || repaint.request())
            .join()
            .expect("asked");
        assert!(take_repaint());
        assert!(!take_repaint(), "taken once");
    }

    #[test]
    fn test_the_extensions_compiled_in_are_activated_once_into_one_registry() {
        let ping = command("probe.ping").expect("the probe's command is registered");
        assert_eq!(ping.title, "Probe: Ping");
        assert!(std::ptr::eq(registry(), registry()), "one registry, shared");
        assert!(
            command("ping").is_none(),
            "commands are known by their full id"
        );
    }
}
