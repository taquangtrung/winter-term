//! The filter a System page lists by: a field on its header line, borderless,
//! that narrows the list as it is typed into. Empty, it says how many rows
//! the page lists, as the header has no count of its own; holding text, how
//! many it keeps. The page's key (`/`) gives it the keyboard; `Enter`
//! and `Esc` hand the keys back to the list, keeping what is typed.

use misty::view::{Extent, text_field};
use misty::{Element, EventCx, Input};
use winter_model::editor::OwnView;
use winter_model::modal::{EditMode, EditorStatus};

// ========================================================================
// Constants
// ========================================================================

/// The filter field's id, for the page to give it the keyboard.
const FILTER_ID: &str = "monitor.filter";

/// What the filter field shows before anything is typed.
const PLACEHOLDER: &str = "Filter";

/// How wide the filter field is, in cells.
const FILTER_COLS: f32 = 40.0;

// ========================================================================
// Data Structures
// ========================================================================

/// What a page's filter holds: its text, whether the keys are in it, and
/// what the page asks of its field's keyboard.
#[derive(Debug, Default)]
pub struct HeaderFilter {
    /// What the field asks of the view's keyboard, until the page does it:
    /// `true` to give it the keyboard, `false` to take it away.
    asked: Option<bool>,
    /// The key that reaches it, shown at its right end while it is empty.
    hint: String,
    /// Whether a pointer press may have put the keys in it or taken them
    /// away, as the next frame drawn says.
    pressed: bool,
    /// What is typed.
    text: String,
    /// Whether the keys go to the field.
    typing: bool,
}

// ========================================================================
// HeaderFilter
// ========================================================================

impl HeaderFilter {
    /// An empty filter reached by `hint`, the key that gives it the keys.
    pub fn new(hint: String) -> Self {
        Self {
            hint,
            ..Self::default()
        }
    }

    /// What is typed, trimmed.
    pub fn text(&self) -> &str {
        self.text.trim()
    }

    /// Whether nothing is typed.
    pub fn is_empty(&self) -> bool {
        self.text().is_empty()
    }

    /// Whether the keys go to the field.
    pub fn typing(&self) -> bool {
        self.typing
    }

    /// Put the keys in the field.
    pub fn enter(&mut self) {
        self.typing = true;
        self.asked = Some(true);
    }

    /// Hand the keys back to the list, keeping what is typed.
    pub fn leave(&mut self) {
        self.typing = false;
        self.asked = Some(false);
    }

    /// Take `text` as what is typed.
    pub fn set(&mut self, text: String) {
        self.text = text;
    }

    /// Let go of what is typed.
    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// What the status bar says of the page: Insert while the keys go to
    /// the field, else no mode, as a System page has none of its own.
    pub fn status(&self) -> EditorStatus {
        EditorStatus {
            mode: self.typing.then_some(EditMode::Insert),
            segments: Vec::new(),
        }
    }

    /// The field, saying `total`, what the page lists, while empty and
    /// `count` while it holds text: what is typed set through `of` with
    /// `changed` run after it, `Enter` and `Esc` leaving it. `total` is
    /// `None` while the page has read nothing yet.
    pub fn field<'a, A: 'static>(
        &'a self,
        total: Option<String>,
        count: String,
        of: fn(&mut A) -> &mut HeaderFilter,
        changed: fn(&mut A),
    ) -> Element<'a, A> {
        let field = text_field(&self.text)
            .search()
            .borderless()
            .placeholder(match total {
                Some(total) => format!("{PLACEHOLDER} {total}"),
                None => PLACEHOLDER.to_string(),
            })
            .hint(&self.hint)
            .status(count)
            .on_change(move |page: &mut A, typed| {
                of(page).set(typed);
                changed(page);
            })
            .on_submit(move |page: &mut A| of(page).leave())
            .on_cancel(move |page: &mut A| of(page).leave());
        Element::from(field)
            .id(FILTER_ID)
            .width(Extent::Text(FILTER_COLS))
            .shrink(0.0)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Hand `input` to the view of `page`, whose filter `of` gives: the
/// pointer always, keys only while they go to the filter field. Whether
/// the view used it.
pub fn filter_input<P: OwnView>(
    page: &mut P,
    input: &Input,
    cx: &mut EventCx<'_>,
    of: fn(&mut P) -> &mut HeaderFilter,
) -> bool {
    let used = match input {
        Input::Key(_) | Input::KeyReleased(_) | Input::Ime(_) => {
            of(page).typing() && page.own_view_typed(input, cx)
        }
        _ => {
            if let Input::PointerButton(button) = input
                && button.pressed
            {
                of(page).pressed = true;
            }
            page.own_view_input(input, cx)
        }
    };
    sync_filter(page, of);
    used
}

/// Give the filter field of `page` the keyboard or take it away, as its
/// filter last asked.
pub fn sync_filter<P: OwnView>(page: &mut P, of: fn(&mut P) -> &mut HeaderFilter) {
    match of(page).asked.take() {
        Some(true) => page.view_slot().focus(FILTER_ID),
        Some(false) => page.view_slot().blur(),
        None => {}
    }
}

/// Draw the view of `page`, then, after a press, follow where its keyboard
/// went: into the filter field, or away from it.
pub fn draw_filtered<P: OwnView>(
    page: &mut P,
    (frame, area, theme): (&mut misty::Frame, misty::Rect, &misty::Theme),
    of: fn(&mut P) -> &mut HeaderFilter,
) {
    page.draw_own_view(frame, area, theme);
    if std::mem::take(&mut of(page).pressed) {
        let typing = page.view_slot().typing();
        of(page).typing = typing;
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_entering_and_leaving_ask_for_the_keyboard_and_keep_the_text() {
        let mut filter = HeaderFilter::new("f".to_string());
        filter.text = " ssh ".to_string();
        filter.enter();
        assert!(filter.typing());
        assert_eq!(filter.status().mode, Some(EditMode::Insert));
        assert_eq!(filter.asked, Some(true));
        filter.leave();
        assert!(!filter.typing());
        assert_eq!(filter.status().mode, None);
        assert_eq!(filter.asked, Some(false));
        assert_eq!(filter.text(), "ssh", "kept, trimmed");
        filter.clear();
        assert!(filter.is_empty());
    }
}
