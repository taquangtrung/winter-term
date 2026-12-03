//! Agents whose sessions run apart from the terminal that shows them. Claude
//! Code may run a session in its daemon, under no shell of Winter's, while
//! the terminal runs only a client attached to it; a hook the session runs
//! then descends from no terminal's shell, so its report cannot be matched
//! to a tab by its ancestors. Claude Code writes a file for each of its
//! processes, `<pid>.json` in its sessions folder: the session's names its
//! job (`jobId`), and the client's the job it is attached to
//! (`parkedJobId`), which links the two.
//!
//! The folder is read only once the program names it
//! ([`use_claude_sessions`]), so tests never read the user's own.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

// ========================================================================
// Constants
// ========================================================================

/// The variable Claude Code takes its settings folder from, and the folder
/// under the home directory it uses without it.
const CLAUDE_CONFIG_ENV: &str = "CLAUDE_CONFIG_DIR";
const CLAUDE_DIR: &str = ".claude";

/// The folder of Claude Code's process files, inside its settings folder.
const SESSIONS_DIR: &str = "sessions";

/// The fields naming a session's job, and the job a client is attached to.
const JOB_KEY: &str = "jobId";
const PARKED_JOB_KEY: &str = "parkedJobId";

/// Claude Code's sessions folder, once the program names it.
static CLAUDE_SESSIONS: OnceLock<PathBuf> = OnceLock::new();

// ========================================================================
// Functions
// ========================================================================

/// Read Claude Code's process files from `dir` from now on: called by the
/// program, never by a test.
pub fn use_claude_sessions(dir: PathBuf) {
    let _ = CLAUDE_SESSIONS.set(dir);
}

/// Claude Code's sessions folder for a user whose home is `home`: in the
/// folder its variable names, else in `~/.claude`.
pub fn claude_sessions_dir(home: &Path) -> PathBuf {
    std::env::var_os(CLAUDE_CONFIG_ENV)
        .map_or_else(|| home.join(CLAUDE_DIR), PathBuf::from)
        .join(SESSIONS_DIR)
}

/// The sessions folder the program named, if it did.
pub(crate) fn claude_sessions() -> Option<&'static Path> {
    CLAUDE_SESSIONS.get().map(PathBuf::as_path)
}

/// The job of the Claude Code session among `ancestors`, the processes a
/// report came from, as its file in `dir` names it.
pub(crate) fn session_job(dir: &Path, ancestors: &[u32]) -> Option<String> {
    ancestors.iter().find_map(|pid| field(dir, *pid, JOB_KEY))
}

/// The job the Claude Code client `pid` is attached to, as its file in
/// `dir` names it.
pub(crate) fn parked_job(dir: &Path, pid: u32) -> Option<String> {
    field(dir, pid, PARKED_JOB_KEY)
}

/// The text field `key` of process `pid`'s file in `dir`, if it has one.
fn field(dir: &Path, pid: u32, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(format!("{pid}.json"))).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get(key)?.as_str().map(str::to_string)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_daemon_session_and_its_client_meet_on_one_job() {
        let dir = std::env::temp_dir().join(format!("winter-agent-jobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        std::fs::write(dir.join("200.json"), r#"{"pid":200,"jobId":"ed26ab50"}"#).expect("written");
        std::fs::write(
            dir.join("300.json"),
            r#"{"pid":300,"parkedJobId":"ed26ab50"}"#,
        )
        .expect("written");
        // The hook's shell, the session, its host, the daemon: the session's
        // file names the job, whichever ancestor it is.
        assert_eq!(
            session_job(&dir, &[150, 200, 100, 1]).as_deref(),
            Some("ed26ab50")
        );
        assert_eq!(parked_job(&dir, 300).as_deref(), Some("ed26ab50"));
        assert_eq!(session_job(&dir, &[150, 1]), None, "no session among them");
        assert_eq!(
            parked_job(&dir, 200),
            None,
            "a session is parked on nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
