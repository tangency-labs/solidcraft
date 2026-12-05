# solidcraft-ui-kit

The UI kit: the tokenised egui controls every dialog, panel and menu is built from, and the
components built from them. A component takes plain data (labels, icons, entries, values and the
host's prefix for its names), draws with `solidcraft_theme::Tokens`, reads its text through
`solidcraft_ui_text`, publishes its handles into `solidcraft_ui_registry` and returns what the user
chose for the host to run. Nothing here reads an app's state.

What a host draws with is host data, installed once per process before the first frame or passed
in: its icon set (`icons::install`; `icons::IconSet::extended` draws another host's set with a few masters of its own), its glyphs, its tab table (`solidcraft_theme::install_tabs`),
its navigation catalogue (`navigation_bar::install_catalogue`), its message catalogs
(`solidcraft_ui_text::install`), its built-in themes (`theme_files::install_builtin`) and its
fonts. With none installed the kit still draws: icons draw nothing, text shows its message ids and
there are no built-in themes.

## API

| Item | What it is |
|---|---|
| Rows and fields: `row`, `expr_row`, `text_row`, `choice_row`, `count_row`, `slider`, `checkbox`, `dropdown`, ... | The form controls, with aligned label columns |
| `Container`, `Window`, `Panel`, `Menu`, `Confirm` | Every outer window, popup, panel and menu |
| `icons` | The icon renderer over the host's installed icon set |
| `type_face` | The kit's font weights over the host's fonts |
| `ribbon`, `app_bar`, `history_bar`, `nav_bar`, `navigation_bar`, `view_compass`, `prefs_window`, `start_page`, `window_chrome` | Components: plain data in, the action chosen out |
| `prefs_appearance`, `prefs_appearance_page` | The Appearance page of Preferences: `AppearanceSettings` (theme, day and night themes, accent, colour vision, interface scale and font) with its defaults and the helpers that apply the scale; `appearance_page` draws it for a host that implements `AppearanceHost`, whose hooks draw the rows only the host has (fonts, view rows, theme options) and give the browser what only the host has (imported themes, option values, a followed theme file, file dialogs) |
| `prefs_appearance_themes`, `prefs_appearance_figures` | The Appearance page's defaults: the theme browser (Light, Dark, the built-in, imported and plugin theme files; one theme, or Day and Night following the system), the rules for the theme in use and its accent, `apply_appearance` (theme, accent, colour vision, the native window's appearance through `sync_window_theme`, and scale into effect for a host without palettes of its own), and the scale preview and colour vision figures |
| `browser` | The Browser panel: the host emits its rows each frame, the panel returns events (select, fold, eye, rename, move, menu, reveal) and never changes host state |
| `frame` | Dock dragging and bounded anchors |
| `panel_runtime` | App-neutral panel placement runtime: docking, stacking, tabbing, floating, desktop pop-out windows, and `PanelLayoutStore` persistence, built atop the low-level `panel_host` chrome widgets |
| `blur` | The blurred backing behind translucent panels |
| `theme_files`, `theme_options` | Theme files: reading, validating, resolving to `Tokens`, their options; the host's built-in themes |

The `test-support` feature adds the kit's test fixtures for a host's own tests of the kit with its
data: `test_support` (a context with egui's default faces and the kit's English test catalog,
headless frames and events, the CPU rasteriser), `gallery` (the specimens and their checks) and
`theme_files::fixtures`.

See `docs/ui-kit.md` for the controls and their rules.

## Licence

MIT OR Apache-2.0, like the rest of SolidCraft.
