# solidcraft-ui-intent

A module describes its content as a tree of nodes. Hosts use the same stable paths to send
intents and receive effects. These wire types depend on serde, serde_json, schemars and
thiserror and build for native and WebAssembly hosts.

## API

| Item | Purpose |
|---|---|
| `NodeId::new`, `NodeId::child` | Construct a checked path or append one segment. JSON input passes the same checks. |
| `Node`, `NodeKind`, `NODE_KIND_COUNT` | Describe the 18 semantic kinds in D1. |
| `Text`, `MessageId`, `Arg`, `IconRef` | Carry a message key and named substitutions, literal user text, or a named icon. |
| `Action`, `ActionRef`, `UiAction`, `Availability` | Expose a command or typed UI action and its current state. |
| `Hints` | Suggest priority, emphasis, tint, density, anchor, flow or continuous input to the host. |
| `ValueNode`, `ValueType`, `ValueData` | Describe a revisioned editable value, its constraints and its commit policy. Option IDs are unique within each choice. Choice and reference data hold lists of IDs. A single-selection field can be empty. |
| `Collection`, `RowWindow`, `Row` | Describe list, tree and table rows in a window of the full collection. |
| `Row::actions`, `Collection::selection_actions` | A row action acts on its row. A selection action acts on the module's current selection. Each is an `Action` node whose ID appends one segment to its owner's ID. Hosts send `Act::Activate` to that action node's ID. |
| `CanvasKind` | Identify a specialised presenter. Each canvas includes a semantic fallback. |
| `Intent`, `InstanceEpoch`, `Act`, `Phase` | Address a particular module instance and carry live, committed or cancelled input. |
| `Outcome::undo`, `UndoClass` | After handling an intent, the module reports a document change, a UI change or no undoable change (the default). For example, the Browser reports `Document` when a move reorders features. |
| `Outcome::effects`, `Effect` | Request focus, a wake-up, closing or a menu with captured context. |
| `validate`, `ValidationError` | Check tree-wide identities, references, value types, selection counts, window bounds and canvas fallbacks. |
| Numeric validation | All floating-point values, including message arguments and numeric constraints, must be finite. Progress fractions must be in `0..=1`. |
| `MAX_DEPTH` | Validation allows up to 64 node-to-node edges below the root, including canvas fallbacks. A row window that `Runtime::rows` fetches later is checked on its own: its row content may go 64 edges below its collection, not below the root. JSON decoding also enforces serde_json's recursion limit. |
| `node_schema`, `intent_schema`, `effect_schema` | Generate JSON Schema for each wire form. |
| `Module<Cx>`, `ModuleId`, `Role` | A module describes content, handles intents and supplies deferred nodes and row windows. Its root ID is its single-segment module ID. Every descendant and row shares that first segment. |
| `IntentQueue`, `IntentSink`, `HostInstance` | Post from any producer. Each queue stamps posts with their host instance and a shared sequence number. Posting after the queue closes returns an error. |
| `HostCaps`, `ActKind` | Describe input sources, hover, precision, text entry, available acts, dimensions and screen class. |
| `Host`, `Frame`, `Described` | Present module snapshots, post intents and apply ordered effects. Each snapshot carries the module ID, role and instance epoch. |
| `Runtime::register`, `Runtime::visible` | Register modules by ID and select the ones presented by the main host. Registration starts hidden. A replacement keeps the visibility selection and must supply a new epoch. |
| `Runtime::frame`, `FrameReport` | Present, drain once and dispatch in order. Adjacent live sets for the same node and epoch collapse to the last preview. A handled batch gets one settle presentation. The report carries rejected intents, invalid descriptions, undo classes and the earliest requested wake-up. |
| `Runtime::post` | Get a sink for the main host (instance zero). Use `IntentSink::for_host` to stamp another host's posts. |
| `Runtime::describe_all`, `Runtime::fill`, `Runtime::rows` | Read all valid module snapshots regardless of visibility, resolve a module's deferred key or request a window from the module owning a collection. Intents may target IDs in the current description or in validated content returned by `fill` or `rows` during the same module epoch. |
| `TestHost` | Queue intents for the next presentation, inspect recorded frames and effects, or find a node by ID in the latest frame. |
