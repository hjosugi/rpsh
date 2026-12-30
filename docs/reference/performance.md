# PowerShell script benchmarks

The [Linux x86-64 baseline](https://github.com/hjosugi/rpsh/blob/main/bench/baselines/2026-12-30-ryzen5-4650u-cases.json)
compares a release-profile build at `3c37533` with pwsh 7.7.1 on a Ryzen 5 PRO
4650U. The checkout had local changes, including the new session benchmarks.
This run predates the dictionary index. It is a development measurement on
one machine with background load.

The baseline verified 56 of 58 cases by stdout and exit code. Two were refused.
The geometric mean speedup was 11.5× across the verified cases only.
The table uses median elapsed milliseconds from that JSON. Each script includes
process startup. The session lookup script performs 1,000 exact lookups.

| Case | pwsh (ms) | rpsh (ms) |
|---|---:|---:|
| startup/command-exit | 175.80 | 2.09 |
| startup/expression | 212.52 | 2.50 |
| startup/module | 354.78 | 4.24 |
| session/command-lookup | 585.69 | 215.22 |
| session/start-job | 626.42 | 14.45 |
| language/hot-loop | 1352.63 | 1176.47 |
| language/array-append-large | 512.60 | 742.80 |
| language/hashtable | 865.71 | 55477.63 |
| pipeline/where-foreach | 1476.37 | 65.44 |
| data/csv-large | 1125.60 | 56.14 |
| fs/create-enumerate-remove | 779.61 | 48.42 |
| text/regex | 1105.76 | 567.78 |
| text/select-string-large | 1119.60 | 170.64 |

## What to optimize

Repeated linear searches in growing dictionaries were the largest loss.
Prioritize indexed lookup and mutation before evaluating a new execution
tier. The arithmetic loop alone gives little evidence for adding a JIT.
Array append remains a separate loss. The pipeline sample includes object
construction and process startup, so isolating the benefit of a pipeline
optimization requires a controlled comparison.

The two missing measurements require `[IO.File]::CreateText` in
`data/get-content-large` and the XML cast in `data/xml-roundtrip`.
The table reports no timings for either refusal.

## Resource checks

The baseline binary occupied 5,776,216 bytes and the largest observed startup
peak RSS was 5,908 KiB. The Linux CI guard allows 8 MiB for the release
executable and 16 MiB peak RSS per startup script, leaving room for runner
variation. It fails on missing results. Feature-specific builds remain pending.

```sh
cargo harness bench --runs 3 --warmup 1 --out bench/results/local.json
python3 scripts/check-startup-resources.py bench/results/local.json
```

Use the [profiling guide](../project/profiling.md) to investigate individual cases.

## Follow-up measurements

The [file search run](https://github.com/hjosugi/rpsh/blob/main/bench/baselines/2026-12-30-ryzen5-4650u-content.json)
uses `WriteAllLines` to generate 50,000 lines and checks both the line count
and the 515 matching lines. The median including setup was 89.0 ms for rpsh
and 1,251.5 ms for pwsh. The original stream-writer case remains in the suite.

The [indexed dictionary run](https://github.com/hjosugi/rpsh/blob/main/bench/baselines/2026-12-30-ryzen5-4650u-index.json)
verified the same 100,000-key script in 318.4 ms median, down from 55,477.6 ms
in the initial run. Peak RSS rose from 13.2 to 20.2 MiB. The runs used
different sample counts and background load. The index trades memory for
fewer full scans and keeps enumeration order in the original entry vector.
