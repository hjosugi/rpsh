# Profiling a benchmark

First verify that `language/loop-sum` gives the same result under both engines.
The profiling profile keeps symbols for stack unwinding. On Linux with perf,
the FlameGraph scripts on PATH and permission to sample this process, run
these commands from the workspace root using Cargo's default target directory.

```sh
cargo harness bench --filter language/loop-sum --runs 3
cargo build --profile profiling -p rpsh-cli
mkdir -p bench/results
perf record -F 99 --call-graph dwarf -o bench/results/loop.data -- \
  target/profiling/rpsh -NoProfile -NonInteractive -File bench/cases/language/loop-sum.ps1
perf script -i bench/results/loop.data | stackcollapse-perf.pl > bench/results/loop.folded
flamegraph.pl bench/results/loop.folded > bench/results/loop.svg
test -s bench/results/loop.folded
```

A wide stack accounts for many CPU samples. Compare the same script and build
profile on both revisions. For initialization order alone, use
`RPSH_TRACE_INIT=1 target/profiling/rpsh -NoProfile -Command exit`.
