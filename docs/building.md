# Building and running

Use Rust and Cargo 1.100 or newer, as declared in the workspace manifest. Check
which tools your shell will run with `rustc --version` and `cargo --version`.
If Cargo reports that resolver `3` is invalid, it is too old to read the
workspace manifest. When using rustup on Linux or macOS, check that
`$HOME/.cargo/bin` comes before the system Cargo directory in `PATH`.

For a headless build, run `cargo build --locked --release -p solidcraft-cli`
from the repository root.

```sh
cargo run --release -p solidcraft -- --sample          # desktop app with a sample part
cargo run --release -p solidcraft-cli -- commands      # the command registry
cargo run --release -p solidcraft-cli -- run examples/bracket.json --out bracket.step
cargo run --release -p solidcraft-cli -- snapshot examples/bracket.json --out bracket.png
cargo run --release -p solidcraft-cli -- snapshot part.sc --out preview.png --tool Pin --section z=12
cargo run --release -p solidcraft-cli -- render examples/render-studio.json --out product.png
cargo run --release -p solidcraft -- part.step          # open a STEP file as a new design
cargo run --release -p solidcraft-cli -- eval part.step # measure an imported STEP file
cargo xtask ci                                          # before pushing: runs what your change needs
cargo xtask ci --affected                               # or this: only the tests your change is likely to break
```

## Faster builds while developing

- To find compile errors, run `cargo check -p solidcraft`: it makes no machine code for our crates.
- For work on the UI kit's components and themes, run `cargo run -p ui-kit-gallery`, a small app
  without `ui-egui` or the engine.
- To run the app, build our own crates without optimisation. Dependencies and solidcore stay
  optimised:

  ```sh
  cargo run -p solidcraft --config profile.dev.opt-level=0 -- --sample
  ```

Most of the time in a dev build of our large crates goes into generating optimised machine code, not
into linking. Without optimisation, a full build takes about 30% less time, and our own crates about
a third of the compile time. Rebuilding after a small edit in `ui-egui` took about a quarter of the
time with that crate alone unoptimised. In exchange, our code runs slower: a headless example took
about 1.4 times as long. Use the normal dev profile when speed matters.

The first build after changing the setting compiles our crates again; later ones are incremental.

UI artwork changes follow the [icon specification](../crates/look/icons/STYLE_GUIDE.md).
The [included review tool](../crates/look/icons/README.md) discovers new icons and keeps
unaccepted artwork Open; run `cargo xtask icons` to check the collection.

Windows builds: `cargo xwin build --release --target x86_64-pc-windows-msvc -p solidcraft`.


In the browser: `cd apps/solidcraft-web && trunk build --release --public-url ./` (WebGPU, or
WebGL2 with `?webgl`; `?sample` opens the sample part).

On a Mac, the web build and `cargo xtask ci` need LLVM's `clang` too (`brew install llvm`). They
compile the script engine's C code for WebAssembly, which Apple's `clang` cannot do. `cargo xtask`
finds Homebrew's LLVM by itself. For `trunk`, name it first:

```sh
export CC_wasm32_unknown_unknown="$(brew --prefix llvm)/bin/clang"
```

The release web build uses Cargo's `web-release` profile (root `Cargo.toml`), which builds
third-party dependencies and cold workspace crates (command dispatch, schemas, IO, formatting,
control, themes, UI chrome) for smallest size (`"z"`) with `codegen-units = 2` so that the
WebAssembly file is smaller to download. The geometry, kernel, sketch solver, rendering and UI
drawing crates stay built for speed (`opt-level = 3`), and core maths/view helpers stay at `"s"`.

To build the documentation, put `mdbook` on `PATH` and run `cargo xtask book`
from the repository root. This command generates the command reference and
screenshots before building the book into `target/book`. A fresh checkout needs
this generation step before `mdbook build docs/book` can read every chapter.

Agents can control the document open in a browser tab through `window.solidcraft.execute(...)`
and `window.solidcraft.request(...)`; see the [browser command API](browser-api.md).

See [CONTRIBUTING](../CONTRIBUTING.md) for the test and review workflow.
