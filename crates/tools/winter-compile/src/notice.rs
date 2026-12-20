//! What a build's tab tells the user, kept typed until the window takes it,
//! so the wording is decided in one `match`.

use std::path::PathBuf;

use winter_model::editor::Notice;
use winter_model::notice::SearchMiss;

// ========================================================================
// Data Structures
// ========================================================================

/// What the Compile page says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CompileNotice {
    /// The build ended badly, by its name, how it ended, and what it found.
    BuildFailed(BuildEnd),
    /// The build finished, by its name and what it found.
    BuildFinished(BuildEnd),
    /// The build was stopped, by its name.
    BuildStopped(String),
    /// The page shows only errors and warnings (`true`) or all the output.
    ErrorsOnly(bool),
    /// No build is running.
    NoBuild,
    /// The line under the cursor names no error.
    NoErrorHere,
    /// Stepping found no more errors.
    NoMoreErrors,
    /// The build makes no PDF.
    NoPdf,
    /// The build's PDF is not written yet.
    NoPdfYet(PathBuf),
    /// A place the build named is no file.
    NoSuchFile(PathBuf),
    /// The build is not taking input.
    NotTakingInput,
    /// The build pointed at nothing, while it runs (`true`) or once done.
    PointedAtNothing(bool),
    /// A search over the output that moved nowhere.
    Search(SearchMiss),
    /// The build is being stopped.
    Stopping,
    /// Stepping opened a place the build named.
    Walked(Walked),
}

/// How a build ended, as its report names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BuildEnd {
    /// The errors and warnings found, as the page counts them.
    pub(crate) counts: String,
    /// How it ended, as the page says it (`failed with exit code 1 after
    /// 2.0s`).
    pub(crate) how: String,
    /// The build's name.
    pub(crate) name: String,
}

/// A place the build named, opened by stepping.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Walked {
    /// Which, from 0.
    pub(crate) at: usize,
    /// How many places there are.
    pub(crate) count: usize,
    /// The place, as `file:line:column`.
    pub(crate) reference: String,
}

// ========================================================================
// CompileNotice
// ========================================================================

impl CompileNotice {
    /// The notice the status bar shows: the one place its wording and
    /// severity are decided.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::BuildFailed(BuildEnd { counts, how, name }) => {
                Notice::error(format!("{name}: {how} ({counts})"))
            }
            Self::BuildFinished(BuildEnd { counts, name, .. }) => {
                Notice::info(format!("{name}: finished ({counts})"))
            }
            Self::BuildStopped(name) => Notice::info(format!("{name}: stopped")),
            Self::ErrorsOnly(true) => Notice::info("showing only errors and warnings"),
            Self::ErrorsOnly(false) => Notice::info("showing all the output"),
            Self::NoBuild => Notice::info("no build is running"),
            Self::NoErrorHere => Notice::info("no error on this line"),
            Self::NoMoreErrors => Notice::info("no more errors"),
            Self::NoPdf => Notice::refusal("this build makes no PDF"),
            Self::NoPdfYet(pdf) => Notice::refusal(format!("no PDF yet: {}", pdf.display())),
            Self::NoSuchFile(file) => Notice::refusal(format!("no such file: {}", file.display())),
            Self::NotTakingInput => Notice::refusal("the build is not taking input"),
            Self::PointedAtNothing(true) => Notice::refusal("the build has pointed at nothing yet"),
            Self::PointedAtNothing(false) => Notice::refusal("the build pointed at nothing"),
            Self::Search(miss) => miss.into_notice(),
            Self::Stopping => Notice::info("stopping the build"),
            Self::Walked(Walked {
                at,
                count,
                reference,
            }) => Notice::info(format!("{} of {count}: {reference}", at + 1)),
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_notice_keeps_winter_s_wording_rules() {
        let end = || BuildEnd {
            counts: "1 error, 0 warnings".to_string(),
            how: "failed with exit code 1 after 2.0s".to_string(),
            name: "cargo build".to_string(),
        };
        let compile = [
            CompileNotice::BuildFailed(end()),
            CompileNotice::BuildFinished(end()),
            CompileNotice::BuildStopped("cargo build".to_string()),
            CompileNotice::ErrorsOnly(true),
            CompileNotice::ErrorsOnly(false),
            CompileNotice::NoBuild,
            CompileNotice::NoErrorHere,
            CompileNotice::NoMoreErrors,
            CompileNotice::NoPdf,
            CompileNotice::NoPdfYet(PathBuf::from("a.pdf")),
            CompileNotice::NoSuchFile(PathBuf::from("a.rs")),
            CompileNotice::NotTakingInput,
            CompileNotice::PointedAtNothing(true),
            CompileNotice::PointedAtNothing(false),
            CompileNotice::Stopping,
            CompileNotice::Walked(Walked {
                at: 0,
                count: 2,
                reference: "a.rs:1:1".to_string(),
            }),
        ];
        for notice in compile.map(CompileNotice::into_notice) {
            let text = &notice.text;
            assert!(!text.is_empty(), "{notice:?} says nothing");
            assert!(
                !text.contains("..."),
                "{notice:?} writes `...`, not `…`: {text}"
            );
            assert!(!text.ends_with('.'), "{notice:?} ends in a period: {text}");
        }
    }
}
