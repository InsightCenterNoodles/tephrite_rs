#!/usr/bin/env python3
"""Align one Tephrite run's Chrome traces and write the result to stdout."""

import argparse
import json
import re
import sys
from pathlib import Path


TRACE_FILENAME = re.compile(r"(logic|single|render-\d+)-(\d+)\.json")


def read_capture(path, role, pid):
    with path.open() as capture:
        events = json.load(capture)

    anchor = next((event for event in events if event.get("name") == "tephrite.clock_sync"), None)
    if anchor is None:
        raise ValueError("missing tephrite.clock_sync event")
    host_us = int(anchor["args"]["host_time_us"])
    local_us = anchor["ts"]

    yield {"name": "process_name", "ph": "M", "pid": pid, "tid": 0, "args": {"name": role}}
    for event in events:
        # tracing-chrome uses process ID 1 in every file and a local time origin.
        event["pid"] = pid
        if "ts" in event:
            event["ts"] = host_us + (event["ts"] - local_us)
        yield event


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="TEPH_TRACE_DIR for a single run")
    args = parser.parse_args()

    captures = []
    for path in sorted(args.directory.glob("*.json")):
        if match := TRACE_FILENAME.fullmatch(path.name):
            captures.append((path, match[1], int(match[2])))
    if not captures:
        parser.error(f"no Tephrite process traces in {args.directory}")
    if len({role for _, role, _ in captures}) != len(captures):
        parser.error("multiple captures for the same role; use one directory per run")

    sys.stdout.write("[\n")
    first = True
    for path, role, pid in captures:
        try:
            for event in read_capture(path, role, pid):
                if not first:
                    sys.stdout.write(",\n")
                json.dump(event, sys.stdout, separators=(",", ":"))
                first = False
        except (OSError, ValueError, KeyError, TypeError) as error:
            parser.exit(1, f"{path}: {error}\n")
    sys.stdout.write("\n]\n")


if __name__ == "__main__":
    main()
