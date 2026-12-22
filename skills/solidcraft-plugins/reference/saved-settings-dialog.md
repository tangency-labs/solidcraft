# Start a dialog from saved settings

Use the existing `dialog@0.1` hook with `dialog_hook: true` on the entry and the
`command-dialog-plugin` world. For design settings, declare `storage@0.1`,
`runtime.data_format` and `storage.get` in `runtime.commands`. Read `storage.get {}`
in the hook and map valid saved document fields to patches such as
`{"width":{"default":24}}`. Return `{}` when no setting exists, keeping schema defaults.
The hook is read-only; save settings from an edit entry using `storage.set`, declared
in `runtime.commands`. User-edited fields win over hook defaults, and the hook may
run repeatedly as inputs change.

**Restore defaults** calls the hook too. Set `"x-solidcraft-hook-reason": true` on the entry's
root `input_schema`: the hook's input then has `reason` (`open`, `change` or `restore`) and
`restored`. Return the saved settings while `restored` is false and `{}` once it is true. Scripts
and MCP calls get neither key.

For personal settings shared across designs, use the existing `user-storage@0.1`
capability and interface instead; do not request file access. Follow the bounded store,
transaction and removal rules in [Plugins](../../../docs/plugins.md#per-user-settings-user-storage01).
