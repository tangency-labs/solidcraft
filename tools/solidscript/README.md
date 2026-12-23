# SolidScript source lab

This standalone Rust workspace parses SolidCraft designs written in the [draft language](../../docs/solidscript/language.md). The CLI can print an outline or preview a parameter edit, rename or migration. It has no third-party dependencies. Use the separate [native tool](../solidscript-native/README.md) to build a supported part, inspect its final shape or edit its history. SolidCraft's app and document readers are unchanged.

## Try it from the repository root

```sh
manifest=tools/solidscript/Cargo.toml
examples=docs/solidscript/examples
cargo test --locked --manifest-path "$manifest"
cargo run --quiet --locked --manifest-path "$manifest" -- parse "$examples/conveyor.solid"
cargo run --quiet --locked --manifest-path "$manifest" -- set "$examples/conveyor.solid" Conveyor.span 204
cargo run --quiet --locked --manifest-path "$manifest" -- set "$examples/rail.solid" bias 4
cargo run --quiet --locked --manifest-path "$manifest" -- rename "$examples/rail.solid" GuideRail.stock blank
```

`parse` shows definitions, nested statements and byte ranges. Try [future.solid](../../docs/solidscript/examples/future.solid) to see the reserved study, feature and setup blocks. That example intentionally returns a nonzero exit status. The command reports all three and keeps the original text available.

`set` prints the proposed source to stdout. Supply a finite number in the existing unit. The conveyor example changes only `200` to `204`. The configuration override stays at `260mm`. A bare parameter name has to be unique across the entire file. When names collide, specify the definition and every nested block, as in `Frame.base.width` for the conveyor's frame sketch. Use declaration paths, never occurrence paths. Computed values, missing or ambiguous names and files containing unsupported blocks are refused.

`rename` takes a declaration path and one new identifier. The command above changes the declaration of `stock` and its uses to `blank`. The comment containing “stock edge” stays unchanged. For a nested declaration, include its owners as in `Frame.base.width`. Check links in other files separately. This command sees one source snapshot.

The CLI opens no network connection, loads no linked definitions and writes no project files. Redirecting onto the input path would truncate it before the command starts. Use a separate output path.

## Migrate early drafts

Names identify declarations within their scope. A single block cannot declare two features named `stock`. Two parts can each define their own `stock`. The reader rejects the early `@id(10) stock = ...` syntax with a migration hint. To preview a copy with just the annotations removed, run the following from the repository root.

```sh
cargo run --quiet --locked --manifest-path tools/solidscript/Cargo.toml -- upgrade old.solid > migrated.solid
```

The upgrader checks the original structure, strips valid statement prefixes and reparses the result. It preserves strings, comments, opaque block bodies and line endings. A malformed annotation, duplicate legacy ID in one definition or conflicting name stops the migration. Running it on an unannotated file leaves the bytes unchanged. Older annotations had no native ID mapping. Review any references in other files before adopting the result.

## Reader API

- `parse_file(source)` returns ordered definitions and an expression arena. Keep the same immutable UTF-8 source snapshot alongside it. Byte ranges are zero-based and half-open. Each definition has a complete span, a body range excluding braces and an optional support or target expression.
- `Definition.name_span`, `Item.name_span` and `Argument.label_span` address only the identifier token. Anonymous statements and positional arguments have no name or label span.
- `Item.span` covers a statement. `rhs` addresses its payload. `values` lists the statement's expression IDs in source order. `children` preserves nested ownership. The arena stores children before parents, so long operator chains can be traversed and dropped without recursive ownership.
- `SourceFile::has_stubs()` flags unsupported blocks. Inspect each `DefinitionKind::Stub` and its original range for details. A consumer that requires a fully understood design must stop here.
- `parse(source)` is the compatibility API for exactly one part.
- `upgrade_legacy_ids(source)` returns a migrated source string after validating both forms.
- `rename::rename(base, current, path, new_name)` previews a rename against an unchanged snapshot.
- `rename::project(files, file, path, new_name)` patches the complete set of named snapshots in input order. A supplied link must resolve within that set. No implicit file loading occurs.
- `links::analyze(files)` resolves imported definitions and parameter overrides, validates paths and rejects cycles. `Graph::affected` returns incoming links, including indirect ones. `Graph::check_bindings` detects removed or redirected imports during unattended reloads.
- `edit::set_literal(base, current, name, value)` rejects stale snapshots and reparses the proposal. A caller writing back to a shared file must recheck the revision before committing it.
- `edit::set_argument(base, current, owner, feature, argument, value)` changes one literal by argument label or zero-based position.
- `edit::append_feature(base, current, owner, statement)` appends one named call to a part. Both helpers check the snapshot and parse the proposal before returning new text.

The reader limits source to 1 MiB and nesting to 64 levels for expressions, blocks and reserved bodies. It checks structure, argument order, duplicate argument labels, scoped names and definition names. Operation names are syntactic paths. Reference resolution is a separate pass for edits and explicit project links. The native tool handles supported signatures, geometry and requirements. No scripts or commands run at parse time.
