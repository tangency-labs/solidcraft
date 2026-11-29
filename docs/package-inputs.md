# Packaging compile-time inputs

Each shared input lives in its lowest reader crate and is exposed by a public
constant. File-based readers use the accompanying `_PATH` constant. Rust tables
used only by doc live inside doc.

Root-owned authoring resources, MCP skill sources, policies, documentation and
generated legal notices remain with their repository tools. A crate build copies
its `package-inputs.txt` inputs into OUT_DIR. An unpacked published crate reads
those inputs from its own `embedded/` directory instead.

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

Stage before inspecting develop, doc, engine, io, mcp and ui-egui. Also inspect kernel,
render, look and craft-plugin-wasm, which own shared inputs or new accessors.
The package-includes gate continues to check static include boundaries; publication
verification must also build the packaged crates to exercise the fallback inputs.

The toolkit-free `color` crate owns `inputs/palette.toml` (`ICON_PALETTE` and
`ICON_PALETTE_PATH`); look builds and engine plugin validation read it. The
`develop` crate stages `skills/solidcraft-sheetmetal/reference.md` and owns its accessors (`SHEETMETAL_REFERENCE` and
`SHEETMETAL_REFERENCE_PATH`); MCP and UI tests read it through engine/doc.
Both owners already lie on every reader's allowed dependency path.
