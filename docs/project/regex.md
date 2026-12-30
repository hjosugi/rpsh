# Regular expression support

Keep the native backtracking engine for the supported subset of `-match`,
`-replace`, `-split`, regex switches and `Select-String`. Its explicit stack,
capture numbering and replacement syntax are used by all these callers.
A replacement engine would need to preserve backreferences, lookaround and
.NET replacement tokens and pass the existing operator cases.

The compiler refuses Unicode properties such as `\p{L}`, atomic groups
`(?>a)`, class subtraction `[a-z-[b]]`, free-spacing mode `(?x)a` and
expansions beyond its program limit. Invalid syntax can still produce the
generic unsupported error. Non-BMP matching and culture-specific case
folding need further comparison with .NET's UTF-16 behavior.

```sh
cargo test -p rpsh-runtime regex::tests
cargo harness conform check --filter regex-operators
cargo harness bench --filter text/regex
```
