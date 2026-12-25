# ArkLog 多设备采集规格

**已实现，双真机验证待完成**

## 采集和显示

每个 ArkLog 采集进程并行读取全部在线设备。TUI 和无界面 CLI 共用采集协调器。设备以 HDC 原始 ID 区分；同型号设备可分别查看和查询。

`DeviceLogRuntime` 管理多个子进程，每个批次包含设备 ID 和流 ID。协调器同时管理多路流，并为日志记录保留设备归属。 [运行时](../../crates/arklog-core/src/runtime.rs#L53) [批次](../../crates/arklog-core/src/stream.rs#L14) [采集协调器](../../crates/arklog-tui/src/capture.rs)

| TUI 操作 | 行为 |
| --- | --- |
| `Ctrl+S` | 启停整组采集。运行中发现新在线的设备即加入，掉线设备按原 ID 重连。 |
| `Ctrl+D` | 在「全部」和各设备 HiLog 面板间循环切换。只改变显示范围，所有设备继续采集。离线设备在本次会话内仍有独立面板可回看。 |
| `Ctrl+L` | 无论当前显示哪个面板，一次清空所有设备的本地 HiLog 和混合视图。各设备继续往新的空会话写入。 |
| `F2` | Fault Log 按设备查询。多设备时在「全部」面板提示先切到单设备，异步结果按设备 ID 和请求代次归属。 |

默认显示「全部」。混合视图按主机提交记录的顺序追加，每行带中性的设备来源。窄窗口可用稳定短 ID，面板标题显示完整 ID。单设备面板沿用全宽 HiLog 布局。来源样式和尺寸放在 `theme.rs`，等级色只用于 Level 字段。Filter、Find 和复制使用原始日志，Filter 和 Find 的结果随当前面板显示范围更新。

## CLI

```sh
arklog devices --json
arklog logs --format jsonl
arklog query --device A --start 2026-12-18T10:00:00+08:00 --end 2026-12-18T10:05:00+08:00
arklog query --device B --start 2026-12-18T10:00:00+08:00 --end 2026-12-18T10:05:00+08:00
```

- `devices` 列出设备 ID、显示名称和连接状态。成功发现零台设备时，`--json` 输出空数组。
- `logs` 从终端直接启动整组采集。文本流给每行标注设备 ID，JSONL 包含 `device_id`、`seq`、`timestamp_ms` 和原文 `text`。诊断写 stderr。收到 `Ctrl+C` 或下游关闭管道时，回收该进程拥有的全部采集子进程。
- `query --device <ID>` 查询正在运行的采集进程中该设备的暂存日志，包括仍在当前会话中的断线前记录。起止时间都包含在范围内。结果以时间倒序分页，同毫秒按采集顺序排列。默认 100 条，可用 `--limit` 调整。每行 JSONL 包含 `device_id`、设备内序号 `index`、`timestamp_ms` 和原文 `text`。stderr 提供下一页的 `next_cursor=TOKEN`，可用 `--cursor TOKEN` 在同一查询快照内续页。已知设备无匹配记录时返回空结果。查询快照独立于 TUI 当前面板和 Filter/Find。 [时间参数格式](agent-log-query.md#tools-and-query-contract)
- TUI 和无界面采集进程可用现有 `ARKLOG_MCP_PORT` 配置启用本地查询入口。CLI 通过同一端口连接目标采集进程，例如在 macOS 用 `ARKLOG_MCP_PORT=38765 arklog` 启动 TUI，再用前述 `query` 命令查询默认端口。多个采集进程使用不同端口，查询端使用与目标进程相同的端口配置。查询复用运行中的采集和暂存数据。 [现有本地查询入口](../../crates/arklog-tui/src/mcp_runtime.rs#L17)

### 命令帮助和用户文档

| 帮助入口 | 帮助内容 |
| --- | --- |
| `arklog --help` | 说明 `arklog` 打开 TUI，列出 `devices`、`logs`、`query`、`update` 和 `--mcp` 入口。 |
| `arklog devices --help` | `arklog devices [--json]`。列出 HDC 设备及状态，`--json` 输出 JSON 数组。 |
| `arklog logs --help` | `arklog logs [--format text\|jsonl]`。采集全部在线设备，新上线设备自动加入。默认文本，每条日志标记设备，`Ctrl+C` 停止。 |
| `arklog query --help` | `arklog query --device <ID> --start <TIME> --end <TIME> [--limit <N>] [--cursor <TOKEN>]`。说明时间边界、分页参数、JSONL 输出，以及如何连接采集进程。 |

各帮助入口支持 `-h` 和 `--help`，先于终端初始化、HDC 发现和本地查询连接处理，帮助正文写 stdout，成功退出码为 `0`。未知命令、未知选项和缺少必填参数应在 stderr 给出用法错误与对应帮助入口，返回 `2`。通过二进制测试验证帮助在无 HDC、无 TTY、无采集进程时可用，并验证从帮助中复制的命令符合实际参数解析。

macOS 和 PowerShell 的例子覆盖设备发现、全组采集、查询端口配置和同一时间范围分别查询 A、B。键盘章节说明 `Ctrl+S` 全组启停、`Ctrl+D` 只切换显示、`Ctrl+L` 全组清空。 [README 运行示例](../../README.md#多设备采集与-cli) [README 键盘操作](../../README.md#键盘操作)

## 协调与存储

1. 一个进程只运行一个设备发现任务。采集意图为整组的 Running/Stopped 状态；每台设备独立管理 HDC 流 ID、启停和退避。发现失败时标记设备列表陈旧并保留健康流，成功发现中确认离线时只回收对应设备。回收完成后才启动该设备的新流，过期批次按设备 ID 和流 ID 拒收。每路使用有界队列，轮询消费，保留设备内行序。
2. 当前临时 HiLog 会话保存全组数据，原文只写一份。索引保存设备归属，并提供混合顺序和每台设备的行索引。设备时间用于查询；混合流按主机提交顺序追加。HDC 重连可能重放设备缓冲，也可能漏过缓冲已淘汰的记录；已采到的记录在本地会话里保留至清空。
3. 清空由协调器在一个提交边界轮换整个本地会话，各设备索引、混合索引和查询快照的入口一起切换。之后提交的记录都写进新会话。已打开的查询可读完原快照，新查询读取新会话，所有引用结束后释放旧临时文件。清空期间各 HDC 流继续运行，当前面板与设备侧缓冲均保留。
4. CLI 查询线程按请求的设备 ID 打开固定范围的索引和数据快照，逐条输出记录。三个 MCP 工具均接受 `device_id`，只有一个已知设备时可省略。全组清空轮换全部 MCP 会话，设备重连只轮换该设备的 MCP 查询会话。CLI 的 `query` 使用当前本地会话，能查询仍保留的重连前记录。 [MCP 会话契约](agent-log-query.md#tools-and-query-contract)

## 实现顺序与验收

1. **多路协调与命令行**。用假 HDC 验证 A/B 同时采集、运行中新设备加入、A 掉线重连期间 B 持续输出，以及发现失败与确认离线的区别。令 A 连续刷量、B 间歇产出，确认 B 能前进。验证各路输出归属、停止尾包、过期批次和管道关闭后的进程回收。
2. **面板、全组清空与按设备查询**。在 A 面板按 `Ctrl+D` 来回切换，验证 A/B 流 ID 和已采集日志稳定。在 A 面板按 `Ctrl+L`，验证 A、B 和「全部」的旧记录同时消失，两个流的 ID 保持稳定，新日志继续出现。用不同标记分别查询 A 和 B，并覆盖当前面板无关、清空前后快照边界、离线设备历史与无匹配结果。
3. **压力与真机**。保留现有单设备 10 万行、RSS 低于 50 MiB 的门禁。增加双设备同总量、突发和异常长记录场景。用两台真机验证并行采集、拔插、重连和全组清空。按仓库要求逐片通过 RED/GREEN，收尾运行 `pnpm test`、`pnpm build`、`cargo test --workspace` 和 `cargo check -p arklog`。

## 验证记录

- macOS 上，`pnpm test`、`pnpm build`、`cargo test --workspace` 和 `cargo check -p arklog` 通过。二进制测试用两个假 HDC 设备覆盖 CLI 流式采集、按设备查询、三个 MCP 查询工具的设备归属、无设备 ID 时的歧义错误，以及中断清理和管道关闭。
- 发布二进制的单设备 10 万行内存检查峰值 RSS 为 12.70 MiB。双设备假 HDC 合计采集 100,002 条记录，验证每台设备内的顺序和两条超过 1 MiB 的原始记录，其中一条再通过 CLI 查回。该次 CLI 峰值 RSS 为 11.25 MiB。
- Windows x64 的交叉编译检查通过，覆盖程序和测试目标。Windows 原生运行以及双设备实机采集、拔插、重连和全组清空仍待验证。
