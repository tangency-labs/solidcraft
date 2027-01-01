# `solidcraft_feature_mesh_fit::untessellator`

Convert Mesh's **Reconstruct** fitting. A closed triangle mesh goes in. It is painted into face
groups, and each group is fitted a plane, cylinder, cone, sphere or torus. What comes out is the
part described as faces on those surfaces, with the edges and vertices where they meet
(`reconstruct`, `reconstruct_watched`, `brep::build`).

The module is math only: no kernel, no files, and nothing from the rest of the crate. Building the
solid from those faces is the kernel's job (`solidcraft_kernel::solid_from_faces`, which takes the
kernel layer's `faces::Solid`). Convert Mesh's evaluation (`crates/doc/src/mesh_reconstruct.rs`)
calls both, and hands the fitter the kernel's watch, so OK computing beside the window shows its
progress as one bar through the fitter's stages and Cancel stops it. Freeform forms are not fitted: a face no primitive holds
stays the mesh's planar facets.

The work is spread over rayon (the crate's default `parallel` feature), on the pool of the thread
that calls it. On WebAssembly it runs on the calling thread.

## Where it comes from

This module is a mirror of `untessellator-core` from
[untessellator-rs](https://github.com/romanjumper/untessellator-rs), tag
[`v0.4.0`](https://github.com/romanjumper/untessellator-rs/tree/v0.4.0) (commit
`5934bc113e3aa29a8eee5e523dbc34c1843d6c3d`). untessellator-rs is in turn a Rust port of the
[Untessellator](https://github.com/h0witzer/Untessellator) studio's geometry. Both are MIT
(untessellator-rs is also Apache-2.0). `LICENSE-MIT` and `LICENSE-UNTESSELLATOR` keep their
notices. untessellator-rs has its own CI, which scores every part of the Untessellator Gallery
face by face against its original STEP: changes to the fitting are proven there and copied here.

Every `.rs` file here is byte-identical to upstream's `crates/untessellator-core/src`, the tests
included; upstream's `lib.rs` is `mod.rs` here. Upstream's modules reach each other with `super::`,
never `crate::`, so they work one level down unchanged, and its lint block stays at the top of
`mod.rs`, covering this module only. The rest of the crate (`Cargo.toml`, `lib.rs`) is SolidCraft's.

To sync from a new upstream tag:

1. Copy its `crates/untessellator-core/src/*` here, then rename `lib.rs` to `mod.rs`.
2. Name the tag and its commit here and in `attribution/pending/mesh-convert-reconstruct.md`.
3. If upstream's dependencies changed, mirror them in `crates/feature-mesh-fit/Cargo.toml`.
4. Run `cargo test -p solidcraft-feature-mesh-fit`.

A fix made here goes back the same way, as a pull request on untessellator-rs.
