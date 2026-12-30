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
.github/workflows/      # GitHub Actions checks and releases for Windows, macOS and Linux
```

## Build

From the plugin folder:

```sh
cd plugins/mysh-dev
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

On Windows without the Visual Studio C++ build tools, run the cargo commands with the GNU toolchain instead: `rustup run stable-x86_64-pc-windows-gnu cargo test` and `rustup run stable-x86_64-pc-windows-gnu cargo build --release`. The GitHub Actions release workflow builds `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`, `macos-x64` and `macos-arm64` archives from the same source on native runners; Linux binaries use the musl target and are statically linked, independent of the host glibc version. `main.binaries` in `plugin.json` points to those release assets.

## Registry

Registration for `myshzzx.mysh-dev` 0.2.0 is submitted to the community [Winc Registry](https://github.com/DEEIX-AI/winc-registry): [pull request #186](https://github.com/DEEIX-AI/winc-registry/pull/186). Once it is merged, the plugin can be installed from **Settings → Plugins → Browse** in Winc. Registrations pin a commit of this repository; updates use a higher version and a new commit.

## License

MIT. See [plugins/mysh-dev/LICENSE](plugins/mysh-dev/LICENSE).