//! Installing an extension from its component, from the palette: the file
//! browser chooses it, a picker shows what it asks to reach, and only once
//! that is allowed is it installed, as `winter extension install` does (see
//! `extensions::manage`). What is installed, and what each may reach, is the
//! Extensions page's (see `editors::extensions`). A change takes effect
//! when Winter next starts.

use std::path::{Path, PathBuf};

use misty::Confirmation;
use winter_model::path::expand_home;

use crate::editors::extensions::ExtensionsPage;
use crate::extensions::manage::{self, Places, Review};

use super::App;
use super::editor::EditorKind;
use super::picker::WindowOutcome;
use super::picker::sources::{BrowserSource, Chooser, Choosing};
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// The directory the installer starts in.
const INSTALL_FROM: &str = "~";

/// What the installer's browser is headed by.
const INSTALL_TITLE: &str = "Install an extension: choose its component";

/// What the install question says before what the component asks, what it
/// says when it asks nothing, and what its yes button says.
const ASKS_HEADING: &str = "Installing it grants:";
const NOTHING_ASKED: &str = "nothing beyond its own directory";
const INSTALL_YES: &str = "Install";

// ========================================================================
// Data Structures
// ========================================================================

/// A step of installing an extension from its component.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum ExtensionRequest {
    /// Install the component reviewed, granting what it asks anew.
    Install(Box<Review>),
    /// Leave the component reviewed uninstalled, by its id.
    Refuse(String),
    /// Read the component at a path, to show what it asks.
    Review(PathBuf),
}

// ========================================================================
// App: installing extensions
// ========================================================================

impl App {
    /// Open the file browser to choose a component to install.
    pub(in crate::window) fn open_extension_installer(&mut self) {
        let chooser = Chooser {
            choose: Box::new(|path| request(ExtensionRequest::Review(path))),
            kind: Choosing::File,
            title: INSTALL_TITLE.to_string(),
        };
        let source = BrowserSource::choosing(expand_home(INSTALL_FROM), chooser);
        self.open_picker(Box::new(source));
    }

    /// Do what a step of the installer asked.
    pub(in crate::window) fn carry_out_extension(&mut self, asked: ExtensionRequest) {
        let Some(places) = Places::user() else {
            self.notify(WindowNotice::NoApprovalStore);
            return;
        };
        let done = match asked {
            ExtensionRequest::Install(review) => self.install_reviewed(*review, &places),
            ExtensionRequest::Refuse(id) => {
                self.notify(WindowNotice::NotInstalled(id.to_string()));
                Ok(())
            }
            ExtensionRequest::Review(path) => self.review_component(&path, &places),
        };
        if let Err(why) = done {
            self.notify(WindowNotice::InstallFailed(why));
        }
    }

    /// Show what the component at `path` asks, to approve, or install it at
    /// once where it asks nothing beyond what was approved before.
    fn review_component(&mut self, path: &Path, places: &Places) -> Result<(), String> {
        let review = manage::review(path, places)?;
        if review.new.is_empty() && review.previous.is_some() {
            return self.install_reviewed(review, places);
        }
        let asked = review_question(&review);
        self.ask_to_install(asked, review);
        Ok(())
    }

    fn install_reviewed(&mut self, review: Review, places: &Places) -> Result<(), String> {
        let id = review.package.id.clone();
        manage::install(review, places)?;
        self.notify(WindowNotice::Installed(id.to_string()));
        // The Extensions page lists it at once.
        if let Some(tab) = self.page_tab(EditorKind::Extensions)
            && let Some(slot) = self.open_tabs.page_mut(&tab)
        {
            slot.page.with_kind_mut(ExtensionsPage::reread);
        }
        Ok(())
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The question asking to install `review`'s component: what it is, then
/// what it asks that was not granted before, its yes installing it.
fn review_question(review: &Review) -> Confirmation {
    let heading = review.package.heading();
    let asks = match review.new.lines() {
        lines if lines.is_empty() => vec![NOTHING_ASKED.to_string()],
        lines => lines,
    };
    let mut paragraphs: Vec<String> = review.package.description.iter().cloned().collect();
    paragraphs.push(format!("{ASKS_HEADING}\n{}", asks.join("\n")));
    Confirmation::new(
        format!("Install {heading}?"),
        paragraphs.join("\n\n"),
        INSTALL_YES,
    )
}

fn request(asked: ExtensionRequest) -> WindowOutcome {
    WindowOutcome::Extension(asked)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::manage::module_with;
    use crate::window::input::overlay::Asker;

    /// A component `notes`, asking to read `~/Notes`, written to fresh
    /// places named `name`, and those places.
    fn component(name: &str) -> (PathBuf, Places) {
        let root =
            std::env::temp_dir().join(format!("winter-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch");
        let file = root.join("notes.wasm");
        let package = "package {\n  id = \"notes\"\n  description = \"Keeps notes\"\n  \
                       permissions { read = [\"~/Notes\"] }\n}";
        std::fs::write(&file, module_with(package)).expect("built");
        let places = Places {
            approvals: root.join("approvals.darl"),
            extensions: root.join("extensions"),
        };
        (file, places)
    }

    #[test]
    fn test_the_install_question_says_what_it_is_and_what_it_grants() {
        let (file, places) = component("question");
        let review = manage::review(&file, &places).expect("reads");
        let asked = review_question(&review);
        assert_eq!(asked.title(), "Install notes (notes)?");
        assert!(
            asked.message().contains("Keeps notes"),
            "{}",
            asked.message()
        );
        assert!(asked.message().contains(ASKS_HEADING));
        assert!(asked.message().contains("~/Notes"), "{}", asked.message());
        assert_eq!(asked.yes(), INSTALL_YES);
        assert!(!asked.is_destructive(), "installing loses nothing");
    }

    #[test]
    fn test_a_component_asking_something_new_is_asked_in_a_dialog_not_a_picker() {
        let (file, places) = component("dialog");
        let mut app = App::new();
        app.review_component(&file, &places).expect("reviewed");
        assert!(app.parts.picker().is_none(), "no list to pick from");
        let then = app.parts.confirm_prompt().map(|prompt| prompt.then.clone());
        assert!(matches!(then, Some(Asker::Install(_))), "{then:?}");
    }
}
