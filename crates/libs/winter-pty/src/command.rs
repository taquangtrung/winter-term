//! The program to start on a terminal: its arguments, its environment
//! (this process's as it was when the builder was made, with the changes
//! asked for since), and the folder it starts in, the home folder where that
//! one is gone. With no program named it is the user's shell, as a login
//! shell on Unix.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

// ========================================================================
// Data Structures
// ========================================================================

/// A program to start on a terminal ([`crate::SlavePty::spawn_command`]).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandBuilder {
    /// The program and its arguments; empty for the user's shell.
    pub(crate) args: Vec<OsString>,
    /// The folder it starts in, if one was asked for.
    pub(crate) cwd: Option<OsString>,
    /// Its environment by name as the system compares names (without case on
    /// Windows): each variable's name as given, and its value.
    pub(crate) envs: BTreeMap<OsString, (OsString, OsString)>,
}

// ========================================================================
// CommandBuilder
// ========================================================================

impl CommandBuilder {
    /// `program`, with no arguments yet, in this process's environment.
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            args: vec![program.as_ref().to_owned()],
            cwd: None,
            envs: base_env(),
        }
    }

    /// The user's shell, as a login shell on Unix, in this process's
    /// environment.
    pub fn new_default_prog() -> Self {
        Self {
            args: Vec::new(),
            cwd: None,
            envs: base_env(),
        }
    }

    /// Whether it starts the user's shell rather than a program it names.
    pub fn is_default_prog(&self) -> bool {
        self.args.is_empty()
    }

    /// The program and its arguments; empty for the user's shell.
    pub fn get_argv(&self) -> &[OsString] {
        &self.args
    }

    /// Add `arg` to its arguments.
    pub fn arg(&mut self, arg: impl AsRef<OsStr>) {
        self.args.push(arg.as_ref().to_owned());
    }

    /// Add each of `args` to its arguments.
    pub fn args<I, S>(&mut self, args: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
    }

    /// Set the variable `key` to `value` in its environment.
    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
        let key = key.as_ref().to_owned();
        self.envs
            .insert(env_key(&key), (key, value.as_ref().to_owned()));
    }

    /// Take the variable `key` out of its environment.
    pub fn env_remove(&mut self, key: impl AsRef<OsStr>) {
        self.envs.remove(&env_key(key.as_ref()));
    }

    /// The value of the variable `key` in its environment, if it is set.
    pub fn get_env(&self, key: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.envs
            .get(&env_key(key.as_ref()))
            .map(|(_, value)| value.as_os_str())
    }

    /// Start it in `dir`.
    pub fn cwd(&mut self, dir: impl AsRef<OsStr>) {
        self.cwd = Some(dir.as_ref().to_owned());
    }

    /// Each variable of its environment, by its name as given, and its value.
    pub(crate) fn environment(&self) -> impl Iterator<Item = (&OsStr, &OsStr)> {
        self.envs
            .values()
            .map(|(key, value)| (key.as_os_str(), value.as_os_str()))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// This process's environment, as a new builder starts from it.
fn base_env() -> BTreeMap<OsString, (OsString, OsString)> {
    std::env::vars_os()
        .map(|(key, value)| (env_key(&key), (key, value)))
        .collect()
}

/// `key` as the system compares variable names: as it is on Unix, and
/// without case on Windows, where `Path` and `PATH` are one variable.
fn env_key(key: &OsStr) -> OsString {
    match cfg!(windows) {
        true => key
            .to_str()
            .map_or_else(|| key.to_owned(), |key| key.to_lowercase().into()),
        false => key.to_owned(),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_builder_starts_from_this_environment_and_changes_it() {
        let mut command = CommandBuilder::new("ls");
        let path = std::env::var_os("PATH");
        assert_eq!(command.get_env("PATH").map(OsStr::to_owned), path);
        command.env("WINTER_PTY_TEST", "1");
        assert_eq!(command.get_env("WINTER_PTY_TEST"), Some(OsStr::new("1")));
        command.env_remove("WINTER_PTY_TEST");
        assert_eq!(command.get_env("WINTER_PTY_TEST"), None);
        command.args(["-l", "-a"]);
        assert_eq!(command.get_argv(), ["ls", "-l", "-a"]);
        assert!(!command.is_default_prog());
        assert!(CommandBuilder::new_default_prog().is_default_prog());
    }
}
