//! What the window's dialogs say and where they open, for the view tree that
//! draws them (`view_tree.rs`): a dialog's title and message, its kind's
//! mark, and the card of the action menu or editor that asked, else the
//! window.

use misty::view::Extent;
use misty::{FontFamily, Paragraph, Rect, Severity, Span, TextSize, ThemeToken};

use crate::render::{InputView, NoticeKind};

// ========================================================================
// Constants
// ========================================================================

/// The title a confirmation without one of its own takes.
const CONFIRM_TITLE: &str = "Confirmation";

/// The title a warning without one of its own takes.
const WARNING_TITLE: &str = "Warning";

/// The title an error without one of its own takes.
const ERROR_TITLE: &str = "Error";

/// The cell height the dialog's sizes below were chosen at; they scale
/// with the window's font from it.
const REFERENCE_CELL_HEIGHT: f32 = 17.0;

/// The room kept between an editor's card and its pane's edges, in pixels
/// at the reference cell height.
const EDGE_ROOM: f32 = 40.0;

/// An editor's card: its share of the pane and its least and most size, in
/// pixels at the reference cell height.
const EDITOR_CARD_WIDTH_SHARE: f32 = 0.6;
const EDITOR_CARD_MIN_W: f32 = 480.0;
const EDITOR_CARD_MAX_W: f32 = 720.0;
const EDITOR_CARD_HEIGHT_SHARE: f32 = 0.4;
const EDITOR_CARD_MIN_H: f32 = 240.0;
const EDITOR_CARD_MAX_H: f32 = 340.0;

/// How wide a report is, an error with its details: room for a
/// command's output, past the short column a question takes.
pub(in crate::window) const REPORT_WIDTH: Extent = Extent::Text(72.0);

/// How big a report's details and note are set, against its message.
const SMALL_PRINT: TextSize = TextSize::Scale(0.9);

// ========================================================================
// Functions
// ========================================================================

/// The title `view`'s dialog takes: its own, a question's label, or its
/// kind's.
pub(in crate::window) fn title_of(view: &InputView) -> &str {
    match &view.title {
        Some(title) => title,
        None if view.input.is_some() => &view.label,
        None => default_title(view.kind),
    }
}

/// The paragraphs under `view`'s title: its message, then what caused it,
/// its details in small type, and its note.
pub(in crate::window) fn body_of(view: &InputView) -> Vec<Paragraph> {
    let message = match &view.title {
        Some(_) => view.label.as_str(),
        None if view.input.is_some() => "",
        None => view.label.as_str(),
    };
    let muted = |text: &str| Span::new(text, ThemeToken::Muted.into()).size(SMALL_PRINT);
    message
        .split("\n\n")
        .filter(|paragraph| !paragraph.trim().is_empty())
        .map(|paragraph| Paragraph::plain(paragraph, ThemeToken::Foreground.into()))
        .chain(
            view.cause
                .iter()
                .map(|cause| Paragraph::plain(cause, ThemeToken::Muted.into())),
        )
        .chain(
            view.detail
                .iter()
                .map(|detail| Paragraph::new().with(muted(detail).family(FontFamily::Monospace))),
        )
        .chain(
            view.note
                .iter()
                .map(|note| Paragraph::new().with(muted(note))),
        )
        .collect()
}

/// The title a dialog of `kind` takes without one of its own.
fn default_title(kind: Option<NoticeKind>) -> &'static str {
    match kind {
        Some(NoticeKind::Error) => ERROR_TITLE,
        Some(NoticeKind::Warning) => WARNING_TITLE,
        Some(NoticeKind::Info | NoticeKind::Progress) | None => CONFIRM_TITLE,
    }
}

/// The mark a dialog of `kind` shows before its title; `None` for a plain
/// question.
pub(in crate::window) fn severity_of(kind: NoticeKind) -> Option<Severity> {
    match kind {
        NoticeKind::Error => Some(Severity::Error),
        NoticeKind::Warning => Some(Severity::Warning),
        NoticeKind::Info => Some(Severity::Info),
        NoticeKind::Progress => None,
    }
}

/// The letter a shortcut written as one character is, which also chooses
/// its button; `None` for a key named in words (`Esc`, `Enter`).
pub(in crate::window) fn single_letter(shortcut: &str) -> Option<char> {
    let mut chars = shortcut.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) => Some(letter),
        _ => None,
    }
}

/// How much bigger than at the reference cell height the window's font is.
fn scale(metrics: misty::CellMetrics) -> f32 {
    metrics.height / REFERENCE_CELL_HEIGHT
}

/// The card `view` opens on: the action menu card that asked, else the editor
/// card in the asking editor's pane; `None` for the window's own questions.
pub(in crate::window) fn card_of(view: &InputView, metrics: misty::CellMetrics) -> Option<Rect> {
    if let Some((x, y, width, height)) = view.card {
        return Some(Rect::new(x, y, width, height));
    }
    let (pane_x, pane_y, pane_w, pane_h) = view.pane?;
    let scale = scale(metrics);
    let length = |pane: f32, share: f32, low: f32, high: f32| {
        (pane * share)
            .clamp(low * scale, high * scale)
            .min((pane - EDGE_ROOM).max(0.0))
            .floor()
    };
    let width = length(
        pane_w,
        EDITOR_CARD_WIDTH_SHARE,
        EDITOR_CARD_MIN_W,
        EDITOR_CARD_MAX_W,
    );
    let height = length(
        pane_h,
        EDITOR_CARD_HEIGHT_SHARE,
        EDITOR_CARD_MIN_H,
        EDITOR_CARD_MAX_H,
    );
    Some(Rect::new(
        (pane_x + (pane_w - width) / 2.0).floor(),
        (pane_y + (pane_h - height) / 2.0).floor(),
        width,
        height,
    ))
}
