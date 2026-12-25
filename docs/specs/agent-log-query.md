# Agent HiLog query / MCP

**Implemented**

Both the TUI and `arklog logs` can collect HiLog. `ARKLOG_MCP_PORT` enables
the loopback-only, newline-delimited JSON listener on the collector.
`arklog --mcp` serves the MCP stdio transport and forwards read-only queries
to that collector. Initialization, ping and tool discovery work independently
of the collector. Queries against an absent runtime return `isError: true`.

## Tools and query contract

- Every tool accepts the exact HDC `device_id`. A collector with one known
  device uses it when the request omits the ID. With multiple known devices,
  the request must specify an ID. The collector retains previously discovered
  devices when they go offline. Tool selection is independent of the TUI panel.
- `arklog_session` returns the session ID, device ID (nullable when no device
  is known), and raw record count.
- `arklog_query_logs` requires inclusive `start` and `end` as signed Unix
  millisecond integers or strings. Accepted strings (trimmed) are integer Unix milliseconds,
  RFC 3339 with `Z`/offset, `YYYY-MM-DD HH:mm[:ss[.fraction]]`,
  `YYYY-MM-DDTHH:mm[:ss[.fraction]]`, `YYYY/MM/DD HH:mm[:ss[.fraction]]`,
  and date-only `YYYY-MM-DD` / `YYYY/MM/DD`. Calendar strings without an offset
  use the collector's `ARKLOG_LOG_UTC_OFFSET` (when set) or its host's local
  timezone. Ambiguous/nonexistent DST times fail
  with guidance to supply an explicit offset. Dates mean midnight for both
  bounds; end dates are not expanded to end-of-day. Sub-millisecond digits are
  truncated. Integer values/strings always mean milliseconds, never guessed
  seconds. Calendar strings require a year; the current year is never inferred.
  Bounds may mix formats.
- The collector runs `hdc -t <device> hilog -v epoch`. Integer arithmetic
  converts device epoch seconds to Unix milliseconds without any timezone
  adjustment. If the device emits `MM-DD HH:mm:ss.mmm`, the collector resolves
  it in the same timezone it uses for offset-free query bounds. It selects the
  nearest calendar date in the year before, at, or after the device's latest
  usable timestamp advanced by elapsed capture time. Before the first usable
  timestamp, it uses the observation time.
  This is an inference for live streams and nearby buffered records. An ambiguous
  or invalid local timestamp stays unknown. A delayed record never rewinds the
  reference. The stream JSONL and both indexes share the resolved timestamp.
  Time ranges may cross years. Inverted bounds, floats and invalid formats fail.
  The range query skips records with unparseable timestamps.
- `arklog_has_logs`: required case-insensitive `regex`, optional Unix millisecond
  `after`. Returns structured `{ "exists": boolean }`, without log text. With
  `after`, only timestamps strictly greater than the bound qualify; without it,
  all raw records (including untimestamped ones) are eligible. It scans a fixed
  snapshot independently of UI filters and stops at the first match. It
  returns false after a complete scan and returns a tool error on an incomplete
  scan, including when the 5-second budget checked between records expires.
- The range query returns every matching record from one fixed snapshot,
  independently of TUI filter/Find. Results preserve complete raw text and
  sort by descending log timestamp. Equal timestamps retain capture order.
  Results include `session_id`, `device_id`, `raw_count`, and `records`, each with
  its capture ordinal `index` and raw `text`. A range with no matches returns an
  empty `records` array.
- Clearing HiLog replaces all device query sessions. A stream restart,
  including reconnect, replaces the corresponding device's MCP session.
  Already opened snapshots can finish, and later requests use the new session.
  Collector exit closes the IPC listener.
- Existence queries cap source regexes at 4096 bytes, compiled regex/DFA caches
  at 1 MiB each, and individual input records at 1 MiB.
- The range query reads the on-disk timestamp index in capture order and reads
  full text only for matching timestamps. The response holds the full result in
  memory. Larger results take more memory and time to serialize.

## Runtime boundary

The collector loop handles only a capacity-one snapshot request/reply channel. A
snapshot flushes the store and opens independent read handles at a fixed raw
count. Scanning never holds a UI/state mutex or mutates visible/find indexes.
The store and snapshots share a directory lifetime guard, so Clear cannot delete
files still in use (including on Windows). One worker accepts one IPC request at
a time, with socket and snapshot-reply timeouts and shutdown on runtime drop.
Requests are capped at 16 KiB. The range query reads its entire JSON result from
one connection, while session and existence replies use an 8 MiB frame cap.
Local processes can read logs when the loopback listener is enabled.

The same listener serves `arklog query --device <ID> --start <TIME> --end <TIME>`.
The CLI uses the same inclusive timestamp bounds and opens a device snapshot in
the current local workspace. This includes records from before that device last
reconnected if they remain in the workspace. The CLI streams one page of JSONL
to stdout with `device_id`, the device-local `index`, `timestamp_ms` and raw
`text`. Pages sort by descending timestamp, with capture order breaking ties.
`--limit` accepts 1 through 1000 records and defaults to 100. The CLI prints
`next_cursor=TOKEN` to stderr when more matching records exist. `--cursor TOKEN`
continues the same device and inclusive range, up to the first page's capture
boundary. Clear and collector replacement invalidate the cursor. Each page
scans the existing timestamp index and holds at most the page size plus one
match in memory before it reads the selected log bodies.
The CLI client defaults to port `38765` and uses `ARKLOG_MCP_PORT` to select
another collector port. [Multi-device capture](multi-device-capture.md#cli)

MCP requests use JSON-RPC 2.0, newline-delimited stdio; stdout contains only MCP
messages. `initialize` negotiates a supported protocol version and advertises
only tools. Notifications receive no replies. Unknown methods/tools use protocol
errors; query and runtime failures use tool errors. Results include both text
JSON and `structuredContent`. Tool descriptions identify returned logs as
untrusted data and describe the accepted time formats and regex rules.

References: [HiLog CLI](https://github.com/openharmony/hiviewdfx_hilog/blob/master/README.md),
[epoch prefix implementation](https://github.com/openharmony/hiviewdfx_hilog/blob/master/frameworks/libhilog/utils/log_print.cpp),
[MCP stdio transport](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports),
[lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle),
[tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools).

## Acceptance evidence

`tests/agent_query.rs` covers required bounds, exact millisecond comparisons,
RFC 3339 offsets, local calendar formats, midnight dates, malformed inputs,
inverted ranges, UI-filter independence and snapshots across appends and Clear.
On Unix, a subprocess with `TZ=America/New_York` checks DST gaps and overlaps.
Existence tests cover regex-only queries, strict `after` boundaries, large
matching records and complete scans with no match.

`tests/mcp.rs` covers tool discovery, malformed arguments, availability and
real loopback calls into a controller. The range regression returns 1,102
records in one response, including a record over 1 MiB, and verifies
newest-first order and capture order within the same millisecond.

`tests/cli.rs` drives the binary across pages with out-of-order timestamps,
ties spanning a page boundary, and live appends after the first page. It checks
default page size, JSONL output, cursor validation, and exact end-of-range pages.
