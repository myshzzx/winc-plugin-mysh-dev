# winc-plugin-mysh-dev

A Rust code plugin for [Winc](https://winc.si): convert the selected text (or the whole document when nothing is selected) with Base64, Base64 URL Safe, XML, URL and Unicode escape encoding/decoding. The ten commands live in the editor/selection right-click menu under the plugin's submenu.

- Plugin ID: `myshzzx.mysh-dev`
- Version: 0.2.0
- Plugin folder: [`plugins/mysh-dev/`](plugins/mysh-dev/)
- Usage, permissions, encoding rules and limitations: [English](plugins/mysh-dev/README.md) · [简体中文](plugins/mysh-dev/README.zh-CN.md)
- Design document: [plugins/mysh-dev/docs/encoding-plugin.md](plugins/mysh-dev/docs/encoding-plugin.md)

## Installation

Install it from **Settings → Plugins → Browse** in Winc (search for `myshzzx.mysh-dev`) once the registration is published. For local development, build the process and load `plugins/mysh-dev` with **Add Plugin → Load Development Plugin**.

## Repository layout

```text
plugins/mysh-dev/
├── plugin.json         # Winc v1 code-plugin manifest
├── Cargo.toml          # Rust process and tests
├── src/                # Rust main process and protocol code
├── tests/              # Protocol integration tests
├── locales/            # zh-CN / en-US text (Winc picks by interface language)
├── docs/               # Design document
├── README.md           # English plugin documentation
├── README.zh-CN.md     # Simplified Chinese plugin documentation
├── CHANGELOG.md
└── LICENSE
.github/workflows/      # GitHub Actions checks and Windows release builds
```

## Build

From the plugin folder:

```powershell
cd plugins/mysh-dev
cargo test
cargo build --release
New-Item -ItemType Directory -Force .winc-bin | Out-Null
Copy-Item target\release\mysh-encoding.exe .winc-bin\mysh-encoding.exe
```

The plugin folder pins the GNU Rust toolchain for Windows so local builds work without the Visual Studio linker. The GitHub Actions workflow builds the `windows-x64` and `windows-arm64` archives with MSVC from the same source; `main.binaries` in `plugin.json` points to the release assets.

## Registry

Registration for `myshzzx.mysh-dev` 0.2.0 is submitted to the community [Winc Registry](https://github.com/DEEIX-AI/winc-registry): [pull request #186](https://github.com/DEEIX-AI/winc-registry/pull/186). Once it is merged, the plugin can be installed from **Settings → Plugins → Browse** in Winc. Registrations pin a commit of this repository; updates use a higher version and a new commit.

## License

MIT. See [plugins/mysh-dev/LICENSE](plugins/mysh-dev/LICENSE).