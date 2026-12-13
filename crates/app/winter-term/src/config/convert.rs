//! Bringing a file Winter reads up to date, once: renaming one from while
//! Darl was called Tydal, and writing one in Darl 0.0 again in 0.1.

use std::path::Path;

use darl::syntax::CURRENT_VERSION as DARL_VERSION;

use super::upgrade::upgrade;

// ========================================================================
// Constants
// ========================================================================

/// The extension Winter's files had while Darl was called Tydal: one is
/// renamed to `.darl` the first time Winter reads it.
pub(crate) const TYDAL_EXTENSION: &str = "tdl";

// ========================================================================
// Functions
// ========================================================================

/// Brings `path` up to date, once. When it is not there, a `.tdl` file of
/// its name, from while Darl was Tydal, is renamed to it. When it is
/// written in Darl 0.0, it is written again in 0.1. Says what was done, or
/// why it could not be, for a notice.
pub(crate) fn migrate(path: &Path) -> Option<String> {
    let renamed = match path.exists() {
        true => None,
        false => rename_tydal(path),
    };
    let upgraded = upgrade_file(path);
    match (renamed, upgraded) {
        (Some(renamed), Some(upgraded)) => Some(format!("{renamed}; {upgraded}")),
        (renamed, upgraded) => renamed.or(upgraded),
    }
}

/// Renames the `.tdl` file of `path`'s name to `path`, saying so; `None`
/// when there is none.
fn rename_tydal(path: &Path) -> Option<String> {
    let tydal = path.with_extension(TYDAL_EXTENSION);
    if !tydal.exists() {
        return None;
    }
    let (from, to) = (file_name(&tydal), file_name(path));
    Some(match std::fs::rename(&tydal, path) {
        Ok(()) => format!("{from} was renamed {to}"),
        Err(error) => format!("{from} could not be renamed {to}: {error}"),
    })
}

/// Writes the Darl 0.0 file at `path` again in Darl 0.1, saying so; `None`
/// when it is not there or not written in 0.0.
fn upgrade_file(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let upgraded = upgrade(&text)?;
    let name = file_name(path);
    Some(match std::fs::write(path, upgraded) {
        Ok(()) => format!("{name} was rewritten for Darl {DARL_VERSION}"),
        Err(error) => format!("{name} could not be rewritten for Darl {DARL_VERSION}: {error}"),
    })
}

/// The last part of `path`, for a notice.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_tydal_file_is_renamed_to_darl() {
        let dir = std::env::temp_dir().join(format!("winter-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tydal, darl) = (dir.join("settings.tdl"), dir.join("settings.darl"));
        std::fs::write(&tydal, "font-size = 13\n").unwrap();
        let said = migrate(&darl);
        let renamed = std::fs::read_to_string(&darl);
        let tydal_left = tydal.exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            said.as_deref(),
            Some("settings.tdl was renamed settings.darl")
        );
        assert_eq!(renamed.unwrap(), "font-size = 13\n");
        assert!(!tydal_left);
    }

    #[test]
    fn test_a_darl_0_0_file_is_rewritten_for_0_1_once_its_comments_kept() {
        let dir = std::env::temp_dir().join(format!("winter-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let darl = dir.join("settings.darl");
        std::fs::write(&darl, "# mine: kept\nfont-size: 13\n").unwrap();
        let said = migrate(&darl);
        let again = migrate(&darl);
        let written = std::fs::read_to_string(&darl);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            said.as_deref(),
            Some("settings.darl was rewritten for Darl 0.1")
        );
        assert_eq!(again, None, "once");
        assert_eq!(written.unwrap(), "# mine: kept\nfont-size = 13\n");
    }
}
