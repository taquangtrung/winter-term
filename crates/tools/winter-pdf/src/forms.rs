//! Filling in a PDF's form: its fields, read from the file, and what a
//! click on one asks.

use std::collections::HashMap;

use pdfty::model::{self, FieldKind};
use pdfty::{Dictionary, Object, ObjectId, Store};

use winter_model::editor::{EditorOutcome, PickPlacement, PickRequest, PromptMode, PromptRequest};

use super::annotate::{Edit, Fill};
use super::file::PdfFile;
use super::markup::{many_lines, one_line};
use super::notice::PdfNotice;
use super::{Bounds, HintTo, PdfEditor, Pending};

// ========================================================================
// Constants
// ========================================================================

/// The tag a field's text is asked for under, and its choice.
pub(super) const ASK_FIELD: &str = "field";
pub(super) const CHOOSE_FIELD: &str = "field choice";

/// The state of a check box or radio button that is off.
const OFF: &str = "Off";

/// The state of a check box that names none for being on.
const ON: &str = "Yes";

/// Field flags, `/Ff`: not to be changed; text shown as dots; a combo box
/// that takes typed text too.
const FLAG_READ_ONLY: u32 = 1;
const FLAG_PASSWORD: u32 = 1 << 13;
const FLAG_EDIT: u32 = 1 << 18;

/// The last choice of a combo box that takes text typed in.
const OTHER_VALUE: &str = "Other…";

/// How many parents up a field's name for people is looked for.
const MAX_PARENTS: usize = 32;

// ========================================================================
// Data Structures
// ========================================================================

/// A field of the form.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Its flags, `/Ff`.
    flags: u32,
    kind: FieldKind,
    /// What people call it.
    label: String,
    /// Its full name, which it is set by.
    name: String,
    /// Its choices, or the states that turn its buttons on.
    options: Vec<String>,
    value: Option<String>,
    /// Where it is shown.
    widgets: Vec<Widget>,
}

/// One place a field is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    /// Its box on its page as shown at scale one.
    pub bounds: Bounds,
    /// The state it stands for, for a button.
    on_state: Option<String>,
    pub page: usize,
}

/// A place of a field: the field's index in the form, and the widget's in
/// the field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldPlace {
    pub field: usize,
    pub widget: usize,
}

// ========================================================================
// Field
// ========================================================================

impl Field {
    /// What people call it.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Its places on pages.
    pub fn widgets(&self) -> &[Widget] {
        &self.widgets
    }

    /// Whether it takes a value: a button that only does something and a
    /// signature take none.
    fn is_fillable(&self) -> bool {
        self.flags & FLAG_READ_ONLY == 0
            && !matches!(self.kind, FieldKind::PushButton | FieldKind::Signature)
    }

    /// The value a press on `widget` gives a check box or a radio button;
    /// `None` for one that would change nothing.
    fn pressed_state(&self, widget: usize) -> Option<String> {
        let on = self
            .widgets
            .get(widget)
            .and_then(|widget| widget.on_state.as_deref())
            .or(self.options.first().map(String::as_str))
            .unwrap_or(ON);
        let is_on = self.value.as_deref() == Some(on);
        match (self.kind, is_on) {
            (FieldKind::RadioButton, true) => None,
            (_, true) => Some(OFF.to_string()),
            (_, false) => Some(on.to_string()),
        }
    }
}

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    /// Change the field at `place`, or ask what to: a check box turns over,
    /// a radio button is chosen, a list offers its choices, and text is typed.
    pub(super) fn act_on_field(&mut self, place: FieldPlace) -> EditorOutcome {
        self.pending = Pending::default();
        let Some(field) = self.field(place.field) else {
            return EditorOutcome::Consumed;
        };
        if !field.is_fillable() {
            self.notice = Some(PdfNotice::FieldLocked(field.label));
            return EditorOutcome::Consumed;
        }
        match field.kind {
            FieldKind::CheckBox | FieldKind::RadioButton => {
                match field.pressed_state(place.widget) {
                    Some(state) => self.fill_field(&field, state),
                    None => EditorOutcome::Consumed,
                }
            }
            FieldKind::ComboBox | FieldKind::ListBox if !field.options.is_empty() => {
                let other = (field.flags & FLAG_EDIT != 0).then(|| OTHER_VALUE.to_string());
                self.filling = Some(place.field);
                EditorOutcome::Pick(PickRequest {
                    icons: Vec::new(),
                    items: field.options.into_iter().chain(other).collect(),
                    label: field.label,
                    placeholder: String::new(),
                    placement: PickPlacement::Centered,
                    tag: CHOOSE_FIELD,
                })
            }
            _ => self.ask_field(place.field, field),
        }
    }

    /// The fields in view that take a value, each at each of its places.
    pub(super) fn fields_in_view(&mut self) -> Vec<(usize, Bounds, HintTo)> {
        if let Some(doc) = self.document.as_mut() {
            doc.fields();
        }
        let fields = self.document.iter().flat_map(|doc| doc.read_fields());
        fields
            .enumerate()
            .filter(|(_, field)| field.is_fillable())
            .flat_map(|(index, field)| {
                let places = field.widgets.iter().enumerate();
                places.map(move |(widget, shown)| {
                    let place = FieldPlace {
                        field: index,
                        widget,
                    };
                    (shown.page, shown.bounds, HintTo::Field(place))
                })
            })
            .filter(|(page, bounds, _)| self.in_pane(*page, *bounds).is_some())
            .collect()
    }

    /// Ask for `field`'s text, the text it holds filled in.
    fn ask_field(&mut self, index: usize, field: Field) -> EditorOutcome {
        self.filling = Some(index);
        EditorOutcome::Prompt(PromptRequest {
            initial: one_line(&field.value.unwrap_or_default()),
            label: format!("{}: ", field.label),
            mode: match field.flags & FLAG_PASSWORD {
                0 => PromptMode::Text,
                _ => PromptMode::Secret,
            },
            tag: ASK_FIELD,
        })
    }

    /// The field asked about was answered: set it, or leave it for none.
    pub(super) fn on_field_text(&mut self, answer: Option<String>) -> EditorOutcome {
        let field = self.filling.take().and_then(|index| self.field(index));
        match (field, answer) {
            (Some(field), Some(value)) => self.fill_field(&field, many_lines(&value)),
            _ => EditorOutcome::Consumed,
        }
    }

    /// A choice of the field asked about was made, its last perhaps asking
    /// for any text.
    pub(super) fn on_field_choice(&mut self, answer: Option<String>) -> EditorOutcome {
        let index = self.filling;
        let typed = answer.as_deref() == Some(OTHER_VALUE);
        match index.and_then(|index| Some((index, self.field(index)?))) {
            Some((index, field))
                if typed && !field.options.iter().any(|option| option == OTHER_VALUE) =>
            {
                self.ask_field(index, field)
            }
            _ => self.on_field_text(answer),
        }
    }

    fn fill_field(&mut self, field: &Field, value: String) -> EditorOutcome {
        if field.value.as_deref().unwrap_or_default() == value {
            return EditorOutcome::Consumed;
        }
        let mut pages: Vec<usize> = field.widgets.iter().map(|widget| widget.page).collect();
        pages.dedup();
        self.make_edit(Edit::Fill(Fill {
            name: field.name.clone(),
            pages,
            value,
        }))
    }

    fn field(&mut self, index: usize) -> Option<Field> {
        self.document.as_mut()?.fields().get(index).cloned()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The fields of `pdf`'s form that are shown on a page; none when it has no
/// form.
pub fn read(pdf: &PdfFile) -> Vec<Field> {
    let store = pdf.store();
    let fields = model::form_fields(store).unwrap_or_default();
    if fields.is_empty() {
        return Vec::new();
    }
    let shown: HashMap<ObjectId, (usize, Bounds)> = pdf
        .pages()
        .iter()
        .enumerate()
        .flat_map(|(page, placed)| {
            let listed = model::annotations(store, &placed.page).unwrap_or_default();
            listed.into_iter().filter_map(move |listed| {
                Some((listed.id?, (page, placed.shown_box(listed.rect?))))
            })
        })
        .collect();
    fields
        .into_iter()
        .map(|field| Field {
            flags: field.flags,
            kind: field.kind,
            label: label(store, field.id).unwrap_or_else(|| last_name(&field.name)),
            name: field.name,
            options: field.options,
            value: field.value,
            widgets: field
                .widgets
                .iter()
                .filter_map(|id| {
                    let &(page, bounds) = shown.get(id)?;
                    Some(Widget {
                        bounds,
                        on_state: on_state(store, *id),
                        page,
                    })
                })
                .collect(),
        })
        .filter(|field: &Field| !field.widgets.is_empty())
        .collect()
}

/// The name for people, `/TU`, of the field `id`, or of the nearest field
/// it is part of that has one.
fn label(store: &Store, id: ObjectId) -> Option<String> {
    let mut id = id;
    for _ in 0..MAX_PARENTS {
        let object = store.get(id).ok()?;
        let dictionary = object.as_dict().ok()?;
        if let Ok(Some(name)) = store.get_key(dictionary, b"TU")
            && let Object::String(name) = &*name
        {
            let name = model::decode_text(&name.bytes).trim().to_string();
            return (!name.is_empty()).then_some(name);
        }
        id = dictionary.get(b"Parent")?.as_reference()?;
    }
    None
}

/// The last part of a field's full name, `address.city`.
fn last_name(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).to_string()
}

/// The state that turns the button widget `id` on: the one its appearances
/// name beside `Off`.
fn on_state(store: &Store, id: ObjectId) -> Option<String> {
    let object = store.get(id).ok()?;
    let appearances = store.get_key(object.as_dict().ok()?, b"AP").ok()??;
    let normal = store.get_key(appearances.as_dict().ok()?, b"N").ok()??;
    let normal: &Dictionary = normal.as_dict().ok()?;
    normal
        .iter()
        .map(|(state, _)| String::from_utf8_lossy(state.as_bytes()).into_owned())
        .find(|state| state != OFF)
}
