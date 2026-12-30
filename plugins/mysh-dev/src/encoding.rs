//! Text encodings for Base64 payloads and for detecting the encoding of the
//! document's file.
//!
//! Winc 0.4.0 does not expose the document encoding through its plugin protocol.
//! We therefore read the first 64 KiB of the file through `winc/readFile` and
//! reproduce Winc's own detection order: BOM, unmarked UTF-16 heuristic, valid
//! UTF-8, then chardetng (GBK is widened to GB18030, as Winc does for writing).
//! The plugin setting can override the detected encoding.

use encoding_rs::Encoding;
use std::borrow::Cow;

pub const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const UTF16LE_BOM: [u8; 2] = [0xFF, 0xFE];
const UTF16BE_BOM: [u8; 2] = [0xFE, 0xFF];

/// Bytes requested per `winc/readFile` chunk (Winc's maximum chunk is 512 KiB).
pub const READ_CHUNK_BYTES: usize = 512 << 10;
/// Bytes fed to chardetng, mirroring Winc's detection sample.
const DETECT_SAMPLE_BYTES: usize = 64 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    /// UTF-8 without BOM (UTF-8 BOM documents use this for their text content).
    Utf8,
    /// UTF-16 little endian; no BOM is written when encoding.
    Utf16Le,
    /// UTF-16 big endian; no BOM is written when encoding.
    Utf16Be,
    /// Any legacy encoding known to `encoding_rs` (GBK, GB18030, Big5, ...).
    Legacy(&'static Encoding),
}

impl TextEncoding {
    /// Human-readable label used in settings and error messages.
    pub fn label(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::Utf16Le => "UTF-16LE",
            TextEncoding::Utf16Be => "UTF-16BE",
            TextEncoding::Legacy(encoding) => match encoding.name() {
                "gb18030" => "GB18030",
                "GBK" => "GBK",
                "Big5" => "Big5",
                "Shift_JIS" => "Shift_JIS",
                "EUC-JP" => "EUC-JP",
                "EUC-KR" => "EUC-KR",
                "windows-1252" => "Windows-1252",
                "windows-1251" => "Windows-1251",
                "windows-1250" => "Windows-1250",
                "KOI8-R" => "KOI8-R",
                "macintosh" => "Macintosh",
                other => other,
            },
        }
    }

    /// Parses one of the values offered by the `base64Encoding` setting.
    /// `auto` and unknown values are not encodings and return `None`.
    pub fn from_setting(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "" | "auto" => None,
            "utf-8" | "utf8" => Some(TextEncoding::Utf8),
            "utf-16le" | "utf16le" => Some(TextEncoding::Utf16Le),
            "utf-16be" | "utf16be" => Some(TextEncoding::Utf16Be),
            _ => {
                let encoding = Encoding::for_label_no_replacement(value.as_bytes())?;
                if encoding == encoding_rs::UTF_8 {
                    Some(TextEncoding::Utf8)
                } else if encoding == encoding_rs::UTF_16LE {
                    Some(TextEncoding::Utf16Le)
                } else if encoding == encoding_rs::UTF_16BE {
                    Some(TextEncoding::Utf16Be)
                } else if encoding == encoding_rs::REPLACEMENT {
                    None
                } else {
                    Some(TextEncoding::Legacy(encoding))
                }
            }
        }
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units = bytes.chunks_exact(2).map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    let mut out = String::with_capacity(bytes.len() / 2);
    for unit in char::decode_utf16(units) {
        out.push(unit.ok()?);
    }
    Some(out)
}

/// Decodes `bytes` strictly with `encoding`. A leading BOM that belongs to the
/// encoding is removed. Invalid byte sequences return `None` instead of U+FFFD.
pub fn decode_strict(bytes: &[u8], encoding: TextEncoding) -> Option<String> {
    match encoding {
        TextEncoding::Utf8 => {
            let bytes = bytes.strip_prefix(&UTF8_BOM).unwrap_or(bytes);
            std::str::from_utf8(bytes).ok().map(str::to_owned)
        }
        TextEncoding::Utf16Le => {
            let bytes = bytes.strip_prefix(&UTF16LE_BOM).unwrap_or(bytes);
            decode_utf16(bytes, true)
        }
        TextEncoding::Utf16Be => {
            let bytes = bytes.strip_prefix(&UTF16BE_BOM).unwrap_or(bytes);
            decode_utf16(bytes, false)
        }
        TextEncoding::Legacy(encoding) => encoding
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(Cow::into_owned),
    }
}

/// Encodes `text` strictly with `encoding`; no BOM is written. Returns `None`
/// when the encoding cannot represent a character of the text.
pub fn encode_strict(text: &str, encoding: TextEncoding) -> Option<Vec<u8>> {
    match encoding {
        TextEncoding::Utf8 => Some(text.as_bytes().to_vec()),
        TextEncoding::Utf16Le => Some(
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>(),
        ),
        TextEncoding::Utf16Be => Some(
            text.encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<u8>>(),
        ),
        TextEncoding::Legacy(encoding) => {
            let (bytes, _, unmappable) = encoding.encode(text);
            (!unmappable).then(|| bytes.into_owned())
        }
    }
}

fn bom_encoding(bytes: &[u8]) -> Option<TextEncoding> {
    if bytes.starts_with(&UTF8_BOM) {
        Some(TextEncoding::Utf8)
    } else if bytes.starts_with(&UTF16LE_BOM) {
        Some(TextEncoding::Utf16Le)
    } else if bytes.starts_with(&UTF16BE_BOM) {
        Some(TextEncoding::Utf16Be)
    } else {
        None
    }
}

fn is_text_char(ch: char) -> bool {
    // Mirrors `winc_search::file::is_text_char`: only ASCII controls are
    // considered, and tab, newline, carriage return, backspace, form feed and
    // escape are allowed in text (C1 controls are allowed too).
    !ch.is_ascii_control() || matches!(ch, '\t' | '\n' | '\r' | '\x08' | '\x0c' | '\x1b')
}

/// Whether decoded text is displayable text rather than binary data, using the
/// same character rules as Winc's text detection.
pub fn is_text(text: &str) -> bool {
    text.chars().all(is_text_char)
}

/// Detects UTF-16 without a BOM using the same heuristic as Winc: the first 512
/// bytes must alternate ASCII characters and NUL bytes, contain few pairs without
/// NUL, and decode to text characters. Returns the byte order.
fn unmarked_utf16(bytes: &[u8]) -> Option<TextEncoding> {
    let head = &bytes[..bytes.len().min(512)];
    if head.len() % 2 == 1 || head.is_empty() {
        return None;
    }
    let pairs = head.as_chunks::<2>().0;
    let nuls = |at: usize| pairs.iter().filter(|pair| pair[at] == 0).count();
    let (even, odd) = (nuls(0), nuls(1));
    let (ascii, other) = (even.max(odd), even.min(odd));
    if ascii == 0 || ascii * 4 < pairs.len() || other * 4 > ascii {
        return None;
    }
    let wide = pairs.iter().filter(|pair| !pair.contains(&0));
    let wide_count = wide.clone().count();
    let visible = wide.filter(|pair| pair.iter().all(|byte| matches!(byte, b' '..=b'~')));
    if visible.count() * 4 > wide_count * 3 {
        return None;
    }
    let little_endian = odd > even;
    let mut units: Vec<u16> = pairs
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    // The sniffed prefix may end in the middle of a surrogate pair.
    if units
        .last()
        .is_some_and(|unit| (0xD800..0xDC00).contains(unit))
    {
        units.pop();
    }
    let valid = char::decode_utf16(units).all(|unit| unit.is_ok_and(is_text_char));
    if !valid {
        return None;
    }
    Some(if little_endian {
        TextEncoding::Utf16Le
    } else {
        TextEncoding::Utf16Be
    })
}

fn utf8_prefix_ok(bytes: &[u8], complete: bool) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(error) => !complete && error.error_len().is_none(),
    }
}

/// Winc's "mostly UTF-8" tolerance (8 valid non-ASCII bytes per broken spot).
fn mostly_utf8(bytes: &[u8], complete: bool) -> bool {
    let mut good: u64 = 0;
    let mut bad: u64 = 0;
    let mut used = 0usize;
    for chunk in bytes.utf8_chunks() {
        let valid = chunk.valid();
        good += valid.as_bytes().iter().filter(|&&byte| byte >= 0xc0).count() as u64;
        used += valid.len();
        let invalid = chunk.invalid();
        if !invalid.is_empty() {
            if !complete
                && used + invalid.len() == bytes.len()
                && std::str::from_utf8(invalid).is_err_and(|error| error.error_len().is_none())
            {
                return good >= 8 * bad;
            }
            bad += 1;
            used += invalid.len();
        }
    }
    good >= 8 * bad
}

/// Mirrors `winc_search::text::detection_sample`: skip the ASCII-only part of a
/// complete file, start at the beginning of the line holding the first non-ASCII
/// byte (or at most half a sample before it), and take at most 64 KiB. The
/// boolean says whether the sample reaches the end of the file.
fn detection_sample(bytes: &[u8]) -> (&[u8], bool) {
    let first = bytes
        .iter()
        .position(|byte| !byte.is_ascii())
        .unwrap_or(0);
    let line_start = bytes[..first]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |index| index + 1);
    let start = line_start.max(first.saturating_sub(DETECT_SAMPLE_BYTES / 2));
    let end = bytes.len().min(start + DETECT_SAMPLE_BYTES);
    (&bytes[start..end], end == bytes.len())
}

fn guess_legacy(
    bytes: &[u8],
    complete: bool,
    region: Option<&str>,
) -> Option<&'static Encoding> {
    let (sample, last) = if complete {
        detection_sample(bytes)
    } else {
        (bytes, false)
    };
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(sample, last);
    let guess = detector.guess(region.map(str::as_bytes), false);
    if guess == encoding_rs::UTF_8 || guess == encoding_rs::REPLACEMENT {
        return None;
    }
    // A GBK guess may contain four-byte GB18030 characters; Winc records such
    // files as GB18030 so they can be written back.
    Some(if guess == encoding_rs::GBK {
        encoding_rs::GB18030
    } else {
        guess
    })
}

/// Whether the (possibly incomplete) prefix in `sample` can be decoded strictly
/// with `encoding`. An incomplete multi-byte sequence at the end is tolerated.
fn strict_decode_prefix(sample: &[u8], encoding: TextEncoding, complete: bool) -> bool {
    if complete {
        return decode_strict(sample, encoding).is_some();
    }
    for trim in 0..=3usize {
        let Some(end) = sample.len().checked_sub(trim) else {
            break;
        };
        if end == 0 {
            continue;
        }
        if decode_strict(&sample[..end], encoding).is_some() {
            return true;
        }
    }
    false
}

/// Detects the encoding of the document's file. `complete` is true when `data`
/// is the whole file; the plugin reads the whole file (up to Winc's 16 MiB text
/// limit) so the result matches Winc's own open logic. When only a prefix could
/// be read, a best-effort prefix detection is used. Returns `None` when nothing
/// suitable is recognized.
pub fn detect_file_encoding(
    data: &[u8],
    complete: bool,
    region: Option<&str>,
) -> Option<TextEncoding> {
    if data.is_empty() {
        return Some(TextEncoding::Utf8);
    }
    if let Some(encoding) = bom_encoding(data) {
        return Some(encoding);
    }
    if let Some(encoding) = unmarked_utf16(data) {
        if strict_decode_prefix(data, encoding, complete) {
            return Some(encoding);
        }
    }
    if complete {
        if std::str::from_utf8(data).is_ok() {
            return Some(TextEncoding::Utf8);
        }
        // Winc shows mostly-UTF-8 files as lossy UTF-8; keeping UTF-8 here makes
        // Base64 payload detection behave the same way.
        if mostly_utf8(data, true) {
            return Some(TextEncoding::Utf8);
        }
        let guessed = guess_legacy(data, true, region)?;
        let encoding = TextEncoding::Legacy(guessed);
        // Winc requires the guessed encoding to decode the whole file without
        // replacement; otherwise the document opens as lossy/read-only.
        return decode_strict(data, encoding).is_some().then_some(encoding);
    }
    if utf8_prefix_ok(data, false) || mostly_utf8(data, false) {
        return Some(TextEncoding::Utf8);
    }
    let guessed = guess_legacy(data, false, region)?;
    let encoding = TextEncoding::Legacy(guessed);
    strict_decode_prefix(data, encoding, false).then_some(encoding)
}

/// Detects the encoding of a complete Base64 payload. Only encodings that decode
/// the whole payload without errors are accepted.
pub fn detect_payload_encoding(bytes: &[u8], region: Option<&str>) -> Option<TextEncoding> {
    if let Some(encoding) = bom_encoding(bytes) {
        if decode_strict(bytes, encoding).is_some_and(|text| is_text(&text)) {
            return Some(encoding);
        }
    }
    if !bytes.is_empty() {
        if let Some(encoding) = unmarked_utf16(bytes) {
            if decode_strict(bytes, encoding).is_some_and(|text| is_text(&text)) {
                return Some(encoding);
            }
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        if is_text(text) {
            return Some(TextEncoding::Utf8);
        }
    }
    let guessed = guess_legacy(bytes, true, region)?;
    let encoding = TextEncoding::Legacy(guessed);
    decode_strict(bytes, encoding)
        .filter(|text| is_text(text))
        .map(|_| encoding)
}

/// Derives Winc's chardetng region hint from a BCP 47 locale, e.g. `zh-CN` → `cn`,
/// `zh-Hant` → `tw`, `ja` → `jp`.
pub fn region_of(locale: &str) -> Option<String> {
    let language = locale.split(['.', '@']).next()?;
    let parts: Vec<&str> = language.split(['-', '_']).collect();
    if let Some(region) = parts
        .iter()
        .skip(1)
        .find(|part| part.len() == 2 && part.chars().all(|ch| ch.is_ascii_alphabetic()))
    {
        return Some(region.to_ascii_lowercase());
    }
    let script = parts.get(1).map(|part| part.to_ascii_lowercase());
    match (parts[0].to_ascii_lowercase().as_str(), script.as_deref()) {
        ("zh", Some("hant")) => Some("tw".to_owned()),
        ("zh", _) => Some("cn".to_owned()),
        ("ja", _) => Some("jp".to_owned()),
        ("ko", _) => Some("kr".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_labels_parse() {
        assert_eq!(TextEncoding::from_setting("UTF-8"), Some(TextEncoding::Utf8));
        assert_eq!(
            TextEncoding::from_setting("UTF-16LE"),
            Some(TextEncoding::Utf16Le)
        );
        assert_eq!(
            TextEncoding::from_setting("UTF-16BE"),
            Some(TextEncoding::Utf16Be)
        );
        assert_eq!(
            TextEncoding::from_setting("GBK"),
            Some(TextEncoding::Legacy(encoding_rs::GBK))
        );
        assert_eq!(
            TextEncoding::from_setting("GB18030"),
            Some(TextEncoding::Legacy(encoding_rs::GB18030))
        );
        assert_eq!(TextEncoding::from_setting("auto"), None);
        assert_eq!(TextEncoding::from_setting("no-such-encoding"), None);
    }

    #[test]
    fn utf8_roundtrip_and_bom() {
        let bytes = encode_strict("中文abc", TextEncoding::Utf8).unwrap();
        assert_eq!(
            decode_strict(&bytes, TextEncoding::Utf8).as_deref(),
            Some("中文abc")
        );
        let mut with_bom = UTF8_BOM.to_vec();
        with_bom.extend_from_slice(&bytes);
        assert_eq!(
            decode_strict(&with_bom, TextEncoding::Utf8).as_deref(),
            Some("中文abc")
        );
        // Invalid UTF-8 is rejected instead of producing replacement characters.
        assert_eq!(decode_strict(&[0xE4, 0xB8], TextEncoding::Utf8), None);
        // A UTF-16 BOM is not a UTF-8 BOM and is kept as U+FFFD-free text only if valid.
        assert_eq!(decode_strict(&[0xFF, 0xFE], TextEncoding::Utf8), None);
    }

    #[test]
    fn utf16_roundtrip_and_bom() {
        for encoding in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
            let bytes = encode_strict("中文 😀", encoding).unwrap();
            assert_eq!(
                decode_strict(&bytes, encoding).as_deref(),
                Some("中文 😀")
            );
        }
        let mut le = UTF16LE_BOM.to_vec();
        le.extend_from_slice(&encode_strict("hello", TextEncoding::Utf16Le).unwrap());
        assert_eq!(decode_strict(&le, TextEncoding::Utf16Le).as_deref(), Some("hello"));
        assert_eq!(decode_strict(&le, TextEncoding::Utf8), None);
        // Odd length and unpaired surrogates are rejected.
        assert_eq!(decode_strict(&[0x41, 0x00, 0x42], TextEncoding::Utf16Le), None);
        assert_eq!(decode_strict(&[0x00, 0xD8], TextEncoding::Utf16Le), None);
    }

    #[test]
    fn gbk_roundtrip_and_rejections() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let bytes = encode_strict("中文", gbk).unwrap();
        assert_eq!(bytes, vec![0xD6, 0xD0, 0xCE, 0xC4]);
        assert_eq!(decode_strict(&bytes, gbk).as_deref(), Some("中文"));
        // GBK cannot encode emoji; GB18030 can.
        assert_eq!(encode_strict("中文😀", gbk), None);
        let gb18030 = TextEncoding::Legacy(encoding_rs::GB18030);
        let bytes = encode_strict("中文😀", gb18030).unwrap();
        assert_eq!(decode_strict(&bytes, gb18030).as_deref(), Some("中文😀"));
        // Truncated double-byte sequence.
        assert_eq!(decode_strict(&[0xD6], gbk), None);
    }

    #[test]
    fn detects_boms_and_utf8() {
        let region = Some("cn");
        assert_eq!(
            detect_file_encoding(b"hello", true, region),
            Some(TextEncoding::Utf8)
        );
        assert_eq!(
            detect_file_encoding(&[0xEF, 0xBB, 0xBF, b'a'], true, region),
            Some(TextEncoding::Utf8)
        );
        assert_eq!(
            detect_file_encoding(&[0xFF, 0xFE, b'a', 0], true, region),
            Some(TextEncoding::Utf16Le)
        );
        assert_eq!(
            detect_file_encoding(&[0xFE, 0xFF, 0, b'a'], true, region),
            Some(TextEncoding::Utf16Be)
        );
        assert_eq!(
            detect_file_encoding(&[0xE4, 0xB8, 0xAD], true, region),
            Some(TextEncoding::Utf8)
        );
    }

    #[test]
    fn detects_unmarked_utf16() {
        let le = encode_strict("Hello world", TextEncoding::Utf16Le).unwrap();
        let be = encode_strict("Hello world", TextEncoding::Utf16Be).unwrap();
        assert_eq!(
            detect_file_encoding(&le, true, Some("us")),
            Some(TextEncoding::Utf16Le)
        );
        assert_eq!(
            detect_file_encoding(&be, true, Some("us")),
            Some(TextEncoding::Utf16Be)
        );
        assert_eq!(
            detect_payload_encoding(&le, Some("us")),
            Some(TextEncoding::Utf16Le)
        );
    }

    #[test]
    fn detects_gbk_with_region_hint() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let text = "中文测试内容：这是一个用于检测编码的示例文档，包含足够多的汉字。".repeat(4);
        let bytes = encode_strict(&text, gbk).unwrap();
        let detected = detect_file_encoding(&bytes, true, Some("cn"));
        assert_eq!(
            detected,
            Some(TextEncoding::Legacy(encoding_rs::GB18030)),
            "detected {detected:?}"
        );
        let detected = detect_payload_encoding(&bytes, Some("cn"));
        assert_eq!(detected, Some(TextEncoding::Legacy(encoding_rs::GB18030)));
    }

    #[test]
    fn detects_gbk_after_long_ascii_prefix_in_complete_file() {
        // The first 64 KiB are pure ASCII, so a first-chunk-only detector would
        // wrongly choose UTF-8; whole-file detection skips the ASCII prefix.
        let mut bytes = vec![b'a'; 100_000];
        let text = "中文测试内容：这是一个用于检测编码的示例文档，包含足够多的汉字。".repeat(4);
        bytes.extend_from_slice(&encode_strict(&text, TextEncoding::Legacy(encoding_rs::GBK)).unwrap());
        assert_eq!(
            detect_file_encoding(&bytes, true, Some("cn")),
            Some(TextEncoding::Legacy(encoding_rs::GB18030))
        );
        // A prefix-only read is explicitly best effort and must not claim more.
        assert_eq!(
            detect_file_encoding(&bytes[..64 << 10], false, Some("cn")),
            Some(TextEncoding::Utf8)
        );
        // The same bytes through payload detection take the same sample path.
        assert_eq!(
            detect_payload_encoding(&bytes, Some("cn")),
            Some(TextEncoding::Legacy(encoding_rs::GB18030))
        );
    }

    #[test]
    fn detects_partial_prefix_at_multibyte_boundary() {
        // Cut a valid UTF-8 string in the middle of a character; still UTF-8.
        let text = "abc中文".repeat(100);
        let bytes = text.as_bytes();
        let cut = &bytes[..bytes.len() - 1];
        assert_eq!(
            detect_file_encoding(cut, false, Some("cn")),
            Some(TextEncoding::Utf8)
        );
    }

    #[test]
    fn payload_detection_falls_back_and_rejects_binary() {
        let gbk = TextEncoding::Legacy(encoding_rs::GBK);
        let bytes = encode_strict("中文解码测试，内容足够长以便检测。", gbk).unwrap();
        assert_eq!(
            detect_payload_encoding(&bytes, Some("cn")),
            Some(TextEncoding::Legacy(encoding_rs::GB18030))
        );
        assert_eq!(
            detect_payload_encoding("plain ascii".as_bytes(), Some("us")),
            Some(TextEncoding::Utf8)
        );
        // Random binary bytes do not decode as any text encoding.
        let binary = [0u8, 1, 2, 3, 0xFF, 0xFE, 0xFD, 0xFC, 0x00, 0x80];
        assert_eq!(detect_payload_encoding(&binary, Some("us")), None);
    }

    #[test]
    fn regions_from_locale() {
        assert_eq!(region_of("zh-CN").as_deref(), Some("cn"));
        assert_eq!(region_of("zh-Hant").as_deref(), Some("tw"));
        assert_eq!(region_of("zh_Hans_CN").as_deref(), Some("cn"));
        assert_eq!(region_of("ja-JP").as_deref(), Some("jp"));
        assert_eq!(region_of("ko").as_deref(), Some("kr"));
        assert_eq!(region_of("en-US").as_deref(), Some("us"));
        assert_eq!(region_of("de").as_deref(), None);
    }
}