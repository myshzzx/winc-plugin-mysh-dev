# mysh Dev Tools

A Rust code plugin for [Winc](https://winc.si) that converts selected text (or the whole document when nothing is selected) with Base64, URL and XML encoding/decoding as well as Unicode escape encoding/decoding. The commands live in the editor/selection context menu.

## Requirements

- Winc 0.4.0 or newer on Windows, macOS or Linux (x64 and arm64 builds are published for all three systems)
- The ten context-menu commands work with any text document; Base64 decoding uses the current document's encoding as described below.

## Commands

Right-click in the editor (or on a selection) and open the **mysh Dev Tools** submenu (Winc groups more than three plugin menu entries under a submenu named after the plugin), then choose:

| Command | Behaviour |
| --- | --- |
| Base64 Encode | Encodes the text's bytes in the document encoding with standard Base64 and `=` padding. |
| Base64 Decode | Decodes standard or URL-safe Base64 (whitespace and missing padding are accepted); the bytes are decoded as text. |
| Base64 URL Safe Encode | Same bytes, URL-safe alphabet, no padding. |
| Base64 URL Safe Decode | Accepts both alphabets, padding or no padding. |
| XML Encode | Escapes `& < > " '` as `&amp; &lt; &gt; &quot; &apos;`. |
| XML Decode | Decodes the five XML entities and decimal/hex numeric character references (`&#20013;`, `&#x6587;`). Unknown or invalid references are left unchanged. |
| URL Encode | RFC 3986 component encoding: every byte of a non-unreserved character (A-Z a-z 0-9 - . _ ~) becomes uppercase `%XX` using UTF-8. Space becomes `%20`. |
| URL Decode | Decodes runs of `%XX` bytes as UTF-8. Malformed sequences, invalid UTF-8 runs and literal `+` are left as they are. |
| Unicode Encode | Writes every non-ASCII character as `\uXXXX` (uppercase; supplementary characters become surrogate pairs). ASCII stays unchanged, except a lone backslash directly before a non-ASCII character becomes `\u005C` so decoding restores the original. Matches Winc's built-in character-to-Unicode-escape command. |
| Unicode Decode | Decodes visible `\uXXXX` escapes (lowercase `u` and four hex digits; surrogate pairs and ASCII escapes included). Doubled backslashes are kept; lone surrogates and control/invisible characters stay escaped. Matches Winc's built-in Unicode-escape-to-character command. |

Unicode Encode/Decode only recognize the `\uXXXX` form (with paired surrogates for characters outside the BMP); `\UXXXXXXXX` and `\xXX` are left unchanged.

All selections are empty: the whole document is transformed. Otherwise every non-empty selection is transformed and the transformed text stays selected. Multiple cursors are supported.

## Base64 and the document encoding

Winc 0.4.0 does not expose the document encoding to plugins. With the default setting **Base64 text encoding = Auto-detect**, the plugin reads the current file through Winc in chunks (up to the 16 MiB plugin text limit) and detects its encoding the way Winc opens files: BOM, unmarked UTF-16, valid UTF-8 for the whole file, then offline encoding detection over Winc's 64 KiB sample starting at the first non-ASCII line (GBK is stored as GB18030). Untitled documents default to UTF-8. If the file cannot be read (permission, remote, or too large), auto-detection falls back to the bytes it could read, or for decoding to the payload itself.

- **Encoding** uses the detected (or selected) document encoding, without BOM.
- **Decoding** first tries the document encoding strictly. If the bytes are not valid in that encoding, Auto-detect falls back to the payload's own BOM / UTF-16 / UTF-8 / detected legacy encoding, so Base64 copied from a UTF-8 or UTF-16 source still displays correctly. Binary data is rejected with a message.
- Set **Base64 text encoding** to a concrete value (UTF-8, GBK, GB18030, Big5, Shift_JIS, EUC-JP, EUC-KR, UTF-16LE/BE, Windows-1250/1251/1252, KOI8-R) to force it for both encoding and decoding. With a concrete value there is no fallback.
- If you used Winc's *Reopen with Encoding* on a file whose bytes do not match the encoding Winc normally detects, the automatic detection may differ from the encoding shown in the status bar; choose the encoding in the plugin settings instead.

## Interface language

The plugin ships Simplified Chinese ([locales/zh-CN.json](locales/zh-CN.json)) and English ([locales/en-US.json](locales/en-US.json)) text. Winc resolves the `%key%` references in `plugin.json` — the right-click submenu name, the ten menu entries, setting labels/descriptions and option labels — from those files according to its current interface language, and refreshes them when the language changes. Error notifications use the same language with Winc's fallback order (exact locale, bare language, other variants of the same language, then `en-US`/`en`). Winc does not notify a running code-plugin process of a language change, so an error notification from a process that was already running may still use the previous language until Winc restarts it; menu and setting text always switch immediately.

To add a language, copy `locales/en-US.json` to `locales/<tag>.json`, translate its values, and add `("<tag>", include_str!("../locales/<tag>.json"))` to `EMBEDDED` in `src/l10n.rs`. Winc reads the new file for manifest text automatically; the Rust entry is needed for notifications only. Every file must have the same keys; the tests verify that every `%key%` used by `plugin.json` exists in all embedded tables.

## Permissions

- **Process** — only the plugin's own `.winc-bin/mysh-encoding.exe` on Windows, `.winc-bin/mysh-encoding` on macOS/Linux (downloaded from this repository's GitHub release when installed from Winc Registry).
- **Files (all)** — only used to read the current document's file (in chunks, up to 16 MiB) via `winc/readFile` for encoding detection. The plugin never writes files through this permission. All-files scope is needed because Winc can open single files outside a workspace folder.
- **Commands** — only used for `winc/setSelection` to keep the transformed text selected and carets in place.

No network, terminal, clipboard or project access is requested.

## Build

Run the commands in the plugin folder:

```sh
cargo test
cargo build --release
```

Stage the process for local Winc development:

```powershell
# Windows
New-Item -ItemType Directory -Force .winc-bin | Out-Null
Copy-Item target\release\mysh-encoding.exe .winc-bin\mysh-encoding.exe
```

```sh
# macOS / Linux
mkdir -p .winc-bin
cp target/release/mysh-encoding .winc-bin/mysh-encoding
```

On Windows without the Visual Studio C++ build tools, run the cargo commands with the GNU toolchain instead (`rustup run stable-x86_64-pc-windows-gnu cargo ...`). `.winc-bin/` is not committed. The GitHub Actions release workflow builds the `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`, `macos-x64` and `macos-arm64` archives from this source on native runners and uploads them to the release referenced by `main.binaries` in `plugin.json`. Linux archives use the musl target and are statically linked, independent of the host glibc version. After rebuilding locally, restart the plugin process from Winc's command palette (the plugin's "Restart Process" entry) or reload the plugin.

## Load in Winc

**Settings → Plugins → Add Plugin → Load Development Plugin**, choose this folder, enable the plugin and approve its permissions. Winc's plugin page also lists this folder's commands in the **Overview**; the commands themselves are in the editor/selection context menu.

## Limitations

- Winc rejects plugin messages (other than render/update/putImage) above 1 MiB. A conversion whose `winc/applyEdit` request would exceed that limit is refused with an explanatory notification before anything is changed. This in practice limits a single conversion to roughly 1 MiB of inserted text.
- Winc's `winc/getEditor` refuses documents above its 16 MiB plugin text limit.
- A conversion that would need more than Winc's 1000 changes in one request is merged where the untouched text has no mixed line endings. If more than 1000 separate changes cannot be merged safely (mixed line endings), the conversion is refused with a message instead of altering unrelated line endings.
- Winc 0.4.0 only lists declarative plugin commands in the command palette. The actions of this code plugin are therefore exposed through the context menu (and could be added to keybindings in the manifest), not as palette entries.

## License

MIT. See [LICENSE](LICENSE).