//! Bringing a file Winter reads up to date, once: writing one in Darl 0.0
//! again in 0.1.

use std::path::Path;

use darl::syntax::CURRENT_VERSION as DARL_VERSION;

use super::upgrade::upgrade;

// ========================================================================
// Functions
// ========================================================================

/// Writes the Darl 0.0 file at `path` again in Darl 0.1, once, saying so
/// or why it could not, for a notice; `None` when it is not there or not
/// written in 0.0.
pub(crate) fn migrate(path: &Path) -> Option<String> {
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
