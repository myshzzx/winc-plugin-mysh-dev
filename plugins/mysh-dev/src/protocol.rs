//! JSON-RPC 2.0 over `Content-Length` framed stdin/stdout, as Winc code plugins
//! use it.
//!
//! The connection is single threaded: while waiting for a response to one of our
//! requests, incoming notifications (including further `winc/action`s) are
//! processed and queued.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Winc rejects plugin-to-Winc messages other than its large render methods
/// above 1 MiB (including JSON encoding). `winc/applyEdit` is such a message.
pub const MAX_REQUEST_BODY_BYTES: usize = 1 << 20;
/// Incoming reply bodies can be much larger (a 16 MiB document plus JSON
/// escaping for control characters). 128 MiB covers the worst case with margin.
const MAX_INCOMING_BODY_BYTES: usize = 128 << 20;
/// A request that gets no reply within this time exits the process; Winc starts
/// it again on the next action. Longer than Winc's 60 s file-read timeout, so a
/// slow `winc/readFile` still receives Winc's own error reply instead of being
/// treated as a plugin crash.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_HEADER_BYTES: usize = 8 << 10;
const MAX_HEADERS: usize = 64;

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    Protocol(String),
    Remote { code: i64, message: String },
    /// The connection closed, or Winc asked the process to exit.
    Closed,
    /// The serialized request body would exceed Winc's incoming message limit.
    TooLarge { len: usize },
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Io(error) => write!(formatter, "I/O error: {error}"),
            ClientError::Protocol(message) => write!(formatter, "protocol error: {message}"),
            ClientError::Remote { code, message } => {
                write!(formatter, "RPC error {code}: {message}")
            }
            ClientError::Closed => write!(formatter, "connection closed"),
            ClientError::TooLarge { len } => {
                write!(formatter, "request body of {len} bytes exceeds the 1 MiB limit")
            }
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        ClientError::Io(error)
    }
}

/// Cancels a request watchdog when the request finishes.
struct RequestDeadline {
    done: Arc<AtomicBool>,
}

impl RequestDeadline {
    fn arm(method: &str) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let method = method.to_owned();
        thread::spawn(move || {
            let deadline = Instant::now() + REQUEST_TIMEOUT;
            while Instant::now() < deadline {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            if !flag.swap(true, Ordering::SeqCst) {
                eprintln!(
                    "[mysh-dev] request {method} got no reply within {}s; exiting process",
                    REQUEST_TIMEOUT.as_secs()
                );
                std::process::exit(1);
            }
        });
        Self { done }
    }
}

impl Drop for RequestDeadline {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 32);
    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
    out.extend_from_slice(body);
    out
}

fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>, ClientError> {
    let mut length: Option<usize> = None;
    let mut header_count = 0usize;
    let mut header_bytes = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            if header_count == 0 && header_bytes == 0 && length.is_none() {
                return Ok(None);
            }
            return Err(ClientError::Protocol(
                "connection closed inside message headers".to_owned(),
            ));
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(ClientError::Protocol("message headers are too large".to_owned()));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if length.is_some() {
                break;
            }
            // Tolerate stray blank lines between messages.
            continue;
        }
        header_count += 1;
        if header_count > MAX_HEADERS {
            return Err(ClientError::Protocol("too many message headers".to_owned()));
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                let parsed = value.trim().parse::<usize>().map_err(|_| {
                    ClientError::Protocol(format!("invalid Content-Length: {value:?}"))
                })?;
                length = Some(parsed);
            }
        }
    }
    let length = length.ok_or_else(|| {
        ClientError::Protocol("message has no Content-Length header".to_owned())
    })?;
    if length > MAX_INCOMING_BODY_BYTES {
        return Err(ClientError::Protocol(format!(
            "incoming message of {length} bytes is too large"
        )));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let message: Value = serde_json::from_slice(&body)
        .map_err(|error| ClientError::Protocol(format!("invalid JSON body: {error}")))?;
    Ok(Some(message))
}

pub struct Connection {
    reader: BufReader<io::Stdin>,
    writer: BufWriter<io::Stdout>,
    next_id: u64,
    pub settings: Value,
    pub locale: String,
    pub initialized: bool,
    pub exiting: bool,
    pub actions: VecDeque<Value>,
}

impl Connection {
    pub fn new() -> Self {
        Self {
            reader: BufReader::new(io::stdin()),
            writer: BufWriter::new(io::stdout()),
            next_id: 1,
            settings: Value::Null,
            locale: "en-US".to_owned(),
            initialized: false,
            exiting: false,
            actions: VecDeque::new(),
        }
    }

    fn write_body(&mut self, body: &[u8]) -> Result<(), ClientError> {
        self.writer.write_all(&frame(body))?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), ClientError> {
        let message = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let body = serde_json::to_vec(&message)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        if body.len() > MAX_REQUEST_BODY_BYTES {
            return Err(ClientError::TooLarge { len: body.len() });
        }
        self.write_body(&body)
    }

    /// Sends a best-effort error notification. Transport failures are ignored by
    /// the caller; nothing more can be shown to the user in that case.
    pub fn notify_error(&mut self, message: &str) {
        let _ = self.notify(
            "winc/notify",
            json!({ "message": message, "level": "error" }),
        );
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let body = serde_json::to_vec(&message)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        if body.len() > MAX_REQUEST_BODY_BYTES {
            return Err(ClientError::TooLarge { len: body.len() });
        }
        self.write_body(&body)?;
        let _deadline = RequestDeadline::arm(method);
        loop {
            let Some(message) = read_message(&mut self.reader)? else {
                return Err(ClientError::Closed);
            };
            if let Some(result) = self.handle_message(message, Some(id))? {
                return Ok(result);
            }
            if self.exiting {
                return Err(ClientError::Closed);
            }
        }
    }

    /// Reads and dispatches one message from Winc. Returns false at end of input.
    pub fn pump(&mut self) -> Result<bool, ClientError> {
        let Some(message) = read_message(&mut self.reader)? else {
            return Ok(false);
        };
        let _ = self.handle_message(message, None)?;
        Ok(true)
    }

    fn handle_message(
        &mut self,
        message: Value,
        expected_id: Option<u64>,
    ) -> Result<Option<Value>, ClientError> {
        if let Some(method) = message.get("method").and_then(Value::as_str).map(str::to_owned) {
            if let Some(id) = message.get("id").cloned() {
                // Winc sends us no requests for this plugin; answer unknown methods
                // instead of leaving the host waiting.
                let response = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": "Method not found" },
                });
                let body = serde_json::to_vec(&response)
                    .map_err(|error| ClientError::Protocol(error.to_string()))?;
                self.write_body(&body)?;
            } else {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                self.handle_notification(&method, params);
            }
            return Ok(None);
        }
        if let Some(expected) = expected_id {
            if message.get("id").and_then(Value::as_u64) == Some(expected) {
                if let Some(error) = message.get("error") {
                    let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603);
                    let text = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown RPC error")
                        .to_owned();
                    return Err(ClientError::Remote { code, message: text });
                }
                return Ok(Some(message.get("result").cloned().unwrap_or(Value::Null)));
            }
        }
        Ok(None)
    }

    fn handle_notification(&mut self, method: &str, params: Value) {
        match method {
            "winc/initialize" => {
                self.initialized = true;
                if let Some(settings) = params.get("settings") {
                    self.settings = settings.clone();
                }
                if let Some(locale) = params.get("locale").and_then(Value::as_str) {
                    self.locale = locale.to_owned();
                }
            }
            "winc/settingsChanged" => {
                if let Some(settings) = params.get("settings") {
                    self.settings = settings.clone();
                } else if params.is_object() {
                    self.settings = params;
                }
            }
            "winc/action" => {
                self.actions.push_back(params);
            }
            "winc/exit" => {
                self.exiting = true;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse(frame: &[u8]) -> Result<Option<Value>, ClientError> {
        let mut reader = BufReader::new(Cursor::new(frame.to_vec()));
        read_message(&mut reader)
    }

    #[test]
    fn frames_roundtrip() {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "winc/getEditor", "params": {}});
        let body = serde_json::to_vec(&message).unwrap();
        let bytes = frame(&body);
        assert_eq!(parse(&bytes).unwrap(), Some(message));
        // EOF at a message boundary.
        assert_eq!(parse(b"").unwrap(), None);
    }

    #[test]
    fn rejects_bad_frames() {
        assert!(matches!(
            parse(b"Content-Length: 5\r\n\r\n{"),
            Err(ClientError::Io(_))
        ));
        assert!(matches!(
            parse(b"Content-Type: x\r\n\r\n{}"),
            Err(ClientError::Protocol(_))
        ));
        assert!(matches!(
            parse(b"Content-Length: nope\r\n\r\n"),
            Err(ClientError::Protocol(_))
        ));
        assert!(matches!(
            parse(b"Content-Length: 3\r\n\r\nabc"),
            Err(ClientError::Protocol(_))
        ));
    }

    #[test]
    fn tolerates_extra_headers_and_blank_lines() {
        let message = json!({"jsonrpc":"2.0","method":"winc/exit"});
        let body = serde_json::to_vec(&message).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"\r\nContent-Type: application/json\r\n");
        bytes.extend_from_slice(format!("content-length: {}\r\n\r\n", body.len()).as_bytes());
        bytes.extend_from_slice(&body);
        assert_eq!(parse(&bytes).unwrap(), Some(message));
    }

    #[test]
    fn request_body_limit_constant_matches_winc() {
        assert_eq!(MAX_REQUEST_BODY_BYTES, 1 << 20);
    }
}