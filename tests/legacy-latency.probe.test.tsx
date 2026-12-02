import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { App } from "../src/App";
import { DeviceLogSession } from "../src/device-log-session";
import { DeviceLogFilter } from "../src/device-log-filter";
import { DeviceLogEntry } from "../src/device-log-entry";
import { FakeArkLogApi } from "./support/fake-arklog-api";

afterEach(cleanup);
const env = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env;
// Explicit opt-in: timings are evidence, not machine-dependent pass thresholds.
it.runIf(env?.ARKLOG_LEGACY_PROBE === "1")("measures the independent legacy session and React display path", async () => {
  for (const size of [100_000, 1_000_000]) {
    const session = new DeviceLogSession({ schedule: (notify) => { notify(); return () => {}; } });
    const lines = Array.from({ length: size }, (_, i) => `HEARTBEAT seq=${i} ${"a".repeat(220)}`);
    const appendStart = performance.now();
    session.append(lines);
    const appendMs = performance.now() - appendStart;
    const filterStart = performance.now();
    session.setFilter({ query: "HEARTBEAT seq=\\d+" });
    const filterMs = performance.now() - filterStart;
    expect(session.getSnapshot().visibleCount).toBe(size);
    console.log(JSON.stringify({ legacy: "session", size, appendMs, filterMs }));
    session.dispose();
  }
  for (const query of ["a", ".*Z|a"]) {
    const filter = new DeviceLogFilter({ query });
    const entry = DeviceLogEntry.parse(`HEARTBEAT ${"a".repeat(4096)}`);
    const start = performance.now();
    const ranges = filter.matchRanges(entry);
    expect(ranges.length).toBeGreaterThan(4000);
    console.log(JSON.stringify({ legacy: "highlight", query, lineBytes: entry.raw.length, elapsedMs: performance.now() - start, matches: ranges.length }));
  }
  const api = new FakeArkLogApi();
  render(<App api={api} />);
  await screen.findByRole("option", { name: "USB-01 · online" });
  fireEvent.click(screen.getByRole("button", { name: "Start stream" }));
  await screen.findByText("Streaming USB-01");
  const generation = performance.now();
  act(() => api.emit({ streamId: "stream-1", deviceId: "USB-01", lines: Array.from({ length: 10_000 }, (_, i) => `HEARTBEAT seq=${i}`) }));
  await waitFor(() => expect(screen.getByRole("region", { name: "HiLog output" })).toHaveTextContent("HEARTBEAT seq=9999"));
  const displayMs = performance.now() - generation;
  const switchStart = performance.now();
  fireEvent.change(screen.getByRole("textbox", { name: "Filter logs" }), { target: { value: "HEARTBEAT.*" } });
  expect(screen.getByRole("region", { name: "HiLog output" })).toHaveTextContent("HEARTBEAT seq=9999");
  console.log(JSON.stringify({ legacy: "React-jsdom", lines: 10_000, displayMs, filterInputToCommitMs: performance.now() - switchStart }));
}, 60_000);
