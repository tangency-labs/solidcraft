# craft-plugin-wasm

App-independent Wasmtime component execution for
[`craft-plugin`](../craft-plugin/README.md). The app supplies commands through `PluginHost`;
this crate has no SolidCraft or CAD dependency.

## Public API and lifecycle

- `run(host, manifest, component, entry, params)` uses default runtime options.
- `run_with_options(...)` also accepts `RuntimeOptions { stack_bytes }`.
- `describe_ui(host, manifest, component)` reads and validates static panel declarations without command or file authority.
- `run_ui_event(host, manifest, component, entry, params, event)` delivers a declared panel action and runs its ordinary entry in the same transaction.
- Entry calls return `(host, Result<serde_json::Value>)`; `describe_ui` returns
  `(host, Result<craft_plugin::ui::Declarations>)`. Both retain the host on failure.
  The owned host must implement `PluginHost + 'static` because Wasmtime stores own their host data.

Each invocation compiles a component and creates a fresh store. After preparation, the
runtime begins the app transaction, instantiates the component and calls its requested
entry. Preparation failures return the host without starting a transaction. Guest failures
request rollback; a successful JSON result requests `commit_transaction`.

Granted file writes are staged, and reads in that invocation can see staged content.
A guest failure or failed app commit discards staged writes without replacing targets.
After app commit, the runtime publishes writes in call order. Publication across several
files is not atomic: an error can leave the app committed and some files changed.
The returned error reports that possibility; this is not an unconditional rollback guarantee.

Panel plugins use the additive `panel-plugin` world. Their typed `ui-provider.describe`
records must match `runtime.ui` exactly before panel host calls are enabled. The runtime
validates slash paths and typed values, then forwards `set-data`, `clear-data` and
`show-panel` to `PluginHost`. The app stages these changes with its command transaction
and merges successful data updates once per frame. Existing command and importer
worlds, including the frozen 0.1 interfaces, retain their original behavior.

The caller owns approval. The runtime validates the runtime declaration; it does not obtain
user consent or install packages.

## Sandbox and targets

Native execution is provided on x86-64 and AArch64. On other architectures, including
browser `wasm32`, functions return the supplied host and `HostError::Trap` explaining that
execution is unsupported. There is no browser execution backend.

The [WIT](../craft-plugin/wit/plugin.wit) imports app commands, logging, progress,
cancellation, named files and a clock. No WASI is linked. Commands are intersected with
the host catalog; read entries cannot invoke commands marked edit, and a command in a
sensitive group needs that group requested by the manifest and granted by the host. A
component importing another version of the `craft:plugin` interfaces is refused before
instantiation with `HostError::UnsupportedCapability`. File access requires
matching approved grants and `PluginHost::authorize_file_path` approval for each complete
path. A symbolic link (or Windows junction) anywhere in a requested path inside a granted
folder is refused, not followed. There is no ambient filesystem access. Wall time requires
clock permission.
Requests for `net` and reserved socket, HTTP and fetch imports are refused.

The additive `user-storage` interface requires `user-storage@0.1` in a command plugin's
manifest. It delegates JSON get/set/remove/list calls to the host for the calling plugin
alone. A `read` entry cannot set or remove settings, even when the capability is present.
Keys and JSON inputs are checked before delegation; the host applies persistence and
commit/rollback policy. Settings have no size or key-count limit. Existing
0.1 and 0.2 components continue linking without importing the new interface.

A run has no fuel, memory, time or host-call budget: it goes on until it finishes or the host
cancels it (`PluginHost::is_cancelled`, checked on every epoch tick). Fuel is metered only to
report what a run used. Every run may use all a 32-bit plugin can address (4096 MiB); a run whose
memory cannot grow fails with `HostError::Exhausted` for `memory_mib`, never aborting the app.
One linear memory is allowed; memory64 is disabled. Components and JSON parameters and results
have no size limit. `RuntimeOptions` defaults to a 512 KiB stack; a manifest's `stack_kib`
replaces it, at most 1024 KiB for a command, which runs on its caller's thread.
Native commands keep their existing limits and cancellation behaviour.
A refused host call discards the transaction even if the guest catches its error.

## Validation

From the repository root, `cargo test -p craft-plugin-wasm` exercises original synthetic
components, transactions, traps, memory, file scope and staged writes on supported native
targets. `cargo xtask shared` also checks isolated shared-crate builds and tests.
See [the runtime reference](../../docs/plugin-runtime.md) for app policy.
