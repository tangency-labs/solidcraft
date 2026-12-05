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
| `MAX_DEPTH` | Validation allows up to 64 node-to-node edges below the root, including canvas fallbacks. JSON decoding also enforces serde_json's recursion limit. |
| `node_schema`, `intent_schema`, `effect_schema` | Generate JSON Schema for each wire form. |
