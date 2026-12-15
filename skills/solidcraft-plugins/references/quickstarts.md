<<<<<<< HEAD
# Plugin quickstarts

Use the current WIT and read the plugin skill for permissions, budgets and package checks.

## Rust quickstart

Create a `cdylib` crate with `wit-bindgen` and copy the current WIT into its `wit` folder.
Generate the `command-plugin` world, implement the exported guest and export it:

```rust
wit_bindgen::generate!({ path: "wit", world: "command-plugin" });
struct Plugin;
impl exports::craft::plugin::entry::Guest for Plugin {
    fn execute(_: String, _: String) -> Result<String, craft::plugin::types::PluginError> {
        craft::plugin::commands::run("solid.box", r#"{"length":20,"width":10,"height":3}"#)?;
        Ok("{}".into())
    }
}
export!(Plugin);
```

Build for `wasm32-unknown-unknown`, then wrap the module with `wasm-tools component new`.
Use the book's manifest and build steps; build no WASI dependency.

## TypeScript quickstart

Generate bindings with `jco types` from the same WIT. Compile this entry module to JavaScript:

```typescript
import { run } from 'craft:plugin/commands@0.2.0';
export const entry = {
  execute(_entry: string, _params: string): string {
    run('solid.box', JSON.stringify({ length: 20, width: 10, height: 3 }));
    return '{}';
  }
};
```

Use `jco componentize` with world `command-plugin` and the current WIT; disable its `stdio`,
`random`, `clocks`, `http` and `fetch-event` WASI features. Run the host's package check to
verify the resulting imports. The component contains its JavaScript engine; the host permits
no network imports.
||||||| 76441fa1f6
=======
# Plugin language quickstarts

Use the current [WIT](../../../crates/craft-plugin/wit/plugin.wit) and the
[book walkthrough](../../../docs/book/src/dev/plugins.md) for manifest and build steps.

## Rust quickstart

Create a `cdylib` crate with `wit-bindgen` and copy the current WIT into its `wit` folder.
Generate the `command-plugin` world, implement the exported guest and export it:

```rust
wit_bindgen::generate!({ path: "wit", world: "command-plugin" });
struct Plugin;
impl exports::craft::plugin::entry::Guest for Plugin {
    fn execute(_: String, _: String) -> Result<String, craft::plugin::types::PluginError> {
        craft::plugin::commands::run("solid.box", r#"{"length":20,"width":10,"height":3}"#)?;
        Ok("{}".into())
    }
}
export!(Plugin);
```

Build for `wasm32-unknown-unknown`, then wrap the module with `wasm-tools component new`.
Use the book's manifest and build steps; build no WASI dependency.

## TypeScript quickstart

Generate bindings with `jco types` from the same WIT. Compile this entry module to JavaScript:

```typescript
import { run } from 'craft:plugin/commands@0.2.0';
export const entry = {
  execute(_entry: string, _params: string): string {
    run('solid.box', JSON.stringify({ length: 20, width: 10, height: 3 }));
    return '{}';
  }
};
```

Use `jco componentize` with world `command-plugin` and the current WIT; disable its `stdio`,
`random`, `clocks`, `http` and `fetch-event` WASI features. Run the host's package check to
verify the resulting imports. The component contains its JavaScript engine; the host permits
no network imports.
>>>>>>> origin/main
