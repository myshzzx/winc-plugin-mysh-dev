# mysh开发工具

一个用 Rust 编写的 [Winc](https://winc.si) 代码插件：对选中的文本（没有选中时整篇文档）做 Base64、URL、XML 编解码以及 Unicode 转义编解码。入口挂在编辑区/选区右键菜单中。

## 要求

- Windows、macOS、Linux 上 Winc 0.4.0 或更新版本（三种系统均提供 x64 与 arm64 构建）
- 10 个右键菜单命令适用于任意文本文档；Base64 解码会按当前文档编码显示，规则见下文。

## 命令

在编辑区或选中文本上右键，打开 **mysh开发工具** 子菜单（Winc 会把同一插件超过 3 项的菜单条目收进以插件名命名的子菜单），然后选择：

| 命令 | 行为 |
| --- | --- |
| Base64 编码 | 按文档编码取出文本字节，使用标准 Base64 编码并带 `=` 填充。 |
| Base64 解码 | 接受标准或 URL 安全 Base64（忽略空白、可无填充）；再把字节按文本解码。 |
| Base64 URL Safe 编码 | 字节相同，使用 URL 安全字母表，不带填充。 |
| Base64 URL Safe 解码 | 同时接受两种字母表，可带或不带填充。 |
| XML 编码 | 把 `& < > " '` 转义为 `&amp; &lt; &gt; &quot; &apos;`。 |
| XML 解码 | 解码 5 个 XML 预定义实体以及十进制/十六进制数字字符引用（`&#20013;`、`&#x6587;`）。无法识别或非法的引用原样保留。 |
| URL 编码 | RFC 3986 组件编码：非 unreserved 字符（A-Z a-z 0-9 - . _ ~）的 UTF-8 字节写成大写 `%XX`，空格为 `%20`。 |
| URL 解码 | 连续 `%XX` 字节按 UTF-8 解码；格式错误、无效 UTF-8 序列和字面 `+` 原样保留。 |
| Unicode 编码 | 把非 ASCII 字符写成 `\uXXXX`（大写；补充平面字符写成代理对）。ASCII 保持原样，但紧挨非 ASCII 字符的落单反斜杠写成 `\u005C`，保证解码可还原。与 Winc 内置“字符转为 Unicode 转义”一致。 |
| Unicode 解码 | 把可见的 `\uXXXX` 转义还原为字符（小写 `u`、4 位十六进制，支持代理对，也还原 ASCII 的转义）。成对的 `\\` 保留；落单代理项、控制字符和不可见字符保留转义。与 Winc 内置“Unicode 转义转为字符”一致。 |

Unicode 编解码只识别 `\uXXXX` 形式（BMP 外字符用代理对）；`\UXXXXXXXX` 和 `\xXX` 保持原样。

所有选区都为空时转换整篇文档；否则转换每个非空选区，转换后的文字保持选中。支持多光标。

## Base64 与文档编码

Winc 0.4.0 不向插件暴露文档当前编码。默认设置 **Base64 文本编码 = 自动检测** 时，插件通过 Winc 分块读取当前文件（最多到 Winc 插件文本上限 16 MiB），并按 Winc 打开文件的规则识别编码：BOM、无 BOM 的 UTF-16、整篇文件的合法 UTF-8，最后对从首个非 ASCII 行起的 64 KiB 样本做离线检测（GBK 归为 GB18030 以便写回）。未命名文档默认 UTF-8。文件无法读取（权限、远端或过大）时，自动检测退回已读到的字节；解码时还可退回按载荷内容识别。

- **编码**：使用检测到（或用户选择）的文档编码，不写 BOM。
- **解码**：先用文档编码严格解码；如果字节在该编码下无效，自动检测会再按载荷自身的 BOM / UTF-16 / 严格 UTF-8 / 猜测出的旧编码识别，因此从 UTF-8 或 UTF-16 来源复制来的 Base64 也能正确显示。二进制数据会报错而不写入。
- 把 **Base64 文本编码** 设为具体值（UTF-8、GBK、GB18030、Big5、Shift_JIS、EUC-JP、EUC-KR、UTF-16LE/BE、Windows-1250/1251/1252、KOI8-R）即强制用于编码和解码，不再回退。
- 如果你用状态栏的“通过编码重新打开”为文件指定了与 Winc 默认检测不同的编码，自动检测可能与状态栏显示的编码不一致；此时请在插件设置中直接指定编码。

## 界面语言

插件内置简体中文（[locales/zh-CN.json](locales/zh-CN.json)）和英文（[locales/en-US.json](locales/en-US.json)）文案。Winc 按当前界面语言解析 `plugin.json` 中的 `%key%` 引用——右键子菜单名、10 个菜单项、设置标题/说明以及选项标签——并在切换界面语言时立即刷新。错误通知使用相同的语言和回退顺序（精确语言标签、主语言、同一语言的其他变体，最后 `en-US`/`en`）。Winc 不会把界面语言变化通知给正在运行的代码插件进程，因此如果之前已有进程在运行，它发出的错误通知可能仍使用旧语言，直到 Winc 重新启动该进程；菜单和设置文案始终立即切换。

要添加其他语言：把 `locales/en-US.json` 复制为 `locales/<tag>.json` 并翻译，再在 `src/l10n.rs` 的 `EMBEDDED` 中加一行 `("<tag>", include_str!("../locales/<tag>.json"))`。清单文案由 Winc 直接读取新文件，Rust 表只用于通知。所有语言文件的键必须一致；测试会校验 `plugin.json` 用到的每个 `%key%` 都存在于每个内嵌语言表中。

## 权限

- **程序**：只允许启动插件自身的 `.winc-bin/mysh-encoding.exe`（Windows）或 `.winc-bin/mysh-encoding`（macOS/Linux）；从 Winc Registry 安装时由本仓库 GitHub Release 下载。
- **文件（全部）**：只用于通过 `winc/readFile` 分块读取当前文档所在文件（最多 16 MiB）来做编码检测，不通过该权限写文件。需要“全部”范围是因为 Winc 可以打开工作区目录之外的单个文件。
- **编辑器命令**：只用于 `winc/setSelection`，让转换后的文字保持选中、光标留在原处。

不申请网络、终端、剪贴板或项目访问权限。

## 构建

在插件目录执行：

```sh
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

Windows 上没有 Visual Studio C++ 构建工具时，可改用 GNU 工具链执行同样的 cargo 命令（`rustup run stable-x86_64-pc-windows-gnu cargo ...`）。`.winc-bin/` 不提交到仓库。GitHub Actions 的发布工作流会在各平台原生 runner 上从同一份源码构建 `windows-x64`、`windows-arm64`、`linux-x64`、`linux-arm64`、`macos-x64`、`macos-arm64` 归档，并上传到 `plugin.json` 的 `main.binaries` 指向的 Release。Linux 归档使用 musl 目标静态链接，不依赖宿主 glibc 版本。本地重新构建后，在 Winc 命令面板中重启该插件进程（插件的“重新启动进程”条目）或重新加载插件。

## 在 Winc 中加载

**设置 → 插件 → 添加插件 → 加载开发插件**，选择本目录，启用插件并批准权限。插件页面的“概览”会列出该目录提供的命令；实际入口在编辑区/选区右键菜单中。

## 已有限制

- Winc 拒绝大于 1 MiB 的插件消息（render/update/putImage 除外）。如果一次转换的 `winc/applyEdit` 请求超过该上限，插件会在修改文档前直接报错提示；一次转换实际最多只能插入约 1 MiB 文本。
- `winc/getEditor` 拒绝超过 Winc 插件文本上限 16 MiB 的文档。
- 一次转换需要的修改点超过 Winc 单次 1000 处时，插件会在不会改变原样间隔行尾的前提下合并相邻修改。若超过 1000 处且混合行尾无法安全合并，转换会被拒绝并给出提示，而不会擅自改动无关的行尾。
- Winc 0.4.0 的命令面板只会列出声明式插件的命令。因此本代码插件的动作挂在右键菜单中，也可以在清单中为它们添加快捷键，但不是命令面板条目。

## 许可证

MIT，见 [LICENSE](LICENSE)。