# SolidCraft document icons

The icons a file manager shows for the linked design files: SolidCraft Part (`.scprt`), Assembly
(`.scasm`), Drawing (`.scdwg`) and Drawing Template (`.scdwgt`). `.sc` designs keep the app icon.

A Part, Assembly or Drawing file shows the icon on its start page card ("New part", "New assembly",
"New drawing"), so a file looks the same in the file manager as where it is created. These icons have
no master here: they are drawn from the card's UI icon master in
`crates/look/icons/design/svg/model`, and at 24 px and below from its `svg/small` variant where one
exists, as in the app. They use the UI icon's light theme colours, its accent included. The "+" badge
is the card's own (`Icon::New` in `crates/ui-kit`), so it is on the card and not on the file. The "New
design" cards show the app icon with the same badge, because a `.sc` design has the app icon.

| File type | Card | UI icon |
|---|---|---|
| Part | `home:new_part` | `box` |
| Assembly | `home:new_assembly` | `component` |
| Drawing | `home:new_drawing_file` | `drawing_file` |

No card creates a Drawing Template, so it has its own master: a page with an empty purple sheet border
and its title block. The masters' colours are fixed here, not theme roles: the system draws these
icons, not SolidCraft.

- `source/drawing-template.svg`: the Drawing Template's master (64 unit grid, the UI icons' outline
  weight).
- `linux/exports/hicolor/<size>/mimetypes/io.tangencylabs.solidcraft.<kind>.png`: Linux, FreeBSD,
  Nix, the Flatpak and the Snap, named in `assets/platforms/linux/io.tangencylabs.solidcraft.mime.xml`.
- `windows/exports/<kind>.ico`: the MSI installs them in `icons\` and the file types' ProgIds show them.
- `macos/exports/<kind>.icns`: the app bundle's `Resources`, named in `Info.plist`.

After editing one of these masters or giving a card another icon (then also change `KINDS` in
`xtask/src/document_icons.rs`), regenerate every export together and commit them with it:

```sh
cargo xtask document-icons
```

`cargo xtask icons` fails when an export or a card does not match.

## Licence

Part of SolidCraft's branding, under the SolidCraft Brand Licence
([LICENSE-BRAND](../../../LICENSE-BRAND)), as the app icon. ATTRIBUTION.md lists every file.
