# Live filter latency

Status: Accepted. Implementation and local A/B evidence: 2026-12-02.
Baseline: `1b18ba3`; fixed version: the Rust TUI fix prepared for v0.2.15.
A/B measurements preceded the release metadata update. No HDC device was used.

## Fixed references and scope

- [lnav logfile_sub_source.cc, a964060e1c7a85040ba4cbbf6f9eddaccb2399e3](https://github.com/tstack/lnav/blob/a964060e1c7a85040ba4cbbf6f9eddaccb2399e3/src/logfile_sub_source.cc), retrieved from the requested master-file reference via its last file commit. SHA-256 of the downloaded raw file: `54c7e5b236b1658691d1a2831eae2ad3387db311e6bb5a06d2b5b51ea4437618`. `prescan_files` passes deadlines and checks interruption; `rebuild_index` retains `ld_lines_indexed`, distinguishes appended/full rebuilds and resumes unfinished work. ArkLog adopts bounded/resumable work and cancellation, not lnav's multi-file time merge, parallel indexing or SQLite facilities. Source was reviewed; no lnav code was copied.
- [regex 1.13.1 performance](https://docs.rs/regex/1.13.1/regex/#performance) and [match iteration](https://docs.rs/regex/1.13.1/regex/#iterating-over-matches). The requested `latest` page served 1.13.2; Cargo.lock pins 1.13.1, so the fixed-version documentation and local crate source were also checked. Existence tests use `is_match`; compilation is reused. Full-match iteration can repeatedly search suffixes and has a different cost from one existence test. ArkLog keeps full-haystack greedy/anchor/Unicode semantics; it does not adopt earliest-match semantics or match a cropped display substring.

## Interactive path

- `ArkLogController::pump_live_log_batches` yields after eight batches or eight milliseconds, checking between batches. Any capture activity makes the next input poll nonblocking; a subsequent empty turn returns to idle waiting. A continuous producer cannot prevent input polling.
- `LiveSchedule` retains dirty state until a frame is due. It measures the 33ms frame interval from the start of a draw and keeps capture independent of the frame rate. User interaction can bring the next frame forward to 16ms from the previous frame start. The terminal polls for queued logs within 8ms while capture is active, waits up to 30ms while idle, and handles input during either wait.
- `DecorationCache` owns at most 128 recent records and 8MiB of copied raw text, plus viewport-bounded geometry/ranges. It clones the store's compiled Filter and Find handles. Regex searches run cooperatively before drawing. Layout preparation uses the current frame's dimensions and reuses geometry and ranges. Moving an unwrapped record up one screen row does not restart matching.
- Decoration has a two-millisecond cooperative budget per turn. Each cursor searches the complete raw record using `find_at`, preserving the engine's non-overlapping/adjacent-empty/UTF-8 behavior. It retains only match ranges overlapping the requested source-byte window. A paused task resumes from its previous search position instead of restarting `find_iter` from the beginning.
- Before a record's requested decoration is complete, its original characters and Level color are rendered without partial Filter/Find decorations. The footer says `DECORATING`. Under continuous viewport movement, recent records can remain undecorated until the view settles. Over-budget windows say `DECORATION DEFERRED (WINDOW LIMIT)`; excess records remain intact and visible with neutral undecorated text. A smaller window/record can make them eligible again. No raw record or filter predicate is skipped because of decoration limits.
- `render_app_with_decorations` is the pure interactive renderer. `render_app` remains a synchronous snapshot convenience for tests/noninteractive callers; the live terminal does not call that helper.

## Re-indexing

After the first two changes, the synchronous million-record memory probe still spent 201ms in filter application, justifying a third slice.

`request_filter` validates/compiles the requested filter and replaces the sole active scan cursor. Previous visible/Find indexes are cleared. A turn scans at most 1,024 records or three milliseconds and publishes only the current query's ordered prefix; the footer explicitly says `INDEXING`. There is no detached old job capable of publishing stale results. Applying the unchanged valid query does not restart the cursor.

While scanning, append writes each complete source record and raw offset once, without separately indexing it. The scanner follows the same append-only file through all intervening appends; once it catches the raw count, later records return to immediate incremental indexing. This avoids a second delta queue, reorder, duplication, an exclusive scan lock, and worker publication races. New matching tail records may wait for the scan to reach them; this is explicit indexing progress rather than a claim that the filtered view is already complete. A new filter, invalid query, clear or stream replacement cancels the old cursor. Find changes re-index the currently scanned prefix and subsequent scanning uses the new Find predicate.

`set_filter`/`ArkLogState::apply_filter` remain synchronous conveniences for noninteractive callers. The real Filter Enter handler calls `request_filter`.

## Limits and tradeoffs

Budgets are cooperative, checked between complete batches/records/searches. A single expensive regex search, compilation, filesystem operation, geometry computation or terminal write cannot be forcibly preempted. This change does not promise a hard input-latency bound for arbitrary patterns or records. Find-only history re-indexing and filter-history persistence still have synchronous operations.

The existing lossless queues remain 256 complete lines and eight batches of at most 50 lines, with blocking backpressure. Their limits are counts, not byte limits. A sustained producer above service capacity still accumulates upstream waiting; no finite queue can prevent this while preserving every record. Actual HDC/device retention or drops, source-clock skew, initial old-buffer delivery, Windows terminal behavior and physical key-to-screen timing require field verification. Displayed log timestamps remain unmodified source timestamps, not host ingest clocks.

## Reproduce the A/B

On macOS/Unix with Rust dependencies already cached (run `pnpm build` first),
run `tools/run-latency-ab.sh` from the repository, optionally with a case name (for example `high-switch`). `ARKLOG_PROBE_BASE` defaults to `1b18ba3`; `ARKLOG_PROBE_OUTPUT` chooses a fresh local artifact directory. It archives the baseline without a checkout/worktree mutation, uses separate Cargo target directories and copies the same heartbeat probe into both builds. The baseline adapter reproduces the old eight-batch/draw/30ms loop; the current adapter uses the production scheduling constants, cursor and decoration API. The production controller boundary also remains covered by fake-HDC stream tests.

The probe uses the actual core reader/batcher, session store, filtering and Ratatui renderer. An independent generator and UnixStream replace HDC. A test-only unbounded source queue models retained upstream traffic; it is not an ArkLog queue. Capture instrumentation has overhead. Input pulses every 100ms interrupt the idle wait, like the terminal event poll. Their measured latency ends when the main loop dispatches an editor insertion, not at physical keyboard or terminal presentation.

Each sample matches every live record and carries a stable sequence and monotonic generation time. CSV records generation, complete-line Read observation, pre-send batching, successful store append (consumption), and first completed frame containing that record. Consumption during indexing means raw storage, not completion of the new query. Display timestamps are upper bounds at TestBackend draw completion. Display percentiles cover painted records only; virtualized rows skipped between frames are not reported as dropped logs. Every stored live record is independently re-read through paginated raw snapshots and checked for exact sequence/order/count. Final heartbeat delay and consumption percentiles complement the painted subset.

Cases include off, text-shaped regex, simple regex, million-record configuration changes, 20,000/s traffic, 64KiB lines with greedy alternation, and overload/recovery. Overload deliberately pauses the test consumer 5ms per batch: 40,000/s for one second, followed by 600/s for one second. This makes demand exceed capacity in both variants and tests recovery without hiding backlog by dropping data.

The independently measured legacy React path shares only the core collector; Tauri emits directly to JavaScript. It does not use the TUI channel, cooperative store indexes or decoration cache. Run `ARKLOG_LEGACY_PROBE=1 pnpm legacy:web:test tests/legacy-latency.probe.test.tsx`. It measures actual legacy session/filter/highlight objects and App through FakeArkLogApi/jsdom; it is not native WebView/HDC evidence. No graphical product behavior was changed.

Results and verification are recorded in [the local A/B report](../evidence/live-filter-latency/report.md).
