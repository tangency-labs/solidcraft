# SolidScript source lab

This standalone Rust workspace parses SolidCraft designs written in the [draft language](../../docs/solidscript/language.md). The CLI can print an outline or preview a parameter edit. It has no third-party dependencies. Use the separate [native tool](../solidscript-native/README.md) to build a supported part, inspect its final shape or edit its history. SolidCraft's app and document readers are unchanged.

## Try it from the repository root

```sh
manifest=tools/solidscript/Cargo.toml
examples=docs/solidscript/examples
cargo test --locked --manifest-path "$manifest"
cargo run --quiet --locked --manifest-path "$manifest" -- parse "$examples/conveyor.solid"
cargo run --quiet --locked --manifest-path "$manifest" -- set "$examples/conveyor.solid" Conveyor.span 204
cargo run --quiet --locked --manifest-path "$manifest" -- set "$examples/rail.solid" bias 4
```

`parse` shows definitions, nested statements and byte ranges. Try [future.solid](../../docs/solidscript/examples/future.solid) to see the reserved study, feature and setup blocks. That example intentionally returns a nonzero exit status. The command reports all three and keeps the original text available.

`set` prints the proposed source to stdout. Supply a finite number in the existing unit. The conveyor example changes only `200` to `204`. The configuration override stays at `260mm`. A bare parameter name has to be unique across the entire file. When names collide, specify the definition and every nested block, as in `Frame.base.width` for the conveyor's frame sketch. Use declaration paths, never occurrence paths. Computed values, missing or ambiguous names and files containing unsupported blocks are refused.

The CLI opens no network connection, follows no links and writes no project files. Redirecting onto the input path would truncate it before the command starts. Use a separate output path.

## Reader API

- `parse_file(source)` returns ordered definitions and an expression arena. Keep the same immutable UTF-8 source snapshot alongside it. Byte ranges are zero-based and half-open. Each definition has a complete span, a body range excluding braces and an optional support or target expression.
- `Item.span` covers a statement, including any identity. `rhs` addresses its payload. `values` lists the statement's expression IDs in source order. `children` preserves nested ownership. The arena stores children before parents, so long operator chains can be traversed and dropped without recursive ownership.
- `SourceFile::has_stubs()` flags unsupported blocks. Inspect each `DefinitionKind::Stub` and its original range for details. A consumer that requires a fully understood design must stop here.
- `parse(source)` is the compatibility API for exactly one part.
- `edit::set_literal(base, current, name, value)` rejects stale snapshots and reparses the proposal. A caller writing back to a shared file must recheck the revision before committing it.
- `edit::set_argument(base, current, owner, feature, argument, value)` changes one literal by argument label or zero-based position.
- `edit::append_feature(base, current, owner, statement)` appends one named call to a part. Both helpers check the snapshot and parse the proposal before returning new text.

The reader limits source to 1 MiB and nesting to 64 levels for expressions, blocks and reserved bodies. It checks structure, argument order, duplicate labels, names and IDs. Operation names are syntactic paths. Resolving names and external links, validating native signatures, solving geometry and evaluating requirements are later stages. No scripts or commands run at parse time.
