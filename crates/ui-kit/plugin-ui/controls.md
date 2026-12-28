# Plugin UI controls

Generated from the kit's `#[plugin]` functions by `cargo xtask plugin-ui`. Each control is the kit function of its name; its args are the function's parameters. This is `ui_version` 3, which plugins can't use yet.

- **`column`**(`children`): Its children, one under the other.
- **`line`**(`children`): Its children side by side, wrapping when the panel is narrow.
- **`row`**(`text`, `children`): Aligned label/control row, 28 pt. Tokens: `control_height, form_label_width, font_label, dialog_label, space_8`.
- **`section`**(`title`, `default_open`, `children`): A titled group that folds open and shut, as in the built-in dialogs.
- **`text`**(`text`, `style`): Read-only text in one of the kit's styles: a note wraps to the width it has, a heading heads a group.
- **`image`**(`source`, `alt`): A still PNG picture, fitted to the width it has and keeping its proportions. `source` is the picture's path inside the plugin's package: folders and names of letters, digits, `.`, `_` and `-`, separated by `/`, ending in `.png`. Of any size; the app keeps at most 1024 pixels on a side. `alt` shows in its place until the picture is read, and when it can't be.
- **`button`**(`label`, `options`): A push button in one of the kit's variants. Runs `on_press` when pressed.
- **`checkbox`**(`label`, `value` (value, `on_change`)): Checkboxes only via crate::checkbox. Labels, accessibility, keyboard and response stay native.
- **`slider`**(`value` (value, `on_change`), `range`, `options`?): The only slider element, including stepped preferences and editor-free timeline controls. Native input, keyboard routing, enabled state and accessibility; one token-painted track/thumb. Tokens: control_height, space_24/8/4/2, dialog_rule, control_fill, form_primary.
- **`text_area`**(`label`, `value` (value, `on_change`), `rows`, `limit`): Bounded multiline data input. Caller owns validation and keyboard semantics. Tokens: control_height/fill, form_inset, font_label.
