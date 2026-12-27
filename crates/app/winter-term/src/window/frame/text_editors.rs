//! The text tabs, drawn by Cherry's `EditorView` in their panes in
//! the terminal's font: the frame leaves a text tab's body to it, the
//! highlighter's styles resolved against Winter's theme. The pointer over
//! a text tab and an input method's text while one has the focus go to
//! its view straight from misty; keys come through the window's dispatch.

use std::time::Instant;

use misty::grid::Attributes;
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::{Element, EventCx, Frame, Input, Point, Rect, Rgb};
use winter_emulator::{Color, Style};
use winter_model::layout::TabId;
use winter_text::{HighlightStyle, TextEditor};

use crate::render::Theme;
use crate::window::App;
use crate::window::frame::frame_grid::span_style;
use crate::window::frame::view_tree::WindowPart;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the text tabs' layer.
const TEXT_EDITORS_NAME: &str = "Text Editors";

// ========================================================================
// App: the text tabs Cherry draws
// ========================================================================

impl App {
    /// The text tabs the panes show, as a layer of the window's tree; the
    /// window hands them the pointer.
    pub(in crate::window) fn text_editors_layer(&self) -> Option<Layer<'_, App>> {
        if self.shown_text_editors().is_empty() {
            return None;
        }
        let texts = canvas(|frame, _, _| self.draw_text_editors(frame)).name(TEXT_EDITORS_NAME);
        Some(overlay(
            Element::from(texts).app_region(WindowPart::TextEditors.key()),
        ))
    }

    /// Draw every text tab a pane shows over `frame`, in its pane's body.
    fn draw_text_editors(&self, frame: &mut Frame) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let theme = renderer.misty_theme();
        let styles = highlight_styles(renderer.theme());
        let font = renderer.grid_font();
        // The cursor is solid only in the focused pane of a focused window.
        let keyboard = self.active_pane().filter(|_| self.input.focus.window);
        for (tab, body) in self.shown_text_editors() {
            let focused = keyboard == Some(tab);
            // The view's scrollbar runs up to the separator, not under it.
            let body = self.scrollbar_room(tab, body);
            let Some(mut page) = self.open_tabs.page_to_draw(&tab) else {
                continue;
            };
            page.with_kind_mut(|text: &mut TextEditor| {
                text.draw(frame, body, theme, &font, styles.clone(), focused);
            });
        }
    }

    /// Whether `point` is over the scrollbar of a text tab a pane shows,
    /// which wins over a split's resize zone, as a terminal's does.
    pub(in crate::window) fn over_text_scrollbar(&self, point: Point) -> bool {
        self.shown_text_editors().into_iter().any(|(tab, body)| {
            body.contains(point)
                && self.open_tabs.page(&tab).is_some_and(|slot| {
                    slot.page
                        .with_kind(|text: &TextEditor| text.is_over_scrollbar(point))
                        .unwrap_or(false)
                })
        })
    }

    /// When a text tab shown next needs drawing for its scroll's glide.
    pub(in crate::window) fn text_editors_deadline(&self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.shown_text_editors()
            .into_iter()
            .filter_map(|(tab, _)| {
                let slot = self.open_tabs.page(&tab)?;
                slot.page.with_kind(|text: &TextEditor| text.glide(cx))?
            })
            .min()
    }

    /// Hand `input` to a text tab's view: the pointer while over its body,
    /// an input method's text while it has the focus. Whether it took it;
    /// what it asks of the window is carried out at once.
    pub(in crate::window) fn offer_to_text_editors(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let focused = self.active_pane();
        let shown = self.shown_text_editors();
        if let Input::PointerMoved(_) | Input::PointerLeft = input {
            self.hover_text_editors(&shown, focused, input, cx);
        }
        // Scrollbar and divider drags belong to the window, never to the text.
        let dragging =
            self.dragged_scrollbar().is_some() || self.input.pointer.divider_drag.is_some();
        let viewport = self.viewport_rect();
        let on_scrollbar = |tab: TabId, x: f32, y: f32| self.scrollbar_at(x, y) == Some(tab);
        let target = shown.into_iter().find(|(tab, body)| match input {
            _ if dragging && !matches!(input, Input::Ime(_)) => false,
            Input::Ime(_) => focused == Some(*tab),
            Input::PointerButton(button) => {
                let at = button.position;
                let on_divider = button.pressed
                    && self.layout().divider_at(at.x, at.y, viewport).is_some()
                    && !self.over_text_scrollbar(at);
                body.contains(at) && !on_scrollbar(*tab, at.x, at.y) && !on_divider
            }
            Input::Wheel(wheel) => body.contains(wheel.position),
            Input::PointerMoved(_) => focused == Some(*tab),
            _ => false,
        });
        let Some((tab, _)) = target else {
            return false;
        };
        let outcome = self.open_tabs.page_mut(&tab).and_then(|slot| {
            slot.page
                .with_kind_mut(|text: &mut TextEditor| text.handle_input(input, cx))
        });
        let Some(outcome) = outcome else {
            return false;
        };
        if outcome == winter_model::editor::EditorOutcome::Ignored {
            return false;
        }
        if matches!(input, Input::PointerButton(button) if button.pressed) {
            self.set_focus(tab);
        }
        self.act_on_editor_outcome(tab, outcome);
        self.dirty = true;
        // The pointer moving is still Winter's, for its hovers.
        !matches!(input, Input::PointerMoved(_))
    }

    /// Hand the pointer moving, or leaving the window, to a text tab it is
    /// over that has no focus (the focused one hears every move, for its
    /// drags), for its gutter's tooltips; and tell the one it left.
    fn hover_text_editors(
        &mut self,
        shown: &[(TabId, Rect)],
        focused: Option<TabId>,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) {
        let over = match input {
            Input::PointerMoved(point) => shown
                .iter()
                .find(|(_, body)| body.contains(*point))
                .map(|(tab, _)| *tab),
            _ => None,
        };
        let left = std::mem::replace(&mut self.input.pointer.over_text, over);
        let told = |app: &mut Self, tab: TabId, input: &Input, cx: &mut EventCx<'_>| {
            if let Some(slot) = app.open_tabs.page_mut(&tab) {
                slot.page
                    .with_kind_mut(|text: &mut TextEditor| text.handle_input(input, cx));
            }
        };
        if let Some(left) = left.filter(|left| Some(*left) != over && Some(*left) != focused) {
            told(self, left, &Input::PointerLeft, cx);
        }
        if let Some(over) = over.filter(|over| Some(*over) != focused) {
            told(self, over, input, cx);
        }
    }

    /// The text tabs a pane shows, each with the body it is drawn in.
    pub(in crate::window) fn shown_text_editors(&self) -> Vec<(TabId, Rect)> {
        self.pane_rects()
            .into_iter()
            .filter(|(tab, _)| {
                self.open_tabs
                    .page(tab)
                    .is_some_and(|slot| slot.page.with_kind(|_: &TextEditor| ()).is_some())
            })
            .collect()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How each style the highlighter numbered is drawn under `theme`, by its
/// number: its colors and weight as the window colors a run of source.
pub(in crate::window) fn highlight_styles(theme: &Theme) -> Vec<HighlightStyle> {
    winter_syntax::highlight_styles()
        .into_iter()
        .map(|style| highlight_style(&span_style(style, theme), theme))
        .collect()
}

/// `style`, a cell's as the window resolves a run, as a highlight style.
fn highlight_style(style: &Style, theme: &Theme) -> HighlightStyle {
    let flags = [
        (style.bold, Attributes::BOLD),
        (style.italic, Attributes::ITALIC),
        (style.faint, Attributes::DIM),
        (style.strikethrough, Attributes::STRIKETHROUGH),
    ];
    let attributes = flags
        .into_iter()
        .filter(|(set, _)| *set)
        .fold(Attributes::NONE, |all, (_, flag)| all | flag);
    HighlightStyle {
        attributes,
        background: rgb_of(style.background, theme),
        foreground: rgb_of(style.foreground, theme),
    }
}

/// `color` as an RGB color, an indexed one from `theme`'s palette; `None`
/// for the default.
fn rgb_of(color: Color, theme: &Theme) -> Option<Rgb> {
    match color {
        Color::Default => None,
        Color::Indexed(index) => theme
            .ansi
            .get(usize::from(index))
            .map(|c| Rgb::new(c.r, c.g, c.b)),
        Color::Rgb(c) => Some(Rgb::new(c.r, c.g, c.b)),
    }
}
