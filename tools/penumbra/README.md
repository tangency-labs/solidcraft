# Penumbra engineering lab

See [development overview and actual captured images](../../docs/penumbra/README.md), [roadmap](../../docs/penumbra/ROADMAP.md), and [validation](../../docs/penumbra/VALIDATION.md).

## Code and evidence

- `crates/gpu/src/wavefront` is the opt-in renderer. The native examples in `crates/gpu/examples` cover CAD capture, optics, texture atlas work, motion, and guarded export.
- `reference/` contains standalone analytic Rust prototypes. They are references, not wired to the shipping application unless explicitly stated.
- `patches/` preserves historical and alternative arms. These target different checkpoint baselines; do not apply them all or presume a particular proposal was promoted. Local machine paths have been replaced with explicit fixture path options where relevant.
- `materials.py` validates physical contrast, width, scale and orientation. `fdm.py` exports a normal-map relief and an exact-body CAD import payload. `penumbra_fdm_coupons` is the native validation entry point for the three saved coupons. Both Radeon and software Vulkan passed the 0.20/0.40 mm and orientation controls; this does not qualify every FDM material.
- The Opus resumable producer and `accept.py` / `publish.py` form an offline test/export path, not an installer or a publishing destination on the network. The publisher expects Linux's no-replace rename support.
- `evidence/` contains small numerical receipts for representative verified runs. The gallery documents authentic renders; source project files, original Opus designs, external materials and raw EXR planes are not distributed.

## Run self-contained tests and examples

```sh
cargo build -p solidcraft-gpu --example penumbra_machined_normal_map
cargo run -p solidcraft-gpu --example penumbra_machined_normal_map -- ./local-run all
python3 tools/penumbra/materials.py selftest
python3 tools/penumbra/fdm.py ./fdm-demo --body-name "PLA coupon" --body-index 0 \
  --anchor 0 0 2 --build-axis 1 0 0 --side-normal 0 0 1
```

The Python probes require NumPy, Pillow and (for EXR verification) the OpenEXR Python bindings. The first example writes only to a new output directory. Set `SOLIDCRAFT_GPU=hardware` or `SOLIDCRAFT_GPU=software` to run a backend separately. Additional fixture examples report required parameters when called without arguments.

For a qualified native Opus fixture, `penumbra_opus_resumable DESIGN.sc FLUX_ROOT CAPTURE_DIR all` expects separately sourced inputs. It commits matching EXR/PNG pairs. Only a complete capture produces `delivery-plan.json` and its seal. Use a digest recorded at the trusted capture boundary:

```sh
python3 tools/penumbra/publish.py CAPTURE_DIR/delivery-plan.json PLAN_DIGEST CAPTURE_DIR NEW_DELIVERY_DIR
python3 tools/penumbra/accept.py NEW_DELIVERY_DIR/plan.json NEW_DELIVERY_DIR
```

The final video and production migration are separate acceptance milestones.


## Reproduce the native FDM coupon check

```sh
python3 tools/penumbra/prepare_fdm_coupons.py ./fdm-cad
SOLIDCRAFT_GPU=hardware cargo run -p solidcraft-gpu --example penumbra_fdm_coupons -- ./fdm-cad ./fdm-radeon all
SOLIDCRAFT_GPU=software cargo run -p solidcraft-gpu --example penumbra_fdm_coupons -- ./fdm-cad ./fdm-software quick
python3 tools/penumbra/checks/check_fdm_native.py ./fdm-radeon ./fdm-software --reject-controls
```

The CAD preparation command uses an existing `solidcraft-cli` that supports embedded surfaces; use `--solidcraft-cli PATH` to choose it. The renderer command invokes the experimental native example, not the installed app’s default render engine. Output directories must be new.


## Reproduce the polymer finish calibration

```sh
SOLIDCRAFT_GPU=hardware cargo run -p solidcraft-gpu --example penumbra_polymer_finishes -- ./polymer-radeon
SOLIDCRAFT_GPU=software cargo run -p solidcraft-gpu --example penumbra_polymer_finishes -- ./polymer-software
python3 tools/penumbra/checks/check_polymer_native.py ./polymer-radeon ./polymer-software
```

The example authors and reopens its own editable coupons and executes 129 angle captures and two colored studio passes per backend. The test compares linear images to a scalar oracle and runs negative controls. The generated calibration and studio scene require new output paths.
