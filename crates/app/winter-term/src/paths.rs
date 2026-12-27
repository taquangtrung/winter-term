//! Winter's own folders. In this crate's tests each is a folder of the
//! test's own, so that no test reads or writes the user's.

use std::path::PathBuf;

/// The configuration directory: the user's own, except in this crate's
/// tests, which read and write a folder of their own so that no test sees
/// the user's settings and keys, or writes over them.
pub(crate) fn config_dir() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("winter-term-test-config-{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::config_dir()
    }
}

/// Where `name` is kept in the state directory (the session, the
/// workspaces, the extensions' data): the user's own, except in this
/// crate's tests, which keep a folder of their own as they do for the
/// configuration.
pub(crate) fn state_file(name: &str) -> Option<PathBuf> {
    #[cfg(test)]
    {
        let dir =
            std::env::temp_dir().join(format!("winter-term-test-state-{}", std::process::id()));
        Some(dir.join(name))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::state_file(name)
    }
}

/// The data directory, where the user's own files go when they name no
/// other place: the user's own, except in this crate's tests, which keep a
/// folder of their own as they do for the state.
pub(crate) fn data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join(format!("winter-term-test-data-{}", std::process::id())))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::data_dir()
    }
}
