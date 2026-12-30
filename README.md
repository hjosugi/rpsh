# rpsh

rpsh is an implementation of PowerShell in Rust, measured against the latest stable upstream
[PowerShell](https://github.com/PowerShell/PowerShell) release. The command is
`rpsh`.

The aim is to run `.ps1` scripts exactly as `pwsh` does, cover what `pwsh`
ships, run Linux commands the way a shell should, and find out by measurement
how much faster that is without a .NET runtime to start. The user documentation is at
<https://hjosugi.github.io/rpsh/>. The design is
[DESIGN.md](DESIGN.md); the work is tracked in the
[issues](https://github.com/hjosugi/rpsh/issues), starting from the
[roadmap](https://github.com/hjosugi/rpsh/issues/182).

## Status

An alpha. Scripts that stay within variables, control flow, functions, classes,
pipelines, the common file, object and data cmdlets, modules and native
commands run; everything else is refused by name with exit code 99 rather than
approximated:

```console
$ rpsh -Command '1..3 | ForEach-Object { $_ * 2 }'
2
4
6
$ rpsh -Command 'Compress-Archive a b'
rpsh: not implemented: a PowerShell command rpsh does not have yet
$ echo $?
99
```

Interactive sessions, remoting, the debugger and most of the .NET type surface
are not there yet. `cargo harness inventory` reports how much of upstream's
surface is covered, and [`passing.txt`](tests/conformance/passing.txt) lists the
cases that must match `pwsh`.

See the [compatibility scorecard](docs/reference/scorecard.md), [performance report](docs/reference/performance.md) and [migration guide](docs/guide/migration.md).

## Install

Releases carry binaries for Linux x86-64 and arm64 and for macOS arm64, each
with a SHA-256 checksum. The script below downloads the newest one, verifies it
and puts `rpsh` in `~/.local/bin` (set `PREFIX` to change that):

```console
$ curl -fsSLO https://raw.githubusercontent.com/hjosugi/rpsh/main/scripts/install.sh
$ sh install.sh                     # or: sh install.sh v0.0.395-alpha.14
```

Or take the archive from the
[releases page](https://github.com/hjosugi/rpsh/releases), or build it with the
toolchain in `rust-toolchain.toml`:

```console
$ git clone https://github.com/hjosugi/rpsh.git
$ cargo install --path rpsh/crates/rpsh-cli --locked
```

## Quick start

```bash
cargo build --release               # target/release/rpsh
scripts/fetch-pwsh.sh               # the latest stable pwsh, into .cache/
cargo harness bench                 # rpsh vs pwsh, per script
cargo harness bench --compare bench/baselines/2026-11-20-ryzen5-4650u-scaffold.json
cargo harness bench --filter native/ --bash
cargo harness bench --suite shells # bash/zsh/fish/nu/pwsh/rpsh startup
cargo harness bench --suite profiles # pwsh profile cost by fixture
cargo harness bench --export-hyperfine hyperfine.json
cargo bench -p rpsh-research --bench engine_micro
cargo harness conform check         # differential tests; needs no pwsh
cargo harness inventory             # inventory status and verified parameter counts
cargo harness inventory --parameters --command Sort-Object
cargo harness inventory --check-parameters --registered-only
scripts/check.sh                    # fmt, clippy, tests, conformance
```

The parameter audit compares the declarations used for binding and `Get-Command -Syntax`
with the pinned PowerShell inventory. It reports missing and unexpected names, types,
parameter sets and aliases per cmdlet. Use `--platform linux-x64` to select an inventory.
CI publishes the full report and checks registered signatures. The manual CI workflow's
`strict_parameter_inventory` option runs `cargo harness inventory --check-parameters`
over every upstream cmdlet, including those that declare zero parameters. Parameter
metadata coverage is tracked separately from cmdlet behavior.

## Measurements

`cargo harness bench` prints a table and writes `bench/results/latest.json`
(schema `rpsh-bench-v2`). Results worth citing are kept in
[bench/baselines](bench/baselines).

Each run goes through `scripts/spawn-measure.c`, compiled into `.cache/tools/`
on first use, so the result file has more than wall time: `wait4` reports user
and system CPU time and peak RSS, and the table shows a 95% bootstrap
confidence interval for rpsh's median. Samples outside Tukey's fences are
listed as outliers and the file records the CPU governor, load average and any
warning about them. The `rpsh` block also records the binary size.

`--compare BASELINE.json` prints a before/after table; both the current schema
and the `rpsh-bench-v1` baselines already in `bench/baselines/` are readable.
`--export-hyperfine FILE` writes hyperfine-compatible JSON.

`cargo harness bench --filter native/ --bash` times each native workload under
all three shells. The matching Bash scripts launch external `true` processes,
count the same lines and lengths, and pass the same byte streams between
processes. Every timed sample must reproduce pwsh's stdout and exit code.
The JSON includes the Bash executable, version and per-case samples.

On Unix, rpsh caches the ordered directories in the shell's `PATH` and checks
the filesystem on each invocation. A new executable in an earlier directory
therefore takes precedence immediately. Passing the resolved path to Rust's
process API allows its Linux `posix_spawn` implementation to handle a
shell-local `PATH`. Adjacent native commands exchange bytes through OS pipes.
The engine splits output into lines when it enters a PowerShell object pipeline.

`cargo harness bench --suite shells` compares the installed shells (bash,
dash, zsh, fish, nu, pwsh and rpsh): a one-line run through `wait4`, and the
time to the first output on a pseudo-terminal, which is the prompt. A shell
that is not installed is recorded as skipped. The result is
`bench/results/shells-latest.json`; a baseline is in `bench/baselines/`.

`cargo harness bench --suite profiles` loads the fixtures under
`bench/profiles` as pwsh's profile: an empty profile, 100 functions, a module
import, `tool init | Invoke-Expression`, alias/completer registration and all
of them together. The deltas against the empty profile are the per-shape
cost. rpsh does not read profiles yet, so its row is recorded as not
implemented.

`cargo bench -p rpsh-research --bench engine_micro` measures parse throughput
and invoke cost in process, next to stopwatch loops inside the reference pwsh.
It is the in-process counterpart to `cargo harness bench`; the upstream
numbers are estimates, not BenchmarkDotNet results.

The suite has 52 cases across language, pipeline, text/data, filesystem,
native and startup, with at least two sizes in every workload category.
The first baseline was taken on the scaffold. Read it for what it is: `pwsh`'s
times are real and are the numbers to beat; `rpsh` is verified on the two
startup cases only, and there it measures a process that initializes nothing.
That is a floor, not a result (DESIGN.md §7).

## Layout

| Path | What |
|---|---|
| `crates/rpsh-syntax` | tokenizer, parser, AST |
| `crates/rpsh-runtime` | values, conversions, operators |
| `crates/rpsh-engine` | execution, session state, binding, pipeline |
| `crates/rpsh-dotnet` | the .NET surface: native shim and lazy CLR bridge |
| `crates/rpsh-providers` | FileSystem, Environment, Variable, Function, Alias |
| `crates/rpsh-native` | native commands: processes, pipes, terminal |
| `crates/rpsh-format` | `Format-*`, `Out-*`, default views |
| `crates/rpsh-commands` | the cmdlets |
| `crates/rpsh-host` | command line, script and interactive sessions |
| `crates/rpsh-cli` | the `rpsh` executable |
| `crates/rpsh-bench` | `cargo harness`: benchmarks, conformance, inventory |
| `bench/cases` | benchmark scripts |
| `tests/conformance` | differential cases and their recorded `pwsh` output |
| `inventory` | upstream's surface, with status |

## The name

The project and the command are both `rpsh`.

## License

MIT, the license of upstream PowerShell. See [LICENSE](LICENSE) and
[NOTICE](NOTICE).
