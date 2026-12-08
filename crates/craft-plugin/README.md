# craft-plugin

App-independent contracts for one-shot plugins in Craft apps. Commands and schemas are
JSON data supplied by the app. This crate has no SolidCraft or CAD dependency and runs
no plugin code.

## Public API

| Item | Purpose |
|---|---|
| `PluginHost` | App command catalog and execution, transactions, file authorization, optional per-user settings, logging, progress and cancellation |
| `CommandSchema`, `Effect` | Command input/output schemas and read/edit effects |
| `Manifest`, `RuntimeManifest`, `Entry`, `UiSlot` | Package metadata, executable entries, declared inputs and placement preferences |
| `parse_manifest`, `valid_id` | Parsing and validation; package ids must match folder names |
| `Permissions`, `FilePermission`, `FileGrant` | Requested capabilities and separately approved named folders |
| `Limits` | `runtime.limits`: only `stack_kib` is used; older budget fields load and are ignored |
| `HostError`, `Result` | Typed permission, command, limit, manifest, input, trap and cancellation failures |
| `API`, `WIT`, `MAX_*` | Interface identifier, WIT text and the 32-bit address-space limit |
| `ui` | Typed panel declarations, widgets, events, slash-path data and validation |

The app implements `PluginHost` and defines command policy, approval and transaction history.
`authorize_file_path` applies caller scope to each complete file path, in addition to folder
grants. Its default denies hidden child names unless a more specific approved folder grant
covers them; an app may override it to enforce its explicit scope policy.

The [WIT](wit/plugin.wit) declares `craft:plugin@0.2.0`, world `command-plugin`: the
capability `commands@0.2` (`CAPABILITIES`). A manifest lists the capabilities it needs
(`"capabilities": ["commands@0.2"]`); `check_capabilities` refuses an unknown or newer one with
`HostError::UnsupportedCapability`. While a version is 0.x, minors may break each other. 0.2 added
`plugin-error.unsupported`; the frozen [0.1 WIT](wit-0.1/plugin.wit) (`WIT_0_1`,
`OLDER_CAPABILITIES`) is still served, so plugins built against it keep running.
`HostError::Exhausted` names the memory or stack that ran out and how much was allowed.
The [Wasm runtime](../craft-plugin-wasm/README.md) begins an app transaction and requests
commit or rollback after guest execution. It stages granted file writes until the guest
succeeds and the app commits. File publication after app commit is not atomic across
multiple targets; a publication failure can leave files changed. These contracts do not
promise atomic rollback of all external effects.

The additive `user-storage@0.1` capability exposes `user-storage` in the current command
world and the additive `importer-plugin-with-storage` world in `craft:plugin@0.2.0`. The
existing `importer-plugin` world is unchanged, so existing importers keep loading and running.
Importers request `user-storage@0.1` alongside `formats@0.2`; importing the interface without
the manifest capability grants no access. `PluginHost::user_storage_get/set/remove/list` default
to refusal, so existing hosts still compile. Hosts that implement them authenticate the calling
plugin, keep JSON values outside designs, and stage changes until commit. Importers can read
during an import, but staged writes commit only after the host validates and accepts
the successful import. Failed or cancelled imports, including invalid output designs, discard
all staged settings. Settings have no size or key-count limit; `check_user_storage_key`
refuses an empty key or one with control characters. The app chooses the per-user location and
removal policy. Importer settings share the calling plugin's store and removal policy with its
command entries. Settings writes are external effects and do not add design undo steps.

## Limits and permissions

A plugin has no fuel, memory, time or host-call budget; a run goes on until it finishes or the
host cancels it. Every run may use all a 32-bit plugin can address (`MAX_MEMORY_MIB`, 4096 MiB).
`runtime.limits` still parses for older manifests, but `fuel`, `memory_mib`, `deadline_ms` and
`host_calls` are ignored; only `stack_kib` is used. Manifests have no size limit.

Commands are exact ids, intersected with the app catalog. A catalog command may carry a
sensitive `group`; the guest calls it only when `permissions.command_groups` requests the
group and `PluginHost::granted_command_groups` grants it. Folder requests alone grant
nothing: the app supplies matching `FileGrant` values. Clock permission allows wall time;
without it, the runtime returns a fixed epoch. Requests for `net` are refused.
Parsing a manifest neither approves nor executes its component. These contracts have no
native execution requirement.

## Declarative panels

`ui@0.1` adds the `panel-plugin` world, which includes `command-plugin`, imports `ui`
and exports `ui-provider`. Its records match RFC 0015. `runtime.ui` declares the layouts
shown before approval; `ui-provider.describe` must return those same declarations.
A panel carries only host-drawn widgets and theme colour roles. Unknown widget kinds
remain loadable as placeholders; trees, charts and workspaces are reserved for phase 3.

`ui::Declarations::validate` checks dock zones, command entry references and rooted
layout trees. `ui::PanelData::set_data_for` validates an entire slash-path update before
staging it; `merge_frame` adopts all successful updates once for the renderer. Values
always use millimetres and degrees. Panel data, widgets, panels, rows and chart points and
series have no count or size limit. Default `PluginHost::ui_*` methods refuse panels for apps
that do not serve them.

## Validation

From the repository root, `cargo test -p craft-plugin` exercises manifests, permissions
and entries. `cargo xtask shared` checks extraction and tests an isolated workspace.
See [the runtime reference](../../docs/plugin-runtime.md) for the SolidCraft adapter policy.
