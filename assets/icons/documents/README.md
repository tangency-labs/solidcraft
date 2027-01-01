# SolidCraft document icons

The icons a file manager shows for the linked design files: SolidCraft Part (`.scprt`), Assembly
(`.scasm`), Drawing (`.scdwg`) and Drawing Template (`.scdwgt`). `.sc` designs keep the app icon.

All four share one document shape, a page with its corner folded, and differ in colour and in what
the page shows, so they stay apart at 16 px: a blue cube (Part), a grey and an orange cube
(Assembly), green views with a title block (Drawing), and an empty purple sheet border with its
title block (Drawing Template). The colours are the light values of the icon palette's accent
ramps (`crates/color/inputs/palette.toml`): base blue, surface orange, sketch green, form purple.
They are fixed colours, not theme roles: the system draws these icons, not SolidCraft.

- `source/*.svg`: the masters (64 unit grid, the UI icons' outline weight).
- `linux/exports/hicolor/<size>/mimetypes/io.tangencylabs.solidcraft.<kind>.png`: Linux, FreeBSD,
  Nix, the Flatpak and the Snap, named in `assets/platforms/linux/io.tangencylabs.solidcraft.mime.xml`.
- `windows/exports/<kind>.ico`: the MSI installs them in `icons\` and the file types' ProgIds show them.
- `macos/exports/<kind>.icns`: the app bundle's `Resources`, named in `Info.plist`.

After editing a master, regenerate every export together and commit them with it:

```sh
cargo xtask document-icons
```

## Licence

Part of SolidCraft's branding, under the SolidCraft Brand Licence
([LICENSE-BRAND](../../../LICENSE-BRAND)), as the app icon. ATTRIBUTION.md lists every file.
