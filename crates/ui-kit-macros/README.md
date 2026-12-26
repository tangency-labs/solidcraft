# solidcraft-ui-kit-macros

`#[plugin]`, the attribute that makes a UI kit function callable from a plugin panel. It is used by
`solidcraft-ui-kit`, which re-exports it as `crate::plugin`.

```rust,ignore
/// A push button in one of the kit's variants.
#[crate::plugin]
pub fn button(ui: &mut Ui, label: impl Into<egui::WidgetText>, options: Button) -> Response { .. }
```

The function stays exactly as written, so built-in dialogs call it as before. Next to it the
attribute adds `__plugin_<name>`, a `crate::plugin_ui::Export` that calls the same function from a
node of a plugin's panel. A control is offered to plugins once that is listed in
`plugin_ui::KIT`.

Each parameter after the `&mut Ui` becomes what its type says:

| Parameter | In a plugin node |
|---|---|
| `&str`, `String`, `impl Into<..>` | text, the prop of the parameter's name |
| `&mut T` | the control's value: shown from the prop or its `{"bind"}`, sent back with `on_change` |
| `impl FnOnce(&mut Ui) -> R` | the node's `children` |
| `impl AsIdSalt`, `egui::Id` | the node's own id |
| any other `T` or `&T` | the prop of the parameter's name, read by `T`'s own serde |

A generic parameter is pinned in the attribute: `#[plugin(T = f64)]`. A parameter it can't map is a
compile error at the function.

The crate has no other public API. The code it writes names `crate::plugin_ui`, so it only works
inside a crate that has that module.
