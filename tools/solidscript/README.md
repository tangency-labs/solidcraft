# SolidScript source lab

This standalone Rust workspace parses SolidCraft designs written in the [draft language](../../docs/solidscript/language.md). The CLI can print an outline, preview point positions or propose a source edit. Its only runtime crate dependency is the portable Rust math library `libm`. Use the separate [native tool](../solidscript-native/README.md) to build a supported part, inspect its final shape or edit its history. The [SolidCraft I/O adapter](../../crates/io/src/design/part_source.rs) uses this library for [Partdown packages](../../docs/solidscript/SKILL.md#edit-partdown-inside-one-sc-file). The native tool above remains specific to earlier SolidScript experiments.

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

## Read Partdown and edit generated points

From the repository root, try these source previews. Every edit writes a complete proposal to stdout. Keep the input until you have checked the output.

```sh
cargo build --locked --manifest-path tools/solidscript/Cargo.toml
lab=tools/solidscript/target/debug/solidscript-lab
examples=docs/solidscript/examples
work=$(mktemp -d)
"$lab" parse "$examples/fixture.asm"
"$lab" points "$examples/strip.part" 'Index strip.holes'
"$lab" set "$examples/base.part" 'Base plate.span' 60 > "$work/base.part"
"$lab" points "$work/base.part" 'Base plate.bolts'
"$lab" set "$examples/stations.solid" Strip.pitch 20 > "$work/pitch.solid"
"$lab" offset "$work/pitch.solid" 'Strip.holes[3]' '[3mm,0mm]' > "$work/shifted.solid"
"$lab" points "$work/shifted.solid" Strip.holes
"$lab" reset "$work/shifted.solid" 'Strip.holes[3]' > "$work/reset.solid"
"$lab" points "$work/reset.solid" Strip.holes
```

The first plate edit leaves the four centers at X = ±30 mm, Y = ±10 mm. The fourth hole of the strip is at X = 23 mm after the offset and X = 20 mm after reset. A point preview works in the local coordinate system. It cannot verify a solid, assembly motion or a clearance. See the [supported expressions and limits](../../docs/solidscript/language.md#editable-point-patterns). Partdown 3 is an input dialect, selected by header. Per-member offsets require a SolidScript file. Neither the desktop application nor the native replay command runs these new generators.

## Migrate early drafts

Names identify declarations within their scope. A single block cannot declare two features named `stock`. Two parts can each define their own `stock`. The reader rejects the early `@id(10) stock = ...` syntax with a migration hint. To preview a copy with just the annotations removed, run the following from the repository root.

```sh
cargo run --quiet --locked --manifest-path tools/solidscript/Cargo.toml -- upgrade old.solid > migrated.solid
```

The upgrader checks the original structure, strips valid statement prefixes and reparses the result. It preserves strings, comments, opaque block bodies and line endings. A malformed annotation, duplicate legacy ID in one definition or conflicting name stops the migration. Running it on an unannotated file leaves the bytes unchanged. Older annotations had no native ID mapping. Review any references in other files before adopting the result.

## Reader API

- `generator::points(source, path)` returns each member's ordinal, generated point, optional delta and effective local position in millimetres.
- `edit::set_offset(base, current, target, value)` accepts a literal vector string or `None` to reset. The target includes the zero-based member index. A stale snapshot or invalid proposed override returns an error.
- `parse_file(source)` returns the dialect, ordered definitions and an expression arena. Keep the same immutable UTF-8 source snapshot alongside it. Byte ranges are zero-based and half-open. Each definition has a complete span, a body range excluding braces and an optional support or target expression.
- `Definition.name_span`, `Item.name_span` and `Argument.label_span` address only the identifier token. A Partdown title span excludes the surrounding quotes. Anonymous statements and positional arguments have no name or label span.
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

## Fuzz the reader and edits

The nested `fuzz` workspace keeps libFuzzer out of ordinary builds. Run from the repository root on a machine with Rust nightly, cargo-fuzz and a C++ compiler. Copy the examples into a disposable corpus because the fuzzer writes new inputs there.

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
cd tools/solidscript
mkdir -p fuzz/corpus/language
cp ../../docs/solidscript/examples/*.solid ../../docs/solidscript/examples/*.part ../../docs/solidscript/examples/*.asm fuzz/corpus/language/
cargo +nightly fuzz run language --sanitizer none -- -seed=31852 -runs=50000 -max_len=8192 -timeout=10
cargo +nightly fuzz run stations --sanitizer none -- -seed=94211 -runs=30000 -max_len=8
```

`language` mutates UTF-8 source. It checks deterministic parsing, valid spans, idempotent migration, reversible renames, stale edits and isolation of a moved member. `stations` turns up to eight bytes into two programs with the same parameters, formula and point pattern. It compares the preview of the edited Partdown file with the unshifted SolidScript points and checks each shifted coordinate independently with integer arithmetic. It also checks rollback, rejected range violations and removal of an overridden index.

Both commands check assertions and crashes without a memory sanitizer. The second target checks both dialects of this reader against independently calculated positions for plots and grids. It does not invoke a separate CAD compiler. Save any failure under `fuzz/artifacts` and rerun `cargo +nightly fuzz run TARGET --sanitizer none PATH_TO_INPUT` with the failing input before reducing it to a regression test.

## Optional comparison with PartUp

[compat/partup.rs](compat/partup.rs) reads the same edited Partdown text through the lab and an independent [PartUp checkout](https://github.com/pzfreo/partup/tree/eae07193d950b8868ce1119e7965829ed9295e7c). It compares local hole coordinates by index with the axes from PartUp and checks the solid count and analytic volume. The two tests cover 43 variants and 172 centers across `formula` with `plot`, `grid`, `row` and `ring`. The tests assume the top face is aligned with the world XY plane. The normal builds and fuzz targets have no dependency on PartUp.

Use the same Rust toolchain for both builds. Run from the SolidCraft repository root with a separate PartUp 0.2.8 checkout at the linked revision. Change the first path as needed. The commands assume Cargo's default target directories.

```sh
partup=../partup
cargo build --locked --manifest-path tools/solidscript/Cargo.toml
cargo build --locked --no-default-features --manifest-path "$partup/Cargo.toml"
lab=tools/solidscript/target/debug
other="$partup/target/debug"
rustc --edition 2024 --test tools/solidscript/compat/partup.rs \
    --extern solidscript_lab="$lab/libsolidscript_lab.rlib" --extern partup="$other/libpartup.rlib" \
    -L dependency="$lab/deps" -L dependency="$other/deps" -o "$lab/compare-partup"
"$lab/compare-partup"
"$other/partup" check docs/solidscript/examples/fixture.asm
```

The external check evaluates the assembly in PartUp. Its result does not establish support for these operations in SolidCraft's native replay.
