//! Locale tables for user-facing plugin messages.
//!
//! The same flat JSON tables in `locales/` are used by the Winc manifest
//! (`%key%` references in `plugin.json`, e.g. menu item titles and setting
//! labels) and by the main process for notifications. Winc selects the manifest
//! language from its interface language automatically; the main process selects
//! runtime messages from the `locale` sent in `winc/initialize` with the same
//! fallback order.
//!
//! To add a language:
//! 1. create `locales/<tag>.json` with the same keys as `en-US.json` (Winc reads
//!    this directory directly for manifest text);
//! 2. add `("<tag>", include_str!("../locales/<tag>.json"))` to `EMBEDDED`.
//!
//! The fallback order is exact locale tag, bare language tag, other tags of the
//! same language (same script first, then same region), then `en-US` and `en`.
//! Missing keys fall back through the same chain to English.

use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

/// Locale tables compiled into the binary for runtime notifications.
const EMBEDDED: &[(&str, &str)] = &[
    ("en-US", include_str!("../locales/en-US.json")),
    ("zh-CN", include_str!("../locales/zh-CN.json")),
];

type Table = HashMap<String, String>;

fn parsed() -> &'static Vec<(&'static str, Table)> {
    static PARSED: OnceLock<Vec<(&'static str, Table)>> = OnceLock::new();
    PARSED.get_or_init(|| {
        EMBEDDED
            .iter()
            .map(|(tag, raw)| {
                let value: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
                let table = value
                    .as_object()
                    .map(|object| {
                        object
                            .iter()
                            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                            .collect()
                    })
                    .unwrap_or_default();
                (*tag, table)
            })
            .collect()
    })
}

fn parsed_table(tag: &str) -> Option<&'static Table> {
    parsed()
        .iter()
        .find(|(stored, _)| *stored == tag)
        .map(|(_, table)| table)
}

/// Normalizes a BCP 47-like locale tag the way Winc stores its locale tags
/// (language lowercase, script title case, region uppercase).
fn normalize_locale(locale: &str) -> String {
    let base = locale.split(['.', '@']).next().unwrap_or(locale);
    let mut parts = Vec::new();
    for (index, part) in base
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .enumerate()
    {
        let word = if index == 0 {
            part.to_ascii_lowercase()
        } else if part.len() == 4 && part.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            // Script subtag: title case ("Hant", "Hans").
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + &chars.as_str().to_ascii_lowercase(),
                None => String::new(),
            }
        } else if (part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_alphabetic()))
            || (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            // Region subtag: uppercase ("CN", "US", "419").
            part.to_ascii_uppercase()
        } else {
            part.to_ascii_lowercase()
        };
        parts.push(word);
    }
    parts.join("-")
}

/// Mirrors Winc's `script_of`: explicit script subtag, or the default Chinese
/// script inferred from the region.
fn script_of(tag: &str) -> Option<&str> {
    let mut parts = tag.split('-');
    let language = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    if let Some(script) = rest
        .first()
        .filter(|part| part.len() == 4 && part.bytes().all(|byte| byte.is_ascii_alphabetic()))
    {
        return Some(script);
    }
    (language == "zh").then(|| match region_of(tag) {
        Some("TW" | "HK" | "MO") => "Hant",
        _ => "Hans",
    })
}

/// Mirrors Winc's `region_of`.
fn region_of(tag: &str) -> Option<&str> {
    tag.split('-').skip(1).take(2).find(|part| {
        (part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_uppercase()))
            || (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

/// Returns embedded locale tags in the same fallback order Winc uses for
/// manifest text. Unknown languages end with English.
fn fallback_tags(locale: &str) -> Vec<&'static str> {
    let tags: BTreeSet<&'static str> = EMBEDDED.iter().map(|(tag, _)| *tag).collect();
    let exact = normalize_locale(locale);
    let language = exact.split('-').next().unwrap_or("");
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for candidate in [exact.as_str(), language] {
        if let Some(stored) = tags.get(candidate) {
            if seen.insert(*stored) {
                order.push(*stored);
            }
        }
    }
    let mut related: Vec<&'static str> = tags
        .iter()
        .copied()
        .filter(|tag| tag.split('-').next() == Some(language))
        .collect();
    related.sort_by_key(|tag| {
        (
            script_of(tag) != script_of(&exact),
            region_of(tag) != region_of(&exact),
        )
    });
    for tag in related {
        if seen.insert(tag) {
            order.push(tag);
        }
    }
    for tag in ["en-US", "en"] {
        if let Some(stored) = tags.get(tag) {
            if seen.insert(*stored) {
                order.push(*stored);
            }
        }
    }
    order
}

pub struct L10n {
    /// Tables in fallback order (usually the requested locale followed by English).
    tables: Vec<&'static Table>,
}

impl L10n {
    /// Selects the locale tables for Winc's `locale` (for example `zh-CN` or
    /// `en-US`). Unknown locales fall back to English.
    pub fn new(locale: &str) -> Self {
        let tables = fallback_tags(locale)
            .into_iter()
            .filter_map(parsed_table)
            .collect();
        Self { tables }
    }

    /// The message for `key`, searching the selected locale and then its
    /// fallbacks. Returns `key` itself when no table has an entry.
    pub fn text<'a>(&'a self, key: &'a str) -> &'a str {
        self.tables
            .iter()
            .find_map(|table| table.get(key).map(String::as_str))
            .unwrap_or(key)
    }

    /// Replaces `{name}` placeholders in one pass. Unknown placeholders are kept
    /// verbatim so malformed messages remain visible in logs.
    pub fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut rest = self.text(key);
        let mut out = String::with_capacity(rest.len());
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else {
                out.push_str(&rest[open..]);
                return out;
            };
            let name = &after_open[..close];
            if let Some((_, value)) = args.iter().find(|(arg, _)| *arg == name) {
                out.push_str(value);
            } else {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            rest = &after_open[close + 1..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_refs() -> Vec<String> {
        let manifest: Value =
            serde_json::from_str(include_str!("../plugin.json")).expect("manifest is JSON");
        fn collect(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::String(text) => {
                    if let Some(inner) = text.strip_prefix('%').and_then(|rest| rest.strip_suffix('%')) {
                        if !inner.contains('%') && !inner.is_empty() {
                            out.push(inner.to_owned());
                        }
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
                Value::Object(fields) => fields.values().for_each(|item| collect(item, out)),
                _ => {}
            }
        }
        let mut refs = Vec::new();
        collect(&manifest, &mut refs);
        refs.sort();
        refs.dedup();
        refs
    }

    #[test]
    fn fallback_order_matches_winc() {
        assert_eq!(fallback_tags("zh-CN"), vec!["zh-CN", "en-US"]);
        assert_eq!(fallback_tags("zh-Hant"), vec!["zh-CN", "en-US"]);
        assert_eq!(fallback_tags("zh-Hans-CN"), vec!["zh-CN", "en-US"]);
        assert_eq!(fallback_tags("en-US"), vec!["en-US"]);
        assert_eq!(fallback_tags("en-GB"), vec!["en-US"]);
        assert_eq!(fallback_tags("fr-FR"), vec!["en-US"]);
        assert_eq!(fallback_tags(""), vec!["en-US"]);
    }

    #[test]
    fn menu_texts_follow_the_interface_language() {
        let en = L10n::new("en-US");
        assert_eq!(en.text("menu.base64Encode"), "Encoding: Base64 Encode");
        assert_eq!(en.text("plugin.name"), "mysh Dev Tools");
        let zh = L10n::new("zh-CN");
        assert_eq!(zh.text("menu.base64Encode"), "编码转换：Base64 编码");
        assert_eq!(zh.text("plugin.name"), "mysh开发工具");
        // Winc falls back to Simplified Chinese for zh-Hant when only zh-CN exists,
        // and to English for languages without an embedded table.
        assert_eq!(L10n::new("zh-Hant").text("menu.xmlDecode"), "编码转换：XML 解码");
        assert_eq!(L10n::new("fr-FR").text("menu.xmlDecode"), "Encoding: XML Decode");
    }

    #[test]
    fn every_manifest_key_is_translated_in_every_locale_table() {
        let refs = manifest_refs();
        assert!(refs.iter().any(|key| key.starts_with("menu.")));
        assert!(refs.iter().any(|key| key == "plugin.name"));
        for (tag, table) in parsed() {
            for key in &refs {
                let value = table.get(key);
                assert!(
                    value.is_some_and(|value| !value.trim().is_empty()),
                    "locale {tag} is missing manifest key {key}"
                );
            }
        }
        // The English and Chinese tables must actually differ for menu labels.
        let en = parsed_table("en-US").unwrap();
        let zh = parsed_table("zh-CN").unwrap();
        for key in refs.iter().filter(|key| key.starts_with("menu.")) {
            assert_ne!(en.get(key), zh.get(key), "menu key {key} is not localized");
        }
    }

    #[test]
    fn missing_runtime_key_falls_back_to_english_then_key() {
        // Every runtime key used by the binary exists in both tables; an unknown
        // key still comes back verbatim instead of disappearing.
        let zh = L10n::new("zh-CN");
        assert_eq!(zh.text("error.unknown.key"), "error.unknown.key");
        assert_eq!(
            zh.format("error.decodeFailed", &[("encoding", "GBK")]),
            "Base64 解码结果不是有效的 GBK 文本。请在插件设置中改选合适的编码后重试。"
        );
        assert_eq!(
            L10n::new("fr-FR").format("error.decodeFailed", &[("encoding", "GBK")]),
            "The decoded bytes are not valid GBK text. Choose a suitable encoding in the plugin settings and try again."
        );
    }
}