# ArkLog

ArkLog 是面向 HarmonyOS 开发者的低内存实时日志终端。正式入口使用
Ratatui + Crossterm，同一份 Rust 程序支持 Windows Terminal/PowerShell 和
macOS Terminal/iTerm2，不再依赖浏览器窗口承载实时日志。

## 当前能力

- 通过 `hdc list targets -v` 发现设备；在线设备可显示从 `/version/special_cust` 读取的手机代号和原始设备 ID
- 启动时并行采集所有在线设备，采集中上线的设备会自动加入，离线设备按同一 ID 恢复采集。`Ctrl+D` 只在「全部」和单设备面板间切换显示
- 每路采集使用最多 50 行/首条后 25 ms 等待预算的批次和固定 8 批次通道传输，拥塞时通过背压控制队列长度
- 通过单一、不区分大小写的正则表达式过滤并高亮全部非空命中，正则源和编译内存都有硬上限
- 实时消费按批次和时间预算让位；有消费活动时不再固定等待完整 30 ms，重绘与采集分别调度
- 修改过滤后分批重扫完整会话，`INDEXING` 表示结果尚未完整；新过滤、Clear 或会话替换会取消旧扫描
- Filter/Find 复用编译结果与近期可见行装饰缓存；`DECORATING` 表示装饰处理中，超出装饰窗口预算时明确暂缓高亮，原文和过滤含义保持完整
- 使用 `Ctrl+F` 做不区分大小写的视图内字面量查找，支持循环定位和命中高亮
- 超宽原始记录默认保持单行，可在 HiLog 正文用左右键横向浏览；屏幕外 Find 命中会自动进入可见区
- `Ctrl+W` 可切换按终端显示格软换行；滚动、resize、Find 和 follow-latest 共用同一个内容锚点
- 正则过滤保留最近 50 条成功表达式，支持跨启动历史、上下键复用和灰字前缀提示；`Tab` 接受提示，`Enter` 应用
- 滚动离开末尾后固定当前锚点，按 `Ctrl+G` 回到最新并恢复自动跟随
- HiLog 支持鼠标拖选、Shift 方向键扩展选区和 `Ctrl+C` 复制原文；选择期间固定视窗但继续采集
- HiLog/Fault Log 共用工作区，通过 `F1`/`F2` 直接选择；普通浏览时也支持 `Tab`/`Shift+Tab` 切换，Fault Log 可刷新和浏览原始诊断
- 顶部设备、日志视图、过滤/查找和流状态共用一行紧凑控制区；没有底部状态栏，HiLog 使用完整工作区宽度
- HDC 查询带超时与输出上限，设备刷新、Fault Log 查询和停流均不阻塞界面线程
- `Clear` 一次清空所有设备的本地 HiLog，所有在采集的设备继续写入新会话。设备上的 HiLog 缓冲保留，重连时设备可能再次发送缓冲中的记录
- 无界面 CLI 支持设备列表、多设备采集和按设备查询。可选 MCP 只读工具支持按设备查询时间范围或判断正则是否命中
- 不使用 SQLite，不跨启动保留 HiLog
- 完整 HiLog 写入进程生命周期临时文件；内存只保留有界批次、索引状态和当前视窗
- release 压力探针对 100,000 行执行 50 MiB RSS 硬门禁

本轮合成日志 A/B、适用范围与复现方法见 [实时过滤延迟报告](docs/evidence/live-filter-latency/report.md)。旧图形版产品行为未改，真实 HDC 设备延迟尚需现场验证。

## 运行

可从 [GitHub Releases](https://github.com/liuhui-code/ArkLog/releases/latest) 下载 `ArkLog-windows-x86_64.exe`、
`ArkLog-macos-x86_64` 或 `ArkLog-macos-aarch64`。
macOS 首次运行前需要赋予执行权限：

```bash
chmod +x ArkLog-macos-aarch64
./ArkLog-macos-aarch64
```

### 原地更新

在现有程序所在目录执行，无需重新手动下载或启动日志界面：

```bash
./ArkLog-macos-aarch64 update
# Intel Mac 使用 ./ArkLog-macos-x86_64 update
# 如果已将程序加入 PATH 并命名为 arklog：arklog update
```

Windows PowerShell：

```powershell
.\ArkLog-windows-x86_64.exe update
```

更新命令检查本仓库的最新正式发布版；当前版本相同或更高时不下载、不降级。
发现新版后下载对应 Windows x64、macOS x64 或 ARM64 的完整程序，检查下载大小，
然后替换当前可执行文件。新版仍需联网下载；不提供增量或离线更新。

安装目录需要可写权限。替换前会备份原程序；更新失败时尝试恢复，若恢复也失败，
错误信息会给出保留的原程序备份路径。成功后重新启动 ArkLog 即可使用新版。
可用 `update --help` 查看命令用法；更新命令不依赖 `hdc`。

要求 Rust 1.85+ 和可用的 HarmonyOS `hdc`：

```bash
pnpm dev
```

也可以完全绕过 Node.js：

```bash
cargo run -p arklog --release
```

如果 HDC 不在 PATH：

```bash
ARKLOG_HDC_PATH=/path/to/hdc cargo run -p arklog --release
```

Windows PowerShell：

```powershell
$env:ARKLOG_HDC_PATH = "C:\path\to\hdc.exe"
cargo run -p arklog --release
```

### 多设备采集与 CLI

用 `arklog --help` 查看命令，用 `arklog devices --help`、`arklog logs --help` 或 `arklog query --help` 查看子命令选项。以下例子假定可执行文件名为 `arklog`。用 `devices` 输出的实际设备 ID 替换示例中的 `A` 和 `B`。

macOS，在第一个终端启动采集并开启本机查询通道。可将最后一行改为 `ARKLOG_MCP_PORT=38765 arklog` 来使用 TUI。

```bash
arklog devices --json
ARKLOG_MCP_PORT=38765 arklog logs --format jsonl
```

在第二个终端查询同一时间段内两台设备的最新日志。查询客户端默认使用端口 `38765`。

```bash
arklog query --device A --start 2026-12-18T10:00:00+08:00 --end 2026-12-18T10:05:00+08:00 --limit 50
arklog query --device B --start 2026-12-18T10:00:00+08:00 --end 2026-12-18T10:05:00+08:00
```

Windows PowerShell，在第一个终端启动采集。在第二个终端分别执行两条查询。

```powershell
# 第一个终端
arklog devices --json
$env:ARKLOG_MCP_PORT = '38765'
arklog logs --format jsonl
```

```powershell
# 第二个终端
arklog query --device A --start '2026-12-18T10:00:00+08:00' --end '2026-12-18T10:05:00+08:00'
arklog query --device B --start '2026-12-18T10:00:00+08:00' --end '2026-12-18T10:05:00+08:00'
```

`logs` 默认输出带设备 ID 的文本，`--format jsonl` 每行输出 `device_id`、`seq`、`timestamp_ms` 和 `text`。`Ctrl+C` 停止整组命令行采集。

`logs` 不按时间筛选。设备返回 `MM-DD HH:mm:ss.mmm` 时，ArkLog 保留原文并在采集时补足年份和时区。设备时区与采集电脑不同时，在启动采集的环境中设置 `ARKLOG_LOG_UTC_OFFSET=+08:00` 等固定偏移。该设置也用于解释 `query` 中未写偏移的完整日期时间。

`query` 按日志时间从新到旧输出一页，同毫秒按采集顺序排列。默认 100 条，`--limit` 可设为 1 到 1000 条。stdout 每行仍是含 `device_id`、`index`、`timestamp_ms` 和 `text` 的 JSONL。起止时间都包含在范围内，零条匹配时 stdout 为空。已知设备离线时也可查询其在当前会话中已采到的日志。

有更早的日志时，stderr 会输出 `next_cursor=TOKEN`。保留设备和时间范围，把等号后的值传给 `--cursor` 续页。续页基于第一页时已有的记录。采集进程重启或清空日志后，需要从第一页重新查询。

采集进程须设置 `ARKLOG_MCP_PORT` 才会开放本机查询。如果采集进程使用其他端口，第二个终端也须设置相同的 `ARKLOG_MCP_PORT`。查询基于采集快照，和 TUI 当前显示的面板、Filter 或 Find 无关。 [多设备采集规格](docs/specs/multi-device-capture.md)

## AI Agent / MCP 查询

先在 TUI 启动前设置本机查询端口，使用 `arklog logs` 的无界面采集进程也可设置同一环境变量。

```bash
ARKLOG_MCP_PORT=38765 cargo run -p arklog --release
```

Windows PowerShell：

```powershell
$env:ARKLOG_MCP_PORT = "38765"
.\ArkLog-windows-x86_64.exe
```

然后在 AI Agent 的 MCP 配置中注册同一个 ArkLog 可执行文件。以下为常见的
`mcpServers` JSON 格式；将 `command` 替换成已构建二进制的绝对路径：

```json
{
  "mcpServers": {
    "arklog": {
      "command": "/absolute/path/to/arklog",
      "args": ["--mcp"],
      "env": { "ARKLOG_MCP_PORT": "38765" }
    }
  }
}
```

`--mcp` 通过标准输入/输出提供 MCP，并连接已经运行的采集进程。两端须使用相同端口，适配器默认使用 `38765`。多个采集进程可分别使用不同端口（`1`–`65535`），端口已被占用时启动报错。通道只监听 `127.0.0.1`，开启后本机进程可读取当前日志。采集进程退出时关闭查询通道。

提供三个只读工具：

- `arklog_session` 返回对应设备的会话标识、设备 ID 和原始记录数。
- `arklog_query_logs` 一次返回对应设备在指定时间范围内的全部原始 HiLog，结果独立于界面正则和 Find。
- `arklog_has_logs` 判断对应设备在指定时间戳之后是否存在匹配正则的日志，返回 `{"exists": true/false}`。

三个工具都接受 HDC 原始 `device_id`，一次查询一台设备。只有一台已知设备时可省略。多台已知设备时须显式指定，已知设备包括本次会话内曾发现的离线设备。重连会轮换该设备的 MCP 查询会话，使用 `arklog query` 可以查询当前本地会话中仍保留的重连前日志。

`arklog_query_logs` 参数示例：

```json
{
  "device_id": "A",
  "start": "2026-11-03T10:00:00+08:00",
  "end": "2026-11-03T10:05:00+08:00"
}
```

`start` 和 `end` 都必填，均包含边界，允许混用以下格式。

- Unix 毫秒整数或数字字符串，例如 `1793527200000`、`"1793527200000"`；不会自动猜测为秒。
- RFC 3339，例如 `"2026-11-03T10:00:00.123+08:00"`、`"2026-11-03T02:00:00Z"`。
- 本地日期时间：`"2026-11-03 10:00:00.123"`、`"2026/11/03 10:00:00"`、`"2026-11-03T10:00:00"`；秒可省略，如 `"2026-11-03 10:00"`。
- 纯日期：`"2026-11-03"` 或 `"2026/11/03"`，均表示当天零点；用于 `end` 时也不会自动扩展到当天结束。

不带偏移的查询边界默认用 **采集进程所在电脑的本地时区**，也可用采集进程的 `ARKLOG_LOG_UTC_OFFSET` 指定固定偏移。跨时区查询可直接带 `Z` 或 `+08:00` 等偏移。夏令时造成的重复或不存在的本地时间会报错，请用带显式偏移的边界。查询日期必须包含年份。字符串两端空白会被忽略，超过毫秒的小数位会被截去。

采集仍请求 `hilog -v epoch`，例如 `1793527200.001` 精确写成 `1793527200001` 毫秒。若设备仍发来 `MM-DD HH:mm:ss.mmm`，ArkLog 以该设备最新已解析时间为参照，按采集经过的时间向前推算，再从前一年、当年和下一年中选择最近的有效日期。该设备首条可用日志以采集时刻为参照。跨年迟到的旧日志不会把参照时间拨回。原文不变，写入的时间供实时 JSONL 和后续查询共同使用。格式无效或落在夏令时重复、跳过的本地时刻时，实时 JSONL 的时间为 `null`，范围查询跳过该记录。

只有月日的历史文本无法区分相隔多年的同一天。优先使用设备提供的 epoch。升级后需重启采集进程，新采的日志会建立时间索引。ArkLog 不会重新索引旧进程的临时会话或已导出的 JSONL。无效时间格式、浮点数、缺失参数和起止倒置会返回查询错误。

结果含 `session_id`、`device_id`、`raw_count` 和 `records`。每条记录含从 `0` 开始的采集序号
`index` 和完整 `text`。记录按日志时间从新到旧返回，同一毫秒内保留采集顺序。没有命中时，
`records` 为空数组。后台线程通过时间戳索引筛选当前快照，读取命中的日志正文。

`arklog_has_logs` 参数示例：

```json
{
  "device_id": "A",
  "after": 1793527200000,
  "regex": "error|timeout|失败"
}
```

其中 `regex` 必传，使用不区分大小写的 Rust regex 语法。`after` 可省略，传入时必须是 Unix 毫秒整数，
只检查时间戳 **严格大于** 它的记录。省略时检查整个当前快照，包括没有时间戳的记录。
工具命中即返回 `{"exists": true}`，检查完整个快照才返回 `{"exists": false}`。
扫描超时、读取失败或遇到超过 1 MiB 的原始记录时返回工具错误。

完整行为与验证见 [MCP 查询规格](docs/specs/agent-log-query.md)。

## 键盘操作

- `F1` / `F2`：直接打开 HiLog / Fault Log。Fault Log 按设备查看，多设备时可先用 `Ctrl+D` 切到目标设备。未应用的输入草稿不会自动提交
- `Tab` / `Shift+Tab`：普通浏览时切换 HiLog/Fault Log；Windows Terminal 的 `Ctrl+Tab` / `Ctrl+Shift+Tab` 切换的是终端自身标签页
- `Ctrl+D`：在「全部」和各设备面板间循环切换，只改变显示范围
- `Ctrl+S`：启动或停止整组 HiLog 采集，刷新或启停过渡期间再次按下可取消或反转待执行操作
- `Ctrl+R`：刷新设备发现结果或当前设备的 Fault Log
- `←`/`→`：在 HiLog 正文横向浏览
- `Home`：在 HiLog 正文回到第 0 列
- `Ctrl+W`：仅在 HiLog 正文切换 Soft Wrap
- `Ctrl+E`：编辑正则过滤；编辑时 `↑`/`↓` 浏览更旧/更新的成功表达式
- `Ctrl+F`：打开视图内查找；`Enter`/`Shift+Enter` 前后定位
- `Ctrl+N`/`Ctrl+P`：下一个/上一个查找命中
- `↑`/`↓`：滚动 HiLog 或选择 Fault Log 条目
- `PageUp`/`PageDown`：滚动 HiLog 或当前 Fault Log 原始诊断
- `Ctrl+G`：回到最新
- `Ctrl+L`：在任意 HiLog 面板一次清空所有设备的本地日志，采集继续
- `Ctrl+Q`：安全停止日志流并退出

正则和查找输入框支持桌面文本编辑习惯：Windows 使用 `Ctrl`，macOS 使用 `⌘`；
`A/C/X/V` 为全选、复制、剪切、粘贴，`Z/Y` 与 `Shift+Z` 为撤销/重做。
方向键、`Home`、`End` 可移动光标，配合 `Shift` 选择；Windows 用 `Ctrl`
按词移动/删除，macOS 用 `Option` 按词、`⌘` 按整行。输入、粘贴及 32 级
撤销历史均有界，不会随日志增长。

HiLog 正文支持应用内选择与复制（Windows Terminal 同样适用）：

- 鼠标左键拖动可跨行选择；滚轮上下滚动。
- `Shift+←/→` 按完整字符扩展选区，`Shift+↑/↓` 按原始记录扩展；
  `Shift+Home/End` 选到记录开头/结尾，`Shift+PgUp/PgDn` 跨页扩展。
- `Ctrl+A` 选择当前过滤结果中的全部记录；后续新日志不加入已有选区。
- **`Ctrl+C` 复制 ArkLog 选区**，`Esc` 取消。Windows Terminal 的 `Ctrl+Shift+C`
  通常由终端截获，用于终端自身的屏幕选区；复制 ArkLog 选区请使用 `Ctrl+C`。
- 选择时暂停自动跟随，后台继续采集；`Ctrl+G` 清除选区并恢复跟随。
  Clear、过滤条件变化、会话替换或切换日志视图会清除选区。
- 复制原始 UTF-8 文本及 Tab，保留原始记录之间的换行；不复制边框、溢出符或软换行续行符。
  单次复制最多 1 MiB、10,000 条记录，超出时明确报错并保留原剪贴板内容。

鼠标捕获只在 HiLog 正文浏览时启用，退出、进入查询编辑器或切换视图时释放。
Fault Log 的屏幕选区仍由终端处理。TUI 使用 `Ctrl+Q` 退出，`arklog logs` 使用 `Ctrl+C` 停止采集并退出。
Windows 经典控制台运行期间会关闭 Quick Edit，避免鼠标误选文本后暂停控制台 I/O、
导致全部快捷键失去响应；退出时恢复启动前的控制台输入设置。

普通单字符不会触发命令；在正则和查找输入框中可直接输入文本。

等级过滤复用 `Ctrl+E` 输入框，采用 [Android Studio Logcat](https://developer.android.com/studio/debug/logcat)
的 `level:WARN` 最低等级语义，不增加控件或快捷键：

```text
level:WARN                       Warning、Error、Fatal
level:ERROR timeout|connection    Error/Fatal，且原始行匹配后面的正则
level:DEBUG                      Debug 及以上
```

可在输入开头添加一个 `level:` 条件，以空白分隔后续正则；等级值不区分大小写，
支持 `VERBOSE`、`DEBUG`、`INFO`、`WARN`、`ERROR`、`FATAL`，以及等同 `FATAL` 的
Logcat 名称 `ASSERT`。没有等级条件时保留原有正则行为，包括显示无法解析等级的行；
指定等级后仅显示能解析等级且达到阈值的行。等级取自 HiLog 字段，不匹配正文中的等级词。
只有后续正则的实际命中字符高亮，Find 在过滤后的记录中查找。清空输入恢复全部日志。
空输入编辑时显示灰色 `Regex: level:WARN` 提示，`Tab` 和 `Enter` 都不会把提示写入输入。
即使没有使用历史，也预置等级语法补全：`lev` → `level:WARN`、`level:` → `level:WARN`、
`level:E` → `level:ERROR`，并支持其余等级和不区分大小写的等级前缀。匹配到历史时优先
显示历史，否则显示预置候选；灰字通过 `Tab` 接受到草稿，可一次撤销，`Enter` 仍只应用
实际输入。预置候选仅补全开头的等级语法，不进入历史列表，也不会改写后面的正则。
如需搜索字面量 `level:WARN`，可用 `level\:WARN` 或 `(?:level:WARN)` 避开开头条件解析。
这里只支持开头的等级条件，其余部分仍为 Rust Regex，不解释 Logcat 的其他字段或逻辑运算。

过滤历史容量为最近 50 条，每条最多 4 KiB（包含可选等级前缀）。仅按 `Enter` 成功验证并应用的
非空表达式会记录；合法零命中表达式也会记录。表达式按原文精确去重，不会 trim、
lowercase 或预编译保存。编辑时按最近使用顺序匹配字面量前缀，以灰字预览剩余部分；
只有光标在末尾且没有选区时才显示，空输入不显示历史候选。`Tab` 接受历史提示到草稿，支持撤销；
`Enter` 只应用实际草稿，不会自动接受灰字。上下键继续浏览历史并保留当前草稿，
`Esc` 取消编辑。提示和历史导航都不会自动改变正在生效的过滤条件。

成功应用后以临时文件替换方式保存历史，启动时恢复候选，不自动应用上次的正则：

- Windows：`%APPDATA%\ArkLog\regex-history.json`
- macOS：`~/Library/Application Support/ArkLog/regex-history.json`
- 其他平台：`$XDG_CONFIG_HOME/arklog/regex-history.json`，未设置时使用 `~/.config/arklog/regex-history.json`

文件只保存完整过滤字符串（含可选等级前缀）。读取有大小上限，加载时丢弃空值、超长项和控制字符；
损坏或不可读文件会提示错误，仍可正常编辑和过滤。保存失败保留内存历史并提示，
不会截断旧文件。Clear、设备切换和重连不清除历史；日志、查询结果和草稿不落盘。

默认显示策略仍是一条原始记录占一行。横向偏移按终端 cell 计算，左右溢出符只表示
对应方向确有隐藏内容；它们和软换行续行符都不是原文，不参与存储、匹配或复制。
Soft Wrap 按 Unicode 字素边界折行，无空格 URL/JSON 也可继续阅读；Tab 仅在显示时按
4-cell tab stop 展开，磁盘中的 UTF-8 原始记录保持不变。应用内选区使用原文字节位置，
横向滚动、Soft Wrap 和终端缩放不会把显示标记混入复制内容；需要整条长记录时可用
`Shift+Home/End`，需要当前过滤结果的全部记录时可用 `Ctrl+A`，均受上述复制上限约束。

## 执行诊断日志

ArkLog 默认把应用执行轨迹写入系统临时目录：Windows 为
`%TEMP%\arklog-execution.log`，macOS 为 `$TMPDIR/arklog-execution.log`。退出后终端会
打印实际路径。需要把日志放到容易找到的位置时，可以在启动前指定：

```powershell
$env:ARKLOG_EXECUTION_LOG = "$PWD\arklog-execution.log"
.\ArkLog-windows-x86_64.exe
```

```bash
ARKLOG_EXECUTION_LOG="$PWD/arklog-execution.log" ./ArkLog-macos-aarch64
```

该文件记录 `Ctrl+S` 等命令、连接/流/Fault 状态变化、时间戳和错误，最大 1 MiB；
不会记录 HiLog、Fault Log 正文、正则/查找内容或剪贴板内容。系统或 HDC 错误可能带有
设备标识或本机路径，公开上传前请检查。报告真实设备问题时，请同时附上复现步骤、
ArkLog 版本和这份执行日志。

## 显示建议

ArkLog 使用 Catppuccin Mocha 语义色和标准 Unicode 圆角边框，不依赖 Nerd Font。
终端程序不能修改宿主字体，因此建议选择无连字的等宽字体，避免正则与原始日志字符
被视觉合并：

双击 Windows 发布版 `.exe` 时，ArkLog 保持在 Windows 分配的当前控制台中，避免强制
转交给 `wt.exe` 后任务栏只显示 Windows Terminal 图标。如果明确希望使用 Windows
Terminal 的字体渲染，可执行 `ArkLog-windows-x86_64.exe --windows-terminal`。如果系统已将
Windows Terminal 设为默认终端宿主，窗口和任务栏图标仍由终端宿主控制。

- Windows Terminal：`Cascadia Mono`，12–13 pt（Windows Terminal 默认自带）
- macOS Terminal：`Menlo`，12–13 pt
- iTerm2：`JetBrains Mono`，12–13 pt，并关闭 ligatures

普通 HiLog 只有 Level 字段使用语义色：错误/致命为红色，警告为黄色，信息为绿色，
调试为蓝色，verbose 为弱化灰。时间、行号、PID/TID、Tag 和 Message 始终使用中性正文色；
只有已激活正则过滤或 Find 的实际命中字符可以局部覆盖样式。正则命中使用黄色底色，
查找命中使用紫色下划线，当前查找行只增加低对比度表面背景，不改变其他字段颜色。
颜色只改变显示样式，不改写、裁剪或重新排序原始日志。

横向溢出、软换行续行标记、Tab stop、横移步长及其样式同样由语义设计 Token 提供。

全部颜色、样式、边框、选中/命中状态及属于视觉设计的布局尺寸和间距由
`crates/arklog-tui/src/theme.rs` 以语义 token 统一提供；渲染模块不持有 raw RGB 或
未命名视觉 magic value。`Constraint::Fill(1)` 等结构语义保持为布局代码本身。

## 验证

```bash
pnpm test
pnpm build
pnpm memory:check
cargo check -p arklog
```

`memory:check` 会构建 release 二进制，写入并读取 100,000 条模拟日志，采样进程
峰值 RSS，同时保留 2 MiB Fault Log；达到或超过 50 MiB 时返回失败。GitHub CI
会在 macOS 和 Windows 上执行相同门禁。

## 结构

```text
crates/arklog-core/          HDC 发现、命令、无损批处理和进程生命周期
crates/arklog-tui/           Ratatui 应用、临时会话仓库、状态、界面和内存门禁
docs/specs/                  行为与架构规格
src/、src-tauri/、tests/     迁移期间保留的旧 React/Tauri 实现与回归证据
```

正式 Cargo workspace 只包含 `arklog-core` 和 `arklog-tui`。旧 Web/Tauri 代码不参与
默认构建，可通过 `legacy:*` 脚本单独验证，待跨平台验收后删除。

## 已知限制

- 当前支持的 HDC/HiLog 命令面没有经过验证的服务端 `since`、cursor 或 attach
  boundary。普通 `hilog` 可能先输出设备缓冲区中的既有记录；ArkLog 不用电脑本地时间
  猜测边界，也不会默认执行会清除全设备日志缓存的 `hilog -r`。严格 LiveOnly 请求通过
  `DeviceLogStartError::UnsupportedLiveStart` 明确失败，不会静默回退后声称“只看新日志”。
- `SessionLogStore` 对固定正则和 Find 的新日志 append 是增量的；但用户调用
  `set_filter` 或 `set_find` 更换查询时，历史索引仍在调用线程同步重建。该卡顿风险留作
  独立后续问题，本轮没有引入 QueryWorker 或第二套存储服务。
