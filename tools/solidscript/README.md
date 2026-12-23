# SolidScript source lab

This dependency-free Rust experiment reads one part and previews a literal parameter change. It is separate from the app workspace and does not modify existing commands, formats or runtime behavior. See the [language draft](../../docs/solidscript/README.md).

## Run from the repository root

Use a Rust toolchain that supports edition 2024.

```sh
cargo test --locked --manifest-path tools/solidscript/Cargo.toml
cargo run --quiet --locked --manifest-path tools/solidscript/Cargo.toml -- parse docs/solidscript/examples/rail.solid
cargo run --quiet --locked --manifest-path tools/solidscript/Cargo.toml -- set docs/solidscript/examples/rail.solid bias 4
```

`parse` lists declarations with half-open byte ranges for their expressions. `set` prints a candidate file to stdout, preserving its original unit and all other text. It takes a replacement number in the parameter's current unit. Send the output to a new file if you need to keep it. Redirecting onto the input path truncates the input before the process starts. The tool opens no network connections, loads no plugins and writes no project files itself.

The library's `edit::set_literal(base, current, name, value)` compares two snapshots and rejects stale edits. The CLI operates on a single snapshot because it only previews the text. A future writer must validate the revision again at commit time.

## Limits

The scanner accepts ASCII names, UTF-8 line comments, optional semicolons, unit suffixes, signed decimal quantities and scientific notation. It caps input at 1 MiB and nesting at 64. The structural reader locates value spans, checks delimiters, expression shape, labels and IDs, and rejects duplicate bindings. It does not bind calls, check all semantic argument rules, compute expressions, evaluate requirements, produce geometry or implement the extension profiles. Do not use successful parsing as a release check.
