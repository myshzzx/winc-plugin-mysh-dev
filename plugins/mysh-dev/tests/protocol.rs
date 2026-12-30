//! End-to-end tests of the plugin binary against a simulated Winc host speaking
//! JSON-RPC 2.0 with Content-Length framing.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse().ok()?);
            }
        }
    }
    let length = length?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

struct Mock {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<Value>,
}

impl Mock {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mysh-encoding"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn plugin binary");
        let stdin = child.stdin.take().expect("stdin piped");
        let stdout = child.stdout.take().expect("stdout piped");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(message) = read_message(&mut reader) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin: Some(stdin),
            messages: receiver,
        }
    }

    fn send(&mut self, message: Value) {
        let body = serde_json::to_vec(&message).expect("serialize message");
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let stdin = self.stdin.as_mut().expect("stdin still open");
        stdin.write_all(header.as_bytes()).expect("write header");
        stdin.write_all(&body).expect("write body");
        stdin.flush().expect("flush");
    }

    fn initialize(&mut self, locale: &str, encoding_setting: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "winc/initialize",
            "params": {
                "protocol": 2,
                "version": "0.4.0",
                "capabilities": {},
                "plugin": "myshzzx.mysh-dev",
                "locale": locale,
                "settings": { "base64Encoding": encoding_setting },
                "workspace": null,
                "folders": [],
                "window": 1
            }
        }));
    }

    fn action(&mut self, action: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "winc/action",
            "params": { "action": action, "context": { "source": "menu", "target": "editor" } }
        }));
    }

    fn recv(&mut self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(10))
            .expect("timed out waiting for plugin message")
    }

    fn reply(&mut self, request: &Value, result: Value) {
        let id = request.get("id").cloned().expect("request has id");
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn finish(&mut self) {
        self.send(json!({ "jsonrpc": "2.0", "method": "winc/exit" }));
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().expect("poll plugin") {
                assert!(status.success(), "plugin exited with {status}");
                return;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("plugin did not exit after winc/exit");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn method(message: &Value) -> &str {
    message.get("method").and_then(Value::as_str).unwrap_or("")
}

fn editor(
    document: u64,
    revision: u64,
    text: &str,
    path: Option<&str>,
    selections: Value,
) -> Value {
    json!({
        "document": document,
        "revision": revision,
        "name": "test.txt",
        "path": path,
        "remote": null,
        "language": "plaintext",
        "readOnly": false,
        "modified": false,
        "vim": null,
        "selections": selections,
        "text": text,
    })
}

fn wait_for_request(mock: &mut Mock, expected_method: &str) -> Value {
    let message = mock.recv();
    assert_eq!(
        expected_method,
        method(&message),
        "unexpected plugin message: {message}"
    );
    message
}

fn expect_notify(mock: &mut Mock, locale_message_part: &str) {
    let message = mock.recv();
    assert_eq!(method(&message), "winc/notify", "unexpected message: {message}");
    let params = message.get("params").expect("notify params");
    assert_eq!(params.get("level").and_then(Value::as_str), Some("error"));
    let text = params
        .get("message")
        .and_then(Value::as_str)
        .expect("notify message");
    assert!(
        text.contains(locale_message_part),
        "notification {text:?} does not contain {locale_message_part:?}"
    );
}

#[test]
fn xml_encode_selection_applies_edits_and_restores_selection() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    let text = "plain <x> & \"y\"";
    mock.action("xmlencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    assert!(request["params"].is_object());
    mock.reply(
        &request,
        editor(
            1,
            1,
            text,
            None,
            json!([{ "start": {"line": 1, "column": 7}, "end": {"line": 1, "column": 16}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["document"], 1);
    assert_eq!(apply["params"]["revision"], 1);
    let edits = apply["params"]["edits"].as_array().expect("edits array");
    assert_eq!(edits.len(), 5);
    let expected = [
        (7, 8, "&lt;"),
        (9, 10, "&gt;"),
        (11, 12, "&amp;"),
        (13, 14, "&quot;"),
        (15, 16, "&quot;"),
    ];
    for (edit, (start_column, end_column, replacement)) in edits.iter().zip(expected) {
        assert_eq!(edit["start"]["line"], 1);
        assert_eq!(edit["start"]["column"], start_column);
        assert_eq!(edit["end"]["line"], 1);
        assert_eq!(edit["end"]["column"], end_column);
        assert_eq!(edit["text"], replacement);
    }
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    assert_eq!(refresh["params"]["text"], false);
    mock.reply(
        &refresh,
        json!({ "document": 1, "revision": 2, "name": "test.txt", "selections": [] }),
    );

    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["document"], 1);
    assert_eq!(selection["params"]["revision"], 2);
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 7}, "end": {"line": 1, "column": 36}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn whole_document_base64_encode_untitled_document() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64encode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            4,
            7,
            "hello",
            None,
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 1}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["document"], 4);
    assert_eq!(apply["params"]["revision"], 7);
    assert_eq!(
        apply["params"]["edits"],
        json!([{
            "start": {"line": 1, "column": 1},
            "end": {"line": 1, "column": 6},
            "text": "aGVsbG8="
        }])
    );
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 4, "revision": 8, "selections": [] }));

    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 1}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn base64_decode_reads_document_encoding_and_decodes_utf8() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            2,
            3,
            "5Lit5paH",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    let read = wait_for_request(&mut mock, "winc/readFile");
    assert_eq!(read["params"]["path"], "C:\\work\\doc.txt");
    assert_eq!(read["params"]["offset"], 0);
    assert_eq!(read["params"]["length"], 524288);
    assert!(read["params"].get("remote").is_none());
    // The file bytes are UTF-8 "中文": base64 "5Lit5paH".
    mock.reply(&read, json!({ "base64": "5Lit5paH", "length": 6 }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(
        apply["params"]["edits"],
        json!([{
            "start": {"line": 1, "column": 1},
            "end": {"line": 1, "column": 9},
            "text": "中文"
        }])
    );
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 2, "revision": 4, "selections": [] }));

    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 3}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn invalid_base64_notifies_without_apply_edit() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            3,
            1,
            "!!!!",
            None,
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 5}, "reversed": false }]),
        ),
    );

    expect_notify(&mut mock, "不是有效的 Base64");
    mock.finish();
}

#[test]
fn read_only_document_notifies_and_does_not_edit() {
    let mut mock = Mock::start();
    mock.initialize("en-US", "auto");
    mock.action("xmlencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    let mut value = editor(
        8,
        1,
        "<x>",
        None,
        json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 2}, "reversed": false }]),
    );
    value["readOnly"] = json!(true);
    mock.reply(&request, value);

    expect_notify(&mut mock, "read-only");
    mock.finish();
}

#[test]
fn oversized_edit_is_rejected_before_sending() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64encode");

    let text = "a".repeat(800_000);
    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            9,
            1,
            &text,
            None,
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 1}, "reversed": false }]),
        ),
    );

    expect_notify(&mut mock, "1 MiB");
    mock.finish();
}

#[test]
fn decode_fallback_uses_payload_when_document_encoding_fails() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            5,
            1,
            "aABpAA==",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    let read = wait_for_request(&mut mock, "winc/readFile");
    // The document file is GBK (bytes D6 D0 CE C4 = "中文" in GBK), so UTF-16LE
    // payload bytes "hi" are not valid GBK and must fall back to payload detection.
    mock.reply(&read, json!({ "base64": "1tDOxA==", "length": 4 }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "hi");
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 5, "revision": 2, "selections": [] }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["revision"], 2);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}
#[test]
fn xml_decode_normalizes_newlines_to_document_line_ending() {
    let mut mock = Mock::start();
    mock.initialize("en-US", "auto");
    mock.action("xmldecode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            11,
            1,
            "x\r\n&#10;",
            None,
            json!([{ "start": {"line": 2, "column": 1}, "end": {"line": 2, "column": 6}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    // Winc normalizes inserted line feeds to the document's CRLF ending.
    assert_eq!(
        apply["params"]["edits"],
        json!([{
            "start": {"line": 2, "column": 1},
            "end": {"line": 2, "column": 6},
            "text": "\r\n"
        }])
    );
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 11, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 2, "column": 1}, "end": {"line": 3, "column": 1}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn missing_editor_notifies_no_document() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("xmlencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&request, Value::Null);
    expect_notify(&mut mock, "没有可用的文本文档");
    mock.finish();
}

#[test]
fn multiple_selections_are_transformed_and_restored_in_order() {
    let mut mock = Mock::start();
    mock.initialize("en-US", "auto");
    mock.action("xmlencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            12,
            1,
            "<a<b",
            None,
            json!([
                { "start": {"line": 1, "column": 3}, "end": {"line": 1, "column": 4}, "reversed": false },
                { "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 2}, "reversed": false },
                { "start": {"line": 1, "column": 5}, "end": {"line": 1, "column": 5}, "reversed": false }
            ]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(
        apply["params"]["edits"],
        json!([
            {
                "start": {"line": 1, "column": 1},
                "end": {"line": 1, "column": 2},
                "text": "&lt;"
            },
            {
                "start": {"line": 1, "column": 3},
                "end": {"line": 1, "column": 4},
                "text": "&lt;"
            }
        ])
    );
    mock.reply(&apply, json!({ "applied": true }));

    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 12, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([
            { "start": {"line": 1, "column": 6}, "end": {"line": 1, "column": 10}, "reversed": false },
            { "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 5}, "reversed": false },
            { "start": {"line": 1, "column": 11}, "end": {"line": 1, "column": 11}, "reversed": false }
        ])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn explicit_encoding_setting_skips_file_detection() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "GBK");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            13,
            1,
            "suLK1A==",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    // With an explicit encoding no file read happens; the next message is the edit.
    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "测试");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 13, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["selections"][0]["end"]["column"], 3);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn settings_changed_updates_base64_encoding() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.send(json!({
        "jsonrpc": "2.0",
        "method": "winc/settingsChanged",
        "params": { "settings": { "base64Encoding": "GBK" } }
    }));
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            14,
            1,
            "suLK1A==",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );
    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "测试");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 14, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["revision"], 2);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn read_file_denied_falls_back_to_payload_detection() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            15,
            1,
            "5Lit5paH",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    let read = wait_for_request(&mut mock, "winc/readFile");
    let id = read["id"].clone();
    mock.send(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32010, "message": "permission denied" }
    }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "中文");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 15, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["revision"], 2);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn utf16le_bom_file_encoding_is_used_for_base64_decode() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    // Base64 of the document bytes 68 00 69 00 (UTF-16LE "hi").
    mock.reply(
        &request,
        editor(
            16,
            1,
            "aABpAA==",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    let read = wait_for_request(&mut mock, "winc/readFile");
    // Whole file: UTF-16LE BOM + "hi" (68 00 69 00).
    mock.reply(&read, json!({ "base64": "//5oAGkA", "length": 6 }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "hi");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 16, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["selections"][0]["end"]["column"], 3);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn bare_cr_line_breaks_use_the_same_positions_as_winc() {
    let mut mock = Mock::start();
    mock.initialize("en-US", "auto");
    mock.action("xmlencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            17,
            1,
            "a\rbc\n<x",
            None,
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 1}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    // The `<` is on line 3 because Winc's ropey treats bare CR as a line break.
    assert_eq!(
        apply["params"]["edits"],
        json!([{
            "start": {"line": 3, "column": 1},
            "end": {"line": 3, "column": 2},
            "text": "&lt;"
        }])
    );
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 17, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 1}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn encoding_detection_reads_the_file_in_contiguous_chunks() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            18,
            1,
            "5Lit5paH",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    // Whole file is "aaa" (ASCII) + UTF-8 "中文": 9 bytes. Simulate Winc returning
    // it in two chunks even though the first request asked for 512 KiB.
    let first = wait_for_request(&mut mock, "winc/readFile");
    assert_eq!(first["params"]["offset"], 0);
    assert_eq!(first["params"]["length"], 524288);
    mock.reply(&first, json!({ "base64": "YWFh", "length": 9 }));

    let second = wait_for_request(&mut mock, "winc/readFile");
    assert_eq!(second["params"]["offset"], 3);
    assert_eq!(second["params"]["length"], 6);
    mock.reply(&second, json!({ "base64": "5Lit5paH", "length": 9 }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "中文");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 18, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["revision"], 2);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn encoding_detection_crosses_the_real_chunk_boundary() {
    use base64::Engine as _;

    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("base64decode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            19,
            1,
            "5Lit5paH",
            Some("C:\\work\\doc.txt"),
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 9}, "reversed": false }]),
        ),
    );

    // A real 512 KiB + 1 byte UTF-8 file: 524286 ASCII bytes followed by "中"
    // (3 bytes). The first Winc chunk ends in the middle of that character.
    let mut file = vec![b'a'; 524_286];
    file.extend_from_slice("中".as_bytes());
    assert_eq!(file.len(), 524_289);
    let first = wait_for_request(&mut mock, "winc/readFile");
    assert_eq!(first["params"]["offset"], 0);
    assert_eq!(first["params"]["length"], 524_288);
    let first_chunk = base64::engine::general_purpose::STANDARD.encode(&file[..524_288]);
    mock.reply(&first, json!({ "base64": first_chunk, "length": 524_289 }));

    let second = wait_for_request(&mut mock, "winc/readFile");
    assert_eq!(second["params"]["offset"], 524_288);
    assert_eq!(second["params"]["length"], 1);
    let last = base64::engine::general_purpose::STANDARD.encode(&file[524_288..]);
    mock.reply(&second, json!({ "base64": last, "length": 524_289 }));

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(apply["params"]["edits"][0]["text"], "中文");
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 19, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(selection["params"]["revision"], 2);
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn unicode_decode_action_replaces_escape_with_character() {
    let mut mock = Mock::start();
    mock.initialize("zh-CN", "auto");
    mock.action("unicodedecode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            20,
            1,
            r"\u4E2D",
            None,
            json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 7}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(
        apply["params"]["edits"],
        json!([{
            "start": {"line": 1, "column": 1},
            "end": {"line": 1, "column": 7},
            "text": "中"
        }])
    );
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 20, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 2}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}

#[test]
fn unicode_encode_action_handles_backslash_before_non_ascii() {
    let mut mock = Mock::start();
    mock.initialize("en-US", "auto");
    mock.action("unicodeencode");

    let request = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(
        &request,
        editor(
            21,
            1,
            "a\\中",
            None,
            json!([{ "start": {"line": 1, "column": 2}, "end": {"line": 1, "column": 4}, "reversed": false }]),
        ),
    );

    let apply = wait_for_request(&mut mock, "winc/applyEdit");
    assert_eq!(
        apply["params"]["edits"],
        json!([
            {
                "start": {"line": 1, "column": 2},
                "end": {"line": 1, "column": 3},
                "text": "\\u005C"
            },
            {
                "start": {"line": 1, "column": 3},
                "end": {"line": 1, "column": 4},
                "text": "\\u4E2D"
            }
        ])
    );
    mock.reply(&apply, json!({ "applied": true }));
    let refresh = wait_for_request(&mut mock, "winc/getEditor");
    mock.reply(&refresh, json!({ "document": 21, "revision": 2 }));
    let selection = wait_for_request(&mut mock, "winc/setSelection");
    assert_eq!(
        selection["params"]["selections"],
        json!([{ "start": {"line": 1, "column": 2}, "end": {"line": 1, "column": 14}, "reversed": false }])
    );
    mock.reply(&selection, json!({ "applied": true }));
    mock.finish();
}
