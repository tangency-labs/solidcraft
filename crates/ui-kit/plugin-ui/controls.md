# Plugin UI controls

Generated from the kit's `#[plugin]` functions by `cargo xtask plugin-ui`. Each control is the kit function of its name; its args are the function's parameters. This is `ui_version` 3, which plugins can't use yet.

- **`column`**(`children`): Its children, one under the other.
- **`line`**(`children`): Its children side by side, wrapping when the panel is narrow.
- **`row`**(`text`, `children`): Aligned label/control row, 28 pt. Tokens: `control_height, form_label_width, font_label, dialog_label, space_8`.
- **`section`**(`title`, `default_open`, `children`): A titled group that folds open and shut, as in the built-in dialogs.
- **`text`**(`text`, `style`): Read-only text in one of the kit's styles: a note wraps to the width it has, a heading heads a group.
- **`image`**(`source`, `alt`): A still PNG picture, fitted to the width it has and keeping its proportions. `source` is the picture's path inside the plugin's package: folders and names of letters, digits, `.`, `_` and `-`, separated by `/`, ending in `.png`. At most 512 KiB and 1024 pixels on a side. `alt` shows in its place until the picture is read, and when it can't be.
- **`button`**(`label`, `options`): A push button in one of the kit's variants. Runs `on_press` when pressed.
- **`checkbox`**(`label`, `value` (value, `on_change`)): Checkboxes only via crate::checkbox. Labels, accessibility, keyboard and response stay native.
- **`slider`**(`value` (value, `on_change`), `range`, `options`?): The only slider element, including stepped preferences and editor-free timeline controls. Native input, keyboard routing, enabled state and accessibility; one token-painted track/thumb. Tokens: control_height, space_24/8/4/2, dialog_rule, control_fill, form_primary.
- **`text_area`**(`label`, `value` (value, `on_change`), `rows`, `limit`): Bounded multiline data input. Caller owns validation and keyboard semantics. Tokens: control_height/fill, form_inset, font_label.
- **`file`**(`label`, `value` (value, `on_change`), `extensions`?, `grant`?): A file's path in a labelled row, with Browse… for the system's file dialog. The path is sent when one is chosen, or typed and confirmed with Enter or by leaving the field. `extensions` is what Browse offers, comma-separated without dots (`stl,obj`); any file when left out, and a typed path of another kind is still sent. `grant` is `none` or `read`: `read` lets the entry its change runs read the chosen file, and only that file, for that run (capability `folders@0.1`). Nothing is remembered. Neither can be bound to data. Tokens: the row's, `text_field`'s and `button`'s.
