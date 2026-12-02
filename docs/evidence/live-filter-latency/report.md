# Local live-filter latency A/B

2026-12-02, macOS, release builds, regex 1.13.1, Ratatui TestBackend 120x30.
Baseline `1b18ba3`; after = the Rust TUI fix prepared for v0.2.15, measured before
the release metadata update. Fixed references, behavior,
limits and reproduction commands are in [the specification](../../specs/live-filter-latency.md).

## Results

All delays below use a matching sequence's monotonic source-generation time,
not the age of the raw timestamp. Every live record matches in every case.
Consumption is successful raw append; display is first completed frame containing
that sequence. Virtualization does not promise to paint every source record.

| Case | Version | Consume P95 ms | Painted display P95 ms | Final consume / display ms | Peak total backlog (records) | Input dispatch P95 / max ms | Throughput records/s | Loss / duplicates |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| off | before | 102.90 | 69.13 | 36.31 / 37.32 | 73 | 0.04 / 0.77 | 579.7 | 0 / 0 |
| text | before | 100.97 | 66.02 | 1.10 / 3.18 | 69 | 0.06 / 0.41 | 600.0 | 0 / 0 |
| regex | before | 100.42 | 64.65 | 32.62 / 35.00 | 67 | 0.05 / 0.44 | 581.8 | 0 / 0 |
| switch | before | 292.62 | 72.17 | 31.34 / 33.06 | 236 | 185.53 / 292.56 | 591.0 | 0 / 0 |
| high-off | before | 1092.14 | 1082.95 | 1139.62 / 1140.66 | 14800 | 0.40 / 0.68 | 12740.6 | 0 / 0 |
| high-regex | before | 1137.78 | 1121.21 | 1203.87 / 1205.01 | 15200 | 1.30 / 2.14 | 12485.0 | 0 / 0 |
| high-switch | before | 1613.67 | 1597.86 | 1678.68 / 1679.84 | 19330 | 1.69 / 163.10 | 10873.6 | 0 / 0 |
| long-off | before | 91.12 | 78.48 | 15.23 / 59.10 | 200 | 74.58 / 75.64 | 1985.2 | 0 / 0 |
| long-regex | before | 252.40 | 322.24 | 147.03 / 317.35 | 525 | 1053.13 / 1161.42 | 1863.4 | 0 / 0 |
| overload-recovery | before | 5556.77 | 5531.61 | 4928.76 / 4929.86 | 33231 | 40.12 / 46.37 | 5861.0 | 0 / 0 |
| off | after | 96.25 | 62.54 | 17.88 / 21.41 | 71 | 0.87 / 3.36 | 590.1 | 0 / 0 |
| text | after | 101.36 | 65.60 | 11.69 / 18.23 | 68 | 0.43 / 3.11 | 593.7 | 0 / 0 |
| regex | after | 98.24 | 64.62 | 3.77 / 10.83 | 69 | 0.46 / 1.67 | 598.4 | 0 / 0 |
| switch | after | 98.95 | 69.93 | 35.03 / 36.64 | 72 | 1.32 / 1.42 | 590.0 | 0 / 0 |
| high-off | after | 34.70 | 23.09 | 28.75 / 31.39 | 1357 | 0.22 / 0.79 | 19716.9 | 0 / 0 |
| high-regex | after | 33.69 | 23.74 | 35.01 / 38.09 | 846 | 0.48 / 1.79 | 19656.3 | 0 / 0 |
| high-switch | after | 32.20 | 22.85 | 20.33 / 22.17 | 813 | 0.57 / 2.62 | 19799.0 | 0 / 0 |
| long-off | after | 84.83 | 94.61 | 30.78 / 73.76 | 203 | 51.04 / 54.12 | 1970.1 | 0 / 0 |
| long-regex | after | 66.07 | 83.45 | 38.29 / 100.81 | 144 | 45.30 / 46.83 | 1962.7 | 0 / 0 |
| overload-recovery | after | 3599.30 | 3594.63 | 2847.32 / 2877.78 | 31452 | 11.52 / 13.89 | 8377.6 | 0 / 0 |

`off`, `text`, `regex`: 600 records/s for one second, short lines. There is no
separate plain-text mode; `text` uses the literal-shaped `HEARTBEAT` regex.
`switch`: same rate, two seconds, one million historical records, filter change
at 400ms. `high-*`: 20,000/s for two seconds; `high-switch` has the same history.
`long-*`: 2,000/s for two seconds, 64KiB payloads; `long-regex` uses `.*Z|a`.

`overload-recovery`: a TEST-ONLY 5ms consumer pause per batch deliberately lowers
service capacity. Source runs 40,000/s for one second, then 600/s for one second.
Both variants backpressure and retain all records; recovery means the outstanding
source-minus-consumed count returns to at most one batch after the burst. It is
not evidence that production requires an injected sleep.

## Interpretation and caveats

The normal high-rate cases now keep pace with the source; measured throughput in
paced tests is capped by the generator, not maximum application capacity. Long
records still cost layout time; cooperative decoration removes repeated greedy
iteration from drawing but does not make all long-record operations cheap.

Changing a filter now returns before scanning all history. The filtered view is
explicitly incomplete while INDEXING. Tail visibility can wait for the ordered
scan even when capture is current; this tradeoff is intentional and must not be
hidden by reporting only painted-frame percentiles. Indexed prefixes and live
appends were checked for order/count through raw snapshots and regression tests.

Peak backlog is total generated-minus-consumed traffic across the entire test
pipeline, including its upstream source queue. It is NOT TUI queue length.
The source queue is test-only and unbounded; product queues remain bounded.
Read instrumentation, UnixStream and the independent generator differ from HDC.
Draw completion is not physical terminal presentation. Scheduled editor events
interrupt idle waits and measure main-loop dispatch, not hardware input latency.
Budgets are cooperative; they do not preempt a single search or I/O operation.

The baseline and after targets were built separately. An earlier trial that
shared one Cargo target directory was rejected because it could copy the wrong
same-named example binary. Those trial numbers are not included here. The final
after run also includes the follow-latest cache-key correction and compiled Find
handle reuse. The published evidence contains only synthetic aggregate metrics, source hashes
and reproduction code, not device logs, binaries or per-record trace archives.
`tools/run-latency-ab.sh` rebuilds
both variants from source using isolated targets. [summary.csv](summary.csv)
contains all fields, including capture latency, frame cost, blocking sends,
filter request time and indexing/recovery completion times. [before.txt](before.txt)
and [after.txt](after.txt) retain the complete probe output.

## Independent legacy path

No legacy product code changed. The opt-in probe uses actual DeviceLogSession,
DeviceLogFilter and React App/FakeArkLogApi/jsdom. Tauri/native WebView and HDC
are outside this measurement. It shares the core reader with TUI, but does not
share the TUI delivery channel, cooperative indexes, scheduler or decoration cache.
The measured legacy path remains synchronous and therefore requires its own
remediation if the field report is from that host.

- `{"legacy":"session","size":100000,"appendMs":64.8540129999999,"filterMs":9.142127000000073}`
- `{"legacy":"session","size":1000000,"appendMs":722.1637149999997,"filterMs":103.41661900000008}`
- `{"legacy":"highlight","query":"a","lineBytes":4106,"elapsedMs":1.2341550000001007,"matches":4096}`
- `{"legacy":"highlight","query":".*Z|a","lineBytes":4106,"elapsedMs":24.758690000000115,"matches":4096}`
- `{"legacy":"React-jsdom","lines":10000,"displayMs":45.53543499999978,"filterInputToCommitMs":21.603062000000136}`

Raw independent measurements: [legacy.json](legacy.json).

## Validation

TDD commands and observed RED/GREEN transitions are in [tdd-evidence.md](../../tdd-evidence.md).
Final required checks all passed:

- `pnpm test`
- `pnpm build`
- `cargo test --workspace`
- `cargo check -p arklog`
- Additional: `pnpm legacy:web:build`; `pnpm legacy:web:test` (59 passed, one opt-in probe skipped); opt-in legacy probe passed separately.

MCP tests used localhost temporary ports outside the restricted sandbox. Test
fixtures used their own child processes; no existing log process was touched.
An initial full run caught the 500-line source limit: query state methods were
extracted to `state_query.rs` without changing the scan algorithm, then the full
checks were rerun. Retained heap accounting now also includes the active scan's
64KiB reader (RED/GREEN regression). These final follow-up changes do not alter
the A/B scheduling/decoration/indexing policy. The test-only environment gate was
also checked against the repository's TypeScript configuration before accepting
the final independent legacy results.

Complete check outputs were retained locally and excluded from the public evidence.
Source hashes are retained in [source-sha256.txt](source-sha256.txt).
The physical HDC/device case, upstream retention/drop behavior, clock alignment,
Windows terminal execution and physical key-to-screen latency remain field checks.
During the diagnostic/A/B phase no current user log process was controlled, and
no push or publication was performed. The subsequent v0.2.15 release is a
separately authorized step.
