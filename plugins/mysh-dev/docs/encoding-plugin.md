# mysh-dev 编码转换插件设计

## 背景与目标

在 Winc 中把选中的文本（没有选中时整篇文档）做编码转换，入口挂在编辑区右键菜单中，与 Winc 内置的「Unicode 转义转为字符」一样是所有文本命令：

- Base64 编码 / 解码
- Base64 URL Safe 编码 / 解码
- XML 编码 / 解码
- URL 编码 / 解码
- Unicode 编码 / 解码（`\uXXXX` 转义，与 Winc 内置的 Unicode 转义命令一致）

约束：

- 插件用 Rust 实现，位于仓库的 `plugins/mysh-dev` 目录；Winc Registry 登记标识为 `myshzzx.mysh-dev`（Registry 要求至少两段标识，原 `mysh-dev` 因此加上作者前缀）。
- 目标环境 Winc 0.4.0，Windows、macOS、Linux（每个系统均提供 x64 与 arm64 构建）。
- 支持多选区：所有选区都为空时转换整篇文档；否则只转换非空选区。
- Base64 解码后的字节按“当前文档的编码”解释；Winc 不暴露该字段，采用自动检测 + 插件设置覆盖（用户已确认）。

## Winc 0.4.0 插件能力与事实（已核对源码）

- 能在命令面板里列出自定义命令的只有声明式命令（`contributes.commands`，调用外部程序）。代码插件（`type: "code"`）的主进程动作 `main:<id>.<action>` 只能由 `menus`、`buttons`、`keybindings` 触发；命令面板只会列出插件的页面与“重启/查看输出”。因此按用户选择，10 个动作只挂右键菜单。
- 代码插件主进程通过 stdin/stdout 交换带 `Content-Length` 头的 JSON-RPC 2.0 消息。相关请求：
  - `winc/getEditor`：返回当前文本编辑区（否则最近使用的文本编辑区）的 `document`、`revision`、`path`、`remote`、`readOnly`、`selections`、`text` 等；**没有 encoding 字段**。
  - `winc/applyEdit`：按 `document`、`revision` 应用一组文本修改，一次撤销；每次用户操作插件后 30 秒内只允许一次成功修改；最多 1000 处修改；位置按 1 起算的行号与 Unicode 标量列号；插入的换行会按文档换行风格归一化。
  - `winc/setSelection`：按文档、版本设置选区；需要 `commands` 权限；用于恢复/重定位选区。
  - `winc/readFile`：受文件权限约束；带 `offset`/`length` 时返回原始字节的 `base64` 和文件总长度，用来做编码探测。
- 插件发给 Winc 的消息（`winc/render`、`winc/update`、`winc/putImage` 除外）正文上限 1 MiB；因此一次 `winc/applyEdit` 的修改正文必须小于 1 MiB，超出时插件提前给出可读错误。
- 右键菜单由 `contributes.menus` 的 `where: ["editor", "selection"]` 声明，`command` 为 `main:myshzzx.mysh-dev.<action>`。Winc 会把同一插件超过 3 项的插件菜单条目收进以插件显示名命名的子菜单，因此 10 个动作实际显示在右键菜单的「mysh开发工具」子菜单中。
- Winc 的 Ropey 以 `default-features = false, features = ["simd", "cr_lines"]` 构建：行分隔符为 LF、CRLF 与裸 CR，不启用 Unicode 换行（VT/FF/NEL/U+2028/U+2029 不是行分隔符）。插件的位置换算必须按这个行模型。

## 总体方案

**Rust 代码插件**（`type: "code"`），不声明页面、不订阅文档：

```
右键菜单动作
   └─ winc/action (action=base64encode 等)
        ├─ winc/getEditor（全文 + 选区 + 版本）
        ├─ [Base64] winc/readFile（分块读取整个文件，上限 16 MiB）→ 检测文档编码，或使用设置
        ├─ 本地转换：生成 Char 偏移的 Change 列表
        ├─ winc/applyEdit（修改正文 < 1 MiB）
        └─ winc/getEditor(text:false) → winc/setSelection（恢复/重定位选区）
```

失败时用 `winc/notify { message, level: "error" }` 给出本地化的可执行提示，并把细节写到 stderr 供 Winc 插件日志查看。

### 变化轴与接缝

- 10 种转换算法各自独立为纯函数（`transform` 模块），动作分发只传 `Operation` 枚举；新增算法只加分支/函数，不需要抽象层。
- 编码来源有两种：自动检测（读当前文件字节）与显式设置（`base64Encoding`）。用 `EncodingContext { doc_encoding, explicit, region }` 统一传入，编解码函数只认这个上下文。
- 没有引入进程间 IPC、全局可变状态或事件总线。

### 模块与依赖方向

```
main.rs（协议循环、动作编排）
  ├─ protocol.rs（Content-Length 帧、JSON-RPC 请求/通知）
  ├─ transform.rs（10 种纯文本转换，返回 Change）
  ├─ encoding.rs（encoding_rs / chardetng：检测、严格解码、严格编码）
  ├─ text_index.rs（字符偏移 ↔ 行列、换行风格、Change 应用与选区映射）
  └─ l10n.rs（内嵌多语言表、Winc 兼容回退链与 `{name}` 参数替换）
```

依赖方向自上而下，无环。所有业务逻辑在本地同步执行；一次只处理一个动作，动作之间的事件在等待响应时排队。

## 多语言（本地化）

- 清单文案：`plugin.json` 的插件名、描述、设置标题/说明、选项标签和 10 个菜单项都使用 `%key%` 引用，由 Winc 从 `locales/*.json` 解析。Winc 按界面语言及回退顺序（精确标签→主语言→同语言其他变体（先同文字、再同地区）→`en-US`→`en`）选表，切换界面语言时调用 `relocalize_plugins` 立即刷新；右键子菜单标题就是插件 `name`，也随语言切换。当前提供 `locales/en-US.json` 与 `locales/zh-CN.json`，两者键集合一致。
- 运行时文案：`src/l10n.rs` 把运行时文案表内嵌在 `EMBEDDED` 中，按 `winc/initialize` 的 `locale` 用与 Winc 相同的回退顺序选表（主表缺键继续查后续表），用于错误通知等；每张表只解析一次。Winc 不向运行中的代码插件进程通知界面语言变化，所以菜单/设置立即切换，而运行中进程的错误通知在下次进程启动（Winc 空闲五分钟后会请求退出，或插件重启）后切换为新语言。
- 添加语言：复制 `locales/en-US.json` 为 `locales/<tag>.json` 并翻译；清单文案 Winc 会自动读取，运行时通知只需在 `EMBEDDED` 中增加一行。所有语言文件的键必须一致，单元测试会校验 `plugin.json` 引用的每个键都在每个内嵌表中存在且不为空。

## 接口与数据模型

### 动作

| `winc/action` 的 action | 菜单文案（zh-CN） | 语义 |
| --- | --- | --- |
| `base64encode` | 编码转换：Base64 编码 | 选区内文本 → base64（按文档编码取字节，标准字母表，带 `=` 填充） |
| `base64decode` | 编码转换：Base64 解码 | base64 → 字节 → 按文档编码解码为文本 |
| `base64urlencode` | 编码转换：Base64 URL Safe 编码 | 同上，URL 安全字母表，**不带填充** |
| `base64urldecode` | 编码转换：Base64 URL Safe 解码 | 接受标准/URL 安全字母表，可无填充、可含空白 |
| `xmlencode` | 编码转换：XML 编码 | `& < > " '` → `&amp; &lt; &gt; &quot; &apos;` |
| `xmldecode` | 编码转换：XML 解码 | 解码 5 个 XML 预定义实体 + 十进制/十六进制数字字符引用；无法识别/非法引用原样保留 |
| `urlencode` | 编码转换：URL 编码 | RFC 3986 组件编码：非 unreserved（A-Z a-z 0-9 - . _ ~）的 UTF-8 字节写成大写 `%XX` |
| `urldecode` | 编码转换：URL 解码 | 连续 `%XX` 字节按 UTF-8 解码；无效 UTF-8/不完整 `%` 序列原样保留；不把 `+` 当空格 |
| `unicodeencode` | 编码转换：Unicode 编码 | 非 ASCII 字符 → 大写 `\uXXXX`（补充平面字符写成代理对）；ASCII 保持，但紧邻非 ASCII 字符的落单反斜杠写成 `\u005C`；与 Winc 内置 `escape_unicode` 一致 |
| `unicodedecode` | 编码转换：Unicode 解码 | 可见的 `\uXXXX` → 字符（小写 `u`、4 位十六进制、支持代理对与 ASCII 转义）；`\\` 成对保留，落单代理项/控制/不可见字符保留转义；与 Winc 内置 `unescape_unicode` 一致 |

Unicode 编解码只识别 `\uXXXX`（BMP 外字符用代理对），不识别 `\UXXXXXXXX`、`\xXX`。

### 设置

- `base64Encoding`（choice，默认 `auto`）：`auto`、`UTF-8`、`GBK`、`GB18030`、`Big5`、`Shift_JIS`、`EUC-JP`、`EUC-KR`、`UTF-16LE`、`UTF-16BE`、`Windows-1252`、`Windows-1250`、`Windows-1251`、`KOI8-R`。
- 只影响 Base64 四个动作；XML/URL 在 Unicode 文本上工作（URL 的字节始终是 UTF-8）。
- 设置对所有文档生效；Winc 支持项目级插件设置后可按项目覆盖。

### 转换数据模型

```rust
struct Change { start: usize, end: usize, inserted: String } // 字符偏移，end 不含
```

- 选区来自 `winc/getEditor` 的 `selections`（主选区在前）：`{ start:{line,column}, end:{line,column}, reversed }`，行列 1 起、列按 Unicode 标量计。
- 全部选区为空 → 转换整个文档（`0..字符数`）。
- 否则对每个非空选区应用转换；空选区保留为光标，随后按修改平移。
- 每次转换生成按位置升序、互不重叠的 `Change`；XML/URL 生成“只覆盖实际变化”的细粒度修改，以便光标尽量留在原处；Base64 为每个转换范围生成一处修改。
- 修改数超过 Winc 的 1000 上限时，在相邻修改之间合并（把原样间隔并入替换文本），但只在该间隔经过换行归一化后保持原样时才允许合并；混合行尾且无法安全合并时报错 `error.tooManyEdits`，不擅自改动无关行尾。
- 修改中的换行在加入构建器时即按文档换行风格归一化（与 Winc `normalize_newlines` 相同），保证本地计算的新文本与 Winc 实际应用的一致；归一化后与原样相同的修改被丢弃。
- 通过 `winc/applyEdit` 提交；请求正文按实际序列化字节检查，超过 1 MiB 则报错，不发送。
- 成功或无需修改后，按“原选区端点穿过 Change 的映射”计算新端点，读一次 `winc/getEditor {text:false}` 取得新版本，再 `winc/setSelection` 恢复选区/光标（需要 `commands` 权限；失败只记日志）。选区映射语义对齐 Winc `shift_selection`。

### Base64 编码策略

- 编码：将文本按选定/检测到的文档编码转换为字节（UTF-8、UTF-16LE/BE 不写 BOM；GBK/GB18030 等用 `encoding_rs`，无法表示的字符报错并提示改用 UTF-8）。标准 Base64 用 `base64` 0.22 的 `STANDARD`，URL Safe 用 `URL_SAFE_NO_PAD`。
- 解码：输入忽略 ASCII 空白，接受标准与 URL 安全字母表，补齐/忽略末尾 `=`；其余非法字符报错。解码得到的字节：
  - `auto` 且已知文档编码：先用文档编码严格解码（UTF-8/16 匹配的 BOM 会被去掉）；失败后再按载荷自动识别（BOM → UTF-16LE/BE（含无 BOM 的启发式）→ 严格 UTF-8 → chardetng 猜测并严格校验），仍失败则报错。
  - `auto` 且文档编码未知（未命名文档、`readFile` 无权限/失败/远端不可读）：直接按载荷自动识别，未命名文档的 **编码** 默认按 UTF-8。
  - 显式设置：严格按该编码解码，不做回退；失败时报错。
  - `auto` 编码阶段：已知文档编码用文档编码；未知用 UTF-8。
- 文档编码自动检测：通过 `winc/readFile` 以 512 KiB 分块顺序读取整个当前文件（最多 16 MiB，即 Winc 插件文本上限），拼成完整字节后按 Winc 打开文件的规则检测：BOM（UTF-8→无 BOM 的 UTF-8，UTF-16 BOM→对应端序）→ 无 BOM UTF-16 启发式 → 整篇合法 UTF-8 → 大体 UTF-8 → chardetng（区域提示取自 `winc/initialize` 的 locale，GBK 归并为 GB18030；样本与 Winc 一致：跳过纯 ASCII 前缀，从首个非 ASCII 所在行首起最多 64 KiB）→ 猜测编码须能严格解码整个文件。读取失败或超过上限时退回已读前缀的尽力检测（允许末尾不完整多字节字符），完全读不到则视为未知。
- 与 Winc 行为一致：文档在 Winc 状态栏手动“通过编码重新打开”后，磁盘字节与当前视图编码可能不一致；自动检测基于磁盘字节，此时用设置覆盖。

## 权限

- `process`：只允许启动插件自身二进制 `${plugin:dir}/.winc-bin/mysh-encoding.exe`（Windows）与 `${plugin:dir}/.winc-bin/mysh-encoding`（macOS/Linux）。
- `file`（`scope: "all"`）：只用于 `winc/readFile` 分块读取当前文档所在文件（最多 16 MiB）做编码探测；不写文件。使用 `all` 是因为 Winc 允许打开工作区外的单文件，若只给工作区权限则这类文档无法自动识别编码。
- `commands`：只用于 `winc/setSelection` 恢复选区。
- 不申请网络、终端、项目列表等权限；插件进程不发起任何网络访问。

## 发布与平台

- 插件支持 Windows、macOS、Linux，每种系统发布 x64 与 arm64 归档。`plugin.json` 的 `platforms` 与 `main.platforms` 列出三种系统，`main.command` 按系统分别指向 `.winc-bin/mysh-encoding.exe`（Windows）或 `.winc-bin/mysh-encoding`（macOS/Linux）。
- `.github/workflows/release.yml` 在推送 `v*` 标签（或手动触发）时用矩阵在原生 runner 上构建并测试：`windows-latest` 构建 x64 与交叉编译 arm64，`ubuntu-latest`/`ubuntu-24.04-arm` 用 musl 目标构建静态链接的 Linux x64/arm64（不依赖宿主 glibc 版本），`macos-15-intel`/`macos-latest` 构建 macOS x64/arm64。每个进程被打包为根目录单文件 ZIP（macOS/Linux 保留可执行权限），上传到该标签的 GitHub Release，并生成 `binaries.json` 供 `main.binaries` 填入 URL、SHA-256 与大小。
- `.github/workflows/plugins.yml` 在三种系统上运行 `cargo test`，并在 Windows 上构建后运行 `wp check` 与 `wp test`。

## 失败处理与日志

- 用户可见错误（通过 `winc/notify`，level=error，本地化）：无文本文档、文档只读、Base64 输入非法、Base64 载荷无法按目标编码/可识别编码解码、文本无法用目标编码表示、`.git` 内文档、版本变化、文档过大、单次修改正文超 1 MiB、内部错误（带错误编号）。
- 每次失败都向 stderr 记录：动作名、文档号、错误码/错误类别、错误编号；不记录选区文本或文档内容。内部错误在用户提示中带同一个错误编号，便于在 Winc 插件运行记录中对应；普通用户错误只写日志不向提示暴露编号。
- 请求等待 90 秒无响应时由看门狗线程记录日志并退出进程（长于 Winc 自身的 60 秒文件读取超时，避免慢 `winc/readFile` 被当成插件崩溃；Winc 在下次动作时重新启动进程）。
- `winc/setSelection` 返回 `applied:false` 时只记日志（编辑已经成功）。
- 传输层错误（Winc 关闭、帧非法、请求超时/断开）记录日志后退出进程，不再尝试通知。

## 测试计划

单元测试（`cargo test`）：

- 转换：各操作正常/边界（空文本、无变化、非 ASCII、非法 Base64、无填充/空白/URL 字母表、XML 命名/数字/非法实体、URL 百分号序列与无效 UTF-8、URL unreserved 集合、Unicode 转义/代理对/反斜杠/不可见字符）。
- 编码：UTF-8/UTF-16LE/BE/GBK/GB18030 严格编解码、BOM 去除、非法字节拒绝、不可表示字符报错；BOM/UTF-16/chardetng 检测；`auto` 与显式覆盖的优先级/回退。
- 文本索引：LF/CRLF/CR 行列换算（CRLF 内 LF 不可寻址、末尾 CR 后的 EOF 可寻址）、尾随换行、整篇选区/多选区映射、细粒度修改的光标平移、1000 修改合并上限及混合行尾无法合并时报错、请求正文 1 MiB 预检。
- 协议：用模拟 Winc 的 JSON-RPC 对端启动二进制，走通 `initialize → action → getEditor → readFile → applyEdit → getEditor → setSelection`，校验请求形状与错误提示。

校验：

- `winc plugin check` 通过。
- `cargo test` 通过；本地 `cargo build --release` 后把程序放到 `plugins/mysh-dev/.winc-bin/`（Windows 为 `mysh-encoding.exe`，macOS/Linux 为 `mysh-encoding`）。发布二进制由 GitHub Actions 在六个平台上构建并写入 `main.binaries`。
- 在 Winc 0.4.0 中加载开发插件，手工验证右键菜单、选区/全文、多光标与中文 GBK/UTF-8 文档。

## 已知限制

- 自动检测无法得知用户手动“通过编码重新打开”后的文档编码；用 `base64Encoding` 覆盖。
- `winc/applyEdit` 单次请求正文上限约 1 MiB，转换结果非常大的选区/文档会给出错误而不是完成。
- Base64 解码得到的二进制/非法文本不写入文档，报错。
- 一次转换所需的修改点超过 1000 处且混合行尾无法安全合并时，给出 `error.tooManyEdits` 错误而不是完成。
- Winc 会在右键菜单里把本插件的 10 个条目收进以插件显示名命名的子菜单；条目标题保留“编码转换：”前缀。
- 自动检测在 `readFile` 无法读取文件（权限不足、远端不可读、文件超过 16 MiB）时退回前缀/载荷识别，此时不等同于 Winc 的整文件检测。
- 发布归档由 GitHub Actions 从同一仓库源码构建：Windows、macOS、Linux 各提供 x64 与 arm64。macOS/Linux 进程未做代码签名或公证，按系统默认策略运行。
