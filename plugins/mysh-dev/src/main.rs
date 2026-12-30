//! Winc code plugin main process for the mysh-dev encoding conversion commands.
//!
//! Winc starts this process when an editor/selection context-menu action runs
//! and talks JSON-RPC 2.0 over stdin/stdout (`Content-Length` framing).

mod encoding;
mod l10n;
mod protocol;
mod text_index;
mod transform;

use crate::encoding::{detect_file_encoding, region_of, READ_CHUNK_BYTES};
use crate::l10n::L10n;
use crate::protocol::{ClientError, Connection};
use crate::text_index::{
    apply_changes, shift_selection, BuilderError, CharText, EditBuilder, Position, SelectionRange,
    MAX_CURSORS, MAX_EDITS,
};
use crate::transform::{transform_range, EncodingContext, Operation, TransformError};
use base64::Engine as _;
use serde_json::{json, Value};
use std::ops::Range;

enum Failure {
    /// A user-facing localized message plus non-sensitive details for the log.
    User { message: String, detail: String },
    /// A bug/protocol failure; reported with an error id correlated to the log.
    Internal { detail: String },
    /// Winc closed the connection or asked the process to exit.
    Closed { detail: String },
}

struct EditorState {
    document: u64,
    revision: u64,
    path: Option<String>,
    remote: Option<Value>,
    read_only: bool,
    text: String,
    selections: Vec<SelectionRange>,
}

struct Plugin {
    connection: Connection,
    error_sequence: u64,
}

fn main() {
    let mut plugin = Plugin {
        connection: Connection::new(),
        error_sequence: 0,
    };
    plugin.run();
}

impl Plugin {
    fn run(&mut self) {
        loop {
            if self.connection.initialized {
                if let Some(action) = self.connection.actions.pop_front() {
                    self.handle_action(action);
                    if self.connection.exiting {
                        break;
                    }
                    continue;
                }
            }
            match self.connection.pump() {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    eprintln!("[mysh-dev] transport error: {error}");
                    break;
                }
            }
            if self.connection.exiting {
                break;
            }
        }
    }

    fn next_error_id(&mut self) -> u64 {
        self.error_sequence = self.error_sequence.saturating_add(1);
        self.error_sequence
    }

    fn handle_action(&mut self, params: Value) {
        let l10n = L10n::new(&self.connection.locale);
        let action = params
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let Some(operation) = Operation::from_action(&action) else {
            let id = self.next_error_id();
            eprintln!("[mysh-dev] unknown action {action:?} id={id}");
            self.connection.notify_error(l10n.text("error.unknownAction"));
            return;
        };
        match self.execute(operation, &l10n) {
            Ok(()) => {}
            Err(Failure::User { message, detail }) => {
                let id = self.next_error_id();
                eprintln!(
                    "[mysh-dev] action={} failed id={id}: {detail}",
                    operation.action_name()
                );
                self.connection.notify_error(&message);
            }
            Err(Failure::Internal { detail }) => {
                let id = self.next_error_id();
                eprintln!(
                    "[mysh-dev] action={} internal error id={id}: {detail}",
                    operation.action_name()
                );
                let id_text = id.to_string();
                let message = l10n.format("error.internal", &[("id", &id_text)]);
                self.connection.notify_error(&message);
            }
            Err(Failure::Closed { detail }) => {
                let id = self.next_error_id();
                eprintln!(
                    "[mysh-dev] action={} aborted id={id}: {detail}",
                    operation.action_name()
                );
            }
        }
    }

    fn execute(&mut self, operation: Operation, l10n: &L10n) -> Result<(), Failure> {
        let editor = self
            .connection
            .request("winc/getEditor", json!({}))
            .map_err(|error| request_failure("getEditor", error, l10n))?;
        if editor.is_null() {
            return Err(failure_user(
                l10n.text("error.noDocument"),
                "winc/getEditor returned null (no text document)".to_owned(),
            ));
        }
        let state = parse_editor(&editor).ok_or_else(|| {
            let keys: Vec<String> = editor
                .as_object()
                .map(|object| object.keys().cloned().collect())
                .unwrap_or_default();
            failure_internal(format!(
                "winc/getEditor returned an unusable result (object keys: {keys:?})"
            ))
        })?;
        if state.read_only {
            return Err(failure_user(
                l10n.text("error.readOnly"),
                format!("document {} is read-only", state.document),
            ));
        }

        let index = CharText::new(&state.text);
        let all_empty = state.selections.iter().all(SelectionRange::is_empty);
        let ranges = transform_ranges(&state.selections, all_empty, index.len());

        let region = region_of(&self.connection.locale);
        let (doc_encoding, explicit) = if operation.is_base64() {
            self.base64_encoding(&state)
        } else {
            (None, false)
        };
        let context = EncodingContext {
            doc_encoding,
            explicit,
            region: region.as_deref(),
        };

        let mut builder = EditBuilder::new(index.chars(), index.line_ending());
        for range in &ranges {
            let changes = transform_range(operation, index.chars(), range.clone(), &context)
                .map_err(|error| transform_failure(error, l10n, state.document))?;
            for change in changes {
                builder.push(change);
            }
        }
        // Inserted text is normalized by the builder; more than 1000 changes are
        // merged only across gaps whose line endings normalization would keep.
        let changes = builder.finish().map_err(|error| match error {
            BuilderError::TooManyEdits => failure_user(
                l10n.text("error.tooManyEdits"),
                format!(
                    "document {}: more than {MAX_EDITS} changes cannot be merged without changing mixed line endings",
                    state.document
                ),
            ),
        })?;
        if changes.is_empty() {
            return Ok(());
        }

        let mut edits = Vec::with_capacity(changes.len());
        for change in &changes {
            if !index.round_trips(change.start) || !index.round_trips(change.end) {
                return Err(failure_user(
                    l10n.text("error.unaddressable"),
                    format!(
                        "document {} edit range {}..{} cannot be represented by Winc positions",
                        state.document, change.start, change.end
                    ),
                ));
            }
            let start = index.offset_to_position(change.start);
            let end = index.offset_to_position(change.end);
            edits.push(json!({
                "start": { "line": start.line, "column": start.column },
                "end": { "line": end.line, "column": end.column },
                "text": change.inserted,
            }));
        }

        let params = json!({
            "document": state.document,
            "revision": state.revision,
            "edits": edits,
        });
        if let Err(error) = self.connection.request("winc/applyEdit", params) {
            return Err(apply_failure(error, l10n, state.document));
        }

        self.restore_selections(&state, &index, &changes);
        Ok(())
    }

    /// Resolves the Base64 text encoding for this action. Returns the encoding
    /// (if known/detected) and whether it was explicitly chosen in the settings.
    fn base64_encoding(&mut self, state: &EditorState) -> (Option<encoding::TextEncoding>, bool) {
        let configured = self
            .connection
            .settings
            .get("base64Encoding")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        if !configured.is_empty() && configured != "auto" {
            match encoding::TextEncoding::from_setting(configured) {
                Some(encoding) => return (Some(encoding), true),
                None => eprintln!(
                    "[mysh-dev] ignoring unknown base64Encoding setting value {configured:?}"
                ),
            }
        }
        (self.detect_document_encoding(state), false)
    }

    /// Reads the current document's file through Winc (in chunks up to Winc's
    /// 16 MiB plugin text limit) and detects its encoding. Any failure only
    /// disables or limits auto-detection for this action.
    fn detect_document_encoding(&mut self, state: &EditorState) -> Option<encoding::TextEncoding> {
        const MAX_FILE_READ: u64 = 16 << 20;
        let mut params = json!({ "offset": 0, "length": READ_CHUNK_BYTES });
        if let Some(path) = state.path.as_deref() {
            params["path"] = Value::String(path.to_owned());
        } else if let Some(remote) = state.remote.as_ref() {
            params["remote"] = remote.clone();
        } else {
            return None;
        }
        let mut data: Vec<u8> = Vec::new();
        let mut offset = 0usize;
        let mut total = 0u64;
        let mut complete = false;
        loop {
            let chunk_len = if offset == 0 {
                READ_CHUNK_BYTES
            } else {
                total
                    .saturating_sub(offset as u64)
                    .min(READ_CHUNK_BYTES as u64) as usize
            };
            if offset > 0 && chunk_len == 0 {
                complete = true;
                break;
            }
            let mut request = params.clone();
            request["offset"] = json!(offset);
            request["length"] = json!(chunk_len);
            let reply = match self.connection.request("winc/readFile", request) {
                Ok(reply) => reply,
                Err(ClientError::Closed) => return None,
                Err(error) => {
                    eprintln!(
                        "[mysh-dev] readFile for encoding detection failed (document {}): {error}",
                        state.document
                    );
                    break;
                }
            };
            if reply.get("text").and_then(Value::as_str).is_some() {
                // Winc reports UTF-8 files as text when no byte range was requested.
                return Some(encoding::TextEncoding::Utf8);
            }
            let Some(encoded) = reply.get("base64").and_then(Value::as_str) else {
                break;
            };
            let bytes = match base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()) {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!(
                        "[mysh-dev] readFile returned invalid base64 for document {}: {error}",
                        state.document
                    );
                    break;
                }
            };
            if offset == 0 {
                let Some(length) = reply.get("length").and_then(json_u64) else {
                    break;
                };
                total = length;
                if total == 0 {
                    complete = true;
                    break;
                }
            }
            if bytes.is_empty() {
                break;
            }
            offset += bytes.len();
            data.extend_from_slice(&bytes);
            if offset as u64 >= total {
                complete = true;
                break;
            }
            if total > MAX_FILE_READ || data.len() > MAX_FILE_READ as usize {
                break;
            }
        }
        if data.is_empty() && total == 0 {
            return None;
        }
        let region = region_of(&self.connection.locale);
        detect_file_encoding(&data, complete, region.as_deref())
    }

    /// Restores the original selections (shifted through the applied changes) so
    /// the transformed text stays selected and carets do not jump. This is best
    /// effort: the edit already succeeded, so failures are only logged.
    fn restore_selections(&mut self, state: &EditorState, old_index: &CharText, changes: &[text_index::Change]) {
        if state.selections.is_empty() {
            return;
        }
        let new_text = apply_changes(old_index.chars(), changes);
        let new_index = CharText::new(&new_text);
        let mut selections = Vec::with_capacity(state.selections.len());
        for selection in &state.selections {
            let shifted = shift_selection(selection, changes);
            if !new_index.round_trips(shifted.start) || !new_index.round_trips(shifted.end) {
                eprintln!(
                    "[mysh-dev] skipping setSelection for document {}: mapped selection is not addressable",
                    state.document
                );
                return;
            }
            let start = new_index.offset_to_position(shifted.start);
            let end = new_index.offset_to_position(shifted.end);
            selections.push(json!({
                "start": { "line": start.line, "column": start.column },
                "end": { "line": end.line, "column": end.column },
                "reversed": shifted.reversed,
            }));
        }
        let refreshed = match self
            .connection
            .request("winc/getEditor", json!({ "text": false }))
        {
            Ok(value) => value,
            Err(ClientError::Closed) => return,
            Err(error) => {
                eprintln!(
                    "[mysh-dev] getEditor after applyEdit failed for document {}: {error}",
                    state.document
                );
                return;
            }
        };
        if refreshed.is_null()
            || refreshed.get("document").and_then(json_u64) != Some(state.document)
        {
            eprintln!(
                "[mysh-dev] skipping setSelection: document {} is no longer the editor document",
                state.document
            );
            return;
        }
        let Some(revision) = refreshed.get("revision").and_then(json_u64) else {
            eprintln!(
                "[mysh-dev] skipping setSelection: refreshed document {} has no revision",
                state.document
            );
            return;
        };
        let params = json!({
            "document": state.document,
            "revision": revision,
            "selections": selections,
        });
        match self.connection.request("winc/setSelection", params) {
            Ok(reply) => {
                if reply.get("applied").and_then(Value::as_bool) == Some(false) {
                    eprintln!(
                        "[mysh-dev] setSelection was not applied for document {} (editor busy, composing, or dragging)",
                        state.document
                    );
                }
            }
            Err(ClientError::Closed) => {}
            Err(error) => eprintln!(
                "[mysh-dev] setSelection failed for document {}: {error}",
                state.document
            ),
        }
    }
}

fn failure_user(message: impl Into<String>, detail: impl Into<String>) -> Failure {
    Failure::User {
        message: message.into(),
        detail: detail.into(),
    }
}

fn failure_internal(detail: impl Into<String>) -> Failure {
    Failure::Internal {
        detail: detail.into(),
    }
}

fn request_failure(context: &str, error: ClientError, l10n: &L10n) -> Failure {
    match error {
        ClientError::Closed => Failure::Closed {
            detail: format!("{context}: connection closed"),
        },
        ClientError::Remote { code: -32001, message } => failure_user(
            l10n.text("error.documentTooLarge"),
            format!("{context}: RPC error -32001: {message}"),
        ),
        ClientError::Remote { code: -32002, message } => failure_user(
            l10n.text("error.readDocumentChanged"),
            format!("{context}: RPC error -32002: {message}"),
        ),
        other => failure_internal(format!("{context}: {other}")),
    }
}

fn apply_failure(error: ClientError, l10n: &L10n, document: u64) -> Failure {
    match error {
        ClientError::TooLarge { len } => failure_user(
            l10n.text("error.editTooLarge"),
            format!("applyEdit document {document}: request body {len} bytes exceeds 1 MiB"),
        ),
        ClientError::Remote { code, message } => {
            let detail = format!("applyEdit document {document}: RPC error {code}: {message}");
            match code {
                -32001 => failure_user(l10n.text("error.documentTooLarge"), detail),
                -32002 => failure_user(l10n.text("error.applyChanged"), detail),
                -32003 => failure_user(l10n.text("error.readOnly"), detail),
                -32004 => failure_user(l10n.text("error.applyInteraction"), detail),
                -32005 => failure_user(l10n.text("error.busy"), detail),
                -32010 => failure_user(l10n.text("error.applyDenied"), detail),
                -32011 => failure_user(l10n.text("error.composing"), detail),
                other => failure_internal(format!(
                    "applyEdit document {document}: RPC error {other}: {message}"
                )),
            }
        }
        ClientError::Closed => Failure::Closed {
            detail: format!("applyEdit document {document}: connection closed"),
        },
        other => failure_internal(format!("applyEdit document {document}: {other}")),
    }
}

fn transform_failure(error: TransformError, l10n: &L10n, document: u64) -> Failure {
    let (message, detail) = match error {
        TransformError::InvalidBase64 => (
            l10n.text("error.invalidBase64").to_owned(),
            format!("document {document}: selected text is not valid Base64"),
        ),
        TransformError::DecodeFailed { encoding } => (
            l10n.format("error.decodeFailed", &[("encoding", &encoding)]),
            format!("document {document}: decoded bytes are not valid {encoding} text"),
        ),
        TransformError::DecodeUndetectable => (
            l10n.text("error.decodeUndetectable").to_owned(),
            format!("document {document}: decoded bytes have no recognizable text encoding"),
        ),
        TransformError::EncodeFailed { encoding } => (
            l10n.format("error.encodeFailed", &[("encoding", &encoding)]),
            format!("document {document}: text is not representable in {encoding}"),
        ),
    };
    failure_user(message, detail)
}

/// JSON numbers from Winc are integral values; accept both integer and whole
/// floating-point encodings just in case.
fn json_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|number| {
                number.is_finite() && *number >= 0.0 && number.fract() == 0.0
                    && *number <= u64::MAX as f64
            })
            .map(|number| number as u64)
    })
}

fn parse_position(value: &Value) -> Option<Position> {
    let line = json_u64(value.get("line")?)?;
    let column = json_u64(value.get("column")?)?;
    if line == 0 || column == 0 {
        return None;
    }
    Some(Position::new(
        usize::try_from(line).ok()?,
        usize::try_from(column).ok()?,
    ))
}

fn parse_editor(value: &Value) -> Option<EditorState> {
    let object = value.as_object()?;
    let document = json_u64(object.get("document")?)?;
    let revision = json_u64(object.get("revision")?)?;
    let text = object.get("text")?.as_str()?.to_owned();
    let read_only = object.get("readOnly").and_then(Value::as_bool).unwrap_or(false);
    let path = object.get("path").and_then(Value::as_str).map(str::to_owned);
    let remote = object
        .get("remote")
        .filter(|value| value.is_object())
        .cloned();
    let index = CharText::new(&text);
    let mut selections = Vec::new();
    if let Some(items) = object.get("selections").and_then(Value::as_array) {
        if items.len() > MAX_CURSORS {
            return None;
        }
        for item in items {
            let start = parse_position(item.get("start")?)?;
            let end = parse_position(item.get("end")?)?;
            let reversed = item.get("reversed").and_then(Value::as_bool).unwrap_or(false);
            let start = index.position_to_offset(start)?;
            let end = index.position_to_offset(end)?;
            if start > end {
                return None;
            }
            selections.push(SelectionRange::new(start, end, reversed));
        }
    }
    Some(EditorState {
        document,
        revision,
        path,
        remote,
        read_only,
        text,
        selections,
    })
}

/// Ranges to transform, in ascending non-overlapping order. When every selection
/// is empty the whole document is transformed; otherwise non-empty selections
/// are used, merging overlaps.
fn transform_ranges(
    selections: &[SelectionRange],
    all_empty: bool,
    length: usize,
) -> Vec<Range<usize>> {
    if all_empty {
        return vec![0..length];
    }
    let mut ranges: Vec<Range<usize>> = selections
        .iter()
        .filter(|selection| !selection.is_empty())
        .map(|selection| selection.start..selection.end)
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut() {
            if range.start < last.end {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_whole_document_when_all_selections_empty() {
        let selections = vec![
            SelectionRange::new(3, 3, false),
            SelectionRange::new(8, 8, false),
        ];
        assert_eq!(transform_ranges(&selections, true, 20), vec![0..20]);
    }

    #[test]
    fn ranges_skip_empty_selections_and_merge_overlaps() {
        let selections = vec![
            SelectionRange::new(10, 12, false),
            SelectionRange::new(0, 4, true),
            SelectionRange::new(2, 3, false),
            SelectionRange::new(20, 20, false),
        ];
        assert_eq!(
            transform_ranges(&selections, false, 30),
            vec![0..4, 10..12]
        );
    }

    #[test]
    fn parses_editor_selections_and_positions() {
        let value = json!({
            "document": 7,
            "revision": 3,
            "text": "ab\r\ncde",
            "path": null,
            "remote": null,
            "readOnly": false,
            "selections": [
                { "start": {"line": 1, "column": 1}, "end": {"line": 2, "column": 2}, "reversed": false }
            ]
        });
        let state = parse_editor(&value).unwrap();
        assert_eq!(state.document, 7);
        assert_eq!(state.revision, 3);
        assert_eq!(state.selections, vec![SelectionRange::new(0, 5, false)]);
        assert!(state.path.is_none());
        assert!(!state.read_only);

        let bad = json!({
            "document": 7,
            "revision": 3,
            "text": "abc",
            "selections": [
                { "start": {"line": 1, "column": 99}, "end": {"line": 1, "column": 99} }
            ]
        });
        assert!(parse_editor(&bad).is_none());
    }
}