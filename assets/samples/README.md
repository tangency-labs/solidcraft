# Sample previews

The editable authority is the built-in command scripts in
`crates/engine/src/sample.rs`. The six 512 × 384 PNGs in `exports/` are generated
by SolidCraft's thumbnail renderer from those original designs: the same cut-out,
isometric picture and footprint chunk that a save keeps
(`crates/engine/src/thumbnail.rs`). They are embedded by `home.rs`, so displaying Home
does not evaluate sample geometry or read pixels back from the GPU. Selecting a
sample builds its editable design through the normal commands.

Regenerate after changing a sample script:

```sh
cargo test --profile ci -p solidcraft-ui-egui --lib home::tests::regenerate_sample_thumbnails -- --ignored --exact --nocapture
```

`exports/scripts.json` records SHA-256 hashes of the scripts. The regular tests
check the hashes and decode all six pictures with the same bounds as Recent; a
picture that fails names its sample and why (for example its size). At run time the
card shows a placeholder and the log says why.
The generated PNGs and hash file are necessary shipped exports; benchmark
screenshots and other review output stay outside the asset tree.
