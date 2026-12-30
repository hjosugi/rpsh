#!/usr/bin/env python3
"""Summarize the checked-in conformance contract and upstream inventory."""
from collections import Counter
from pathlib import Path
import csv
import os

root = Path(__file__).resolve().parents[1]
suite = root / "tests/conformance"
cases = {p.relative_to(suite / "cases").with_suffix("").as_posix()
         for p in (suite / "cases").rglob("*.ps1")}
required = {s for s in (suite / "passing.txt").read_text().splitlines()
            if s and not s.startswith("#")}
if required - cases:
    raise SystemExit(f"Missing scripts {sorted(required - cases)}")
for name in required:
    if not (suite / "cases" / (name + ".golden")).is_file():
        raise SystemExit(f"Missing golden for {name}")

print("# Compatibility scorecard\n")
if sha := os.environ.get("GITHUB_SHA"):
    print(f"Source revision [`{sha[:9]}`](https://github.com/hjosugi/rpsh/commit/{sha}).\n")
print(f"CI requires **{len(required)} of {len(cases)}** recorded scripts to match the reference.")
print("The table counts scripts in the test contract. Check the [CI results](https://github.com/hjosugi/rpsh/actions/workflows/ci.yml) for actual passes on each platform.\n")
print("| Area | Required | Scripts |\n|---|---:|---:|")
for area in sorted({name.split('/')[0] for name in cases}):
    print(f"| {area} | {sum(n.startswith(area + '/') for n in required)} | {sum(n.startswith(area + '/') for n in cases)} |")
print("\n## Upstream inventory\n")
print("These are manually tracked rows. A partial command can have several working parameter sets.\n")
print("| Surface | Platform | Done | Partial | Todo | N/A |\n|---|---|---:|---:|---:|---:|")
for path in sorted((root / "inventory").glob("*.tsv")):
    with path.open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))
    for platform in sorted({r['platform'] for r in rows}):
        counts = Counter(r["status"] for r in rows if r["platform"] == platform)
        if counts.keys() - {"done", "partial", "todo", "n/a"}:
            raise SystemExit(f"Unknown status in {path}")
        print(f"| {path.stem} | {platform} | {counts['done']} | {counts['partial']} | {counts['todo']} | {counts['n/a']} |")
print("\nThe upstream Pester pass rate is unmeasured. See the [Pester plan](../07_pester_plan.md).")
