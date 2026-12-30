//! Pure text transformations for the eight commands. All offsets are Unicode
//! scalar offsets in the original text; results are changes that can be applied
//! with `winc/applyEdit`.

use crate::encoding::{decode_strict, detect_payload_encoding, encode_strict, is_text, TextEncoding};
use crate::text_index::Change;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Base64Encode,
    Base64Decode,
    Base64UrlEncode,
    Base64UrlDecode,
    XmlEncode,
    XmlDecode,
    UrlEncode,
    UrlDecode,
    UnicodeEncode,
    UnicodeDecode,
}

impl Operation {
    /// Parses the `action` part of a `winc/action` notification.
    pub fn from_action(action: &str) -> Option<Self> {
        match action {
            "base64encode" => Some(Operation::Base64Encode),
            "base64decode" => Some(Operation::Base64Decode),
            "base64urlencode" => Some(Operation::Base64UrlEncode),
            "base64urldecode" => Some(Operation::Base64UrlDecode),
            "xmlencode" => Some(Operation::XmlEncode),
            "xmldecode" => Some(Operation::XmlDecode),
            "urlencode" => Some(Operation::UrlEncode),
            "urldecode" => Some(Operation::UrlDecode),
            "unicodeencode" => Some(Operation::UnicodeEncode),
            "unicodedecode" => Some(Operation::UnicodeDecode),
            _ => None,
        }
    }

    pub fn action_name(self) -> &'static str {
        match self {
            Operation::Base64Encode => "base64encode",
            Operation::Base64Decode => "base64decode",
            Operation::Base64UrlEncode => "base64urlencode",
            Operation::Base64UrlDecode => "base64urldecode",
            Operation::XmlEncode => "xmlencode",
            Operation::XmlDecode => "xmldecode",
            Operation::UrlEncode => "urlencode",
            Operation::UrlDecode => "urldecode",
            Operation::UnicodeEncode => "unicodeencode",
            Operation::UnicodeDecode => "unicodedecode",
        }
    }

    pub fn is_base64(self) -> bool {
        matches!(
            self,
            Operation::Base64Encode
                | Operation::Base64Decode
                | Operation::Base64UrlEncode
                | Operation::Base64UrlDecode
        )
    }

}

/// How Base64 operations map between text and bytes.
#[derive(Debug, Clone, Copy)]
pub struct EncodingContext<'a> {
    /// Encoding of the current document, or `None` if it could not be determined.
    pub doc_encoding: Option<TextEncoding>,
    /// True when the encoding came from the plugin setting and must not be
    /// overridden by payload detection.
    pub explicit: bool,
    /// chardetng region hint derived from the Winc UI locale.
    pub region: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransformError {
    /// The selected text is not Base64.
    InvalidBase64,
    /// The decoded bytes are not valid text in the known/selected encoding.
    DecodeFailed { encoding: String },
    /// No encoding could be detected for the decoded bytes.
    DecodeUndetectable,
    /// The text contains characters the target encoding cannot represent.
    EncodeFailed { encoding: String },
}

/// Applies `operation` to `chars[range]` and returns changes in ascending order.
///
/// XML/URL operations produce only the spans that actually change; Base64
/// operations replace the whole range with the transformed result.
pub fn transform_range(
    operation: Operation,
    chars: &[char],
    range: Range<usize>,
    context: &EncodingContext<'_>,
) -> Result<Vec<Change>, TransformError> {
    if range.start > range.end || range.end > chars.len() {
        return Ok(Vec::new());
    }
    match operation {
        Operation::XmlEncode => Ok(xml_encode_changes(chars, range)),
        Operation::XmlDecode => Ok(xml_decode_changes(chars, range)),
        Operation::UrlEncode => Ok(url_encode_changes(chars, range)),
        Operation::UrlDecode => Ok(url_decode_changes(chars, range)),
        Operation::UnicodeEncode => Ok(unicode_encode_changes(chars, range)),
        Operation::UnicodeDecode => Ok(unicode_decode_changes(chars, range)),
        Operation::Base64Encode | Operation::Base64UrlEncode => {
            let url_safe = operation == Operation::Base64UrlEncode;
            let text: String = chars[range.clone()].iter().collect();
            let transformed = base64_encode_text(&text, url_safe, context)?;
            Ok(single_change(chars, range, transformed))
        }
        Operation::Base64Decode | Operation::Base64UrlDecode => {
            let text: String = chars[range.clone()].iter().collect();
            let transformed = base64_decode_text(&text, context)?;
            Ok(single_change(chars, range, transformed))
        }
    }
}

fn single_change(chars: &[char], range: Range<usize>, transformed: String) -> Vec<Change> {
    let original: String = chars[range.clone()].iter().collect();
    if transformed == original {
        Vec::new()
    } else {
        vec![Change::new(range.start, range.end, transformed)]
    }
}

fn normalize_base64(input: &str) -> Result<Vec<u8>, TransformError> {
    let mut data = Vec::with_capacity(input.len());
    let mut padding = 0usize;
    let mut seen_padding = false;
    for byte in input.bytes() {
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'=' => {
                seen_padding = true;
                padding += 1;
                if padding > 2 {
                    return Err(TransformError::InvalidBase64);
                }
                continue;
            }
            _ => {
                if seen_padding {
                    return Err(TransformError::InvalidBase64);
                }
                let normalized = match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' => byte,
                    b'-' => b'+',
                    b'_' => b'/',
                    _ => return Err(TransformError::InvalidBase64),
                };
                data.push(normalized);
            }
        }
    }
    if data.len() % 4 == 1 {
        return Err(TransformError::InvalidBase64);
    }
    while data.len() % 4 != 0 {
        data.push(b'=');
    }
    STANDARD
        .decode(&data)
        .map_err(|_| TransformError::InvalidBase64)
}

fn base64_encode_text(
    text: &str,
    url_safe: bool,
    context: &EncodingContext<'_>,
) -> Result<String, TransformError> {
    let encoding = context.doc_encoding.unwrap_or(TextEncoding::Utf8);
    let bytes = encode_strict(text, encoding).ok_or_else(|| TransformError::EncodeFailed {
        encoding: encoding.label().to_owned(),
    })?;
    Ok(if url_safe {
        URL_SAFE_NO_PAD.encode(bytes)
    } else {
        STANDARD.encode(bytes)
    })
}

fn base64_decode_text(
    text: &str,
    context: &EncodingContext<'_>,
) -> Result<String, TransformError> {
    let bytes = normalize_base64(text)?;
    decode_payload_text(&bytes, context)
}

fn decode_payload_text(
    bytes: &[u8],
    context: &EncodingContext<'_>,
) -> Result<String, TransformError> {
    if let Some(encoding) = context.doc_encoding {
        if let Some(text) = decode_strict(bytes, encoding).filter(|text| is_text(text)) {
            return Ok(text);
        }
        if context.explicit {
            return Err(TransformError::DecodeFailed {
                encoding: encoding.label().to_owned(),
            });
        }
    }
    if let Some(encoding) = detect_payload_encoding(bytes, context.region) {
        if let Some(text) = decode_strict(bytes, encoding).filter(|text| is_text(text)) {
            return Ok(text);
        }
    }
    if let Some(encoding) = context.doc_encoding {
        Err(TransformError::DecodeFailed {
            encoding: encoding.label().to_owned(),
        })
    } else {
        Err(TransformError::DecodeUndetectable)
    }
}

fn is_unreserved(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | '~')
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn url_encode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut index = range.start;
    while index < range.end {
        if is_unreserved(chars[index]) {
            index += 1;
            continue;
        }
        let start = index;
        let mut inserted = String::new();
        while index < range.end && !is_unreserved(chars[index]) {
            let mut buffer = [0u8; 4];
            let encoded = chars[index].encode_utf8(&mut buffer);
            for byte in encoded.as_bytes() {
                inserted.push('%');
                inserted.push(HEX[(byte >> 4) as usize] as char);
                inserted.push(HEX[(byte & 0x0F) as usize] as char);
            }
            index += 1;
        }
        changes.push(Change::new(start, index, inserted));
    }
    changes
}

fn hex_digit(ch: char) -> Option<u8> {
    match ch {
        '0'..='9' => Some(ch as u8 - b'0'),
        'a'..='f' => Some(ch as u8 - b'a' + 10),
        'A'..='F' => Some(ch as u8 - b'A' + 10),
        _ => None,
    }
}

fn url_decode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut index = range.start;
    while index < range.end {
        if chars[index] == '%' {
            let start = index;
            let mut bytes = Vec::new();
            let mut consumed = 0usize;
            while index + 2 < range.end && chars[index] == '%' {
                let Some(high) = hex_digit(chars[index + 1]) else {
                    break;
                };
                let Some(low) = hex_digit(chars[index + 2]) else {
                    break;
                };
                bytes.push((high << 4) | low);
                index += 3;
                consumed += 3;
            }
            if consumed > 0 {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    changes.push(Change::new(start, start + consumed, text));
                }
                continue;
            }
        }
        index += 1;
    }
    changes
}

/// Writes one character as `\uXXXX` (uppercase) or a surrogate pair, matching
/// Winc's built-in "Character to Unicode Escape" command.
fn push_unicode_escape(out: &mut String, ch: char) {
    let mut units = [0u16; 2];
    for unit in ch.encode_utf16(&mut units) {
        out.push('\\');
        out.push('u');
        for shift in [12u32, 8, 4, 0] {
            out.push(HEX[((u32::from(*unit) >> shift) & 0xF) as usize] as char);
        }
    }
}

/// Whether a character is invisible or breaks lines (controls, line/paragraph
/// separators, zero-width and direction marks, BOM). Mirrors Winc's unescape
/// rule that such characters stay escaped.
fn invisible(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
        )
}

/// Port of Winc's `escape_unicode`: every non-ASCII character becomes
/// `\uXXXX` (supplementary characters become surrogate pairs). ASCII is kept,
/// except that a lone backslash directly before a non-ASCII character becomes
/// `\u005C` so decoding restores the original text.
fn unicode_encode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut index = range.start;
    while index < range.end {
        if chars[index] == '\\' {
            let start = index;
            while index < range.end && chars[index] == '\\' {
                index += 1;
            }
            let count = index - start;
            let followed_by_non_ascii = index < range.end && !chars[index].is_ascii();
            if followed_by_non_ascii && count % 2 == 1 {
                // Even leading backslashes stay; the lone one is escaped.
                let at = index - 1;
                changes.push(Change::new(at, at + 1, "\\u005C"));
            }
            // The non-ASCII character after the run is handled by the next loop.
            continue;
        }
        if !chars[index].is_ascii() {
            let mut escaped = String::new();
            push_unicode_escape(&mut escaped, chars[index]);
            changes.push(Change::new(index, index + 1, escaped));
        }
        index += 1;
    }
    changes
}

/// Reads a `\uXXXX` escape (plus an immediately following low surrogate for a
/// supplementary character) starting at `start`. Only lowercase `u` and exactly
/// four hex digits are accepted, like Winc's `unicode_escape_at`.
fn unicode_escape_at(chars: &[char], start: usize, end: usize) -> Option<(char, usize)> {
    let unit = |at: usize| -> Option<u32> {
        if at + 6 > end || chars.get(at) != Some(&'\\') || chars.get(at + 1) != Some(&'u') {
            return None;
        }
        let digits = chars.get(at + 2..at + 6)?;
        let mut value = 0u32;
        for digit in digits {
            value = value * 16 + digit.to_digit(16)?;
        }
        Some(value)
    };
    let first = unit(start)?;
    let (scalar, len) = if (0xD800..=0xDBFF).contains(&first) {
        let low = unit(start + 6).filter(|low| (0xDC00..=0xDFFF).contains(low))?;
        (0x1_0000 + ((first - 0xD800) << 10) + (low - 0xDC00), 12)
    } else {
        (first, 6)
    };
    let decoded = char::from_u32(scalar)?;
    (!invisible(decoded)).then_some((decoded, len))
}

/// Port of Winc's `unescape_unicode`: decodes visible `\uXXXX` escapes
/// (including ASCII ones and surrogate pairs). A doubled backslash is kept, and
/// lone surrogate, control or invisible results stay escaped.
fn unicode_decode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut index = range.start;
    while index < range.end {
        if chars[index] == '\\' {
            if index + 1 < range.end && chars[index + 1] == '\\' {
                index += 2;
                continue;
            }
            if let Some((decoded, len)) = unicode_escape_at(chars, index, range.end) {
                changes.push(Change::new(index, index + len, decoded.to_string()));
                index += len;
                continue;
            }
        }
        index += 1;
    }
    changes
}

fn xml_encode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    for index in range {
        let replacement = match chars[index] {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => Some("&quot;"),
            '\'' => Some("&apos;"),
            _ => None,
        };
        if let Some(replacement) = replacement {
            changes.push(Change::new(index, index + 1, replacement));
        }
    }
    changes
}

fn is_xml_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

/// Parses one entity starting at `chars[start] == '&'` and returns the number of
/// characters it spans plus the replacement text.
fn xml_entity_at(chars: &[char], start: usize, end: usize) -> Option<(usize, String)> {
    // Numeric references may carry leading zeros; allow a generous window and
    // leave anything longer unchanged.
    let limit = (start + 256).min(end);
    let mut semicolon = None;
    for index in start + 1..limit {
        match chars[index] {
            ';' => {
                semicolon = Some(index);
                break;
            }
            '&' | '<' => return None,
            _ => {}
        }
    }
    let semicolon = semicolon?;
    let body: String = chars[start + 1..semicolon].iter().collect();
    let consumed = semicolon - start + 1;
    if let Some(rest) = body.strip_prefix('#') {
        let (radix, digits) = match rest.strip_prefix(['x', 'X']) {
            Some(hex) => (16u32, hex),
            None => (10u32, rest),
        };
        let valid_digits = match radix {
            16 => !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
            _ => !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()),
        };
        if !valid_digits {
            return None;
        }
        let value = u32::from_str_radix(digits, radix).ok()?;
        let ch = char::from_u32(value)?;
        if !is_xml_char(ch) {
            return None;
        }
        Some((consumed, ch.to_string()))
    } else {
        let ch = match body.as_str() {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => return None,
        };
        Some((consumed, ch.to_string()))
    }
}

fn xml_decode_changes(chars: &[char], range: Range<usize>) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut index = range.start;
    while index < range.end {
        if chars[index] == '&' {
            if let Some((consumed, inserted)) = xml_entity_at(chars, index, range.end) {
                changes.push(Change::new(index, index + consumed, inserted));
                index += consumed;
                continue;
            }
        }
        index += 1;
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_index::apply_changes;

    fn utf8_context() -> EncodingContext<'static> {
        EncodingContext {
            doc_encoding: Some(TextEncoding::Utf8),
            explicit: true,
            region: Some("cn"),
        }
    }

    fn auto_context(encoding: Option<TextEncoding>) -> EncodingContext<'static> {
        EncodingContext {
            doc_encoding: encoding,
            explicit: false,
            region: Some("cn"),
        }
    }

    fn run(operation: Operation, text: &str, context: &EncodingContext<'_>) -> Result<String, TransformError> {
        let chars: Vec<char> = text.chars().collect();
        let changes = transform_range(operation, &chars, 0..chars.len(), context)?;
        Ok(apply_changes(&chars, &changes))
    }

    #[test]
    fn base64_standard_roundtrip() {
        let ctx = utf8_context();
        assert_eq!(
            run(Operation::Base64Encode, "hello", &ctx).unwrap(),
            "aGVsbG8="
        );
        assert_eq!(
            run(Operation::Base64Decode, "aGVsbG8=", &ctx).unwrap(),
            "hello"
        );
        assert_eq!(
            run(Operation::Base64Decode, "aG Vs\nbG8", &ctx).unwrap(),
            "hello"
        );
        assert_eq!(
            run(Operation::Base64Decode, "5Lit5paH", &ctx).unwrap(),
            "中文"
        );
        // Decoding URL-safe text with the standard decoder is accepted.
        assert_eq!(run(Operation::Base64Decode, "77-_", &ctx).unwrap(), "\u{FFFF}");
        assert_eq!(run(Operation::Base64Decode, "w78", &ctx).unwrap(), "ÿ");
    }

    #[test]
    fn base64_url_safe_uses_unpadded_url_alphabet() {
        let ctx = utf8_context();
        // U+FFFF is EF BF BF in UTF-8: base64 "77+/" → URL safe "77-_".
        assert_eq!(
            run(Operation::Base64UrlEncode, "\u{FFFF}", &ctx).unwrap(),
            "77-_"
        );
        assert_eq!(
            run(Operation::Base64UrlDecode, "77-_", &ctx).unwrap(),
            "\u{FFFF}"
        );
        assert_eq!(
            run(Operation::Base64UrlDecode, "77-_=", &ctx).unwrap(),
            "\u{FFFF}"
        );
        assert_eq!(
            run(Operation::Base64Encode, "\u{FFFF}", &ctx).unwrap(),
            "77+/"
        );
        // Padding is omitted for URL Safe encoding.
        assert_eq!(run(Operation::Base64UrlEncode, "ÿ", &ctx).unwrap(), "w78");
        assert_eq!(run(Operation::Base64Encode, "ÿ", &ctx).unwrap(), "w78=");
    }

    #[test]
    fn base64_rejects_invalid_input() {
        let ctx = utf8_context();
        for bad in ["!", "A", "AAAAA", "AA=A", "====", "中"] {
            assert_eq!(
                run(Operation::Base64Decode, bad, &ctx),
                Err(TransformError::InvalidBase64),
                "input {bad:?}"
            );
        }
    }

    #[test]
    fn base64_uses_document_encoding() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let ctx = EncodingContext {
            doc_encoding: Some(gbk),
            explicit: false,
            region: Some("cn"),
        };
        let encoded = run(Operation::Base64Encode, "中文", &ctx).unwrap();
        // The encoded bytes are GBK, not UTF-8.
        let decoded_bytes = STANDARD.decode(encoded.as_bytes()).unwrap();
        assert_eq!(decoded_bytes, vec![0xD6, 0xD0, 0xCE, 0xC4]);
        let payload = STANDARD.encode([0xD6u8, 0xD0, 0xCE, 0xC4]);
        assert_eq!(
            run(Operation::Base64Decode, &payload, &ctx).unwrap(),
            "中文"
        );
    }

    #[test]
    fn base64_encode_reports_unrepresentable_characters() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let ctx = EncodingContext {
            doc_encoding: Some(gbk),
            explicit: true,
            region: Some("cn"),
        };
        assert_eq!(
            run(Operation::Base64Encode, "中文😀", &ctx),
            Err(TransformError::EncodeFailed {
                encoding: "GBK".to_owned()
            })
        );
        let gb18030 = EncodingContext {
            doc_encoding: Some(TextEncoding::Legacy(encoding_rs::GB18030)),
            explicit: true,
            region: Some("cn"),
        };
        assert!(run(Operation::Base64Encode, "中文😀", &gb18030).is_ok());
    }

    #[test]
    fn base64_explicit_decode_does_not_fall_back() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let ctx = EncodingContext {
            doc_encoding: Some(gbk),
            explicit: true,
            region: Some("cn"),
        };
        // A single trailing GBK lead byte is not valid GBK.
        let payload = STANDARD.encode([0xD6u8]);
        assert_eq!(
            run(Operation::Base64Decode, &payload, &ctx),
            Err(TransformError::DecodeFailed {
                encoding: "GBK".to_owned()
            })
        );
    }

    #[test]
    fn base64_auto_decode_falls_back_to_payload_detection() {
        // The document is GBK but the payload is UTF-16LE "hi".
        let ctx = auto_context(Some(TextEncoding::Legacy(encoding_rs::GBK)));
        let payload = STANDARD.encode([b'h', 0, b'i', 0]);
        assert_eq!(
            run(Operation::Base64Decode, &payload, &ctx).unwrap(),
            "hi"
        );
        // No document encoding: UTF-8 is used for detection.
        let ctx = auto_context(None);
        let payload = STANDARD.encode("中文".as_bytes());
        assert_eq!(
            run(Operation::Base64Decode, &payload, &ctx).unwrap(),
            "中文"
        );
        // Binary data is rejected.
        let payload = STANDARD.encode([0u8, 1, 2, 3, 0xFF, 0xFE, 0xFD]);
        assert_eq!(
            run(Operation::Base64Decode, &payload, &ctx),
            Err(TransformError::DecodeUndetectable)
        );
    }

    #[test]
    fn base64_empty_input() {
        let ctx = utf8_context();
        assert_eq!(run(Operation::Base64Encode, "", &ctx).unwrap(), "");
        assert_eq!(run(Operation::Base64Decode, "", &ctx).unwrap(), "");
    }

    #[test]
    fn xml_encode_and_decode() {
        let ctx = utf8_context();
        assert_eq!(
            run(Operation::XmlEncode, "<a href=\"x\">'&'</a>", &ctx).unwrap(),
            "&lt;a href=&quot;x&quot;&gt;&apos;&amp;&apos;&lt;/a&gt;"
        );
        let encoded = "&lt;a&gt; &amp; &quot; &#20013;&#x6587; &unknown; &#x110000;";
        assert_eq!(
            run(Operation::XmlDecode, encoded, &ctx).unwrap(),
            "<a> & \" 中文 &unknown; &#x110000;"
        );
        // Single pass: &amp;lt; becomes &lt;, not <.
        assert_eq!(run(Operation::XmlDecode, "&amp;lt;", &ctx).unwrap(), "&lt;");
        // Leading zeros in numeric references are allowed.
        assert_eq!(
            run(
                Operation::XmlDecode,
                "&#0000000000000000000000000000000000000065;",
                &ctx
            )
            .unwrap(),
            "A"
        );
    }

    #[test]
    fn url_encode_and_decode() {
        let ctx = utf8_context();
        assert_eq!(
            run(Operation::UrlEncode, "a b/中?x=1&y=~-._", &ctx).unwrap(),
            "a%20b%2F%E4%B8%AD%3Fx%3D1%26y%3D~-._"
        );
        assert_eq!(
            run(Operation::UrlDecode, "a%20b%2F%E4%B8%AD%3Fx%3D1%26y%3D~-._", &ctx).unwrap(),
            "a b/中?x=1&y=~-._"
        );
        // Literal plus stays plus.
        assert_eq!(run(Operation::UrlDecode, "a+b", &ctx).unwrap(), "a+b");
        // Malformed or invalid UTF-8 percent sequences stay unchanged.
        assert_eq!(run(Operation::UrlDecode, "%ZZ%4", &ctx).unwrap(), "%ZZ%4");
        assert_eq!(run(Operation::UrlDecode, "%E4%B8", &ctx).unwrap(), "%E4%B8");
        // An invalid consecutive percent run is kept as a whole.
        assert_eq!(
            run(Operation::UrlDecode, "%E4%B8%AD%E4%B8", &ctx).unwrap(),
            "%E4%B8%AD%E4%B8"
        );
        // A raw character separates runs, so the valid run still decodes.
        assert_eq!(
            run(Operation::UrlDecode, "%E4%B8%ADx%E4%B8", &ctx).unwrap(),
            "中x%E4%B8"
        );
        assert_eq!(run(Operation::UrlDecode, "%2520", &ctx).unwrap(), "%20");
    }

    #[test]
    fn xml_and_url_only_touch_changed_spans() {
        let chars: Vec<char> = "plain <x> text".chars().collect();
        let changes = transform_range(
            Operation::XmlEncode,
            &chars,
            0..chars.len(),
            &utf8_context(),
        )
        .unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].start, 6);
        assert_eq!(changes[0].end, 7);
        assert_eq!(changes[1].start, 8);
        assert_eq!(changes[1].end, 9);
    }

    #[test]
    fn unicode_encode_matches_winc_builtin() {
        let ctx = utf8_context();
        assert_eq!(run(Operation::UnicodeEncode, "hello", &ctx).unwrap(), "hello");
        assert_eq!(
            run(Operation::UnicodeEncode, "a中😀", &ctx).unwrap(),
            r"a\u4E2D\uD83D\uDE00"
        );
        // ASCII stays; existing escapes are not escaped again.
        assert_eq!(
            run(Operation::UnicodeEncode, r"\u4E2D", &ctx).unwrap(),
            r"\u4E2D"
        );
        // A lone backslash before a non-ASCII character becomes \u005C so decoding
        // can restore the original.
        assert_eq!(
            run(Operation::UnicodeEncode, r"\中", &ctx).unwrap(),
            r"\u005C\u4E2D"
        );
        assert_eq!(
            run(Operation::UnicodeEncode, r"\\中", &ctx).unwrap(),
            r"\\\u4E2D"
        );
        assert_eq!(
            run(Operation::UnicodeEncode, r"\\\中", &ctx).unwrap(),
            r"\\\u005C\u4E2D"
        );
        // Backslashes before ASCII are untouched.
        assert_eq!(
            run(Operation::UnicodeEncode, r"\\abc", &ctx).unwrap(),
            r"\\abc"
        );
    }

    #[test]
    fn unicode_decode_matches_winc_builtin() {
        let ctx = utf8_context();
        assert_eq!(
            run(Operation::UnicodeDecode, r"\u4E2D\uD83D\uDE00", &ctx).unwrap(),
            "中😀"
        );
        // Hex digits may be lower case; ASCII escapes decode in the editor command.
        assert_eq!(run(Operation::UnicodeDecode, r"\u4e2d", &ctx).unwrap(), "中");
        assert_eq!(run(Operation::UnicodeDecode, r"\u0041", &ctx).unwrap(), "A");
        // Doubled backslashes are kept as a pair.
        assert_eq!(
            run(Operation::UnicodeDecode, r"\\u4E2D", &ctx).unwrap(),
            r"\\u4E2D"
        );
        assert_eq!(
            run(Operation::UnicodeDecode, r"\\\u4E2D", &ctx).unwrap(),
            r"\\中"
        );
        // Lone surrogates, controls and invisible characters stay escaped.
        for kept in [
            r"\uD83D",
            r"\u000A",
            r"\u0000",
            r"\u200B",
            r"\u2028",
            r"\uFEFF",
        ] {
            assert_eq!(run(Operation::UnicodeDecode, kept, &ctx).unwrap(), kept);
        }
        // Malformed escapes and uppercase U are not decoded.
        for kept in [r"\u12", r"\x4E2D", r"\U0001F600", r"\u4E2G"] {
            assert_eq!(run(Operation::UnicodeDecode, kept, &ctx).unwrap(), kept);
        }
    }

    #[test]
    fn unicode_encode_decode_roundtrip_for_visible_text() {
        let ctx = utf8_context();
        let original = "中文😀 a\\中 \\abc";
        let encoded = run(Operation::UnicodeEncode, original, &ctx).unwrap();
        assert_eq!(
            run(Operation::UnicodeDecode, &encoded, &ctx).unwrap(),
            original
        );
    }

    #[test]
    fn action_names_map_to_operations() {
        for (action, operation) in [
            ("base64encode", Operation::Base64Encode),
            ("base64decode", Operation::Base64Decode),
            ("base64urlencode", Operation::Base64UrlEncode),
            ("base64urldecode", Operation::Base64UrlDecode),
            ("xmlencode", Operation::XmlEncode),
            ("xmldecode", Operation::XmlDecode),
            ("urlencode", Operation::UrlEncode),
            ("urldecode", Operation::UrlDecode),
            ("unicodeencode", Operation::UnicodeEncode),
            ("unicodedecode", Operation::UnicodeDecode),
        ] {
            assert_eq!(Operation::from_action(action), Some(operation));
            assert_eq!(operation.action_name(), action);
        }
        assert_eq!(Operation::from_action("unknown"), None);
    }
}