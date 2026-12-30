#!/usr/bin/env python3
"""Check peak memory and executable size in a Linux startup bench report."""
import json
import sys
from pathlib import Path

MAX_BINARY = 8 * 1024 * 1024
MAX_KIB = 16 * 1024
STARTUP = {"command-exit", "core-cmdlet", "empty", "expression", "module"}


def check(report):
    size = report["rpsh"]["size_bytes"]
    if not 0 < size <= MAX_BINARY:
        raise ValueError(f"binary size {size} bytes outside budget {MAX_BINARY}")
    cases = {case["id"]: case for case in report["cases"]}
    for name in sorted(STARTUP):
        case = cases[f"startup/{name}"]
        if case["status"] != "verified":
            raise ValueError(f"{name} could not be verified")
        peak = case["rpsh"]["max_rss_kib"]
        if not peak or not 0 < peak <= MAX_KIB:
            raise ValueError(f"{name} peak RSS {peak} KiB outside budget {MAX_KIB}")
        print(f"{name} peak RSS {peak} KiB")
    print(f"rpsh size {size} bytes")


if __name__ == "__main__":
    check(json.loads(Path(sys.argv[1]).read_text()))
