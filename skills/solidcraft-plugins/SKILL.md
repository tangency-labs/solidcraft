---
name: solidcraft-plugins
description: Use when authoring, packaging or testing a SolidCraft command plugin or importer, including its manifest, permissions and execution budgets.
---

# Author a SolidCraft plugin

Read [Writing a plugin](../../docs/book/src/dev/plugins.md) for Rust instructions,
[Plugins](../../docs/plugins.md) for packaging and importers, and
[the runtime reference](../../docs/plugin-runtime.md) for approval, permissions and limits.
Use [WIT](../../crates/craft-plugin/wit/plugin.wit) and generated command schemas
from `solidcraft-cli commands` or `engine.describe`.
Keep plugin algorithms and packages outside this repository. More: `reference/`.

## Language quickstarts

For Rust bindings or TypeScript component packaging, read
[the language quickstarts](references/quickstarts.md).


## Manifest, budgets and consent

The package folder matches its `id`, holding `plugin.json` and the named component.
Declare `commands@0.2`, exact command ids, entry schemas and only required permissions.
Folder names and command groups request access; only the user's grants authorize it.

For a large command list, declare `host_calls` in `runtime.limits`; omission keeps 256.
The guest compute deadline defaults to 5000 ms and excludes native host work. Raising the
request needs the user's `max_host_calls` or `max_deadline_ms` ceiling raised in Preferences
or the `--plugin-limits` file. Changing a request changes the content hash: inspect again
and obtain approval. Never treat an inspected hash as consent or retry automatically.
One successful run is one undo step; any refusal discards the transaction, even if caught.

## Panel toolbar buttons

Declare docked panels through `runtime.ui` and return the same declarations from the
component's describe export. Both a `button` and each `toolbar` item may set `enabled` to
`true`, `false`, or a panel-data binding such as `{"bind": "/picked"}`. Omission keeps
existing buttons enabled. A binding enables the button only when its value is boolean
`true`; anything else disables it. Disabled buttons use
the host's disabled style and clicks run no entry. Set `/picked` with `ui.set-data` using
`flag(true)` or `flag(false)` as the selection changes. Set `min_host_version` to a host
that supports the field; older hosts refuse it. For typed declarations, use the current WIT's
`panel-plugin-v2` or `panel-dialog-plugin-v2` world. These add `ui-v2` and `ui-provider-v2`
within `craft:plugin@0.2`, preserving the original panel worlds and their compiled plugins.
Return matching declarations from `ui-provider-v2.describe`; its `enabled` field is an
`option<bindable-bool>` with `literal(bool)` and `bind(string)` cases.

## Check, test and package

Run `solidcraft-cli plugin check <package>` before execution. Put synthetic JSON cases in
the package's tests folder, then run `solidcraft-cli plugin test <package> --json --require-cases`.
Assert model measurements and failures, including default-ceiling refusal and approved
raised ceilings. An `over_ceiling` names host policy; `exhausted` names
the manifest budget. Follow each error's named limit instead of raising unrelated budgets.
Ship a zip containing the manifest and component, without source or tests. Review its
dry-run installation result before authorized installation or execution.

Entry dialogs with supported fields offer **Restore defaults** to reset entry values and edits
without running the entry. If the entry declares a dialog hook, it refreshes hook suggestions
once before updating live preview. Without a hook, live preview updates directly.

## Read a large body mesh

Declare `mesh@0.1` alongside `commands@0.2`. Ask `model.mesh` with `count_only: true`
for `{triangle_count}`, or start with `first: 0` and follow `next` until null. Each page
has its own positions and triangle indices; rebase indices when joining pages. Keep the
body, tolerance and design revision unchanged throughout. Omitting `first` preserves the
legacy whole-mesh response and refusal beyond the transfer caps.
