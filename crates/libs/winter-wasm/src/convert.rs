//! The extension API's types, carried across to a component and back.

use winter_ext_api::{
    CompletionItem, CompletionRequest, Completions, Diagnostic, Document, Event, FetchError,
    Fetched, Field, HeaderItem, HeaderPlace, Icon, InlineAnswer, InlineEdit, InlineKind, InlineOffer,
    InlineRequest, Install, Line, PathStep, PickerEvent, PickerRow, PickerSpec, Platform, Ran,
    Request, RunError, ServerSaid, ServerSpec, SettingValue, Severity, Status, Styled,
    TextPosition, TextRange, Tone, ViewHeader, ViewKey,
};

use super::bindings::winter::extension::types;

// ========================================================================
// Functions
// ========================================================================

pub(super) fn to_completions(completions: types::Completions) -> Completions {
    let items = completions
        .items
        .into_iter()
        .map(|item| {
            let offered = CompletionItem::new(item.label, item.insert);
            match item.detail {
                Some(detail) => offered.with_detail(detail),
                None => offered,
            }
        })
        .collect();
    Completions::new(completions.start, items)
}

pub(super) fn to_diagnostic(diagnostic: types::Diagnostic) -> Diagnostic {
    let severity = match diagnostic.severity {
        types::Severity::Error => Severity::Error,
        types::Severity::Hint => Severity::Hint,
        types::Severity::Info => Severity::Info,
        types::Severity::Warning => Severity::Warning,
    };
    let columns = diagnostic.start..diagnostic.end;
    Diagnostic::new(severity, diagnostic.message, diagnostic.line, columns)
}

pub(super) fn to_line(line: types::Line) -> Line {
    line.into_iter()
        .map(|styled| Styled::new(to_tone(styled.tone), styled.text))
        .collect()
}

fn to_tone(tone: types::Tone) -> Tone {
    match tone {
        types::Tone::Accent => Tone::Accent,
        types::Tone::Dim => Tone::Dim,
        types::Tone::Error => Tone::Error,
        types::Tone::Heading => Tone::Heading,
        types::Tone::Info => Tone::Info,
        types::Tone::Normal => Tone::Normal,
        types::Tone::Warning => Tone::Warning,
    }
}

pub(super) fn to_view_header(header: types::ViewHeader) -> ViewHeader {
    let items = |items: Vec<types::HeaderItem>| items.into_iter().map(to_header_item).collect();
    let path = header.path.into_iter().map(to_path_step).collect();
    let view = ViewHeader::new(path, items(header.summary), items(header.controls));
    match header.title {
        Some(title) => view.with_title(title),
        None => view,
    }
}

fn to_path_step(step: types::PathStep) -> PathStep {
    let places = step
        .places
        .into_iter()
        .map(|place| HeaderPlace::new(place.name, place.action, place.current))
        .collect();
    PathStep::listing(step.name, places)
}

fn to_header_item(item: types::HeaderItem) -> HeaderItem {
    let mut built = HeaderItem::label(item.text, to_tone(item.tone));
    built.action = item.action;
    built.chosen = item.chosen;
    built.tooltip = item.tooltip;
    built
}

pub(super) fn to_picker_spec(spec: types::PickerSpec) -> PickerSpec {
    let rows = spec.rows.into_iter().map(to_picker_row).collect();
    let mut made = PickerSpec::new(spec.title).with_rows(rows);
    if spec.streamed {
        made = made.streamed();
    }
    match spec.hears_query {
        true => made.hearing_query(),
        false => made,
    }
}

pub(super) fn to_field(field: types::Field) -> Field {
    match field.kind {
        types::FieldKind::Choice(choice) => Field::choice(
            field.label,
            choice.options,
            usize::try_from(choice.chosen).unwrap_or(usize::MAX),
        ),
        types::FieldKind::Text(value) => Field::text(field.label, value),
    }
}

pub(super) fn to_picker_row(row: types::PickerRow) -> PickerRow {
    let mut made = PickerRow::new(row.label);
    if let Some(description) = row.description {
        made = made.with_description(description);
    }
    if let Some(detail) = row.detail {
        made = made.with_detail(detail);
    }
    if let Some(file) = row.file {
        made = made.with_file(file);
    }
    if let Some(icon) = row.icon {
        made = made.with_icon(to_icon(icon));
    }
    if let Some(preview) = row.preview {
        made = made.with_preview(preview);
    }
    row.actions.into_iter().fold(made, |made, action| {
        made.with_action(action.id, action.title)
    })
}

/// How a component's contribution is drawn, as Winter takes it.
pub(super) fn to_icon(icon: types::Icon) -> Icon {
    match icon {
        types::Icon::File(name) => Icon::File(name),
        types::Icon::Named(name) => Icon::Named(name),
        types::Icon::Svg(svg) => Icon::Svg(svg),
    }
}

/// What happened in a picker, as the guest hears it.
pub(super) fn to_wit_picker_event(event: PickerEvent) -> Option<types::PickerEvent> {
    match event {
        PickerEvent::Chosen(choice) => Some(types::PickerEvent::Chosen(types::PickerChoice {
            action: choice.action,
            row: u32::try_from(choice.row).unwrap_or(u32::MAX),
        })),
        PickerEvent::Closed => Some(types::PickerEvent::Closed),
        PickerEvent::Query(query) => Some(types::PickerEvent::Query(query)),
        // An event added after this crate was built: not one the guest knows.
        _ => None,
    }
}

pub(super) fn to_wit_document(document: &Document) -> types::Document {
    types::Document {
        path: document.path.to_string_lossy().into_owned(),
        text: document.text.clone(),
    }
}

/// `event` as a component hears of it, or `None` for one added to the API
/// after the contract was written.
pub(super) fn to_wit_event(event: &Event) -> Option<types::Event> {
    let path = |path: &std::path::Path| path.to_string_lossy().into_owned();
    Some(match event {
        Event::Configured(settings) => types::Event::Configured(
            settings
                .iter()
                .filter_map(|(name, value)| {
                    Some(types::SettingEntry {
                        name: name.to_string(),
                        value: to_wit_setting_value(value)?,
                    })
                })
                .collect(),
        ),
        Event::Server(event) => types::Event::Server(types::ServerEvent {
            said: to_wit_server_said(&event.said)?,
            server: event.server.clone(),
        }),
        Event::Changed(changed) => types::Event::Changed(path(changed)),
        Event::Clicked(name) => types::Event::Clicked(name.clone()),
        Event::Closed(closed) => types::Event::Closed(path(closed)),
        Event::Fetched(fetched) => types::Event::Fetched(to_wit_fetched(fetched)),
        Event::FileChanged(changed) => types::Event::FileChanged(path(changed)),
        Event::Ran(ran) => types::Event::Ran(to_wit_ran(ran)),
        Event::SecretChanged(key) => types::Event::SecretChanged(key.clone()),
        Event::Shown => types::Event::Shown,
        Event::Timer(name) => types::Event::Timer(name.clone()),
        Event::Focused(front) => types::Event::Focused(front.as_deref().map(path)),
        Event::Opened(opened) => types::Event::Opened(path(opened)),
        Event::Saved(saved) => types::Event::Saved(path(saved)),
        _ => return None,
    })
}

/// What a fetch came to, as a component hears it.
fn to_wit_fetched(fetched: &Fetched) -> types::Fetched {
    let outcome = match &fetched.outcome {
        Ok(response) => Ok(types::Response {
            body: response.body.clone(),
            status: response.status,
        }),
        Err(FetchError::Failed) => Err(types::FetchError::Failed),
        Err(FetchError::MissingSecret(key)) => Err(types::FetchError::MissingSecret(key.clone())),
        Err(FetchError::NotAllowed) => Err(types::FetchError::NotAllowed),
        // A reason the WIT has no word for yet: nothing answered.
        Err(_) => Err(types::FetchError::Failed),
    };
    types::Fetched {
        outcome,
        tag: fetched.tag,
    }
}

/// What running a program came to, as a component hears it.
fn to_wit_ran(ran: &Ran) -> types::Ran {
    let outcome = match &ran.outcome {
        Ok(output) => Ok(types::ProgramOutput {
            code: output.code,
            stderr: output.stderr.clone(),
            stdout: output.stdout.clone(),
        }),
        Err(RunError::Failed(why)) => Err(types::RunError::Failed(why.clone())),
        Err(RunError::NotAllowed) => Err(types::RunError::NotAllowed),
        // A reason the WIT has no word for yet: said in words.
        Err(other) => Err(types::RunError::Failed(format!("{other:?}"))),
    };
    types::Ran {
        outcome,
        tag: ran.tag,
    }
}

/// What a component's segment shows, as Winter takes it.
pub(super) fn to_status(status: types::Status) -> Status {
    let mut taken = Status::new(status.text).with_stale(status.stale);
    if let Some(short) = status.short {
        taken = taken.with_short(short);
    }
    if let Some(tooltip) = status.tooltip {
        taken = taken.with_tooltip(tooltip);
    }
    taken
}

/// A component's web request, as Winter makes it.
pub(super) fn to_request(request: types::Request) -> Request {
    let mut taken = Request::new(request.url);
    for header in request.headers {
        taken = match header.secret {
            Some(key) => taken.with_secret_header(&header.name, &header.value, &key),
            None => taken.with_header(&header.name, &header.value),
        };
    }
    match request.body {
        Some(body) => taken.with_body(body),
        None => taken,
    }
}

/// `request` as a component hears it.
pub(super) fn to_wit_inline_request(request: &InlineRequest) -> types::InlineRequest {
    types::InlineRequest {
        at: types::TextPosition {
            column: request.at.column,
            line: request.at.line,
        },
        insert_spaces: request.insert_spaces,
        invoked: request.invoked,
        kind: to_wit_inline_kind(request.kind),
        path: request.path.to_string_lossy().into_owned(),
        tab_size: request.tab_size,
        ticket: request.ticket,
        uri: request.uri.clone(),
        version: request.version,
    }
}

/// `kind` as a component hears it; a kind added after the contract was
/// written is heard as ghost text.
pub(super) fn to_wit_inline_kind(kind: InlineKind) -> types::InlineKind {
    match kind {
        InlineKind::Edit => types::InlineKind::Edit,
        _ => types::InlineKind::Ghost,
    }
}

pub(super) fn to_inline_offer(offer: types::InlineOffer) -> InlineOffer {
    InlineOffer::new(offer.ghost, offer.edit)
}

pub(super) fn to_inline_answer(answer: types::InlineAnswer) -> InlineAnswer {
    let edit = |edit: types::InlineEdit| {
        let at = |at: types::TextPosition| TextPosition::new(at.line, at.column);
        let range = TextRange::new(at(edit.range.start), at(edit.range.end));
        InlineEdit::new(range, edit.text, edit.receipt)
    };
    match answer {
        types::InlineAnswer::Edit(made) => InlineAnswer::Edit(edit(made)),
        types::InlineAnswer::Ghost(made) => {
            InlineAnswer::Ghost(made.into_iter().map(edit).collect())
        }
        types::InlineAnswer::Nothing => InlineAnswer::Nothing,
    }
}

/// A server from the guest's manifest.
pub(super) fn to_server_spec(server: types::ServerSpec) -> ServerSpec {
    let mut spec = ServerSpec::new(server.name, server.program);
    spec.args = server.args;
    spec.init_options = server.init_options;
    server.install.into_iter().fold(spec, |spec, install| {
        let platform = match install.platform {
            types::Platform::LinuxArm64 => Platform::LinuxArm64,
            types::Platform::LinuxX64 => Platform::LinuxX64,
            types::Platform::MacArm64 => Platform::MacArm64,
            types::Platform::MacX64 => Platform::MacX64,
            types::Platform::WindowsArm64 => Platform::WindowsArm64,
            types::Platform::WindowsX64 => Platform::WindowsX64,
        };
        spec.with_install(Install::new(platform, install.url, install.member))
    })
}

/// What a server said, as a component hears of it, or `None` for what was
/// added to the API after the contract was written.
fn to_wit_server_said(said: &ServerSaid) -> Option<types::ServerSaid> {
    Some(match said {
        ServerSaid::Answer(answer) => types::ServerSaid::Answer(types::ServerAnswer {
            result: answer.result.clone(),
            tag: answer.tag,
        }),
        ServerSaid::Exited(why) => types::ServerSaid::Exited(why.clone()),
        ServerSaid::Message(message) => types::ServerSaid::Message(message.clone()),
        ServerSaid::OpenUrl(url) => types::ServerSaid::OpenUrl(url.clone()),
        ServerSaid::Ready => types::ServerSaid::Ready,
        ServerSaid::Status(status) => types::ServerSaid::Status(types::ServerStatus {
            error: status.error,
            message: status.message.clone(),
        }),
        _ => return None,
    })
}

/// A setting's value from the guest's manifest.
pub(super) fn to_setting_value(value: types::SettingValue) -> SettingValue {
    match value {
        types::SettingValue::Number(number) => SettingValue::Number(number),
        types::SettingValue::Switch(on) => SettingValue::Switch(on),
        types::SettingValue::Text(text) => SettingValue::Text(text),
    }
}

/// `value` as a component hears of it, or `None` for a kind added to the
/// API after the contract was written.
fn to_wit_setting_value(value: &SettingValue) -> Option<types::SettingValue> {
    Some(match value {
        SettingValue::Number(number) => types::SettingValue::Number(*number),
        SettingValue::Switch(on) => types::SettingValue::Switch(*on),
        SettingValue::Text(text) => types::SettingValue::Text(text.clone()),
        _ => return None,
    })
}

/// A key a component's view declared, as the API holds it.
pub(super) fn to_view_key(key: types::ViewKey) -> ViewKey {
    let keys: Vec<&str> = key.keys.iter().map(String::as_str).collect();
    ViewKey::new(&key.id, &key.label, &keys)
}

pub(super) fn to_wit_request(request: &CompletionRequest) -> types::CompletionRequest {
    types::CompletionRequest {
        column: request.column,
        language: request.language.to_string(),
        line: request.line.to_string(),
        path: request.path.to_string_lossy().into_owned(),
        row: request.row,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_view_header_s_title_crosses_the_sandbox_and_none_stays_none() {
        let header = |title: Option<&str>| types::ViewHeader {
            controls: Vec::new(),
            path: Vec::new(),
            summary: Vec::new(),
            title: title.map(str::to_string),
        };
        assert_eq!(
            to_view_header(header(Some("December 2026")))
                .title
                .as_deref(),
            Some("December 2026")
        );
        assert_eq!(to_view_header(header(None)).title, None);
    }
}
