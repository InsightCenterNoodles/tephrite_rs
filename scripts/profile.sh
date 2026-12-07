#!/usr/bin/env bash
set -euo pipefail

if [[ ${1:-} == -h || ${1:-} == --help ]]; then
    printf 'Usage: %s [example] [-- example-args...]\nDefault example: mesh\n' "$0"
    exit 0
fi

example=mesh
if [[ $# -gt 0 && $1 != -- ]]; then
    example=$1
    shift
fi
if [[ ${1:-} == -- ]]; then
    shift
fi

cd -- "$(dirname -- "$0")/.."
capture_dir=$(mktemp -d "${TMPDIR:-/tmp}/tephrite-profile.XXXXXX")
printf 'Writing process traces to %s\n' "$capture_dir"

TEPH_TRACE_DIR="$capture_dir" cargo run --release --features profiling --example "$example" -- "$@"

trace_file="$capture_dir/trace.json"
python3 scripts/merge_traces.py "$capture_dir" > "$trace_file.tmp"
mv -- "$trace_file.tmp" "$trace_file"
printf 'Open this file in https://ui.perfetto.dev/\n%s\n' "$trace_file"
