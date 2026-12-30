# Changelog

## 0.2.0

- Rewritten as a Rust code plugin using Winc's JSON-RPC code-plugin protocol.
- Added ten editor/selection context-menu commands: Base64, Base64 URL Safe, XML, URL and Unicode escape/unescape encode/decode.
- Unicode encode/decode mirror Winc's built-in Unicode escape commands (`\uXXXX`, surrogate pairs, lone-backslash handling, invisible characters kept escaped).
- Selection-aware conversions: all selections empty transforms the whole document; otherwise every non-empty selection is transformed, with selections and carets restored after the edit.
- Base64 encoding and decoding use the current document encoding: automatic detection from the whole file (chunked `winc/readFile`, up to 16 MiB) following Winc's own open rules, with automatic payload detection as a decode fallback and a `base64Encoding` setting for forcing an encoding.
- Line/column conversion matches Winc's line model (LF, CRLF and bare CR); selection/caret mapping follows Winc's `shift_selection`. More than 1000 changes are merged only where line-ending normalization leaves the untouched text unchanged.
- Localized zh-CN/en-US messages and error notifications (menu, submenu, settings and notifications follow Winc's interface language with Winc's fallback order; tables are extensible by adding `locales/<tag>.json` and one `EMBEDDED` entry), error ids in failure logs, request timeout watchdog.
- Removed the declarative Git status template command.
- Prebuilt archives for Windows, macOS and Linux (x64 and arm64 each) are built by GitHub Actions from the same source and referenced by `main.binaries`. Linux archives use the musl target and are statically linked.

## 0.1.0

- First version.