//! `winter agent install-hooks` and `Agent: Install Hooks`: add the hooks
//! through which coding agents tell Winter how they stand (`winter agent
//! report working|waiting|stopped`, or `asking` and what they ask) to their
//! own settings, for the agents whose settings folder is there. What the
//! user has there already is kept; a hook Winter's command already runs from
//! is not added again, so running it twice changes nothing.
//!
//! - Claude Code: a hook for each event in [`CLAUDE_HOOKS`], in
//!   `~/.claude/settings.json`, which keeps the order its keys are in; the
//!   hooks an earlier Winter added that would now say the wrong thing
//!   ([`RETIRED_CLAUDE_HOOKS`]) are taken out.
//! - Codex: its `notify` program, in `~/.codex/config.toml`, unless it names
//!   one of its own already, which is left alone.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

// ========================================================================
// Constants
// ========================================================================

/// Claude Code's settings folder under the home directory, and its file.
const CLAUDE_DIR: &str = ".claude";
const CLAUDE_SETTINGS: &str = "settings.json";

/// The key of Claude Code's hooks, and of the hooks in one of its groups.
const HOOKS_KEY: &str = "hooks";

/// What a Claude Code hook that runs a command says it is.
const COMMAND_TYPE: &str = "command";

/// The key naming the tools a Claude Code hook group is for.
const MATCHER_KEY: &str = "matcher";

/// Each Claude Code event Winter hears of: the event, the tools it is for
/// (`None` for every one), and the command it runs. A permission, a
/// question, a plan to approve, and an MCP server's request each stop it
/// on what it asks; the tool finishing, failing, or refused by auto mode, or
/// the request answered, sets it working again; the turn's end leaves it
/// waiting, as does an interrupt, which a permission turned down is too, and
/// a session starting: Claude Code ends one on `/clear` and `/resume` too, and the
/// agent waits in the next. A compaction starts one mid turn, so it is left
/// out. A prompt still up after a few seconds is told of again, in case the
/// screen was misread as answered meanwhile.
const CLAUDE_HOOKS: [(&str, Option<&str>, &str); 14] = [
    ("UserPromptSubmit", None, "winter agent report working"),
    (
        "PermissionRequest",
        None,
        "winter agent report asking permission",
    ),
    (
        "Notification",
        Some("permission_prompt"),
        "winter agent report asking permission",
    ),
    (
        "PreToolUse",
        Some("AskUserQuestion"),
        "winter agent report asking question",
    ),
    (
        "PreToolUse",
        Some("ExitPlanMode"),
        "winter agent report asking plan",
    ),
    ("Elicitation", None, "winter agent report asking input"),
    ("PostToolUse", None, "winter agent report working"),
    ("PostToolUseFailure", None, "winter agent report working"),
    ("PermissionDenied", None, "winter agent report working"),
    ("ElicitationResult", None, "winter agent report working"),
    ("Interrupt", None, "winter agent report waiting"),
    ("Stop", None, "winter agent report waiting"),
    ("SessionEnd", None, "winter agent report stopped"),
    (
        "SessionStart",
        Some("startup|resume|clear"),
        "winter agent report waiting",
    ),
];

/// Hooks an earlier Winter added, by event and command, that now say the
/// wrong thing: Claude Code's `Notification` follows a permission request,
/// and would set an agent asking for one back to waiting.
const RETIRED_CLAUDE_HOOKS: [(&str, &str); 1] = [("Notification", "winter agent report waiting")];

/// Codex's settings folder under the home directory, and its file.
const CODEX_DIR: &str = ".codex";
const CODEX_CONFIG: &str = "config.toml";

/// The key naming Codex's `notify` program, and the line that names
/// Winter's: a top-level key, so it goes before any table.
const CODEX_NOTIFY_KEY: &str = "notify";
const CODEX_NOTIFY: &str = r#"notify = ["winter", "agent", "report", "waiting"]"#;

/// What a file written whole is first written as, beside it.
const PARTIAL_SUFFIX: &str = "winter-partial";

// ========================================================================
// Data Structures
// ========================================================================

/// What installing the hooks did, agent by agent.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Installed {
    /// Each agent whose settings were looked at, and what became of them.
    pub agents: Vec<(Agent, Outcome)>,
}

/// An agent Winter installs hooks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Agent {
    /// Claude Code, through its hooks.
    ClaudeCode,
    /// Codex, through its `notify` program.
    Codex,
}

/// What became of one agent's settings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Hooks were added, these many, to this file, and these many of an
    /// earlier Winter's taken out.
    Added(usize, usize, PathBuf),
    /// It had every hook already.
    Already,
    /// It names a `notify` program of its own, left alone.
    OwnNotify(PathBuf),
}

// ========================================================================
// Installed
// ========================================================================

impl Installed {
    /// Whether nothing was looked at: no agent's settings folder is there.
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }
}

impl fmt::Display for Installed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.agents.is_empty() {
            return f
                .write_str("no Claude Code or Codex settings folder found: start one once first");
        }
        let lines: Vec<String> = self
            .agents
            .iter()
            .map(|(agent, outcome)| {
                let path = |path: &Path| winter_model::path::abbreviate_home(path);
                match outcome {
                    Outcome::Added(count, 0, file) => {
                        format!("{agent}: added {count} hook(s) to {}", path(file))
                    }
                    Outcome::Added(count, retired, file) => format!(
                        "{agent}: added {count} hook(s) to {}, and took out {retired} outdated",
                        path(file)
                    ),
                    Outcome::Already => format!("{agent}: hooks already installed"),
                    Outcome::OwnNotify(file) => format!(
                        "{agent}: {} names a notify program of its own, left alone",
                        path(file)
                    ),
                }
            })
            .collect();
        f.write_str(&lines.join("; "))
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Install Winter's hooks for every agent whose settings folder is under
/// `home`; what was done, or why a file could not be read or written.
pub fn install(home: &Path) -> Result<Installed, String> {
    let mut installed = Installed::default();
    let claude = home.join(CLAUDE_DIR);
    if claude.is_dir() {
        let outcome = install_claude(&claude.join(CLAUDE_SETTINGS))?;
        installed.agents.push((Agent::ClaudeCode, outcome));
    }
    let codex = home.join(CODEX_DIR);
    if codex.is_dir() {
        let outcome = install_codex(&codex.join(CODEX_CONFIG))?;
        installed.agents.push((Agent::Codex, outcome));
    }
    Ok(installed)
}

/// Add each of [`CLAUDE_HOOKS`] that Claude Code's `settings` does not run
/// already, the file made where missing.
fn install_claude(settings: &Path) -> Result<Outcome, String> {
    let text = read_or_empty(settings)?;
    let mut root: Value = match text.trim().is_empty() {
        true => Value::Object(Map::new()),
        false => serde_json::from_str(&text)
            .map_err(|error| format!("{} is not JSON Winter can read: {error}", shown(settings)))?,
    };
    let Some(object) = root.as_object_mut() else {
        return Err(format!("{} does not hold an object", shown(settings)));
    };
    let hooks = object
        .entry(HOOKS_KEY)
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err(format!(
            "the hooks of {} are not an object",
            shown(settings)
        ));
    };
    let retired = retire(hooks);
    let mut added = 0;
    for (event, matcher, command) in CLAUDE_HOOKS {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(groups) = groups.as_array_mut() else {
            return Err(format!(
                "the {event} hooks of {} are not a list",
                shown(settings)
            ));
        };
        if !groups.iter().any(|group| runs(group, command)) {
            let hook = json!([{ "type": COMMAND_TYPE, "command": command }]);
            groups.push(match matcher {
                Some(tools) => json!({ MATCHER_KEY: tools, HOOKS_KEY: hook }),
                None => json!({ HOOKS_KEY: hook }),
            });
            added += 1;
        }
    }
    if added == 0 && retired == 0 {
        return Ok(Outcome::Already);
    }
    let mut written = serde_json::to_string_pretty(&root)
        .map_err(|error| format!("{} could not be written: {error}", shown(settings)))?;
    written.push('\n');
    write_whole(settings, &written)?;
    Ok(Outcome::Added(added, retired, settings.to_path_buf()))
}

/// Take each of [`RETIRED_CLAUDE_HOOKS`] out of Claude Code's `hooks`: the
/// hook running its command, then a group left with none, then an event
/// left with no group. How many hooks were taken out.
fn retire(hooks: &mut Map<String, Value>) -> usize {
    let mut retired = 0;
    for (event, command) in RETIRED_CLAUDE_HOOKS {
        let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        for group in groups.iter_mut() {
            if let Some(list) = group.get_mut(HOOKS_KEY).and_then(Value::as_array_mut) {
                let before = list.len();
                list.retain(|hook| hook.get("command").and_then(Value::as_str) != Some(command));
                retired += before - list.len();
            }
        }
        groups.retain(|group| {
            group
                .get(HOOKS_KEY)
                .and_then(Value::as_array)
                .is_none_or(|list| !list.is_empty())
        });
        if groups.is_empty() {
            hooks.remove(event);
        }
    }
    retired
}

/// Whether Claude Code's hook `group` runs `command`.
fn runs(group: &Value, command: &str) -> bool {
    group
        .get(HOOKS_KEY)
        .and_then(Value::as_array)
        .is_some_and(|hooks| {
            hooks
                .iter()
                .any(|hook| hook.get("command").and_then(Value::as_str) == Some(command))
        })
}

/// Name Winter's `notify` program in Codex's `config`, the file made where
/// missing, unless it names one already.
fn install_codex(config: &Path) -> Result<Outcome, String> {
    let text = read_or_empty(config)?;
    // A top-level key stands before the first table.
    let named = text
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['))
        .find(|line| {
            let line = line.trim_start();
            line.strip_prefix(CODEX_NOTIFY_KEY)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        });
    match named {
        Some(line) if line.trim() == CODEX_NOTIFY => Ok(Outcome::Already),
        Some(_) => Ok(Outcome::OwnNotify(config.to_path_buf())),
        None => {
            write_whole(config, &format!("{CODEX_NOTIFY}\n{text}"))?;
            Ok(Outcome::Added(1, 0, config.to_path_buf()))
        }
    }
}

/// What `path` holds, empty where it is not there.
fn read_or_empty(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("{} could not be read: {error}", shown(path))),
    }
}

/// Write `text` to `path` whole: beside it first, then in its place, so a
/// failure leaves the file as it was.
fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    let partial = path.with_extension(PARTIAL_SUFFIX);
    fs::write(&partial, text)
        .and_then(|()| fs::rename(&partial, path))
        .map_err(|error| {
            let _ = fs::remove_file(&partial);
            format!("{} could not be written: {error}", shown(path))
        })
}

/// `path` as a message names it, the home directory as `~`.
fn shown(path: &Path) -> String {
    winter_model::path::abbreviate_home(path)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A home of its own under the temporary directory, gone once the test
    /// is, with the settings folders named made.
    struct Home(PathBuf);

    impl Home {
        fn new(tag: &str, dirs: &[&str]) -> Self {
            let home =
                std::env::temp_dir().join(format!("winter-hooks-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&home);
            for dir in dirs {
                fs::create_dir_all(home.join(dir)).expect("a settings folder");
            }
            Self(home)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_hooks_are_added_once_and_the_user_s_own_are_kept() {
        let home = Home::new("claude", &[CLAUDE_DIR]);
        let settings = home.0.join(CLAUDE_DIR).join(CLAUDE_SETTINGS);
        let own = r#"{
  "model": "opus",
  "hooks": {
    "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard.sh" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }]
  }
}"#;
        fs::write(&settings, own).expect("written");

        let first = install(&home.0).expect("installed");
        assert_eq!(
            first.agents,
            [(Agent::ClaudeCode, Outcome::Added(13, 1, settings.clone()))]
        );
        let written = fs::read_to_string(&settings).expect("read");
        assert!(
            written.find("model") < written.find("hooks"),
            "its keys keep their order"
        );
        let root: Value = serde_json::from_str(&written).expect("JSON");
        assert_eq!(
            root["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "guard.sh"
        );
        assert_eq!(
            root["hooks"]["Stop"].as_array().map(Vec::len),
            Some(1),
            "not twice"
        );
        let working = &root["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"];
        assert_eq!(working, "winter agent report working");
        // A question asked through its tool, matched by the tool's name,
        // beside the user's own hook for another tool.
        let question = &root["hooks"]["PreToolUse"][1];
        assert_eq!(question["matcher"], "AskUserQuestion");
        assert_eq!(
            question["hooks"][0]["command"],
            "winter agent report asking question"
        );
        assert_eq!(
            root["hooks"]["PermissionRequest"][0]["hooks"][0]["command"],
            "winter agent report asking permission"
        );
        // A session started again after `/clear` waits; one a compaction
        // starts mid turn is not heard of.
        let started = &root["hooks"]["SessionStart"][0];
        assert_eq!(started["matcher"], "startup|resume|clear");
        assert_eq!(
            started["hooks"][0]["command"],
            "winter agent report waiting"
        );
        let told = &root["hooks"]["Notification"];
        assert_eq!(told.as_array().map(Vec::len), Some(1), "the outdated gone");
        assert_eq!(told[0]["matcher"], "permission_prompt");

        let again = install(&home.0).expect("installed");
        assert_eq!(again.agents, [(Agent::ClaudeCode, Outcome::Already)]);
    }

    #[test]
    fn test_a_settings_file_winter_cannot_read_is_left_as_it_is() {
        let home = Home::new("broken", &[CLAUDE_DIR]);
        let settings = home.0.join(CLAUDE_DIR).join(CLAUDE_SETTINGS);
        fs::write(&settings, "{ not json").expect("written");
        assert!(install(&home.0).is_err());
        assert_eq!(fs::read_to_string(&settings).expect("read"), "{ not json");
    }

    #[test]
    fn test_codex_gets_winter_s_notify_unless_it_names_its_own() {
        let home = Home::new("codex", &[CODEX_DIR]);
        let config = home.0.join(CODEX_DIR).join(CODEX_CONFIG);
        fs::write(&config, "model = \"o4\"\n\n[tui]\nnotify = true\n").expect("written");
        let first = install(&home.0).expect("installed");
        assert_eq!(
            first.agents,
            [(Agent::Codex, Outcome::Added(1, 0, config.clone()))]
        );
        let written = fs::read_to_string(&config).expect("read");
        assert!(
            written.starts_with(CODEX_NOTIFY),
            "a top-level key, before any table"
        );
        assert_eq!(
            install(&home.0).expect("installed").agents,
            [(Agent::Codex, Outcome::Already)]
        );

        fs::write(&config, "notify = [\"my-notifier\"]\n").expect("written");
        let own = install(&home.0).expect("installed");
        assert_eq!(own.agents, [(Agent::Codex, Outcome::OwnNotify(config))]);
    }

    #[test]
    fn test_nothing_is_made_for_an_agent_never_run() {
        let home = Home::new("none", &[]);
        let installed = install(&home.0).expect("installed");
        assert!(installed.is_empty());
        assert!(!home.0.join(CLAUDE_DIR).exists());
    }
}
