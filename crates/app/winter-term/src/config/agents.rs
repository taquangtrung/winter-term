//! The `agent` entries of `settings.darl`'s `agents` block, one block each
//! (`agent.aider { command = "aider" }`): read entry by entry, so one that
//! cannot be read is left out and said of rather than refusing the file;
//! merged over the built-in agents by name, those named first; and written
//! back as given.

use darl::value::Value;
use serde::Deserialize;

use super::schema::{darl_key, darl_string};
use super::{AgentKind, AgentSetting};
use winter_model::darl_file::{deserialize, member, members};

// ========================================================================
// Constants
// ========================================================================

/// The block the agents are listed in, and the node naming each.
pub(super) const AGENTS_BLOCK: &str = "agents";
const AGENT_NODE: &str = "agent";

/// The fields an `agent` entry may set.
const COMMAND_FIELD: &str = "command";
const RESUME_FIELD: &str = "resume";

// ========================================================================
// Data Structures
// ========================================================================

/// An `agent` entry as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentEntry {
    command: Option<String>,
    resume: Option<String>,
}

// ========================================================================
// Functions
// ========================================================================

/// The `agent` entries of `root`'s `agents` block, read from `text`, and
/// what to say of those that cannot be read, which are left out.
pub(super) fn read_agents(root: &Value, text: &str) -> (Vec<AgentSetting>, Vec<String>) {
    let mut settings = Vec::new();
    let mut slips = Vec::new();
    let entries = member(root, AGENTS_BLOCK).and_then(|block| member(block, AGENT_NODE));
    for (name, entry) in entries.map(members).unwrap_or_default() {
        match read_agent(name, &entry.value, text) {
            Ok(setting) => settings.push(setting),
            Err(slip) => slips.push(slip),
        }
    }
    (settings, slips)
}

/// Every agent in `base`, with `written` taken over those it names and the
/// new ones it gives added, those it names first in its order.
pub(super) fn merge_agents(base: &[AgentKind], written: &[AgentSetting]) -> Vec<AgentKind> {
    let mut agents: Vec<AgentKind> = written
        .iter()
        .map(|setting| {
            let mut agent = base
                .iter()
                .find(|agent| agent.name == setting.name)
                .cloned()
                .unwrap_or_else(|| AgentKind {
                    command: setting.name.clone(),
                    name: setting.name.clone(),
                    resume: None,
                });
            if let Some(command) = &setting.command {
                agent.command = command.clone();
            }
            if let Some(resume) = &setting.resume {
                agent.resume = Some(resume.clone());
            }
            agent
        })
        .collect();
    let named = |agent: &&AgentKind| written.iter().any(|setting| setting.name == agent.name);
    agents.extend(base.iter().filter(|agent| !named(agent)).cloned());
    agents
}

/// The `agents` block for `stop_on_quit`, `worktrees`, and `written`, or
/// nothing when all are as built in, so a file that never named an agent
/// gets no block.
pub(super) fn write_agents(
    stop_on_quit: bool,
    worktrees: Option<&str>,
    written: &[AgentSetting],
) -> String {
    if !stop_on_quit && worktrees.is_none() && written.is_empty() {
        return String::new();
    }
    let mut out = format!("{AGENTS_BLOCK} {{\n");
    if stop_on_quit {
        out.push_str("  stop-on-quit = true\n");
    }
    if let Some(worktrees) = worktrees {
        out.push_str(&format!("  worktrees = {}\n", darl_string(worktrees)));
    }
    for setting in written {
        let mut fields = String::new();
        for (field, value) in [
            (COMMAND_FIELD, &setting.command),
            (RESUME_FIELD, &setting.resume),
        ] {
            if let Some(value) = value {
                fields.push_str(&format!("    {field} = {}\n", darl_string(value)));
            }
        }
        let name = darl_key(&setting.name);
        match fields.is_empty() {
            true => out.push_str(&format!("  {AGENT_NODE}.{name} {{}}\n")),
            false => out.push_str(&format!("  {AGENT_NODE}.{name} {{\n{fields}  }}\n")),
        }
    }
    out.push_str("}\n");
    out
}

/// The entry of agent `name` read, or what to say of why it cannot be.
fn read_agent(name: &str, entry: &Value, text: &str) -> Result<AgentSetting, String> {
    let entry: AgentEntry =
        deserialize(entry, text).map_err(|problem| format!("agent {name}: {}", problem.message))?;
    let blank = |field: &str| format!("agent {name}'s {field} takes one line in quotes");
    for (field, value) in [
        (COMMAND_FIELD, &entry.command),
        (RESUME_FIELD, &entry.resume),
    ] {
        if value
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            return Err(blank(field));
        }
    }
    Ok(AgentSetting {
        command: entry.command,
        name: name.to_string(),
        resume: entry.resume,
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// The agents `text` writes, and what is said of those it cannot.
    fn read(text: &str) -> (Vec<AgentSetting>, Vec<String>) {
        let root = winter_model::darl_file::read(text).expect("the text parses");
        read_agents(&root, text)
    }

    fn kind(name: &str, command: &str, resume: Option<&str>) -> AgentKind {
        AgentKind {
            command: command.to_string(),
            name: name.to_string(),
            resume: resume.map(str::to_string),
        }
    }

    #[test]
    fn test_entries_change_built_in_agents_add_new_ones_and_come_first() {
        let text = r#"agents {
  agent.aider { command = "aider --no-auto-commits" }
  agent.claude { resume = "claude -c" }
  agent.broken { colour = "red" }
  agent.blank { command = " " }
}"#;
        let (written, slips) = read(text);
        assert_eq!(slips.len(), 2, "{slips:?}");
        let base = [
            kind("claude", "claude", Some("claude --continue")),
            kind("gemini", "gemini", None),
        ];
        let merged = merge_agents(&base, &written);
        assert_eq!(
            merged,
            [
                kind("aider", "aider --no-auto-commits", None),
                kind("claude", "claude", Some("claude -c")),
                kind("gemini", "gemini", None),
            ]
        );
    }

    #[test]
    fn test_the_block_written_reads_back_as_written_and_is_left_out_when_unset() {
        assert_eq!(write_agents(false, None, &[]), "", "nothing to say");
        let written = vec![
            AgentSetting {
                command: Some("aider".to_string()),
                name: "aider".to_string(),
                resume: None,
            },
            AgentSetting {
                name: "claude".to_string(),
                ..AgentSetting::default()
            },
        ];
        let text = write_agents(true, Some("../wt/{repo}"), &written);
        assert!(text.contains("stop-on-quit = true"), "{text}");
        assert_eq!(read(&text), (written, Vec::new()), "{text}");
        assert!(text.contains("worktrees = \"../wt/{repo}\""), "{text}");
    }
}
