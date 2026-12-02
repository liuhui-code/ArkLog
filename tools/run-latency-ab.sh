#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
base=${ARKLOG_PROBE_BASE:-1b18ba3}
output=${ARKLOG_PROBE_OUTPUT:-$(mktemp -d /private/tmp/arklog-latency-ab.XXXXXX)}
mkdir -p "$output/baseline-source" "$output/before-traces" "$output/after-traces"
git -C "$root" rev-parse "$base" > "$output/baseline-commit.txt"
git -C "$root" diff > "$output/working-change.patch"
git -C "$root" archive "$base" | tar -x -C "$output/baseline-source"
mkdir -p "$output/baseline-source/crates/arklog-tui/examples"
cp -R "$root/crates/arklog-tui/examples/latency" "$output/baseline-source/crates/arklog-tui/examples/"
cp "$root/crates/arklog-tui/examples/latency_probe.rs" "$output/baseline-source/crates/arklog-tui/examples/"
cp "$output/baseline-source/crates/arklog-tui/examples/latency/baseline.rs" "$output/baseline-source/crates/arklog-tui/examples/latency/current.rs"
CARGO_TARGET_DIR="$output/before-target" cargo build --offline --release --manifest-path "$output/baseline-source/Cargo.toml" -p arklog --example latency_probe
cp "$output/before-target/release/examples/latency_probe" "$output/before-probe"
CARGO_TARGET_DIR="$output/after-target" cargo build --offline --release --manifest-path "$root/Cargo.toml" -p arklog --example latency_probe
cp "$output/after-target/release/examples/latency_probe" "$output/after-probe"
ARKLOG_PROBE_TRACE_DIR="$output/before-traces" "$output/before-probe" "$@" | tee "$output/before.txt"
ARKLOG_PROBE_TRACE_DIR="$output/after-traces" "$output/after-probe" "$@" | tee "$output/after.txt"
printf 'A/B evidence: %s\n' "$output"
