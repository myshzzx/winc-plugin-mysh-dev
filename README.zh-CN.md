# winc-plugin-mysh-dev

用 Rust 编写的 [Winc](https://winc.si) 代码插件：对选中的文本（未选中则整篇文档）做 Base64、Base64 URL Safe、XML、URL 与 Unicode 转义编解码。10 个命令挂在编辑区/选区右键菜单的插件子菜单中。

- 插件标识：`myshzzx.mysh-dev`
- 版本：0.2.0
- 插件目录：[`plugins/mysh-dev/`](plugins/mysh-dev/)
- 用法、权限、编码规则与限制：[English](plugins/mysh-dev/README.md) · [简体中文](plugins/mysh-dev/README.zh-CN.md)
- 设计文档：[plugins/mysh-dev/docs/encoding-plugin.md](plugins/mysh-dev/docs/encoding-plugin.md)

## 安装

Winc Registry 登记发布后，在 Winc 的 **设置 → 插件 → 浏览** 中搜索 `myshzzx.mysh-dev` 安装。本地开发时按下面的步骤构建程序，然后在 **添加插件 → 加载开发插件** 中选择 `plugins/mysh-dev`。

## 仓库结构

```text
plugins/mysh-dev/
├── plugin.json         # Winc v1 代码插件清单
├── Cargo.toml          # Rust 进程与测试
├── src/                # Rust 主进程与协议实现
├── tests/              # 协议集成测试
├── locales/            # zh-CN / en-US 文案（Winc 按界面语言自动切换）
├── docs/               # 设计文档
├── README.md           # 英文插件说明
├── README.zh-CN.md     # 简体中文插件说明
├── CHANGELOG.md
└── LICENSE
.github/workflows/      # GitHub Actions 检查与 Windows/macOS/Linux 发布构建
```

## 构建

在插件目录执行：

```sh
cd plugins/mysh-dev
cargo test
cargo build --release
```

本地 Winc 开发时把程序放到 `.winc-bin`：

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

Windows 上没有 Visual Studio C++ 构建工具时，可改用 GNU 工具链执行同样的 cargo 命令：`rustup run stable-x86_64-pc-windows-gnu cargo test`、`rustup run stable-x86_64-pc-windows-gnu cargo build --release`。GitHub Actions 发布工作流会在各平台原生 runner 上从同一份源码构建 `windows-x64`、`windows-arm64`、`linux-x64`、`linux-arm64`、`macos-x64`、`macos-arm64` 归档；Linux 二进制使用 musl 目标静态链接，不依赖宿主 glibc 版本。`plugin.json` 的 `main.binaries` 指向这些 Release 产物。

## Registry

`myshzzx.mysh-dev` 0.2.0 已向社区 [Winc Registry](https://github.com/DEEIX-AI/winc-registry) 提交收录申请：[PR #186](https://github.com/DEEIX-AI/winc-registry/pull/186)。合入后可在 Winc 的 **设置 → 插件 → 浏览** 中安装。登记文件固定本仓库的一个提交；更新插件需要提高版本并提交新提交。

## 许可证

MIT，见 [plugins/mysh-dev/LICENSE](plugins/mysh-dev/LICENSE)。