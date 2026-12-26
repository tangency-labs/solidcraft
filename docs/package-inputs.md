# Packaging compile-time inputs

Shared inputs owned by a crate live in their lowest reader crate and are exposed
by a public constant. Files in folders used as a whole stay in those folders;
their reader crates stage them at publish time. File-based readers use the accompanying `_PATH` constant. Rust tables
used only by doc live inside doc.

Root-owned authoring resources, MCP skill sources, policies, documentation, complete plugin examples, STEP test corpora and
generated legal notices remain with their repository tools. A crate build copies
its `package-inputs.txt` inputs into OUT_DIR. An unpacked published crate reads
those inputs from its own `embedded/` directory instead.

Engine's build script also packs the licences and the render library's JSON beside their
copies (`<input>.z`), and the engine embeds only the packed files: they are unpacked when first
read (`crates/engine/src/packed_text.rs`). The packed bytes depend only on the text, so builds stay
reproducible. `package-inputs.txt` and `embedded/` hold the plain files.

Before packaging or publishing, stage these inputs with the wrapper:

```sh
python3 -B scripts/package-inputs.py -- cargo package -p solidcraft-engine
python3 -B scripts/package-inputs.py -- cargo publish -p solidcraft-engine
```

The wrapper removes staged files when the command finishes, including failures.
For inspecting package lists, stage once, inspect all packages, then clean:

```sh
python3 -B scripts/package-inputs.py
# cargo package --list -p <crate>
python3 -B scripts/package-inputs.py --clean
```

Stage before inspecting develop, doc, engine, io, kernel, mcp and ui-egui. Also inspect
render, look and craft-plugin-wasm, which own shared inputs or new accessors.
The package-includes gate continues to check static include boundaries; publication
verification must also build the packaged crates to exercise the fallback inputs.

The toolkit-free `color` crate owns `inputs/palette.toml` (`ICON_PALETTE` and
`ICON_PALETTE_PATH`); look builds and engine plugin validation read it. The
`feature-sheet-metal` crate stages `skills/solidcraft-sheetmetal/reference.md` and owns its accessors (`SHEETMETAL_REFERENCE` and
`SHEETMETAL_REFERENCE_PATH`); MCP and UI tests read it through engine/doc.
Both owners already lie on every reader's allowed dependency path.

Engine stages the manifests in `docs/plugin-examples/dusk/` and
`docs/plugin-examples/panorama/` so each example remains a complete plugin.
Kernel stages its shared STEP fixtures from `tests/step-conformance/` and
`tests/step-regressions/`; tests and benchmarks enumerate the original corpus
directories. Their `_PATH` constants point to those repository locations.
