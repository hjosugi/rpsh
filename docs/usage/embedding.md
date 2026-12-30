# Embedding the engine in Rust

The [example program](https://github.com/hjosugi/rpsh/blob/main/crates/rpsh-engine/examples/embed.rs)
captures the output of a trusted script in memory.

```sh
cargo run -p rpsh-engine --example embed
cargo test -p rpsh-engine --example embed
```

Use a path dependency on `crates/rpsh-engine` from the same revision as the CLI.
The crate is unpublished and its API may change between alpha releases.

```rust
let mut engine = rpsh_engine::Engine::new();
let mut output = Vec::new();
let status = engine.run_script("$x = 6; $x * 7", &mut output)?;
assert_eq!(status, 0);
assert_eq!(output, b"42\n");
```

Reuse the engine to keep session state. Create a fresh engine to isolate PowerShell
variables. Scripts still have the process's file and command access.
The writer receives formatted output. Diagnostics and native processes may also
use the host's standard streams. Handle both `EngineError` and the integer exit
status. Use `run_command_text` for the CLI's final-pipeline status convention.
Use `run_script_with` to supply script arguments and a file path.
