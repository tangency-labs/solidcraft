# Control protocol

The [universal panel foundation](panel-foundation.md) supplies typed layout actions
and retained runtime guards. The application-layout commands below are registered
engine commands reached through `engine.execute`, `engine.batch`, `engine.script`
and MCP's existing `execute`/`batch` tools. They require an injected application
backend; enabling the internal panel runtime remains an explicit integration step.
Current product defaults and the production shell are unchanged.

### Application panel and layout commands

Every command has input and output schemas through ordinary command discovery.
Inputs are strict at every parameter-check level: unknown fields, including nested
placement fields, are errors. As with other engine calls, omitted/null parameters
mean an empty object. IDs use the foundation's bounded lowercase ID domains;
dimensions are finite positive outer logical units, at most 32768. Requests are
bounded to 16384 encoded bytes before cloning or deserialising. No command opens a
dialog, edits the document, changes dirty/undo/revision, evaluates or tessellates a
model, fits a body, follows a camera request or selects a ribbon/tool/document tab.
Layout revision is independent of document revision.

Canonical existing targets are typed: `{"target":{"type":"instance","id":"log"}}`.
`section`, `workspace` and `native_host` are the other foundation target types;
each command accepts only the domains listed below. A legacy `id` may replace
`target`, but both together are rejected. It first resolves an exact instance ID.
A kind ID resolves only when its registration is single-instance and exactly one
canonical instance exists, including retained closed state. Multi-instance kinds
are rejected even when only one instance currently exists. No first-match guessing
or implicit instance creation occurs. `panel.open` instead requires separate `kind`
and `instance` fields.

All mutations accept optional `expected_revision:u64`. A stale revision produces
the foundation `revision` rule and leaves the command's layout and catalogue
unchanged. Successful mutations return the committed `LayoutReply` (layout,
revision, interaction, effects, capabilities and availability), never an echoed
placement request. `layout` includes all retained instances with `requested_open`,
ordered sections and their active tabs. Missing availability entries mean available.
Query replies contain no new host effects.

| Command | Parameters and behaviour |
|---|---|
| `panel.list` | `{}` → `{state:LayoutReply,kinds:[PanelSpec]}` from the live sink and registry. |
| `panel.open` | `{kind,instance,destination?,expected_revision?}`. New instances require a destination; closed instances can reuse remembered placement. |
| `panel.close` | `{target:instance,expected_revision?}`. Explicit guarded close retains placement and can refuse cancellation. |
| `panel.move` | `{target:instance,destination,activate?:false,expected_revision?}`. Existing open instances only; explicit activation joins atomically. |
| `panel.resize` | `{target:column\|section\|instance,size:{width,height},thickness_only?:bool,expected_revision?}`. Omitted/false keeps full-size behavior. True changes shared Bottom row height or side column width while preserving stack extent preference/rank/weight; Floating/Window refuse. Both size components must remain finite, positive and bounded. All tab and column bounds intersect. |
| `panel.collapse` | `{target:section\|instance,collapsed:bool,expected_revision?}`. Keeps requested dimensions. |
| `panel.float` | Same as move, requiring a `new_section` with `floating` location. |
| `panel.popout` | Same as move, requiring a `new_section` with `window` location and return destination. Desktop/headless without native capability refuse; web explicitly lowers to `floating`. |
| `panel.focus` | `{target:instance,expected_revision?}`. Reopens retained closed state, activates, expands and requests focus. |
| `panel.focus.next`, `panel.focus.previous` | `{expected_revision?}`. Resolve the next or previous eligible panel from the live host's keyboard context. |
| `panel.toggle` | `{expected_revision?}`. Collapse or expand the focused panel's section. |
| `panel.move.next_zone` | `{expected_revision?}`. Move the focused panel to its next permitted zone. |
| `panel.sash.left`, `panel.sash.right`, `panel.sash.up`, `panel.sash.down`, `panel.sash.reset` | `{expected_revision?}`. Resize or reset the focused sash through the same constrained candidate path as pointer resizing. |
| `panel.activate` | `{target:instance,expected_revision?}`. Activates an open tab without expanding or requesting focus. |
| `panel.action` | `{target:instance,action:ControlId,expected_revision?}`. Validates registration, active/open state, availability and owning controller binding, then invokes the real bound action. Returns `LayoutReply`; missing/disabled bindings refuse. |
| `panel.peek` | `{target:instance,expected_revision?}`. Temporary presentation of a collapsed tab, without persistence changes to size/collapse. |
| `panel.dismiss` | `{expected_revision?}`. Dismisses transient peek. |
| `panel.resize_pair` | `{first:SectionId,second:SectionId,first_size:{width,height},second_size:{width,height},expected_revision?}`. Adjacent sections of one dock; conserves split-axis extent and cross-axis dimensions. |
| `panel.reset_pair` | `{first,second,expected_revision?}`. Resets adjacent sections to the registered default ratio within intersected bounds. |
| `panel.native_close` | `{target:{type:"native_host",id:HostId},expected_revision?}`. Native window close redocks its whole section; it does not explicitly close/cancel content. |
| `layout.save` | `{name,overwrite?:false,expected_revision?}` → `{name,overwritten,state}`. Saves the complete current envelope in the injected catalogue. |
| `layout.delete` | `{name,expected_revision?}` → `{name,state}`. Deletes a user layout from the injected catalogue. Built-ins return a capability error, unknown names a missing-target error. The panels stay where they are, even when they match the deleted layout. |
| `layout.apply` | `{name,expected_revision?}`. Applies a named preset to the **current** workspace, rebinding its known layout workspace ID. |
| `layout.reset` | `{expected_revision?}`. Applies the selected workspace's registered immutable default. User presets and other workspace histories remain. Missing defaults return a capability error. |
| `layout.get` | `{}` → `{state,workspaces:[{id,title_key,default_preset,has_remembered_layout}]}`. Selection is only `state.layout.workspace`. |
| `layout.workspace.select` | `{workspace:WorkspaceId,expected_revision?}` → `{previous_workspace,source:"remembered"\|"default_preset"\|"unchanged",state}`. Registered descriptors only; no implicit creation. |

The nine contextual commands above return `LayoutReply`. Their strict input accepts
only the optional revision, checked before resolving the host context. A headless
sink without a live context refuses rather than guessing a focused panel or sash.
Command metadata reports the live availability and a localized disabled reason.
An atomic batch may contain one contextual command alone; a mixed atomic batch
refuses before applying any action.

Shortcuts use the existing rebindable keymap. The four sash arrow bindings retain
their existing defaults; the other contextual commands start unbound. Automatic
host shortcuts defer to a focused text editor. Explicit contextual command calls
may target its actually owned panel, but cannot infer a sash from an editor.
Modal, document, viewport and stale-presentation guards still apply.

Destinations are distinct foundation operations, not aliases:

```json
{"type":"new_section","section":"logs","index":0,"location":{"type":"dock","zone":"left"},"size":{"width":280,"height":240}}
{"type":"join_tab","section":"logs","index":1}
{"type":"relative","section":"logs","placement":"after_column","new_section":"new-logs","new_column":"extra-column","size":{"width":280,"height":240}}
```

New-section indices address the global section order after detachment; join indices
address the destination's tab list after detachment. Joining keeps the destination's
activation, collapse and dimensions. Locations are `dock` (left/right/bottom),
`floating` (`origin:{x,y}`), or `window` (`host`, `origin`, `return_to`). Native
`return_to` contains `{zone,index,size,collapsed,join?:{section,index}}`; it never
recursively contains another native host. Pins and placement/size intersections
retain the foundation's structured refusal rules.

The host's explicit title/tab drag is a separate UX intent: a tab landing sends
Move and Activate in the same guarded transaction so the dragged tab is visible.
Generic background joins keep the activation semantics above.

Side sections reference stable columns, ordered outer to inner, and retain saved
stack weights. Relative Before/After column placement is logical; Above/Below
stacks within a target column. Pointer code maps physical edges through dock side
and RTL. App commands and gestures share host allocation and typed `no_space`
admission. Missing host/environment refuses structural app commands. Overflowing
neutral/worsening proposals reject except Close, Collapse (including expansion),
Focus, Activate, or strict extent improvement without growth on the other axis. Independent
commands and refused batches cancel a pending gesture before parsing/preflight.
Standalone `panel.action` validates registration, the available fallback selection,
owner availability, enabled binding and controller preflight. It can execute
without a host environment, during overflow, or when layout storage refuses writes;
it neither allocates placement nor stages layout persistence. It cannot be combined with structural
mutations in one runtime transaction. Published peek/dismiss requests remain
compatibility commands; the amended host exposes no rail/peek/pin-open UI.

Sole side Content height uses bounded immutable controller metrics at assigned
width, including chrome/body/footer/padding. Fill is declarative registration or
responsive snapshot data. An incoming owner cohort captures its own availability and immutable metric
providers before candidate allocation. Projection and commit retain those same
controllers/providers. Changing metrics cancels previews, pending widget intents,
cached proposals and the old frame, requiring fresh paint for widget admission. No hidden render pass is used.

Preset names trim surrounding whitespace, require 1..64 Unicode scalar values and
reject controls anywhere in the supplied name. Raw input is capped at 1024 UTF-8
bytes before trimming; the trimmed name is at most 256 bytes. Names are case-sensitive.
There are at most 64 user presets. Collisions reject unless `overwrite:true` is
explicit; built-ins are immutable. No production kinds, preset contents or workspace
descriptors are invented. Headless starts with an empty registry/catalogue and an
internal current-layout identity, not a registered product workspace. Fixtures and
peer integrations can inject synthetic or real registrations. Missing capabilities
return errors rather than guessed defaults or disk/native success.

Workspace selection stages the outgoing full envelope, destination and selected
workspace together, then uses one guarded `Replace` on the retained runtime.
Same-workspace selection is a true no-op, preserving revision, focus, peek and
effects even if storage staging is unavailable. Applying/resetting a preset never
selects a workspace. Replacements hide omitted content without implicit Close or
Cancel; retained editors, conversations and hidden services survive A→B→A.

Catalogue preparation uses encoded full `LayoutEnvelope` records and explicit
aggregate caps: 64 registered workspaces, 64 built-ins, 64 remembered envelopes,
64 user presets, 16384 metadata bytes, and 4194304 aggregate envelope/recovery bytes.
Each envelope/rejected recovery buffer remains at most 262144 bytes and obeys the
foundation node/depth/collection caps. Quarantine, retained data, shared section
snapshots including projected sections, complete section order and bounded rejected
recovery intent survive save/apply/reset. Conflicting opaque identities, snapshots,
retained data or recovery intent reject atomically. Restoration uses the foundation
decoder and reappearance logic. Storage preparation finishes before live dispatch;
catalogue publication is infallible after successful native/controller guards.
Revision changes during staging reject the staged catalogue. No fallible storage
write after live commit is treated as an atomic success. The application preference adapter stores the bounded workspace catalogue under
`panel_layout` in `SolveApp::prefs`. Native and web use the same representation.
A saved shared layout takes precedence over older placement settings, which are
read only for migration when no shared record exists.

Atomic layout batches contain 1..64 commands, using the same parser/executor and
one final guarded Apply or Replace plus one catalogue publication. Queries and
saves may accompany mutations; save/apply/reset/workspace sequences can stage
together. Replies describe the **final committed** state, not hypothetical
intermediate live states. Every `expected_revision` in an atomic batch refers to
the initial live revision. Explicit Close/Open conflicts remain `lifecycle` errors.
Atomic batches cannot combine a snapshot replacement with explicit panel mutations,
or mix document commands with application layout; they return `capability` before
publishing anything. This preserves the foundation's explicit lifecycle intents.
Use `rollback:false` for sequential per-command transactions across these domains;
failures report `rolled_back:false`, `undone:0` and completed results. Scripts use
the same injected backend sequentially and stop at the first failure. A Session-only
executor (including ordinary CLI design scripts without an injected backend)
returns a structured missing-capability error for layout commands.

The GUI route uses the enabled runtime's actual content-service provider and an
injected `NativeHostAdapter`, never a reconstructed LayoutService. Headless MCP
owns one persistent application backend distinct from Session; Remote forwards to
the app and keeps no mirrored layout. Auto mode does not discard headless layout
work when an app appears. Foundation errors retain `{rule,detail}` with bounded
details: control replies add `panel_error` alongside the existing error string;
MCP tool errors add `structuredContent.panel_error`. The error string also encodes
that object, preserving identity through older string-only backend boundaries.
Rust integrations implement `ActionSink::project(LayoutAction)` as a pure
projection on the authoritative service. Its default returns `capability` so an
older inspect/dispatch-only sink cannot accidentally publish unstaged commands.
`LayoutService` and `RuntimeActionSink` provide it using the foundation's own
preparation path. `with_live_layout` refreshes the envelope's shared section memory
and projections without discarding opaque fields, then encodes against the same
foundation limits before publication.

Storage consumers can enumerate `CatalogueState::user_presets()` read-only and
round-trip a complete validated catalogue with `export()` and
`CatalogueState::hydrate(bytes,registry)` or `InMemoryCatalogue::from_snapshot`.
Hydration is independent of live commands; restored users remain explicitly
overwritable users, while built-ins remain immutable. Workspace descriptors,
remembered full envelopes, and rejected recovery bytes are included. The versioned
snapshot uses `SCPCAT01`, then length-prefixed little-endian u32 counts/UTF-8 names
and raw byte records, in built-ins/users/workspaces/remembered order. Each envelope
record contains length-prefixed envelope JSON, a recovery-presence byte (0/1), and,
when present, length-prefixed exact recovery bytes. Workspace descriptors contain
ID/title-key/default-name strings. The snapshot has an additional 8192-byte framing
allowance above the existing aggregate payload/metadata caps (4218880 bytes total).
Every count/string/record is bounded before allocation, and hydration rejects
duplicate names across users/built-ins, duplicate workspace keys, corrupt framing,
trailing data, invalid envelope identities and all existing aggregate/node/depth
limits before a candidate can be published. This seam performs no disk storage.

With application panel preferences enabled, the existing Layout preferences page
uses these commands for workspace selection, named layout save/apply/delete and reset.
Reset changes only the current workspace and keeps the named layout library.
Preferences Cancel restores the layout and catalogue through runtime admission;
if restoration is refused, the dialog and its saved baseline stay open. Periodic
preference writes retain that baseline until Apply. Settings profiles carry the
selected layout workspace and each workspace's current arrangement, excluding
the named library and machine-specific native window geometry. Page defaults
preserve all arrangements and the library. None of these operations changes the
design or camera. Names compare case-insensitively; `layout.save {name,replace:true}`
explicitly replaces a user layout. The legacy `overwrite` flag remains accepted.

Reading a retained envelope does not consume quarantine merely because the registry
has grown. `decode_retained_record` validates an already-retained record exactly;
`decode_retained` additionally checks its workspace. Neither reader generates
section order/projections or performs quarantine migration/reappearance. Hydration
preserves the original validated record bytes and rejected binary data, including
records at the per-envelope or aggregate cap when optional panel kinds disappear
or return. Missing registrations do not invalidate unrelated users, built-ins or
workspace memories. Retained validation checks structural ownership, placement
bounds and all applicable known-kind constraints, without invented descriptors.
An exact retained layout can still contain absent kinds and is not live admission.
`StoredEnvelope::project_envelope` (or foundation `project_retained_record`) stages
missing-kind quarantine before a guarded live use, preserving full section order,
activation and opaque records. This staging does not consume existing quarantine;
ordinary save/live overlays therefore keep reappearance retryable after registry
growth. Foundation `decode` also stages migration and attempts restoration, with
its existing fallback/rejected-input result contract.
Materialization may legitimately exceed a cap and reject its staged candidate;
reading/hydrating the accepted original record does not materialize it.
Apply/reset/workspace replacement
explicitly stage restoration, and consume it only with a successful authoritative
Replace and catalogue publication. A failed action leaves the restore obligation
retryable. `panel.popout` requires the panel's `features.popout` on both web and
native policies before any enabled web fallback; `panel.float` remains separate.

Application command, atomic-batch and GUI action boundaries refresh the current
read-only provider/document environment and availability. A document or contextual
model change earlier in a sequential batch/script is visible to the next panel
step without a tick. Queries and failed actions cannot borrow the previous
document's context. No content tick, document edit, geometry work or camera tail is
added to this boundary. All application GUI and command routes use one stored
native adapter. Command-adapter installation is once-only and precedes native
placements. Disabling the runtime preflights retained controllers and native
release through that same adapter; refusal leaves it installed.
Unsupported atomic intent mixtures are rejected by pure structural preflight
before any context/controller publication as well as before layout/native effects.

At MCP tool level, an atomic batch containing any panel/layout command must reach
the authoritative batch transaction. If the endpoint is unavailable or the encoded
request exceeds its transport margin, a structured zero-effect capability/size
refusal replaces the old sequential fallback. No document checkpoint or individual
layout command is sent. Explicit `rollback:false` keeps the sequential fallback
and reports completed layout changes honestly. Document-only batch fallback keeps
its existing checkpoint/rollback behaviour. Explicit null parameters normalize to
an empty object in single, atomic, sequential and script routes for GUI/headless.

Compatibility: `view.layout` still means Floating/Compact **surface styling**.
History-in-Browser, History Bodies/Origin and Render search/options remain content
preferences. `view.history_layout` and `view.render_dock` use the shared host for
placement. Integrations with explicit identities can issue typed `panel.move`,
`panel.resize` and `panel.collapse` requests directly. No command implicitly
selects a layout workspace on a document, ribbon, tool or context change.

At the Rust app boundary, `AppPanelRuntime::new(runtime, services)` is fallible and
rejects incoming native placements. `SolveApp::dispatch_panel_layout(action)` uses
the stored native adapter. It accepts no
borrowed adapter. Install a future native adapter with `set_panel_native_adapter`
before native creation/restore, or install it with the catalogue through
`AppPanelRuntime::set_command_adapters`. Once command adapters are installed,
neither injection API can replace them. App command/action/render/mount boundaries reconcile the
actual current Session without another service tick. Runtime inspection remains
read-only. The shared host adds no production command registration beyond the
application-layout commands above.

For native host evidence, `ui.panel_fixture {enabled?, preset?, remember?, translucency_percent?, reduced_motion?}` installs bounded
synthetic content in the real `SolveApp` workspace host. The normal connection
authentication applies. It is off by default and ephemeral unless explicitly
enabled with `remember:true`. It adds no design change, production content
registration or native panel window.

| Request | Effect |
| --- | --- |
| `{}` | Read current host/probe/Session observations without ticking services or dispatching actions. |
| `{"enabled":true}` | Enable the `docks` specimen if no runtime exists. |
| `{"preset":"tabs"}` | Enable the named specimen if no runtime exists. |
| `{"preset":"tabs","remember":true}` | Enable the specimen and its application preference catalogue. Restore a saved record after valid host dimensions are available. |
| `{"preset":"surfaces","translucency_percent":50}` | Enable declared surface-policy specimens with a runtime-only translucency request (finite 0–100 percent). Readability may raise effective opacity. |
| `{"translucency_percent":100}` | Change the enabled specimen's request without replacing controllers, drafts or layout. Refuse if no specimen owns the host. |
| `{"reduced_motion":true}` | Disable specimen host animation without replacing controllers or changing saved preferences or layout. False restores theme-controlled motion. Refuse if no specimen owns the host. |
| `{"enabled":false}` | Preflight and tear down only the specimen runtime; refusal leaves it intact. |

Presets are `docks` (Left/Right/Bottom, with two Left sections), `tabs` (two groups
of two), `collapsed` (four full-width collapsed headers), `floating` (four in-app floating
sections), `overflow` (24 instances), and `pinned` (an outer pinned Right section
plus ordinary docks), `columns` (three independent Left columns), `stack_tabs`, `content_fill` (sole Content versus Fill), `inline` (one editable total row), and `surfaces` (mixed tab and explicit surface policies). Only `surfaces` opts out of compatibility opaque presentation. Requested opacity is `1 - translucency_percent / 100`; the override never changes saved preferences. The retired `rails` preset is rejected. Original synthetic content retains editable drafts and
controller state across hiding and moves. Services keep ticking while content is
hidden. Apply/Finish/Cancel are synthetic actions; the Session is never passed to
their command sink. The editor's cancellation guard checkbox can refuse explicit
Close and whole-runtime teardown while its synthetic transaction is live.

Enabling always rejects an existing runtime, including an already enabled specimen.
To change preset, disable successfully first, then enable the next preset. Enable
stages the runtime, first tick and host before publishing any of them; teardown
preflights every retained controller. Wrong types, unknown parameters/presets and
`enabled:false` combined with `preset` fail before mutation.

`remember` is an opt-in enable parameter, not a switch on an existing runtime.
To review restart persistence, save through the normal application preference
writer, restart with the same isolated settings, then explicitly enable the same
specimen with `remember:true`. Loading settings alone never starts specimen
content. A failed restore retains the saved record and reports a recovery notice.
Any Modelling, Sketch, Render, Review or Classic arrangements registered by this
fixture are synthetic demonstrations, not production workspace presets.

Replies include `enabled`, `runtime` when the specimen runtime exists, `host`
(null before its first rendered frame), and `session`. `runtime` contains the
committed `LayoutReply`, retained controller count and synthetic probe snapshots
(typed instance/owner, process-local controller identity tokens, drafts,
service/render/lifecycle/action counts, transaction and guard state).
`host` reports the last actual host frame: full semantic control IDs/typed target
descriptions, accessible names, enabled flags and logical rectangles; section/body
rectangles, collapse/inline flags, declared surface policy and captured frame
`paint_alpha` (null without a renderer snapshot), resolved unpresented content,
bounded scroll extent/offset, paint/input/occlusion
rectangles, render domain, placement capacity, usable-space geometry, viewport,
exact prepared preview, menu bounds, observed host events and committed frame
reply. The top-level `effective_usable` application contour additionally includes
current persistent windows and independent navigation controls; the host's own
usable geometry describes host footprints. Sections and resolved geometry retain intended layout;
paint/input/occlusion arrays and published controls describe actual paint, excluding
invisible Area sizing passes. `reply`, `committed` and `prepared_committed` events describe authoritative post-dispatch state.
Region events include the menu and owned overlays in effective paint/input/
occlusion rectangles. Those overlays do not shrink the render domain or become
automatic camera targets. The viewport fills everything below the application
bar, including behind the ribbon and panels; opacity never makes controls
click-through. Ordinary layout commands and gestures preserve camera pose, zoom,
projection and framing offset. Explicit Fit/Centre use safe usable space and the
model extent. The effective contour combines host footprints with current
persistent surfaces outside the host, such as the active sketch palette; hidden
surfaces and transient menus do not create fitting reservations. Fit may change
zoom. Existing Look At/`view.normal_to` centring
preserves zoom/distance, requested orientation and selected focus: it places the
whole footprint at the current zoom when possible, otherwise only the focus at a
stable usable centre. It never silently zooms out, and generic camera apply/replay
does not acquire a centring offset.

Ordinary title/tab drags accept explicit dock, split and tab targets. A landing
preview describes the exact candidate, affected neighbours and insertion index.
Empty space does not create a floating panel; use `panel.float` or the explicit
menu action. Invalid/no target, cancellation and stale captured geometry
commit nothing. A valid unchanged candidate commits once, consuming its owned prepared state without redispatch. Only its landing, changed neighbours and tab marker are painted. There are no idle target widgets. Full-width collapsed headers retain declared custom actions, menu, chevron and optional quick close; one click expands. Tiny windows retain panels at minima in a bounded scroll extent; narrow scroll tracks do not shield uncovered canvas.

Public Rust `SolveApp::universal_panel_frame()` also exposes
`HostFrame::next_layout`, the resolved state pending repaint, and
`owned_overlays`. The fixture JSON does not serialize those two as separate
fields. Never infer painted controls from pending layout geometry. Compare the
painted frame's revision with committed replies and runtime revisions. An empty
fixture query neither reconciles context nor ticks: the current Session may have
changed since the retained runtime/frame was reconciled. Compare document scope
as well as revision. Target descriptions are diagnostics, never command addresses
or strings to parse.

`session` observes actual document ID/UID/revision/dirty/undo/redo, document/model/
cache Arc identities, recomputed feature counts, existing cached mesh identities
(first 128 bodies, with total count), and camera. Pointer strings are opaque
process-local equality tokens. Inspection uses only already cached meshes;
`evaluation_count` counts live-model evaluations after Session initialization.
It excludes construction, other Sessions and trial evaluations of cloned models;
it does not count all geometry work or tessellation. These values permit
before/after comparisons, not a claim that any invariant or visual result has
already been verified.

In the real `cad_ui`, host drawing defers input finalization until after all
foreground windows/modal layers. Finalization checks the current Session and the
actual enabled/top-layer egui target before accepting an initial press, then uses
the stored native adapter for dispatch. Exported rectangles alone do not authorize
clicking through another window. The root host and each native-host presentation
use complete separate mount sets; mounting or unmounting one does not deactivate
the others. These are native-adapter seams, not an implementation of OS panel
windows. The specimen/default adapter advertises no native windows, and the
current opaque renderer rejects unsupported translucent policy requests.

Scenarios accept `{"panel_fixture":{"enabled":true,"preset":"docks"}}`,
`{"panel_fixture":{}}` and `{"panel_fixture":{"enabled":false}}`, using this
same control path and normal `fail:true` handling. Use the returned control
rectangles with existing pointer/key, resize and screenshot requests. Capture real
native `ui.screenshot` output and inspect it for chrome evidence; a model-only
`ui.render` or headless scenario does not show a native panel host.

For UI-kit review, `ui.status_fixture {"preset":"mode"}` shows bounded status
specimens in the real viewport. Presets are `off`, `mode`, `result`, `attention`,
`row`, `kinds`, `many` and `key`; the reply carries the preset and item count. This
scenario fixture does not change engine state or open a dialog. `off` clears it.
The published `viewport_status:<id>:item`, `:setting`, `:key` and `:close` handles
support the ordinary `ui.at`, `ui.move`, `ui.click` and keyboard controls.
With `viewport_status_summary` enabled, `kinds` (three) and `many` (four) exercise
the summary component, using explicit specimen newest metadata. The
`viewport_status:summary` and `menu:viewport_status_clear_all` handles open its
native menu and activate its footer. These specimens are not persistent engine
results; actual production sources currently supply at most three Mode items.

For tests of a lost graphics device, `ui.gpu_fixture {"action":"lose_device"}` reports the
window's graphics device lost on the next frame, as a driver reset is reported. The app makes a
new device and keeps the designs as they are. `ui.gpu_fixture {"action":"state"}` replies with `replaced` (lost
devices replaced this session), `software` (the session now draws on the software renderer),
`preparing` (the 3D view's pipelines are still being built) and `drawing` (the view built its model
scene and the pipelines took it).

Toasts the user may close have a close (×) at their top right instead of a Close button, published
as `toast:<name>:close`: `toast:status:close`, `toast:space_mouse_offer:close` and
`toast:stand_up:close` (#7971). Those that go by themselves draw a thin ring around it that
shrinks over their time; the ring is full again while the pointer is on a toast that waits for it.

Live details publish `details:field:<id>`, `details:show_all` and `details:action:copy`
handles. `details_findings` and `details_readout` are explicitly labelled component-only
`ui.status_fixture` presets. Real card settings execute the normal analysis/Section commands;
agents can read the same structured settings and retained Continuity records with the pure
`view.status_details` engine command. Its `current` flag guards geometry targets, and its
per-record limits prevent mixed measurements from being mistaken for one global tolerance.

The control channel is **off by default**: Preferences > Assistant > Agents through MCP > "Let AI
agents connect" turns it on, and `--control PORT` opens it for one run. Once on, SolidCraft listens on
`127.0.0.1` only, for JSON lines, so agents can drive the app without a launch flag. Every connection
still needs this launch's token (below); nothing else on the machine, and nothing off it, can send a
command.

Internal rendering harness: `ui.blur {radius_px?, surface_alpha?, fixture?}` queries or sets
session-only panel blur. Radius is finite physical pixels in 0..60; the optional
capture tint is 0..1 (`null` restores ordinary fills). This is not a saved
preference. Theme-authored blur is edited with `ui.prefs {theme_options:{theme_id:{blur:18}}}`;
the theme must declare the option. Finite fractional values remain valid, although
the UI slider edits in steps of one physical pixel. The `ui.prefs` option definition's
`available`/translated `reason` describes current app/device/OS availability; its
value remains the saved/default intent while unavailable.

The `ui.blur` reply contains requested radius, renderer capability, app-aware
`available`/`reason`, `guard` (tier cap, streak, notice, session opt-out), and cumulative
actual effect counters, including live resources and encoded passes. Unsupported
software/web/source contexts stay on ordinary painting. Use `ui.screenshot` for
panel evidence; `ui.render` remains a model-only capture. Activation, full egui GPU
fixture and manager-run evidence commands are in [blur-behind.md](blur-behind.md).
Supplying `radius_px` selects the legacy session-only rendering harness override;
`fixture:"clear"` removes that override and any injected availability reason,
returning to theme intent. It does not revoke a quality-guard Undo opt-out.

Explicit evidence-only fixtures are `gpu-software`, `reduce-transparency`, and
`web-unsupported` (force an unavailable reason), plus `guard-60` (inject sixty
eligible 23 ms samples into the transient guard at the current positive radius).
The reply labels the active injection as `evidence_fixture`; `null` means none.
These are not end-user settings, real adapter/OS readings or performance measurements.
There is no fixture that makes an unsupported renderer available. They do not
change saved options, host OS settings or document history. All supplied fields
are validated before mutation. Capture fixture screenshots with that label in the
evidence description, and clear the fixture before checking real capabilities.

| Launch | What listens |
|---|---|
| `solidcraft --control PORT`, or `SOLIDCRAFT_CONTROL_PORT=PORT` | exactly `127.0.0.1:PORT` (the flag wins over the variable), whatever the setting |
| neither, and Preferences > Assistant > Agents through MCP > "Let AI agents connect" on (the default) | the setting's port: the default **27878**, or the next free one up to 27893 when it is taken (a second window, another program); any other port exactly, or nothing when it is taken (the panel says so) |
| neither, and the setting off | nothing |

Turning the setting on or off, or changing its port, takes effect at once: the channel closes (with its connections, token file and discovery file) and opens again where the setting asks. A launch with `--control` or the variable keeps its port for that run, and the setting waits for the next launch. Old preference files, which don't have it, load with it on. A
launch with `--control` or the variable behaves as it always did (the start page stays hidden,
the window doesn't ask for the foreground), because a scripted launch expects that; the default
channel changes neither for a normal launch.

### Finding the port

Each app's own files decide which app a program finds. Each app that opens its channel writes
`<port>.token` and `<port>.pid` ([Token](#token)), and its `<port>.pid` ends with the word
`control`. `solidcraft-cli mcp` with no arguments reads these files. It keeps the apps whose
process still runs and whose port listens, and bridges to the one whose token file is newest: the
app started last. Files that end without `control` (the agent chat's own endpoint) are never
taken. With no app running, or with `--headless`, it runs a session of its own.
`--connect HOST:PORT` (only an address on this machine: loopback or `localhost`) and the other
arguments still decide first. With several windows open, use `--connect` for another one than the
one started last.

Each app also writes its port to a discovery file beside the token files,
`control/current.port` (same folders and permissions as below), for programs that read it. It
removes the file at exit if no later app has replaced it: the file names another port, or another
app now holds that port's token file (two Flatpak windows, each with its own loopback, can listen
on the same port number). It holds only the port, never the token. `solidcraft-cli mcp` reads it
only when it finds no running app from the files that end with `control`, as with an app from
before that word was written. It then checks that something listens on that port.

Requests are one line `{"id": …, "method": "…", "params": {…}}`; replies are described below. Each request is one line `{"id": …, "method": "…", "params": {…}}`; each reply is one
line `{"id": …, "ok": true, "result": …}` or `{"id": …, "ok": false, "error": "…"}`. Requests are
handled on the UI thread between frames; pointer and keyboard input is injected as real egui
events, one pointer event per frame. A connection that sent `control.subscribe` is also sent
event lines `{"event": "…", "params": {…}}`, which have no `id`
([Following the design](#following-the-design)).

### Token

Every connection must authenticate. At start the app makes a random 256-bit token for this
launch and writes it, as one line of hex, to a file only the user can read:

| System | Token file |
|---|---|
| Linux | `$XDG_DATA_HOME/solidcraft/control/PORT.token` (`~/.local/share/solidcraft/control/PORT.token`) |
| macOS | `~/Library/Application Support/SolidCraft/control/PORT.token` |
| Windows | `%LOCALAPPDATA%\SolidCraft\control\PORT.token` |

On Unix the folder is `0700` and the file `0600`; on Windows the file's inherited permissions are
replaced by a single entry for the user. `SOLIDCRAFT_CONTROL_DIR` moves the folder. If Windows
doesn't finish restricting the file within five seconds, the default folder (private to the user)
keeps it, but a custom folder gets no token file, and clients then need
`SOLIDCRAFT_CONTROL_TOKEN`. The file is
removed when the app exits, unless another launch has written its own token there since, and the
next launch writes a new token. The token file's path is
printed to stderr at start-up. Beside it, `<port>.pid` holds the app's process id (and, on Linux,
its start time). For the app's control channel the line ends with the word `control`; a reader
ignores fields it does not know.

An app that is force-quit can't remove its files, so a later client may send that launch's token.
When the app refuses it, `solidcraft-cli mcp` names the token file it read and when it was
written, and says the file is stale when the process in `<port>.pid` has exited. Delete the file
or restart SolidCraft. On Windows, an app or client started from inside an MSIX-packaged app (and
the tools it launches) has its AppData redirected: it writes and reads
`%LOCALAPPDATA%\Packages\<package>\LocalCache\Local\SolidCraft\control\` before the folder above.

The first request on a connection must carry the token as a top-level `"token"` member
(`{"id": 1, "method": "ui.inspect", "params": {}, "token": "…"}`); later requests on the same
connection may leave it out. A first line without the right token is answered with
`{"ok": false, "error": "unauthorized: …"}` and the connection is closed, without running
anything. Tokens are compared in constant time. A connection that hasn't sent that first request
within five seconds is closed without a reply, and blank lines don't extend the time. So connect
when you have something to send; once authenticated, a connection may stay idle.

`solidcraft-cli mcp --connect 127.0.0.1:PORT` reads the token file for that port by itself
(`--token T` or `SOLIDCRAFT_CONTROL_TOKEN` give one explicitly). For a test harness, or a
sandboxed package whose data folder the client can't see, start the app with
`SOLIDCRAFT_CONTROL_TOKEN` set to at least 32 hex characters (for example
`openssl rand -hex 32`) and the app uses that token instead of making one; the file is still
written. A one-line client in Python:

```python
token = (Path.home() / ".local/share/solidcraft/control/7878.token").read_text().strip()
sock.sendall((json.dumps({"id": 1, "method": "ui.inspect", "params": {}, "token": token}) + "\n").encode())
```

#### Access for a second user

An MCP client can run as another user on the same computer, for example under a service account.
That user can't read the token file. An ACL entry that lets them in doesn't last: each start sets
the folder back to `0700` and writes a new `0600` file, which masks the entry. A folder that
`SOLIDCRAFT_CONTROL_DIR` names is treated the same way.

Give both users the same token instead. It keeps working when the app restarts:

1. Make one token, for example with `openssl rand -hex 32`. The app ignores a token shorter than
   32 characters and makes its own.
2. Start the app with `SOLIDCRAFT_CONTROL_TOKEN` set to that token.
3. Start the other user's client with `SOLIDCRAFT_CONTROL_TOKEN` set to the same token, and name
   the app's port: `solidcraft-cli mcp --connect 127.0.0.1:PORT`. Without `--connect` the client
   doesn't find the app and runs a session of its own.

Whoever has the token controls the app, and can read and write files through it as the app's user.
Give each user their own copy in a file that only they can read (`0600`). Don't put it on a command
line, which other users can see. To end the access, change the token and restart the app.

The two users also need a shared folder for files. `screenshot` without a `path` fails, because the
app can't write to the client's private scratch folder. Make a folder where both users can read and
write each other's files, start the client with `--allow-path DIR`, and give `screenshot` a `path`
in that folder.

### Limits

The channel is untrusted input. A request line may be at most 16 MiB; a longer one is answered
with `{"ok": false, "error": "request too large"}` and the connection is closed, as are
connections that send eight lines that are not JSON. A line that is not UTF-8 is one of those: it
is answered with `{"ok": false, "error": "bad JSON: the request is not UTF-8"}` and not run. At most 16 connections are served at once
(further ones get `{"ok": false, "error": "too many connections"}` and are closed, their request
unrun; the app reads what they sent first, so the refusal is not lost to a reset), at most 64
queued requests run per frame so a flood cannot starve drawing, and a request that the UI thread has not
answered within 60 seconds (3600 seconds for `engine.batch`) is replied to with
`{"ok": false, "running": true, "error": "timeout: … is still running …"}`. The same 16 MiB line
limit applies to the MCP server.

A connection the app has no operating-system thread for (that process has reached its thread
limit) is refused the same way, with `{"ok": false, "error": "no thread to serve this connection:
try again"}`, its request unrun: send the call again later (#26214).

A timed-out request has not failed: it is still running in the app, and a change still applies
when it finishes (a long fillet, say), so don't simply send it again. The timeout's text says
what it still does: a request that only reads (`ui.inspect`, `document.inspect`, an inspection
command) "only reads: nothing changes"; one that only writes a file (`file.export`,
`file.save`, `file.save_as`, `file.save_mesh`, another export given a `path`, `ui.render`, or
`ui.screenshot` with a `path`) "will still write the file when it finishes" and leaves the design
as it is; any other request "will still apply when it finishes". The connection keeps its reply (#1618). Ask for it
with `control.pending`: `{"pending": <id>, "method": …, "done": false}` while it runs, then
`{"pending": <id>, "method": …, "done": true, "reply": {…}}` (its own reply, once), and
`{"pending": null}` when nothing is outstanding. Until it lands, any other request on that
connection is refused at once with `{"ok": false, "busy": true, "error": "busy: …"}` and not
run, so nothing is queued to apply unseen behind it. `control.pending` belongs to the
connection: a new connection has nothing pending. The bridged MCP server does this itself
([mcp.md](mcp.md#long-running-requests)).

When SolidCraft detects that a client has hung up, it releases the connection slot (#24359).
Input that is still waiting to be read can delay detection. Closing only the sending side
counts as hanging up. Keep both sides of the connection open until you read the reply.
An ordinary request still runs after the client hangs up, and a change still applies, as after
a timeout. `control.running` lists the request until the app answers it. Its reply is lost with
the connection.

`control.pending` answers for its own connection. When that has no pending request (nothing running, and no finished reply waiting to be collected), it also lists the
requests of other connections in `others`, as `control.running` shows them. A finished reply that was
not collected is returned first, without `others`; the next call lists them. Both it and
`control.running` add a `background` list while the app runs work no connection owns that holds
others out: a plugin package job (`plugin.install`, `plugin.remove`) with its `command`, `subject`
(the archive or plugin), `running_s` and `ends_by_itself_in_s`. Such a job is abandoned after
five minutes and the next install or removal then runs. `control.running` answers for the whole
app, the same on every connection, at once (it never waits behind a running request, and a
connection may ask it while it is `busy`): every request the app has been sent and has not
answered yet, oldest first, from any connection, including one whose connection has since
closed:

```text
{"id":1,"method":"control.running","token":"…"}
→ {"id":1,"ok":true,"result":{"running":[
    {"connection":3,"id":17,"method":"engine.execute","command":"file.export","running_s":312.4,"queued":false},
    {"connection":5,"id":2,"method":"engine.batch","steps":12,"running_s":4.1,"queued":true,"self":true}]}}
```

`running_s` counts seconds since the request arrived; `queued` is true while it still waits its
turn behind another. `command` is the command id of `engine.execute` (a known one only) and
`steps` the length of `engine.batch` or `engine.script`; parameters are never shown, so file
paths and expressions stay with the connection that sent them. `self` marks the asking
connection's own request. `{"running": []}` when the app is idle.

`control.capabilities` says what this app's control channel does beyond the methods every
version has, so a client can find out before it relies on it: `{"param_check": ["off", "warn",
"strict"]}`, the levels a request's own `param_check` takes (below). It is answered at once, like
`control.running`, also on a `busy` connection. An app older than it answers ``unknown method
`control.capabilities` ``; a feature added later is listed here too. `plugin_tools: true`
advertises the `plugin.tools` command. Clients query that command only when advertised;
an absent or false flag means there are no plugin tools to list or call.
`screenshot_labels: ["bodies"]` advertises that `ui.render` supports body labels and returns
label metadata. The bridged MCP server checks it before requesting a labelled screenshot.
`screenshot_shown: ["isolate", "hide", "opacity"]` advertises that `ui.render` takes those keys
for one picture; the bridged MCP server refuses them for an app that does not advertise it.
`screenshot_threads: true` advertises that `ui.render` takes `threads`; the bridged MCP server
refuses `threads: false` for an app that does not advertise it, as that app would draw the marks.
`screenshot_transparent: true` advertises that `ui.render` takes `transparent`; the bridged MCP
server refuses it for an app that does not advertise it.
`joint_drive: true` advertises [interactive joint driving](#driving-a-joint-interactively).
`joint_pose: true` advertises [reading the solved joint pose](#reading-the-solved-joint-pose).
`assistant_bridge: true` advertises the [Assistant bridge](#the-assistant-bridge).
`version` is the app's version, such as `"0.53.0"`, the one `solidcraft --version` prints; an app
older than this field leaves it out.
`patient_wait_ms` is only on a patient connection (the Assistant's own endpoint), where every
request waits as long as a batch (3600 s) before the app says it is still running, since a person
may have to allow it. A client that waits less for a reply asks it when a read times out, and
waits that long plus a margin, so it gets the reply or the "still running" answer instead of
giving up first.

Any request's `params` may carry `allow_paths: ["/abs/folder", …]`: every file that request
reads, writes or deletes (command paths such as `file.export`'s `path` or `doc.recovery_*`'s
`dir`, `ui.render`, `ui.screenshot`) must then lie inside one of those folders after `..` and
symlinks are resolved, or the request fails with `… outside the folders this agent may use …`.
The app adds its own recovery folder. With `allow_paths`, `design_folders: ["/abs/folder", …]`
(at most 16) names folders the agent opened or saved a design in; each counts on the open design
folder's terms (hidden files stay out of reach). When `allow_open_design: true` is also sent (as
bridged MCP servers of 0.78 and earlier started without any `--allow-path` do) or the request belongs to an in-app
assistant turn, the app also adds the open design's folder when it lies safely inside the home or
temporary folder and not in a hidden folder. Otherwise, while the active design's saved file lies
outside the caller's folders, commands that read, edit, export, render, or replace the active
design are refused (`… outside the folders this caller may use …`); `document.list`,
`document.activate`, `mcp.options`, `engine.commands`, `doc.recovery_list`, and `doc.open` /
`file.new` with `new_tab: true` remain available so the caller can switch to or open a design in
its own folders. A bridged MCP server started with `--allow-path` sends its folders this way on every request
([mcp.md](mcp.md)). Without `allow_paths` file paths are not limited: a client holding the token
can do what the user can.

`engine.execute`, `engine.batch` and `engine.script` may carry `param_check: "off" | "warn" |
"strict"` in their `params`: the commands of that request are checked against their typed
contracts at that level, whatever the app's own (which is `off`), as a headless session's
`--param-check` checks them (#9184). `warn` runs a call that breaks its contract and adds
`param_warnings` to its result; `strict` refuses it (a batch before its first step), and the
design is left as it was. Every reply to such a request says the level it was checked at as
`param_check`, beside `ok`. A command that switches to another design (`component.edit_in_place`,
`component.finish_edit`, `view.next_tab`, `view.previous_tab`), or one that goes to the file
loader (`doc.open`, `file.insert_step`, `file.insert_mesh`, `file.export_view_dxf`,
`pointcloud.insert`, `pointcloud.reload`), has its parameters checked at that level before it
runs, and then runs at the app's own level, as each design keeps its own.
Any other word is refused; other methods ignore the field. An app older than this ignores the field and its reply has no
`param_check`, so a client that needs the check asks `control.capabilities` first and treats a
reply without `param_check` as unchecked. The bridged MCP server asks once per connection
([mcp.md](mcp.md)).

The reply to `engine.execute` also has `revisions: {before, after}`, beside `ok`: the design's
revision (as `document.revision` gives it) right before and right after the command ran, also when
it failed. A client that sends several commands sees from them that someone else changed the design:
a command's `before` is then not the `after` of the one before it. That also shows a change made
while the command waited or computed, since the person's edit goes first. Replies that come from
elsewhere (a reading answered on a copy, a file loaded, a plugin run, a request stopped or
refused before it ran) and those of an older app do not have them.

### Cancelling a request

`control.cancel {id?}` cancels the request the connection still waits for: the timed-out one
`control.pending` reports (`id`, when given, must name it). Without `connection`, a connection
cancels only its own requests; another id is refused with `nothing to cancel: request … is not
running on this connection`. `control.cancel {connection, id?}` names a request another connection
of the same app has running, as `control.running` lists it (`id` picks one when that connection has
several; without it the oldest is taken): an agent that reconnected can stop what its old
connection left running. Read the caller's own finished reply first (`control.pending`), or call from a fresh
connection: a reply that was not collected is consumed by the call, which then answers for the caller's own request
(`cancelled: null` with that reply when `id` is left out, a refusal when `id` names another request) and cancels nothing on the
other connection. It ends as the request's own connection would end it, as described next.
The reply is `{"cancelled": id, "connection", "by", "method", "outcome", "note"}`, or `nothing to
cancel: connection N has no such request running` when it is not there, and that connection reads
the result with its own `control.pending`. What happens depends on where the request is:

- **Waiting its turn** (behind a design change that computes, a file opening, the agent cursor):
  it is removed and never runs. `{"cancelled": <id>, "method": …, "outcome": "removed", "note":
  "cancelled: …"}`; its own reply, if anyone still reads it, is `{"ok": false, "cancelled": true,
  "error": "cancelled: …; nothing was applied"}`.
- **Computing off the window thread** (a design change or an export, see below, or one the
  agent cursor is acting out): it is stopped as **Stop** stops it, and nothing of it is applied:
  `"outcome": "stopped"`. Its worker is told to stop as well: the evaluation skips the features it
  has not reached, the kernel starts no further boolean, and nothing it computed after that is
  kept. A boolean or tessellation already under way still runs to its end in the
  background. An export's worker may still write its file; the design is unchanged.
- **Running on the window thread** (with the preference off, while it applies after computing, or
  a file being opened or imported, which the app's own Cancel stops): it can't be cancelled.
  `{"ok": false, "cancellable": false, "error": "cannot be cancelled: …"}`; it will still finish,
  and `control.pending` gets its result.
- **Finished**: its reply comes back as `control.pending` gives it (`done: true, reply`), with
  `cancelled: null`.

With nothing outstanding the reply is `{"cancelled": null, "note": "nothing to cancel: …"}`.
After a request is cancelled or stopped the connection is free at once (`control.pending` says
`{"pending": null}`). Since a connection sends one request at a time, only a request that
outlasted its wait can be cancelled from the connection that sent it: 60 s, or 3600 s for
`engine.batch` and for every request from the agent chat's own connection.

### Params

A field may be left out where a method marks it optional (`?`), but a field that is present must
have the documented type: a wrong type, or `null` for a field with a default (such as `shift` or
`delta`), is refused with an error naming the field, and nothing runs. An optional field without a
default takes `null` as left out (not `ui.scroll`'s `unit` or `ui.home`'s `sample`, which refuse
it); `engine.execute` takes `params: null` as `{}`, and `ui.start` as no params (so
`solid.extrude` starts on `null` but refuses `{}`).
`ui.set`, `ui.blur`, `ui.editFolder`, `ui.resize`, `ui.palette`, `ui.agent_cursor` and
`ui.icon_audit` still read their fields one by one: the first four refuse a wrong type, the other
three pass over it. Screen points (`x`, `y`)
must lie within ±1 000 000. In particular, `engine.execute` takes `command` or its alias `id`,
not both; `ui.help` refuses an item it doesn't know; and `ui.menu` needs both `x` and `y` to open
a menu (neither describes the open one).

## Engine

| Method | Params | Result |
|---|---|---|
| `engine.execute` | `command`: command id, `params`: JSON object, `dry_run?`: bool (default false; a step the client takes back afterwards: the app leaves the user's library places, stars and recent entries as they were) | the command's result |
| `engine.script` | `commands`: `[{command, params}, …]` | results. Each step runs as `engine.execute` runs it, so the window follows it as it does a batch step. The first error stops the script, and the steps before it stay |
| `engine.batch` | `commands`: `[{command, params}, …]` (at most 10 000), `rollback?`: bool (default true), `timings?`, `profile?`, `coalesce_parameters?`: bool (default false), `coalesce_edits?`: bool (default false), `discard?`: bool (default false), `dry_run?`: bool (default false) | `{completed, results, undone}`, plus `failed: {index, command, error}` when a step fails, and with `timings` `timings: [{index, command, ms}]` (the failing step included) and `total_ms` (a reading the batch starts with may be answered on a copy beside the window: its row gives its time there, and `total_ms` includes it); `profile` adds each step's `profile: {boolean_ms, tessellate_ms, other_ms}`. Runs the steps in one request, so within one frame, each as `engine.execute` runs it. The first failure stops the batch, and with `rollback` the design goes back to how it was before it (`undone`: the steps taken back, `rolled_back`: `true` only when a rollback was asked for and the design is where the batch started, `false` when `rollback: false` or when the checkpoint could not restore it). Refused before anything runs, with an error starting `engine.batch unavailable`, when a step loads a file (`doc.open`, `file.insert_step`, `file.insert_mesh`, `pointcloud.insert`, `pointcloud.reload`) or when it goes to another design's tab (`component.edit_in_place`, `component.finish_edit`, `document.activate`, and `file.new` or `doc.open` with `new_tab: true`, which `engine.script` refuses too). Send such steps one by one. A step the batch would certainly refuse at its turn is found before the first step runs (#5853): a step without a command, an unknown command id (with the closest ids) or, with strict parameter checking, a call that breaks its command's contract. The reply is then that step's failure with `completed: 0`, `undone: 0`, `rolled_back` as after a rollback that went back (`true`, or `false` when `rollback: false`: the design is where the batch started), `not_run` listing every step and a `note`; nothing has run. With `rollback`, a run of consecutive `timeline.edit` steps, or of consecutive `sketch.move_point` and `sketch.move_points` steps that each name their `sketch`, evaluates the design once, at its last step (sooner when a step reads what the steps before it changed; in a tab that is not shown, each step evaluates it); each step still has its own result and undo step, and a run with a failing step is run again step by step, so the reply names that step. With `coalesce_parameters`, each run of consecutive plain parameter edits (`parameters.change` with only a name and an expression, or with `changes`) is set as one `parameters.change {changes}`, so the design rebuilds once for the run. Every step still gets its own result (with `coalesced`: the run's length), and the run is one undo step. The run skips the states between its edits: an edit that would be refused on its own, but not once the run's later edits are in, goes through. A run whose combined edit is refused (a new parameter, a bad expression) runs step by step, so the refused step is named. With `coalesce_edits` (default `false`), consecutive `parameters.change`, `timeline.edit`, and `timeline.delete` steps defer their rebuilds until a step that needs an evaluated model (`timeline.delete`, parameter changes that settle sketches, patterns, mirrors, moves, captures, any change in a design with a linked sketch or a driven dimension, suppression rules, or non-value fields, or model-reading feature edits) and the end of the run. A run of `sketch.move_point` and `sketch.move_points` steps that each name their `sketch` evaluates the design once too, also with `rollback: false` and in a tab that is not shown. Unlike `coalesce_parameters`, every command keeps its own undo step; deferred steps reply with `recomputed: 0` and empty `errors`. A failing run rolls back and replays step by step, naming the failing step. Skipping intermediate states means a step that would be refused on its own can succeed when a later step repairs it, and disambiguated body names are pinned from the design state at the end of the run. With `discard: true` (the client throws away what the batch changes, as the MCP `batch` tool's `dry_run` does), a batch whose steps are all design changes computed ahead or readings answered on a copy (no selection, view, layout, file, link, history or sketch step, and, with `rollback` or `coalesce_edits`, no run of consecutive deferrable edit steps, which the window evaluates once) runs whole on a copy of the design, off the window thread, and its reply adds `discarded: true`: the design was never changed, so there is nothing to restore; any other batch sent with `discard: true` runs on the design itself, without `discarded` in its reply: the client puts the design back, and the app puts back the user's library places, stars and recent entries. `dry_run: true` is for a client that reads the changed design before it puts it back: the steps run on the design itself, and the app puts back the places, stars and recent entries as with `discard`. With neither, they are kept. A recovery copy that a step discards (`doc.recover` with `discard: true`, `doc.recovery_discard`) is deleted once the batch stands: one that goes back, or is sent with `discard: true` or `dry_run: true`, keeps it. With `rollback: false` the batch takes no checkpoint, so either field keeps the copy only while the client holds one of its own (`edit.checkpoint` with `held: true`). `recovery_kept` names each copy that is still there after a batch that stands, with its path and why. Answered when done, for up to 3600 s |
| `engine.commands` | — | every command: id, label, tab, panel, icon, shortcut (the user's current first key, or null when cleared), params doc, enabled |
| `document.revision` | — | `{document_id, revision}`: the active design's id and a number that moves whenever the design changes, for programs that follow it ([Following the design](#following-the-design)) |
| `document.selection` | — | `{selection}`: what the user has selected, as the block of text the chat's Attach selection sends (faces and edges with the names and indices the tools take, features and bodies by name, at most 64 items with the rest counted); `null` when nothing is selected. The MCP server adds it to every tool reply |
| `control.subscribe` | — | `{document_id, revision}`, as `document.revision`; the connection is then sent a `design.changed` line whenever they change, and `design.opened`, `design.closed` and `design.saved` events when a design opens, closes or is saved ([Following the design](#following-the-design)) |
| `document.inspect` | `measure?`: bool, `sketch_counts?`: bool (default false), `timeline?`: `true` (default), `"summary"` (each feature as `id`, `name`, `type`, with `error`, `warning`, `suppressed` and `rolled_back` only when set) or `false` (left out), `bodies?`: `true` (default), `"names"` (only the body names, nothing measured) or `false` (left out) | parameters, timeline (errors, timings), `timeline_folders` (including empty folders, each with `id`, `name`, `parent` as an ID or `null`, and direct `features` and `joints` as ID lists; omitted with `timeline: false`), bodies (each with `visible`: false when it is hidden itself, by a placement above it, by its Browser folder or by an Isolate), sketches, selection (assembly joints: `engine.execute` `joint.inspect {joint?}`, which reads only: each joint's two origins with the occurrence, the snap as saved, the feature, face, edge or sketch curve its names refer to, and whether it resolves or why not; kind, offset, angle, flip, values, limits, expressions and motion links); with `sketch_counts` each sketch also gives its `plane` and its number of `points` and `constraints` |
| `mcp.options` | — | `{"compact": bool}`: the output the MCP server bridged to this app should give its agents (Preferences › AI › Agents through MCP, `ui.prefs` `mcp_compact`, default false; [MCP](mcp.md#compact-output)) |
| `document.export` | — | `{document_id, name, revision, dirty, format, text}`: the active design as its file holds it, for a host that keeps the files itself ([browser command API](browser-api.md)). `text` is the design's JSON, what a `.json` design file holds; `format` is `"json"`; `document_id` and `revision` are the ones `document.revision` answers for this state, so the reply says which design was read. Only reads |
| `document.import` | `text`: a design's JSON; `name?`: the name it takes; `document?` | `{name, features, errors, revision}`: replaces the active design with `text`, timeline and parameters as saved; it opens saved, with a new `document_id` and nothing to undo. With `document` naming a design in a background tab, the design goes into that tab, which stays behind the one shown: it opens saved with nothing to undo as well, but keeps the tab's `document_id`, which the reply adds; refused while that tab has a dialog, tool, sketch or work of its own open, or unsaved changes (`document.saved` says the caller has kept them). In the active tab, a design with unsaved changes is not replaced: the imported one opens beside it, and the reply adds `document_id` and `kept_open` (see `file.new`). A page that embeds the app has no tabs, so there the import replaces the design without asking: what to keep is the page's to decide, except that with several designs open it is not run unless it names that design in `document`. A text that does not read changes nothing. Waits behind a file loading or a design change, and evaluates on the window thread in the frame it runs |
| `document.saved` | `revision`: as `document.export` gave it | `{revision, dirty}`: the host saved the design at that revision, so it counts as saved from there. Refused when the design has changed since |

The selection alone is the engine command `selection.get` (run it with `engine.execute`; read-only, no undo step, headless too): `{count, items}`, each item as `select.set` takes it (`type`, `body`, `index`, `point`, `id`, `sketch`, `path`…) with `kind` and, unless `detail: false`, what it resolves to: a face's persistent `name`, `surface` (`plane` with `normal`, `cylinder` with `origin`, `axis` and `radius`, `cone`, `sphere`, `torus`, or `other`) and `area_mm2`; an edge's persistent `name`, `curve` (`line`, `circle`, `arc`, `other`), `length_mm`, `start`, `end` and, when round, `center`, `axis` and `radius`; a body's `volume_mm3`, `feature` and `visible`; a body item's `component` and `occurrence_path` in an assembly; a sketch item's `sketch` (its id, so the item can go back to `select.set`), `sketch_name` and `entity` (a line's `sketch_midpoint` gives `midpoint` and its `position`). `ui.selection` (below) reports the window's view of it with the open dialog's inputs and the hovered item.

Commands never open dialogs when run this way. `solidcraft-cli commands` prints the same registry.

### Design tabs and the active design

The desktop window can hold several designs, one in each design tab, but only one is **active**:
the one the window shows. Every `engine.execute`, `engine.script` and `engine.batch` call acts on
the active design alone, whatever it runs (`plugin.run`, `file.save_as`, `solid.box`…). A command
never names a design, so a client that works on several designs makes the one it wants active
first, then sends the commands, then moves on:

| Command | Parameters | Result |
| --- | --- | --- |
| `file.new` | `name?`, `new_tab?`: bool (default false), `background?`: bool (default false) | `{name}`. With `new_tab: true` the design opens in a tab of its own, after the active one, and becomes active; the design that was open stays open as it was. The reply gives `document_id`, the new design's id. It always opens a tab, even where the active design is blank. With `background: true` (with or without `new_tab`) the tab opens behind the shown one, which stays shown with its camera; later requests act on the new design only when they name it with `document`, and the reply adds `document_id` and `background: true`. Without either (or with `new_tab: false`) the active design is replaced, unless it has unsaved changes: then it stays open and the new design opens in a tab of its own, and `kept_open: {document_id, name}` in the reply names the one left open. `doc.recover` does the same. [Without tabs or in a batch](#a-new-design-over-unsaved-work) it may not run instead. While several designs are open and the active one has unsaved changes, a request that drops them is not run unless it names that design in `document`: `file.revert_saved` and `document.close` with `discard`, also as a step of `engine.batch` or `engine.script` (with `discard` too), started with `ui.start`, or run from the command search with `ui.intent`; and `ui.documents` with `close` and `force`, unless `index` is a whole number |
| `doc.open` | `path`, `new_tab?`: bool (default false), `background?`: bool (default false), and its other parameters | The file opens in a tab of its own and becomes active, even where the active design is blank, which an ordinary open replaces. With `background: true` (with or without `new_tab`) the tab opens behind the shown one, which stays shown with its camera, whatever the person at the window is doing, and the reply adds `document_id` and `background: true`; a file already open in a tab stays where it is, and the reply names that design (`background: true` only when it is not the one shown). Without `background`, a file that is already open in a tab is shown instead, as for any open. Without `background`, ask for the new design's id with `document.revision` once the reply has come; with `background` the shown design stays active, so `document.revision` without `document` names the shown one: use the reply's `document_id` instead. When the person at the window is in the middle of something (a dialog, a tool, a save prompt), the tab opens behind the active one and the active design does not change: `document.list` says which it is. A failed open opens no tab. A `.scasm` opens in Assemble mode (`assemble.begin`), a `.scprt` on the MODEL tab and a `.scdwg` on its drawing's sheet; `assemble.finish` leaves the mode as usual |
| `document.list` | `{}` | `{documents: [{document_id, name, path, active, dirty}], active_document_id, start_page}`: the open designs in tab order, `path` null until the design is saved. `start_page` is true while the File / Start page covers the designs, so the active design is not on screen whatever the view commands do; `document.activate` with its id shows it. For an in-app Assistant turn working in a tab behind the shown one, `active_document_id` (and `active`) name the design its commands act on, and `shown_document_id` names the design on screen; it is left out otherwise. Only reads |
| `document.activate` | `document_id` (from `document.list`, `document.revision` or `file.new`) | `{document_id, name, path}`: shows that design's tab, so every later command acts on it, and closes the File / Start page when it covers the designs (also for the design already active). An id that no open design has is an error and changes nothing. Sent by the in-app Assistant while Preferences → Assistant → **Follow tabs opened by the Assistant** is off, it does not bring another design to the front: the reply adds `background: true` and a `note`, and the turn goes on with that design in its background tab, where commands that need it on screen (such as `component.insert_design`) are refused |

`document_id` is the id `document.revision` gives: it belongs to an open design, stays through saves
and renames, and is new for every design started or opened. `file.new` over a saved design and
`doc.open` into a blank tab replace the design in the active tab, so they give it a new id.
`document.import` into a background tab keeps that tab's id.

`new_tab` and `document.activate` change which design is active, so `engine.batch` and
`engine.script` refuse them, as they refuse `component.edit_in_place` and `view.next_tab` (send
them one by one): a rollback or a later step would otherwise land in the wrong design. They refuse
`background: true` too, as it opens a tab. The command line and the headless MCP server hold one
design and have no tabs: `document.list` answers with that design, `document.activate` accepts its
id, and `new_tab: true` and `background: true` are refused with an error saying so.

#### A new design over unsaved work

`file.new` and `doc.recover` never drop unsaved changes of the active design in the desktop app:

- Sent on its own, the new design opens beside the unsaved one (`kept_open`).
- As the first step of `engine.batch` or `engine.script`, the tab opens before the steps run and all
  of them run there. A batch that is rolled back, or a dry run (`discard`), closes the tab again and
  shows the unsaved design as it was. If someone worked in the new design while the batch's last
  save was being written and that save fails, the tab stays and `note` says so. The reply of a batch
  carries `document_id` and `kept_open`; a script's are in its first result.
- `doc.recover` with `discard: true` as that first step deletes the recovery copy only when the tab
  stays open.
- At most 32 designs can be open. With 32 open, it is not run: save the design in front (a saved one
  is replaced), or close a design with `document.close` and `discard: true`. The same goes for
  `document.import`.
- As a later step, with unsaved changes in front at that point (the batch's own included), the step
  is not run: send it on its own, or as the first step. The same goes for a line run in the command
  search with `ui.intent`.
- In a page that embeds the app there are no tabs, so it is not run: save the design first, or close
  it with `document.close` and `discard: true`.

The command line and the headless MCP server hold one design: there a new design replaces it, and
`warning` in the reply says when unsaved changes were lost.

Plugin approvals (`plugin.install`'s `approve`, the Plugins page of Preferences) belong to the
plugin, not to a design: they are kept in the preferences and the plugins folder's grant store,
and every design tab runs the plugin with them. Opening a design in a new tab asks for no
approval again.

A program that puts one sheet in each tab runs, for each sheet: `file.new {"name": "Sheet 1",
"new_tab": true}`, then the plugin and `file.save_as`, which both act on the new design. A first
design that is still blank when the program starts (a freshly launched window has one) keeps its
tab; `document.close` closes it when it is not wanted.

### View windows

Run these commands through `engine.execute` with the following parameter objects. Window ids
belong to the active design. The main window has id `0`.

| Command | Parameters | Result |
| --- | --- | --- |
| `tab.view.move_to_window` | `view` (required, from `tab.view.list`), `window?` (a window id or `"new"`, default `"new"`). An existing window accepts `index?` (zero-based insertion position, counted after removing the view for a reorder) or `placement?` (the tile placement used by `tab.view.beside`, for transfers between windows). A new window accepts `display?` (name or zero-based index), `x?`, `y?`, `w?`, `h?` (logical points), and `level?` (`"views_only"`) | `{view, window, created, from, closed_source, placement}` |
| `tab.window.list` | `{}` | `{windows: [{id, level, views, active, layout, display, placement, tool_window}]}` |
| `tab.window.focus` | `{window}` | `{window}` |
| `tab.window.close` | `{window}` (a pop-out id) | `{returned}`, the ids returned to the main strip in order |
| `tab.view.activate` | `id` or zero-based `index`, and optional `window` | The active view id and the supplied window id |
| `tab.view.open` | `kind?`, `subject?`, `reuse?`, `window?` | The view id and the checked request |
| `tab.view.layout` | `layout` (`single\|side_by_side\|stacked\|large_and_two\|grid`), `window?` | The layout and the number of visible views |
| `tab.view.beside` | `id?`, `edge?` or `placement?`, `window?` | The view id, position, and number of visible views |

View commands with an omitted window target use the last focused window of the active design.
They use the main window when no window has focus. An explicit window id targets that window.

A placement is `{x, y, w, h, maximised, fullscreen}` or `null`. Positions are relative to the
requested display. A pop-out opens as Views only. A move to the window that already holds the view
returns its current placement without moving it. Moving the last view out of a pop-out closes that
window and sets `closed_source`. Closing a pop-out directly returns its live views to the main
window. Window changes leave the design and its undo history untouched. A design can have eight
pop-outs. Opening a ninth returns `too_many_windows`. Trying to move the last main-window view
returns `last_view_of_main_window`. Closing window `0` returns `cannot_close_main_window`, and renaming it returns
`cannot_rename_main_window`. The window options commands return `main_window_has_no_options` for window `0` and
`no_pop_out_window` when no window is given and none has focus. Invalid ids
return `no_such_view` or `no_such_window` (`window_not_found` for the options commands), and invalid geometry returns `bad_geometry`.
A browser host returns `windows_unavailable` when asked to open a native window.
A headless tab host reports its virtual windows with `display: null`.

`document.export`, `document.import` and `document.saved` are control methods, not commands: they
act on the app's open design rather than on an engine session, and they are not among the methods
the agent chat may use.

### Driving a joint interactively

Keep one authenticated desktop control connection open for all requests of a movement.
Get the active `document_id` from `document.revision` and the numeric joint ID from
`joint.inspect`. The optional `index` selects one coordinate and defaults to zero.

| `control.joint_drive` params | Result |
|---|---|
| `{action: "begin", document_id, joint, index?}` | `{movement}`, the ID for this movement |
| `{action: "update", movement, value}` | The `joint.drive` result, with the values the joint reached and any stop |
| `{action: "finish", movement}` | `{changed}`, true when the final pose became an Undo step |
| `{action: "cancel", movement}` | `{cancelled: true}` |

Each update previews an absolute value in degrees or millimetres, solving from the pose at
Begin. Joint limits, motion links, contact and loop stops use the ordinary `joint.drive` solver.
A failed update leaves the last successful preview available. Wait for the reply before sending
another request. The design and `design.changed` follow the committed pose. Read back an update
in its reply.

Finish keeps the last successful pose as one edit. Undo restores the starting pose, including
joints moved by its couplings. If there was no change, Finish keeps the existing Undo and Redo
history. Another edit keeps its own history and discards any pending movement. A selection
change, a local editing tool or dialog, leaving the design tab, and Cancel also discard the
preview. The movement ID expires. Closing the connection without sending Finish discards the
preview. A Finish already running can still commit. Reconnect with a fresh Begin.

### Reading the solved joint pose

A client that follows a joint while someone adjusts Drive Joints or drags a part along its
joints asks `control.joint_pose`. The reply says what the preview shows: the joints it posed and
the values the solver reached.

```text
{"id":1,"method":"control.joint_pose","token":"…"}
→ {"id":1,"ok":true,"result":{"document_id":"18f3a0c2d4e5b6a7-1","revision":3,"busy":false,"error":null,"pose":{"source":"joint.drive","generation":2,"joints":[{"joint":1,"name":"Hinge","values":[{"name":"angle","value":90.0,"unit":"deg","limits":[0.0,90.0]}]}]}}}
```

- `document_id` and `revision` are the active design's, as `document.revision` gives them.
- `busy` is true while a newer preview is computing. The pose is then the one on show: the last
  that finished, with its own generation.
- `error` says why the current inputs make no preview (null when there is none).
- `pose` is null when no solved joint preview is up. Otherwise:
  - `source` is what posed it: the command that opened the preview (`joint.drive` for Drive
    Joints, `control.joint_drive` for a movement over this channel, `joint.reach` for a part
    dragged along its joints).
  - `generation` counts the completed poses across all these sources. It moves when a new
    completed pose is shown, and is not the design's revision.
  - `joints` are the joints the preview posed: the ones it drove and the ones it moved with
    them (a motion link's follower, a joint a closed loop moved). Each gives its id, its name
    and its values, as `joint.inspect` and `joint.drive` give them (`deg` for an angle, `mm` for
    a distance, rounded for reading).

The pose is read, not computed: it is the state the viewport shows, so reading it changes
nothing in the design, its history, its dirty state or its revision. A preview that poses no
joint leaves no pose. Cancelling the movement, closing the dialog, switching design and
changing the design all drop it.

A native drag reports its completed CPU pose after the drag's existing solve. Reading does not
advance the drag. Release clears the preview and keeps the drag's one Undo step; Escape clears
it without applying it. A drag that already writes each frame to the design (for example, with
uncaptured moves present) has no scratch pose: use the committed joint queries for those frames.

### Following the design

A program that follows the open design (a renderer kept in step, a live link) asks
`document.revision`, which only reads and does not wait behind design changes (a slow command
computing, a file loading, the agent cursor acting one out), and exports only when the answer
changes (#6646):

```text
{"id":1,"method":"document.revision","token":"…"}
→ {"id":1,"ok":true,"result":{"document_id":"18f3a0c2d4e5b6a7-1","revision":3}}
```

- `document_id` names the active design (its tab) while it stays open, through edits, saves and
  renames. Two open designs have different ids even with the same name, and each design started
  or opened gets a new one, also one opened or started in the same tab. Ids of one run never
  match those of another. Treat it as an opaque string.
- `revision` moves whenever the design changes: an edit, a parameter, undo or redo, a design
  opened or started, what is hidden or shown (saved with the design), a component moved and not
  captured yet. It stays the same for reads, a selection, a camera move, a section or an analysis
  view. Revisions come from one counter for the whole run, so a revision never names two
  states, and it never goes back: changes undone before the next ask that end where the design
  was need no new one (its revision still names that design).

Switching tabs changes `document_id`; back on a tab its revision is the one it had, if nothing
changed it meanwhile. Compare both values, and export when either differs from the last
answer. The same answer comes from `engine.execute` `document.revision` (and so from scripts and
MCP `execute`), which waits its turn behind design changes like any command.

`engine.execute` with `view.status_items` and `{}` reads the persistent viewport effects without
evaluating the model or changing the design, undo history or view revision. It returns
`{items: [...]}` in oldest activation order. Each item contains a stable slot `id`
(`surface_analysis`, `section`, or the legacy independent `continuity`), `kind`, source `command`, structured `setting`, `has_key`
and a `clear: {command, params}` request that can be executed unchanged. Settings retain numbers:
lengths use millimetres, Draft's `angle_deg` uses degrees, directions are normalised, and
Continuity's `edge_count` counts the seams currently kept for shading. Section's slot is there
while a section plane is on show: its `setting` is the first plane on show (`origin_mm`,
`normal`) and the section's `hatch`; with every plane hidden, the Analysis folder hidden, or the
section undone away it gives up the slot, and its `clear` takes every plane out. Labels and units are
formatted by clients. `engine.describe {command: "view.status_items"}` exposes both schemas.

By default, surface analyses, including Continuity, share one slot; successful replacement keeps that
slot's position and ends the previous analysis. Section stacks independently. Clearing and
re-enabling a slot makes it newest. Ordering metadata belongs only to the running session;
effects and ordering are not saved in the design. Existing analysis clear semantics apply:
any surface-shading command with `{clear: true}` clears the active surface shading, whereas
Continuity clears its seam records. Section clear never clears an analysis.

The standard **Graphics → Viewport → Use a single surface analysis** preference is
`single_surface_analysis` (default `true`). `ui.prefs {"single_surface_analysis": false}` restores
the legacy behavior: surface shading and Continuity remain independently active and clearable,
and `view.status_items` faithfully lists both, using a separate stable `continuity` ID. Together
with Section there are at most three slots. Turning the preference back on keeps the last
successfully started or changed analysis at the oldest analysis-group position beside Section.
Queries never normalize state. Graphics Restore page defaults restores `true`; other page resets
leave it alone. It applies immediately to all open designs without document edits or undo.
Cancel restores the opening preference value, but does not restart an analysis already stopped
by switching to single mode. Run that analysis again to restore coexistence after cancelling.
Successful Continuity measurements with no seams create no item: legacy mode keeps existing
surface shading; single mode ends the previous analysis as for other successful replacements.

Headless SDK clients use `Session::set_single_surface_analysis(bool)` and
`Session::single_surface_analysis()`. Configuration survives scratch/new/open session lifecycle;
effects and chronology still follow their existing transient lifecycle. The policy is an
application preference/session setting, never saved design-format data. Policy changes update
the view revision only when visible effects or their declarations change.

A client need not ask again and again: after `control.subscribe` on its connection, the app
sends it a line whenever the active design changes (#6985), and an event when a design opens,
closes or is saved (#21184):

```text
{"id":1,"method":"control.subscribe","token":"…"}
→ {"id":1,"ok":true,"result":{"document_id":"18f3a0c2d4e5b6a7-1","revision":3}}
{"event":"design.opened","params":{"document_id":"18f3a0c2d4e5b6a7-2","path":"/work/Bracket.solidcraft","read_only":false}}
{"event":"design.saved","params":{"document_id":"18f3a0c2d4e5b6a7-2","path":"/work/Bracket.solidcraft","previous_path":null,"disk":{"len":5120,"modified_ns":"1763900000000000000"}}}
{"event":"design.changed","params":{"document_id":"18f3a0c2d4e5b6a7-2","revision":4}}
```

- The reply is what `document.revision` answers then (and, like it, does not wait behind design
  changes); no event comes before it. From there on, each `design.changed` line carries what
  `document.revision` would answer, sent when its `document_id` or `revision` differs from the
  last one this connection was told: an edit, undo or redo, a design opened or started, a tab
  switched.
- Lines are coalesced, not sent per frame: at most about ten a second, and changes made faster
  (a parameter dragged) are followed by one line with the latest. Once the design stops
  changing, the last line names it as it is.
- While a sketch drag is open, each `design.changed` line also has `"in_progress": true` (#25965).
  A drag is open from its first `sketch.drag` frame with `live: true` until `sketch.drag_end`.
  A drag in the window and one sent over the channel both count. Another command that changes
  the design also ends the drag. During a drag, the features after the sketch are as last
  evaluated. When the drag ends, the app evaluates the model and sends one more line without
  `in_progress`, even when `revision` did not move. Act on that line to act on finished edits only.
  A client that ignores `in_progress` gets the same lines, plus that last one. The
  `control.subscribe` reply also has `"in_progress": true` when it comes during a drag.
- An event has `event` and `params` and no `id`; every reply still has its request's `id`. Each
  event is a whole line of its own, between replies, never inside one. Ignore events you don't
  know.
- Only connections that subscribed get events, until they close (or shut their sending side). A
  second `control.subscribe` on a subscribed connection is refused with `already subscribed`;
  ask `document.revision` for the design now. A `control.subscribe` that timed out or failed did
  not subscribe the connection: send it again.
- `design.opened` has `{document_id, path, read_only}`. It is sent when a design's id joins the
  open tabs: a second tab, a recovered design, a design started in place of a blank. `path` is
  null for a design with no file yet. `design.closed` has `{document_id, path}`, sent when an id
  leaves the open tabs, with the path it last had. A design swapped in place reports a close for
  the old id and an open for the new one. Opening a file that is already open only switches tabs,
  so nothing is sent.
- `design.saved` has `{document_id, path, previous_path, disk}`. It is sent when a save of the
  design file finishes successfully: Save, Save As, Save a Copy (the tab moves to the copy), and
  `file.save` or `file.save_as` from any caller. `previous_path` is the file the design had before
  the save when the path changed, and null otherwise (a first save of an untitled design, or a save
  to the same file). `disk` is `{len, modified_ns}`, with `modified_ns` as a decimal string, and
  null when there is no file stamp.
- These events are one-off, in order, and never combined: each is a line of its own. The opened,
  closed and saved events from a moment come before the `design.changed` line for it. Only
  `design.changed` is coalesced.
- A client can get an event for a state it has already read, but it never misses one, except as
  the next point says. So it subscribes first, then reads `ui.documents` for its starting point.
  No event comes before the subscribe reply.
- The open designs are compared after each request, before each save is reported, and at the end
  of each frame, so a design's `design.opened` always comes before its `design.saved`. A design
  that the steps of one `engine.script` or `engine.batch` open and close again without saving it
  gives no event. A rolled-back batch that saved nothing sends none. One that saved a file reports
  the saved design as opened, saved and closed, since the file was written, and a design it
  replaced as closed and opened again.
- A connection more than 256 events behind is sent `{"event":"events.dropped","params":{"count":N}}`
  before the events it still gets. The client then reads `ui.documents` again to catch up.
- Nothing sends these events for autosave or recovery files, exports, `document.saved` (which
  writes no file), or quitting the app, which closes the connection instead.

A client that keeps its own copy of the design can ask which features changed, so that it reads
only those (#25222). It subscribes with `{"changes": true}`, and each of its `design.changed`
lines then also carries `changes`:

```text
{"id":1,"method":"control.subscribe","params":{"changes":true},"token":"…"}
→ {"id":1,"ok":true,"result":{"document_id":"18f3a0c2d4e5b6a7-1","revision":3}}
{"event":"design.changed","params":{"document_id":"18f3a0c2d4e5b6a7-1","revision":4,"changes":{"since":3,"features":{"created":[{"id":12,"component":3}],"changed":[{"id":7,"component":0}],"deleted":[{"id":9,"component":3}]}}}}
```

- `since` is the revision the changes are counted from: the last one this connection was told
  of.
- `features` holds three lists: `created`, `changed` and `deleted`. Created and changed are in
  timeline order, deleted in the order the features had. Read each named feature with
  `timeline.inspect`. Its `definition` holds the fields `timeline.edit` can change. Its
  `pick_names` holds the names the feature follows its picked edges and faces by: `edge_names`,
  `edge_refs` and `face_names`, as the design file stores them. A key is left out when the
  feature stores none of that kind, and `pick_names` is left out when the feature stores none.
  Its `design_units` is the unit in which a length typed as arithmetic without a unit, such as
  `1/4`, is read.
- `timeline.inspect` also gives `created_bodies`, `changed_bodies` and `removed_bodies`: the
  bodies the feature made, changed and removed. They come from the model just before the
  feature and just after it, so a join with no `targets` names the one body it joined. They are
  left out when the feature is rolled back, suppressed or fails.
- To read several features in one call, give `timeline.inspect` a list of feature ids as
  `features`, or `"all"` for every feature in timeline order. The reply is
  `{document_id, revision, features, missing}`. `document_id` and `revision` are the ones
  `document.revision` gives, read in the same call, so every feature in the reply comes from that
  revision. Each item in `features` is what `timeline.inspect {feature}` gives for that feature,
  plus `component`: the id of the feature's component, 0 for the root. `missing` lists the ids
  that name no feature, such as a feature deleted since; the call does not fail for them.
  `features` takes ids only, not names, because a name is looked up in the active component.
  It takes up to 10000 ids, and it is not given together with `feature` or `group`.

  ```text
  {"id":2,"method":"engine.execute","params":{"command":"timeline.inspect","params":{"features":[7,9]}},"token":"…"}
  → {"id":2,"ok":true,"result":{"document_id":"18f3a0c2d4e5b6a7-1","revision":4,"features":[{"id":7,"component":0,"name":"Extrude1","type":"extrude",…}],"missing":[9]}}
  ```
- Each entry is `{id, component}`. `component` is the id of the component the feature is in, 0
  for the root. A deleted feature carries the component it was in.
- A feature is changed when its definition changed, or a parameter value it reads. A feature
  moved to another component is changed, and carries its new component. A feature that only
  rebuilds, because a feature before it changed, is not listed. Neither is a feature that only
  moved in the timeline, nor a move of the rollback marker.
- A line may carry three empty lists: the design changed in a way no feature definition shows,
  such as what is shown or hidden.
- `features` is the only kind of change in `changes` for now. Later versions may add other kinds
  beside it. A client must ignore a kind it does not know.
- `changes` is null when the app does not know the changes: the line names another design (a
  tab switched or a design opened), or the connection fell more than 64 revisions behind. The
  client then reads the design again, for example with `document.export`.
- An app older than this sends no `changes`, whatever the client asked. A connection that did
  not ask gets the lines as before.

### Example: driving a hinge and reading its angle (#17909)

A local tool can set a joint's value and read it back, including after someone moves the joint
in the window. This example uses the repository's hinge fixture,
`apps/solidcraft-cli/tests/corpus/joints-hinge.solidcraft`. It has two leaves, `LeafA` (grounded)
and `LeafB`, joined by a revolute joint named `Hinge`. Open the fixture by its full path (the first
request carries the connection's [token](#token)), then give the hinge limits of 0 to 90°:

```text
{"id":1,"method":"engine.execute","params":{"command":"doc.open","params":{"path":"/path/to/solidcraft/apps/solidcraft-cli/tests/corpus/joints-hinge.solidcraft"}},"token":"…"}
{"id":2,"method":"engine.execute","params":{"command":"joint.limits","params":{"joint":"Hinge","min":0,"max":90}}}
```

To be told when the angle changes, subscribe first. Every change to the design, such as a drive
from this tool or OK in Drive Joints in the window, is then followed by a `design.changed` line:

```text
{"id":3,"method":"control.subscribe"}
→ {"id":3,"ok":true,"result":{"document_id":"…","revision":7}}
```

Drive the hinge with `joint.drive`. `value` is in degrees, or it can be an expression such as
`"45 deg"`. `quiet: true` leaves out the solver's degrees-of-freedom report. The reply gives the
value the joint ended at:

```text
{"id":4,"method":"engine.execute","params":{"command":"joint.drive","params":{"joint":"Hinge","value":45,"quiet":true}}}
→ {"id":4,"ok":true,"result":{"joint":1,"moved":true,"values":[{"name":"angle","value":45.0,"unit":"deg","limits":[0.0,90.0]}],"requested":[{"name":"angle","value":45.0,"unit":"deg","limits":[0.0,90.0]}],"stopped_by_contact":null,"stopped_by_loop":null,"conflicts":[],"errors":[]}}
{"event":"design.changed","params":{"document_id":"…","revision":8}}
```

A value outside the limits is clamped to them. `held` then says which value ended up somewhere
other than requested, and why:

```text
{"id":5,"method":"engine.execute","params":{"command":"joint.drive","params":{"joint":"Hinge","value":120,"quiet":true}}}
→ {"id":5,"ok":true,"result":{"joint":1,"moved":true,"values":[{"name":"angle","value":90.0,"unit":"deg","limits":[0.0,90.0]}],"requested":[{"name":"angle","value":120.0,"unit":"deg","limits":[0.0,90.0]}],"held":[{"name":"angle","requested":120.0,"value":90.0,"unit":"deg","why":"angle is held to its limits, 0 to 90 deg"}],"stopped_by_contact":null,"stopped_by_loop":null,"conflicts":[],"errors":[]}}
```

`joint.inspect` only reads the design, so it adds no undo step. Use it to read the angle at any
time, for example after a `design.changed` line. The joint's `values` hold the angle (other fields
left out here):

```text
{"id":6,"method":"engine.execute","params":{"command":"joint.inspect","params":{"joint":"Hinge"}}}
→ {"id":6,"ok":true,"result":{"joints":[{"id":1,"name":"Hinge","type":"revolute","dofs":["angle"],"values":[{"name":"angle","value":90.0,"unit":"deg","limits":[0.0,90.0]}],…}]}}
```

While Drive Joints is open in the window, its preview does not change the design. `joint.inspect`
still reads the last value set, and no event is sent until the dialog's OK stores the new angle.
The joint id `1` comes from the fixture. The revisions are only examples.

### Slow commands and the window (#1989)

With the preference **Preferences > AI > Keep the window responsive while agents run commands**
on (the default; `ui.prefs {"agent_off_thread": false}` turns it off), a design change in the desktop app
that takes longer than about 150 ms (an `engine.execute` of a
modelling command, an `engine.batch` of them) computes off the window thread, so the window keeps
drawing and answering while it runs:
- The command is evaluated ahead on a copy of the design, which also makes the display meshes of
  the bodies it ends with. Then it runs for real on the window thread, reusing every feature the
  evaluation computed (kept for it, whatever the bounded evaluation cache dropped meanwhile), so
  the window waits only for the bookkeeping. Its reply, undo step, autosave and crash journal are
  the same as before. With the agent cursor shown, the evaluation runs while the pointer glides
  to the button, and the pointer waits there until it is done.
- Meanwhile `ui.*` requests, `document.inspect` and `engine.commands` are answered at once
  (inspection shows the design as it was), also while the agent cursor acts a command out. Later
  design changes, from any connection, wait their turn and run in the order they arrived.
- A person's edit made meanwhile goes first. The agent's command is then computed again for the
  design as it is and lands after that edit, never in the middle of it. If the design was replaced
  (another tab made active, a new file opened, its tab closed), the request fails at once with
  `… the design was replaced … nothing was applied`, and the requests behind it go on.
- A row of the operations panel in the view's bottom-right corner names the command, with how
  many of a batch's steps are done (hover it for the steps still to come) and a red X (with
  **Preferences > Layout > Show operations in the view** off, a chip with **Stop** instead;
  `ui.operations` lists and cancels the rows). Each design change waiting behind it is a row of
  its own, numbered by its place in the queue (1 runs next), whose X cancels just that one; the
  panel shows the first 4 and one "N more waiting" row whose X cancels the rest, while
  `ui.operations` lists every one of them, each cancellable by its own `key`.
  The X answers `{"ok": false, "stopped": true, "error": "stopped: …; nothing was applied"}` and
  the requests waiting behind it go on. The computation stops before its next feature or boolean,
  in the background. The agent can do the same for its own request with `control.cancel` (above).
- `file.export` and `file.save_mesh` change nothing in the design. They run on a copy of the
  design as it was when they were asked for, and nothing waits behind them.
- In the native desktop host, `engine.execute` (or `command`) of
  `form.prototype.validate` runs the canonical read-only Form CAD checker on a prepared,
  immutable source, independently of `agent_off_thread`. It copies no editing session,
  preview mesh or history when the request arrives. A ready source is pinned immediately;
  its answer may arrive after later edits, without changing them. If its source is still
  preparing, the request waits and fails if that source or document changes before it can
  be pinned. Preparation failures are reported, including when display fitting is disabled
  or has failed. Explicit command tolerance remains independent of GUI fit settings.
  At most four answer jobs run at once, with at most 256 Form checks awaiting preparation
  or a free slot. Saturation and worker-start failure never run the check synchronously.
  A cancelled chat receives one cancellation reply; its active check drains before its
  slot is reused. Folder scope and parameter-check level/echo apply as for the command run
  directly. Existing ingress file/design-switch barriers still apply.
  In a native host, send this check as a separate `engine.execute` request.
  Batches and scripts containing it are refused before their first step runs.
- Batches with `timings` or `profile` compute no design change ahead, so the times they report
  measure the real work. A reading a batch starts with may be answered on a copy beside the
  window; its row gives its time there, and `total_ms` includes it.

A file being opened or inserted (from the window or the control channel) holds the agent's
design changes the same way until it is in, so an agent's `doc.open` and the edits after it go
in that order. The person at the window can go on working meanwhile: the file is a row of the
operations panel, and its result lands after their edits (`ui.prefs {"file_operations_wait":
true}` brings back the card over the design that makes everything wait for the file).

On the desktop, a direct `engine.execute` of `drawing.export` uses the file operation worker
for both a file and an SVG or DXF returned in the reply. Its operation can be cancelled from
the window or with `ui.operations`.

Timeouts and `control.pending` work as described above. A slow command is still answered when it
is done, from a later frame. With the preference off, modelling commands run on the window
thread; the native read-query exceptions above remain asynchronous. Headless hosts and browser
programmatic calls keep direct command execution. The browser's interactive **Check Form CAD**
action runs in a dedicated worker for bounded independent Forms. The desktop app supports
checks that need the surrounding design or exceed the browser worker's limits.

Product images use `render.preflight/start/status/cancel/export` through `engine.execute`.
Keep the returned session-scoped job ID for subsequent calls; status does not block or
render. See [render jobs](render-jobs.md) for capture, cancellation and export semantics.

Form panel **Extrude Faces** and **Extrude Edges** actions interpret their distance
as a displacement of the original evaluated cap or rim points, matching Shift-drag
(`form.prototype.extrude_drag` with `surface: true`). They remain one-shot actions:
native preparation runs on the existing Form command worker, then one qualified
result creates one Undo checkpoint. No Apply/Cancel tool preview is opened. Failure
or discarded work retains the source, selection and pivot; accepted work clears
the selection as before. Programmatic `form.prototype.topology` extrusion and
`form.prototype.extrude_drag` with omitted or false `surface` keep their raw-control
semantics.

`form.refined_weld` takes `features: [first, second]` and an optional
`name`. Supply `edges: [[a,b],[c,d]]` to specify corresponding rim sides,
or omit `edges` to match the only opening on each Form automatically.
Both sources must be saved, independently editable
refined Forms with one already coincident free rim each, in the same direct
component frame. The command builds one qualified Stitch feature and keeps both
upstream Form features. Each rim side must correspond to one complete native
coedge. The joined body uses the first body's name and preserves both sources'
qualified face names. Edit either source with `form.edit`. Finish refuses an
edit that would break an active seam, including after the timeline marker.
`form.refined_weld.remove` takes the seam `feature` ID, checks named downstream
dependencies and restores the two source bodies. Each successful call is one
document Undo action. Ordinary `surface.stitch` retains its existing behavior.


While an interactive native file picker is open, `ui.inspect` reports `file_picker_busy: true`.
Engine commands, `ui.file` and `ui.home` requests wait for its answer; window resizing,
inspection and screenshots remain available.

Every `sketch.*` command that changes a sketch adds `created: {points, curves, constraints,
dimensions}` to its result (and `wires` for 3D curves): the ids of what it added, in creation
order, next to whatever else the command returns (`curves`, `sides`, `corners`…). Sketch ids are
stable and never reused, even after a delete (`l1`, `l2`, then `l3` once `l2` is gone; only undo
rolls the numbering back with the design), so they can go straight into later commands:

```text
{"id":7,"method":"engine.execute","params":{"command":"sketch.line","params":{"points":[[0,0],[40,0]]}}}
→ {"curves":["l1"],"created":{"points":["l1.start","l1.end"],"curves":["l1"],"constraints":["k1"],"dimensions":[]},…}
{"id":8,"method":"engine.execute","params":{"command":"sketch.dimension","params":{"entities":["l1"],"value":50}}}
```

The ids of features, components, occurrences, joints and the design's other numbered items work
the other way. While a design is open, it never gives one of these ids twice, not even after an
undo. After an undo, a rolled-back batch, a restored checkpoint or a cancelled sketch, the next
new item takes a new id. Redo brings an item back with the id it had. A design saved right after
an undo and opened again can give an undone item's id again.

A bare numeric `value` given to `sketch.dimension` (from the control channel, scripts or MCP) is
read in the design's units, exactly as if it were typed into the dimension box: in an inch design
`"value": 2` makes the line 2 in (50.8 mm) long. Point coordinates stay in millimetres. To pin a
unit regardless of the design, pass an expression with one: `"value": "50 mm"` or
`"value": "0.5 in"`. Angles are degrees unless the expression says otherwise.

Any expression parameter of any command can also define a user parameter as it sets the value:
`"distance": "depth = 15"` adds `depth` (15, read as the bare value would be) and stores `depth`
in the input, in the same undo step. The reply names it in `defined` and lists every definition
in `definitions: [{name, expression, unit}]`; a taken or reserved name fails the command and
changes nothing. `parameters.change` with `"expression": "height = 12"` renames the parameter it
changes instead (see the parameters guide).

The viewport also shows an X/Y/Z-aligned dimension chain between the endpoints of the
currently shown distance (centre, minimum or maximum), with each world-axis distance
labelled separately as an absolute value (including zero).
It uses the design's units and length precision, independently of the view or sketch plane.
Preferences → Graphics → **Show X/Y/Z distances** controls these extra lines and
labels (default on, saved between runs). Set `ui.prefs {"measure_axis_distances": false}`
to hide them while keeping the total distance and the dialog's ΔX/ΔY/ΔZ values. These
overlays remain visible until Measure closes. While the pointer is on the ΔX, ΔY or ΔZ row
of the dialog, only that axis's line and label are drawn beside the total distance.
Overlay handles `measure:label:x`, `measure:label:y` and `measure:label:z` identify the extra
labels; `prefs:measure_axis_distances` identifies the checkbox.
A `ui.drag` from `measure:label` or one of the axis labels moves that label (screen offset, kept
while the measured items stay the same; a double-click puts it back). It picks nothing and starts
no box selection.

With one whole circle picked (a round edge or a sketch circle), the dialog's ⌀ and R rows can be
chosen (`dialog:list:diameter`, `dialog:list:radius`). The chosen one is drawn on the circle: the
diameter across it, the radius from the centre to the rim, with its value at `measure:label`.
Choosing the row again hides it, and none is chosen at first.

The Measure panel's **Spacing of several holes** option (handle `measure:spacing`, off by default)
lets picks add up past two: three or more round edges or holes then measure as a row or a bolt
circle (`inspect.measure`'s `spacing`). The view draws each gap between neighbouring centres with
its length, handles `measure:gap:1`, `measure:gap:2`, … in order along the row (dragged as
`measure:label` is), and numbers each centre as the panel lists the items (`measure:item:N`).

A result the design can keep has a **Keep** button (#39287), handle `measure:keep:ROW`, with the
row's key: `distance`, or `center_distance`, `distance_mm` and `max` of a round pair, `angle`, and
`measure_item_I_K` for line K of picked item I (both from 0). The list of kept measurements below
has `dialog:list:kept_ID` to pick one and `measure:delete:kept_ID` to delete it; for the one picked
`measure:kept_name`, `measure:kept_rename` and `measure:kept_pick_again`, then `measure:kept_use`
and `measure:kept_cancel`. The buttons run the `measurement.*` commands
([kept-measurements.md](kept-measurements.md)).

## UI

| Method | Params | Notes |
|---|---|---|
| `ui.describe` | `module?`, `all?: false` | Returns the module frame, desktop host capabilities, module trees and translated strings. Set `all: true` to include registered hidden modules. |
| `ui.intent` | `{node,instance,act,phase}` or `{intents:[…]}` | Posts to the desktop intent queue. The reply carries the applying frame, one outcome per input in order and the effects returned for those inputs. |
| `ui.inspect` | — | UI state, pending file picker (`file_picker_busy`; compatibility alias `file_dialog_open`, no path), what is hidden (`visibility`: bodies, origin and construction items, sketches, joints (`hidden_joints`, joint ids), named joint origins (`hidden_joint_origins`, names); set it with the `browser.visibility` command; and what is drawn below 100% opacity (`opacity`); set that with `browser.opacity`), viewport rect, camera, the active tool (its command id), the open dialog (`dialog`, below, or else the "Recover unsaved design?" prompt shown after an unclean exit as `{kind: "recover_unsaved", title, designs: [{id, name, path, features, saved_at, autosaved}], actions: ["recover", "discard", "later"]}`, answered with `ui.recover`), the windows open beside the model (`windows`, each named by what opens it: the `ui.start` command `parameters.change`, `document.metadata`, `sketch.inspect`, `assembly.bom` or `material.properties.validate`, or the `ui.help` item `about`, `updates`, `shortcuts`, `crashes`, `report`, or `messages`), what is under the pointer (`hover`, in the form of a selection item: `{"type": "edge", "body", "index", "mid", "point"}`, or null), the status line (`status`: text and whether it is an error), renderer, timings, what the GPU drew last frame (`draw`: `draw_calls`, `triangles`, `line_segments`, `supersampled`, and `gpu`: the GPU time of the view's own render passes in a recent frame, `{span_us, slowest, slowest_us, passes, each}` (the span from the first pass's start to the last one's end, the longest pass by its label and its time, how many passes had valid timestamps, and `each`: every pass asked to be timed in order as `{pass, us}`: `us` is the pass's share of the span, from the end of the passes before it (or its own start, if later) to its end, as a tiled GPU starts a pass before the one before it has finished; null where the device gave no valid timestamps for it, as when a driver merges the pass into the one before it), only while the frame-rate readout (`show_frame_rate`) is on and the device has timestamp queries, else null; `draw` is null without a GPU), what the view has made and kept since the window opened (`view_work`, counts that only grow: `scenes_built` and `scenes_kept`, model scenes put together, and those left as they were because only notes or annotations changed; `bodies_built` and `bodies_kept`, bodies written into a block of the scene, and those taken over with their block; `parts_built` and `parts_kept`, parts drawn at each place they stand whose triangles were packed, and those at hand; `annotations_found` and `annotations_kept`, frames, datums and dimensions worked out on the model again, and those kept; and `late_pictures`, finished pictures of recent files thrown away because the file was saved or opened anew meanwhile; besides them `features_evaluated`, the features the model of the design in front has evaluated: it is another number in another tab and starts again when the design is computed from nothing, as by `timeline.compute_all`, so compare it only while neither happens) and the graphics `adapter`, live preview (`active`, `busy`, `error`, `ms`, bodies it stands in for), and in the Drawing workspace the sheet page (`sheet_page`, null without a drawing open): `drawing`, `sheet`, `size_mm`, `zoom` (1 is 100 %, true size), `points_per_mm`, `true_size_points_per_mm`, `visible_mm` ([x0, y0, x1, y1] on paper), `sheet_colour`, `paper` and `ink` as shown, the scene's `generation`, each view's state (`views`: `view`, `status`, `out_of_date`, `words`), the views that have no lines yet (`waiting_views`: they show Projecting… while they are worked out, or Needs update where `waiting_for_update` is true: a deferred drawing waits for `drawing.update`), `working`, what is under the pointer (`hover`: `object`, `kind`, `on_edge`, and `lit` when it is drawn in the accent colour, as a sketch shows what the pointer is over) and why the sheet is drawn coarser (`error`) |
| `ui.set` | any `UiState` field (`tab`, `perspective`, `showGrid`, `dark`, `layout`, `pickMode` (the selection mode `select.mode` sets: `faces`, `bodies`, `features`, `parts`, `components` or `sketch`; the older flags are each about one mode: `pickComponents: true` sets `parts`, `pickBodies: true` sets `bodies` (components first), and `false` goes back to `faces` from its own mode; any other value is refused; a `pickMode` beside them wins), …), and the browser's view of the design, saved with it: `showOrigin` (the Origin folder's eye), `showSketches` (the design's Sketches folder, `c0/sketches` in `hiddenFolders`), `hiddenBodies`, `hiddenOrigin`, `hiddenSketches`, `shownSketches`, `hiddenJoints`, `hiddenJointOrigins` (names), `hiddenFolders`, `hiddenProfiles`, `shownDims`, `lockedBodies` (whole lists; `browser.visibility` changes single items) | `dark: false` switches to the light theme; `layout: "floating"` (default) or `"compact"` (`"docked"` is also accepted) selects the transient shell layout without saving a preference. Scenarios use `{"call":"ui.set","params":{"layout":"docked"}}` |
| `ui.view` | `view`: `front`, `back`, `top`, `bottom`, `left`, `right`, `iso`, `home`, `fit`; `animate` (bool, default false: snap) | `home` goes to the design's own Home view when it keeps one (`view.set_home`), else to the iso view framing the model. On the drawing sheet page: `fit` and `home` show the whole sheet, `actual_size` shows it at 100 % (true size); other views are refused |
| `ui.camera` | `target?`: `[x, y, z]` (mm), `yaw?`, `pitch?`, `roll?` (radians), `distance?` (mm), `fov?`, `up?`, `frame?`; `fit?`: `true`, `false` or `[occurrence id or name…]` (`root`: the bodies outside every component) | the viewport's orbit camera: it looks at `target` from `distance` away; `yaw` 0 looks along +Y (from the front), `pitch` is the elevation (±π/2: straight down or up), `roll` turns the image. Fields given are set first (the others keep their values), then `fit` frames the listed occurrences (or everything), keeping the direction. The reply, passed back, sets the same view again, so a framing can be stored and replayed. `frame` is the design frame the angles are in (`{front, top}`, or null for none: the up axis); the reply always has it, so it replays to the same view after Set as Front / Top changed the design's frame. Angles given without `frame` are in the current frame; a `frame` that is not null or two principal world axes at right angles is refused. `fov` is the angle the view is drawn with: 0 (parallel) with Perspective view off or while a sketch is open, else `perspective_fov`; in Render, the Render camera's own. `fov` and `up` follow the perspective setting (`ui.set`), its angle (`ui.prefs {perspective_fov}`) and the up axis preference (`ui.prefs`) and can't change here; a refused field changes nothing |
| `ui.start` | `command`, `params?` | like a toolbar click: starts the sketch tool or dialog for the command. `params` sets what the dialog opens on, and nothing runs until OK: `joint.drive` takes `joint` (id or name of a joint that can move; without it, the joint picked in the browser, else the first drivable joint — Drive Joints filters out rigid, suppressed, and fully constrained 0-DOF joints, and opening on one shows why it has nothing to drive, with an Edit Joint or Edit Constraint button on rigid or constrained joints, handle `drive:edit_joint`) and `values` (numbers in degrees or millimetres, or expressions); `motion.study` takes `study` (id or name), which opens that study to edit and chart; `plugin.edit` takes `plugin`, `entry` and stored `params`, opening the normal plugin form with those values and picks and returning `plugin_form: {plugin, entry}` (see `docs/plugins.md`). `solid.extrude` and `solid.revolve` take `sketch` (id or name): what Extrude and Revolve on the sketch's menu do, the sketch's regions picked and the sketch shown while the dialog is open, even when an earlier feature uses it. For ordinary dialog start parameters, a command that takes no params is refused before it starts; a start parameter the dialog doesn't take is refused and the dialog closes. For `plugin.edit`, malformed opening requests are refused, but invalid stored values inside `params`, including picks that no longer resolve, stay in the open form as field errors for correction and keep Apply disabled. Replies what it opened: `tool`, `dialog` and `windows` as `ui.inspect` gives them, `status` (where a command that starts nothing says why), and `pending: true` when the start waits for the history to compute and opens on a later frame |
| `ui.click` | `x`, `y` (screen points), `button?`: left/right/middle, `shift?`, `ctrl?`, `double?` | real pointer input |
| `ui.move` | `x`, `y`, `shift?`, `alt?`, `ctrl?`, `cmd?` | pointer movement without a button; modifiers apply until the next synthetic move/click; a move with omitted modifiers releases them. With `nav: "touchpad"`, Shift pans and Alt/Option orbits. |
| `ui.drag` | `x0`, `y0`, `x1`, `y1`, `via?`, `button?`, `chord?`, `chord_tap?`, `shift?`, `ctrl?`, `steps?`, `hold?`, `hold_end?` | press, move, release; `via` is a list of `[x, y]` points passed through on the way (`steps` moves to each); a left drag on the model is a box selection (left to right: window, right to left: crossing), or with `lassoSelect` on (`ui.set`, the SELECT panel's Lasso) a freehand lasso that takes what is wholly inside it; with OpenSCAD navigation, plain left-drag on empty space orbits, Shift+left-drag box-selects, and drags starting on sketch geometry edit it; `hold` keeps the button down that many frames first (a right press-and-hold opens the marking menu, releasing over a direction picks it), `hold_end` that many frames at the end (a sketch drag shows its snap); `chord` names a second button (`left`, `right` or `middle`) held for the whole drag alongside the first, which under a preset with middle-drag chords does the chord's mode (NX: pan or zoom, CATIA: orbit); `chord_tap` presses and releases that button at once, which under CATIA switches the rest of the middle drag to zoom |
| `ui.menu` | `x?`, `y?`, `target?`, `close?`, `pen?` | with a point: open a context menu there as a right-click would (the viewport's marking menu, a browser menu with `target: {"type": "body", "name"} \| {"type": "sketch", "id"} \| {"type": "component", "id"}`, or a History bar feature's with `{"type": "timeline", "feature": id}`; on a drawing's sheet, the sheet's menu on the view, dimension or note there: Edit, Delete, the tools, Undo and Redo); a target the design doesn't have is refused (`no body \`Name\``); without: the open menu (`radial` and `items`: id, label, shortcut, enabled, icon, placeholder, and `children` for a row that opens a flyout; blank icons on headings/separators have `placeholder: false`). With `pen: true`, opening the viewport menu uses the pen wheel when enabled in Pen & Touch. The description includes `wheel: true` while the wheel is open. |
| `ui.icon_audit` | `reset?`, `stop?` | `reset: true` enables collection on the UI thread and clears previous requests; returns `{requested: [{name, master, placeholder}]}` sorted by requested id. Each read drains names collected since the previous read/reset. Collection stays enabled until `stop: true` (which returns pending names before disabling it). Includes aliases, variable/table ids and cached paints. |
| `ui.menuPick` | `item`: id or label | runs an item of the open menu or of any of its flyouts, as clicking it does; a row that only opens a flyout is refused |
| `ui.selectOther` | `x?`, `y?`, `pick?`, `add?`, `hover?`, `filter?`, `toggle_group?`, `close?` | Select Other: with a point, list compatible hidden and visible geometry under the pointer by default (what its ray passes through, and points and curves within click distance) (as holding the left button does; disable `select_other_hidden` for the original visible-only list); the popup fits the available window space and scrolls only for overflow; `pick`: select row `pick` (`add`: as Shift-click; with a dialog open, into its active input); `hover`: light a row up; `filter`: category key (`"sketch"`, `"faces"`, `"edges"`, `"vertices"`, `"bodies"`, `"construction"`, or `"all"`/`null`), applied only while the list shows its chips; `toggle_group`: collapse/expand a tree group key; without: the open list (`open`, `at`, `total`, `filter`, `grouped`, `filters`, `categories`, `visible_rows`, `groups`, `rows`). A list of one component is plain: `grouped` and `filters` (whether the category chips show) are true only when the rows span components. On a drawing sheet it lists the objects under the point; each row has `object` (its id), or `auto_mark` (`view`, `reference`) for an automatic center mark or line, in place of `sel` |
| `ui.rename` | `text?`, `commit?` (default true) | finishes the rename box a Rename item opened; a refused name is the error and the box stays open |
| `ui.selection` | | the selection, the open dialog's inputs, the hovered item, and the active sketch's drawn dimensions (`dimensions`: id and text centre, `dimension_selected`, `dimension_editing`), and finished sketches' dimensions shown in the model view (`shown_dimensions`: sketch, id and text centre; a double-click there edits the value) |
| `ui.worldToScreen` | `points`: `[[x, y, z]…]` world points | their screen points |
| `ui.triad` | | screen points of a clicked drawn 3D point's arrows (`x`, `y`, `z`, `plane`), there under the `sketch_move_classic` preference |
| `ui.sketchToScreen` | `points`: `[[x, y]…]` in active-sketch coordinates | their screen points (null when behind the camera) |
| `ui.dialogInput` | `index` | what clicking an input's Select chip does: picks go to that input |
| `ui.at` | `world: [x,y,z]` \| `sketch: [x,y]` \| `plane: "XY"` \| `axis: "Z"` \| `dimension: "d1"` (its value text) \| `handle: "arrow"` (a manipulator handle, see `scenario::publish_handle`) | the screen point (a scenario step's target; see `crates/ui-egui/src/scenario.rs`) |
| `ui.pick` | `pixels?: [[x,y]…]`, `rays?: [{origin, dir}…]`, `frame?: "window"\|"model"`, `width?`, `height?`, `edges?` (default true), `edge_px?` (default 6), `all?`, `include_ghosted?`, `bodies?: [names]` | read-only geometry under each pixel or ray (#6304): one entry per input, `null` where nothing is hit — body, face index, exact world `point` and outward `normal`, `depth`, `occurrence`/`component` for placed parts, `edge`/`vertex` within `edge_px` of a pixel, `section_cap: true` and the `section_plane` (its id in `inspect.section`) on a cut face. `window` pixels are physical pixels of a window screenshot; `model` pixels are pixels of a `ui.render` of `width`×`height` (default 960×600), without needing a window screenshot. Both pixel frames require the app's control channel; they are unavailable through `solidcraft-cli mcp --headless`. As `view.pick` through `engine.execute`/`engine.batch` when connected to the app. Without the app (`solidcraft-cli exec`, `run`, `mcp --headless`) the engine's `view.pick` answers `rays` (and `all`) with the same fields, decided on the bodies' exact faces, edges and vertices (`edge`/`vertex` name the one a ray passes through), and refuses `pixels`. `bodies` picks among those bodies only, in the app and headless alike (a name that is no body is refused, `[]` meets none). See `crates/ui-egui/src/view_pick.rs` and `crates/engine/src/cmd/view_pick.rs` |
| `ui.handles` | `prefix?` | the handles drawn last frame, `[{name, x, y}]`: toolbar buttons and drop-down items `toolbar:<command id>` (the button alone: `button:<command id>`; a drop-down row: `dropdown:<command id>`, highlighted `dropdown_hot:<command id>`, its ⋯ menu button `dropdown_more:<command id>`, a grid icon's pin `dropdown_pin:<command id>`; Customize Toolbar's check boxes `customize:<command id>`), ribbon tabs `tab:<name>` (MODEL, SURFACE, ASSEMBLE, INSERT, INSPECT, MANAGE, VIEW, SHEET METAL, WELDMENTS; contextual SKETCH; workspace RENDER), the toolbar menu button `ribbon:add_tab`, the hint when every tab is hidden `ribbon:tabs_hidden`, Preferences tab check boxes `prefs:toolbar_tab:<NAME>`, panel labels `panel:<tab>:<panel>` (also `ribbon:section:<TAB>:<SECTION>`), document overflow list `tab:overflow`, workspace column `ribbon:workspace`, command-search launcher `ribbon:search`, browser rows `row:<label>`, where each row's depth puts it `indent:<label>`, and fold arrows `fold:<label>` (a Section Analysis plane's row is `row:Section <id>` and its eye `eye:Section <id>`, by its `inspect.section` id, in every language), manipulator handles; signed-axis tips `axis_view:z`, `axis_view:-y`; the custom navigator's controls `navigator:control:home` (and other actions); Preferences navigator picker `prefs:navigator`, options `prefs:navigator:Signed axes` and `prefs:navigator:Custom`; in the Motion Study dialog, where the chart puts its first and last step `motion:chart_start` and `motion:chart_end`, the Check collisions button `motion:check` and each collision found `motion:collision:<n>`; with Placement handles on, the move marker of an open placement dialog `<tool>:position` and its ring `<tool>:rotate` (`rest`, `boss`, `snap_fit`, `emboss`; `primitive:position` for Box, Cylinder, Cone, Sphere, Torus and Coil, which have no ring); while the window of a base shape is open, the arrow of each size that is a plain number: `size:length`, `size:width`, `size:height`, `size:diameter`, `size:radius`, `size:top_diameter`, `size:top_radius`, `size:major`, `size:minor`, `size:top_x_min`, `size:top_x_max`, `size:top_z_min`, `size:top_z_max` or `size:pitch`; while the Hole window is open, the arrow or grip of each size that is a plain number or a parameter's name: `size:diameter`, `size:cb_diameter`, `size:cb_depth`, `size:cs_diameter` or `size:cs_angle`; while the window of a Circular Pattern is open, the grip of its total angle `pattern_angle`, and of a Pattern on Path, the mark of its spacing or distance `pattern_path`; with `hole_moves` on, a Single hole's markers `hole:<n>`; with Review on (`view.review`), Mark this `review:mark`, each pin `review:pin:<n>`, the list's rows `review:row:<n>`, filters `review:filter:<all|open|done|rejected>`, eye `review:eye` and close `review:close`, and the card's note `review:note`, `review:add`, `review:cancel`, `review:reply`, `review:send`, `review:go_there`, `review:select`, `review:screenshot`, `review:attach`, `review:resolve`, `review:reject`, `review:reopen` and `review:delete` |
| `ui.editFolder` | `folder` (id or name) | Edit Holes on a History folder that holds holes only: one Hole dialog, filled in from its first hole, whose OK gives every hole in the folder the fields changed there. Replies as `ui.start` does |
| `ui.editFeature` | `feature` (id or name) | what double-clicking a timeline item does: rolls back to it and opens its dialog filled in (sketches open in sketch mode). Items without an edit dialog show a status message naming their kind and saying there is nothing to edit; no command palette opens. Replies as `ui.start` does, with `dialog: null` for these items and the restored history `marker` |
| `ui.scroll` | `x`, `y`, `delta?`, `ctrl?`, `alt?`, `hold_modifiers?`, `unit?`: `point` \| `line` | wheel zoom at the cursor. `ctrl: true` replays a Ctrl+wheel pinch (Ctrl held and the wheel in points); `unit` selects the wheel unit and defaults to points with `ctrl` and lines without it. `delta` is in points either way. `alt: true` sends Alt with the wheel; `hold_modifiers: true` retains explicit modifiers across calls for a continuous gesture. Omitted/false releases them as before; `ui.move` with omitted modifiers releases a held gesture. Invalid units or coordinates outside the finite screen-coordinate range are rejected before queuing input |
| `ui.key` | `key` (egui key name, `Enter`, `Escape`…), `cmd?`, `ctrl?`, `shift?`, `alt?`, `pressed?` | By default, press and release, then release modifiers. With `pressed: true` or `false`, send only that edge; modifiers remain as given. `cmd` retains the legacy primary-modifier alias unless `ctrl` is explicit: `cmd:true, ctrl:false` sends physical Command, and both true sends Control+Command. `ui.move` can change modifiers between edges. |
| `ui.text` | `text` | typed text |
| `ui.screenshot` | `path?` | PNG of the window (needs a presented frame: a minimised or fully covered window answers at once with `hidden: true` and an error; use `ui.render`) |
| `ui.render` | `path`, `width?`, `height?`, `grid?`, `axes?`, `threads?`, `labels?`, `transparent?`, `supersample?`, `isolate?`, `hide?`, `opacity?`, `fit?` | Render of the model with the current camera (no window needed), drawn on the app's GPU device with the viewport's pipelines (the reply's `renderer`: `gpu`, or `gpu-software` on a software adapter) with the device's best anti-aliasing (on a hardware GPU up to 8x multisampling and 2x supersampling, whatever the window's Anti-aliasing setting; on a software adapter 4x multisampling; `supersample` 1 or 2 says how many times larger each way the GPU draws it before filtering it down, by default 2 on a hardware GPU and 1 on a software one), or by the CPU rasterizer in the web app and where the device cannot draw it (`renderer`: `cpu`, with a `warning`), in the window's theme (light or dark; `solidcraft-cli snapshot` keeps the light colours); cut by the section the viewport shows (`inspect.section`, an open Section Analysis dialog's preview, a sketch's Slice), with the cut face capped. The ground grid and the origin's axes are drawn as the window shows them (`ui.set` `showGrid` and `showOrigin`, `hiddenOrigin`); `grid` and `axes` (booleans) say otherwise for this render. The marks of [cosmetic threads](cosmetic-threads.md) are drawn; `threads: false` leaves them out of this render. With `labels: "bodies"`, the PNG includes callouts and the reply includes the same label information as the [MCP screenshot](mcp.md#body-labels-in-screenshots). With `transparent: true` the background is left out: clear pixels around the model, as `solidcraft-cli snapshot --transparent` (not together with `labels`). The reply's `width` and `height` are the pixels drawn; a side outside 16..8192 is drawn at the nearest limit and the reply's `warning` says so. `isolate`, `hide` and `opacity` show bodies differently in this picture only, drawn from a copy of the design ([MCP screenshot](mcp.md#showing-bodies-for-one-screenshot)). `fit: true` frames what this picture shows, looking the same way; the window's view stays as it is. |
| `ui.confirm` | `accept?`: bool | answers the Delete confirmation (shown when a delete takes other features with it or makes some fail); without `accept`, what it lists |
| `ui.messages` | `clear?`: `true` (empty the list), `open?`: bool (show or hide the Messages window) | every status message of this run, oldest first (the last 200; a message repeated in a row is one entry with a `count`): `messages` `[{text, error, at, count}]` (`at` in ms since the Unix epoch), and whether the window is `open` (#2763) |
| `ui.documents` | `action?`: `new`, `switch`, `close`, `close_all`, `close_others`, `duplicate` (opens a copy of tab `index`, or the shown one, right after it: "<name> copy", unsaved, same view; the tab menu's Duplicate, handle `tab_menu:ui.duplicateTab`), `move`, `quit`; `index?`; `from?`, `to?` (move); `save_indices?`: array of tab indices to tick in the grouped save prompt; `save_row?`, `discard_row?`: tab index to save or discard and close in that prompt; `force?` (close without asking); `ask?` (default true; `false` refuses a dirty `close` without opening a prompt); `answer?`: `save`, `dont_save`, `cancel` (answers "save changes?"); `open_elsewhere?`: `read_only`, `anyway`, `cancel` (answers "open elsewhere" for the first Open waiting); `changed_on_disk?`: `save_copy`, `overwrite`, `cancel` (answers "changed on disk" before a Save) | the open designs (tabs): names, unsaved flags, the drawing each has open (`drawing`: `{id, name}` or null), the active one, a pending "save changes?" prompt, `save_prompt` (null or rows with `index`, `name`, `path` (null if never saved), `selected`), whether a quit is asking, whether the active design is `read_only`, the Opens waiting for "open elsewhere" (`open_elsewhere`) and a waiting "changed on disk" (`changed_on_disk`) |
| `ui.operations` | `cancel?`: an operation's `key` | the operations under way, newest first, as the view's operations panel shows them: `key`, `label`, `steps` (`{done, total}` when the work counts them; `percent`: they are bytes, a file read or written), `queued`, `cancelling`, `cancellable`, `next` (on the row of an agent batch: the names of its steps still to come, at most 12, which the row shows as a tooltip); each design change held behind the agent's running one is a queued row of its own, which the X cancels (it is answered as cancelled and never runs); those that ended in the last minute (`finished`, newest first, at most 16): `key`, `label`, `outcome` (`done`, `failed` with its `error`, or `cancelled`) and `ms_ago` (one done within the app's wait was never under way, and isn't listed); and whether the panel is `shown`. With `cancel`: cancels that operation as its X does (its work stops at its next check and nothing of it is applied; operations queued behind it go on); a save stops unless it is already replacing its file, and leaves the file, its backup and the design's unsaved changes as they were (it then ends `cancelled`); an error when no such operation is under way or it can't be cancelled (an opened design's bodies being meshed) |
| `ui.file` | `path`; `insert?`: bool | starts an interactive background Open or Insert; poll `ui.inspect.file_busy` for completion; the window stays responsive |
| `ui.home` | `open?`: bool; `sample?`: index | the start page: show or hide it, open a built-in sample (once built); returns `open` and the recent designs |
| `ui.shortcut` | `command`, `key?`, `slot?`, `replace?` | a command's keys (`key`: the first, shown in menus; `keys`: all), or rebinds it: `key` becomes its only key, or with `slot` replaces its key there (one past the last adds a key, `""` there removes that key); `""` without `slot` clears them; key names are case-insensitive and modifiers are normalized (`shift+ctrl+t` becomes `Ctrl+Shift+T`); unknown and reserved keys are refused; two keys pressed one after the other are written with a space (`N C`, `Ctrl+K Ctrl+D`); a key another command uses is refused unless `replace`, and so is a key alone where a shortcut of two keys begins with it, and the other way round |
| `ui.help` | `item?`: `about`, `updates` (checks for updates and shows the result), `shortcuts` (read only), `report` (opens a report draft for review), `crashes` (the Crash Reports window), `docs` (the documentation in the browser), `messages` (the Messages window), `install_cli` (macOS: links `solidcraft-cli` into `/usr/local/bin`); another item is an error | the version, commit, build date and diagnostic text |
| `ui.prefs` | any of the [`ui.prefs` settings](#uiprefs-settings) below; also `open`, `button` and `stand_up` (listed there) | sets preferences (kept between runs), returns them all plus `dialog` (the open page or null), `apply_enabled` (whether the dialog's Apply has a change to keep), `dark`, `viewport_dark` (whether the 3D view is dark), `stand_up_offer` (the offered bodies, or null), `stand_up_note` (whether that offer is the note), `theme_followed`, `theme_follow_error`, `theme_option_defs`, `theme_option_values` and `theme_option_notices`, and `ignored` (the removed preferences the request named, when there are any). A setting that can't be taken is refused by name and the others are still set: the call then fails, and the error ends with "(the other settings were applied)". Nothing changes when none can be taken, or when the call also has `button: "restart_graphics"`, `stand_up`, `forget_stand_up`, `theme_import`, `theme_remove`, `theme_follow`, `theme_options` or `custom_themes` |
| `ui.capture` | `action?`: `capture`, `revert`, `cancel` | answers the Capture Position question (asked when a command starts or the design is saved while components were moved without capturing); without `action`, what waits |
| `ui.recover` | `action?`: `recover`, `discard`, `later`; `id?` (a design's `id`; default: the first one listed) | answers the "Recover unsaved design?" prompt as its buttons do: `recover` opens that design's last autosave (in the background; poll `ui.inspect.file_busy`; refused while the open design has unsaved changes), `discard` deletes it (`doc.recovery_discard`), `later` closes the prompt and keeps them all for the next launch; a non-string `id` is refused, and so is `recover` while 32 designs are open and the active design is not blank (the entry stays offered); returns the prompt as `ui.inspect` reports it (`dialog`, null when no designs remain) and `file_busy`. Without `action`, returns only the current `dialog` |
| `ui.window` | `action`: minimize, maximize, restore, toggle, close | what the title bar's caption buttons do (on Windows and Linux the application bar is the title bar); close asks about unsaved designs first |
| `ui.agent_cursor` | `show` (bool), `speed`: a number from 1 to 5 (times the normal speed) or `"instant"` (no animation: the command runs at once and the pointer jumps to where it acted), `follow_camera` (bool); all optional | the settings. While the cursor is shown, `engine.execute` first glides to the command's toolbar button and to each pick, then runs and replies; later requests wait their turn. The pointer shows the command's localized name, including commands inside a closed toolbar group; an animated batch names each command it visits. It also follows the pointer input sent with `ui.move`, `ui.click`, `ui.drag` and `ui.scroll`, as each event reaches the app, and a press leaves a ripple. `"animate": false` on a call skips it |
| `engine.execute` → `view.layout` | `mode`: `floating` or `compact` | Apply and save the workspace layout without opening a dialog, changing the design, resetting the camera or cancelling its active tool. General preferences expose the same choice; `ui.prefs {"layout":"compact"}` also saves it. |
| `engine.execute` → `ui.appBarReset` | `{}` → `{reset:true}` | Restore the default application bar layout with the current quick-access commands. Works without an open design, opens no dialog and preserves the community and Assistant visibility preferences. Also available as Reset App Bar in command search and through `ui.start`. Standalone headless sessions validate the request only. |
| `engine.execute` → `ui.appBarCustomize` | `{}` → `{available:true}` | Validate access to the application bar editor without opening a window or changing a design. Use an interactive `ui.start` to toggle Customize App Bar tray edit mode; also available in File, command search and the bar's context menu. The tray edits the saved item list live: drag to or along the bar, drag below it to hide, or use Default/Minimal/Full/Compact presets. Custom is derived from the saved list and changes nothing when clicked. Parts library (the documents button, `|||`) is movable and hideable; the repeatable Separator and Space tiles create unique saved objects. Default and Full restore the two saved dividers; Compact omits dividers. Minimal shows Start: Space, File, Separator, Save, Undo, Redo, Separator, Space; End: Space, Help, Settings. Its object ids are fresh; preset matching compares their kinds and positions, ignoring numeric suffixes. All neighbouring items, including the End stack and window buttons, share a four-point gap. Spaces are eleven points wide and have no line; their background is visible only while editing. Separators occupy one point normally and eleven while editing, with a centred line. Edit cards only paint into existing gaps, inflate by at most four points, and do not affect item positions or the thirty-four-point bar height. The only edit-mode layout change is separator width. Mode changes animate retained items unless the window was resized. File is movable and always shown. Done or Escape finishes; Escape during a drag cancels that drag. |
| `engine.execute` → `browser.expand_all` | `path?`: occurrence ids; `component?`: id; `folder?`: `bodies`\|`sketches`\|`construction`; `group?`: id; omit all for the whole tree | Open every Browser row under that scope, including folders that start closed (Origin, Named Views, Features). Default shortcut: `Alt+Shift+E`. Display only: not saved in the design, not an undo step. |
| `engine.execute` → `browser.expand_visible` | same | Open only visible Browser branches under that scope by eye state, and close hidden rows and non-visibility folders (Document Settings, Named Views, Features). Display only: not saved in the design, not an undo step. |
| `engine.execute` → `browser.collapse_all` | same | Close those rows. The row it starts from (the design row for the whole tree) stays open. Default shortcut: `Alt+Shift+C`. |
| `engine.execute` → `view.history_layout` | `width?`, `dock?`: `bottom`, `left`, `under_browser`, `browser`, `collapsed?` | Update the History panel in the shared layout without changing the design. `browser` shows features in the Browser in place of a separate panel. |
| `ui.agent_chat` | `features?`, `toolbar_button?`, `connect_at_start?` and `open_at_start?` (connect the agent started last, and open the panel, when SolidCraft starts; both off by default, never with `--control`), `instructions?` (the custom instructions every new chat's system note carries, Preferences → AI; at most 24000 characters are kept), `permissions?` (`ask`, `edits`, `all`), `add_agent?` ({`name`, `kind`: `acp`, `api` or `anthropic` (`api` is OpenAI-compatible, `anthropic` Anthropic-compatible), `command` or `base_url` + `model` + `request_timeout_s?` (seconds one model request may take, 300 by default, rounded and clamped to 30 to 86400), `allow_insecure_http?` (OpenAI-compatible endpoints only; false by default; explicitly permits sending the key over unencrypted HTTP to this endpoint, without opening a confirmation dialog), `openai_responses?` (defaults to false and selects Responses for kind `api`)}; no keys), `add_dialog?` (`installed`, `custom`, `api`, `anthropic`, or `false` to close), `edit_dialog?` (the id of an agent you added: the same dialog filled with what it holds, as its **Edit** button opens it; the key is never shown), `default_agent?`, `agent?` (the conversation's agent, by id), `mode?` (the agent's own mode), `provider?` (which provider's group the model picker opens first, when the models come from several), `model?` (one of its models, or see below), `open?`, `toggle?` (true: show or hide the panel as its button does, unfolding a folded one), `side?` (`left` or `right`), `minimized?`, `width?` (placement of the open shared Assistant), `popped?` (in its own window), `picker?`, `refresh?`, `connect?`, `stop?`, `attach?`: a file's path (a picture, a text file or a CAD file, for the next message; CAD files are imported at once; to a coding agent, any file or a folder, which goes by its path), `remove_file?` (index of a file on the next message), `send?`: text (files alone make a message too), `send_input?` (true: send what is in the message box, as Enter does), `attach_view?`, `attach_selection?`, `pick?` (true: open the context picker), `pick_at?` (with `pick`: the character of the message box its pill goes to; the end by default), `permission?`: an option id or `"cancel"` (the newest question of the agent's own), `approve?`: true, false or `"always"` (the oldest request held for Allow/Deny), `cancel?` (Stop: the queue stays), `send_now?` (stop the running step, then send the queued messages), `remove_pending?` (index), `new_chat?` (clear the chat, new session), `undo?` (the last message's changes) | the chat's state: `features`, `agents` (found and added), `currentAgent`, `state` (off, starting, ready, busy, auth, exited, failed: the agent never got ready, and Connect reads Retry), `connectAtStart`, `openAtStart`, `instructions`, `lastAgent` (the agent started last), `popped`, `window` (its place and size), `agent`, `modes`, `mode`, `models`, `model`, `modelWarning` (the model capability warning text, or `null` when unknown or tool support is reported; checked asynchronously and never blocks sending), `turnWarning` (the latest completed turn's no-tool notice, otherwise `null`; cleared on the next turn or new chat), `providers` (`name` and `count` of each, empty with one provider), `provider` (the one listed), `authMethods`, `toolsPort`, `pid`, `waiting`, `turn`, `pending` (queued messages, with their `files`), `input` (the message box's text, picks as `«n: …»` marks), `pills` (what the marks in the box stand for), `picked` (the same items as one list of `label` and `detail`, as before the pills), `attachments` (the files on the next message, by name), `loading` (pictures still being read for it, by name), `stopped`, `detection` and the conversation (`items`). With `features` off only the settings apply. Desktop only; see [Agent chat](agent-chat.md) |
| `ui.resize` | `width`, `height` | the window's inner size in points at an interface scale of 100% (`ui_scale` doesn't change it), from 320×240 to 8192×8192 |
| `ui.library` | `open?` (bool), `size?`: `small`, `medium`, `large` or `list`, `folder?` (a folder or share path), `subfolder?` (one inside it), `insert?` (a listed part's name, or its file name, which two parts of one name need), `at?`: `[x, y, z]` mm | the parts library panel (also `view.parts_library` and the app bar's documents button, `|||`): shows or hides it, sets the card size (three, two or one across; `list` is names only), sets its folder, browses into a subfolder (folder, subfolder and size are kept in the preferences), inserts a part (a design as a linked component placed at `at`, a STEP or mesh file imported); returns `open`, `size`, `folder`, `shown` and the shown folder's `entries` (`name`, `kind`: folder / design / step / mesh, `path`) |
| `app.quit` | `force?` (quit without asking about unsaved designs); `ask?` (default true; `false` refuses unsaved designs by name without opening a prompt). `ask: false, force: true` explicitly discards unsaved designs and their recovery copies; legacy `force: true` alone keeps recovery copies. With `ask: false`, background programs still at work from the installation are left running instead of asked about ([updates](book/src/guide/updates.md#programs-that-keep-running-after-solidcraft-closes)) | `quitting` (the window closes), `asking` (a "save changes?" prompt is open) |

For an active Form, `ui.inspect.forms_prototype.vertices` contains each visible editing
handle's logical `index`, evaluated `world: [x, y, z]` in millimetres, and `screen: [x, y]`.
The world and screen positions are captured together during the last viewport paint.
`edits` is `surface`, or `cage` while the Form's control cage is edited (`ui.set`
`formsCage: true`, the panel's Edit: Cage): `vertices` and `edges` then give the control
points and cage lines, whether or not the Form hides them. `cage_only` is true while the
Form is drawn as its cage's faces in place of the surface (`ui.set` `formsCageOnly: true`
with `formsCage: true`, the panel's Display → Cage only; not while an insertion tool, a
tool panel or an extrusion preview is on); `combination.ready` is then false.
Commands can complete before that paint; poll until the released extrusion is inactive
and the CAD display and context are settled before measuring a finished gesture. These
positions describe the evaluated editing handles; CAD fitting has its own tolerance checks.

On desktop, `ui.inspect.forms_prototype.display.queued` means that the current
preview is waiting for the native CAD-preview worker. `display.busy` includes
both queued and running work. That worker remains bounded across editor resets:
closing an editor discards its result without freeing the slot before its fit
actually exits. A waiting editor schedules its latest source and tolerance when
the slot becomes available.

`ui.inspect.forms_prototype.transform_feedback` is `null` when no current drag
readout is available. Otherwise it contains `semantics: "submitted-request"`,
`request`, the frozen world-axis `basis`, `soft`, `phase`, and localized `text`.
The request is `{kind: "move", delta_mm: [x,y,z]}` in world coordinates,
`{kind: "rotate", axis: 0|1|2, angle_rad: number}` about that basis axis, or
`{kind: "scale", factors: [x,y,z]}` along those basis axes. Phases are
`requested` (queued extrusion), `fitting` (request accepted; CAD preview pending),
and `accepted` (request accepted and its CAD preview ready). Values describe the
submitted transform, not measured displacement: symmetry, pinned points and
soft influence can alter the resulting point motion. Inspection reads the
current qualified state without advancing work or changing the design; the
published `forms_transform_feedback` viewport target and a screenshot establish
that the readout was painted. Release, cancellation, refusal, stale source and
the disabled preference suppress feedback when no active request remains.

`dialog` (in `ui.inspect`, `ui.start` and `ui.editFeature`) is `null`, the recovery prompt
described above, or the open feature dialog as an object that doesn't change with the form's internals:

```json
{"command": "solid.extrude", "title": "EXTRUDE", "editing": null,
 "inputs": [{"label": "Profiles", "items": [{"type": "profile", "sketch": 10, "index": 0}], "active": true}],
 "error": null,
 "commands": [{"command": "solid.extrude", "params": {"sketch": 10, "profiles": [0], "distance": "10 mm",
               "direction": "positive", "operation": "join", "exact_regions": true}}],
 "waiting": null}
```

`command` is the command the dialog runs (null for a few forms that run none), `title` its
header, `editing` the feature id an edit rebuilds, `inputs` its selection inputs (`active`: the
one picks go to), `error` the refusal it shows. `commands` is what OK runs now, with the
parameters as that command takes them (an edit runs `timeline.redefine` with the feature's command and
parameters inside); when OK can't run yet, `commands` is null and `waiting`
says what it waits for (`select profiles first`).

For an ACP agent advertising configuration options, `ui.agent_chat` also accepts
`{"config_option": {"id": "effort", "value": "high"}}`. Use an option ID and choice value
from its reported `configOptions`; IDs and available values belong to the agent. The reply's
`configOptions` is `null` for a legacy agent, or the current list of supported select options
(including an empty list when none remain). `configPending` is true while a selection waits for
the agent's reply. Read the confirmed state after that reply; submitting a change is not its
confirmation. The existing `model` and `mode` inputs use the corresponding configuration option
when advertised, and retain their existing behavior for agents using legacy lists or API endpoints.

`model` may also name a model the agent did not list, as the picker's custom row does: it goes to an
API endpoint, to an agent with a model option, and to a legacy agent that listed models; the reply's
`customModels` says whether this agent takes one. Otherwise it is ignored. A model an agent refuses
leaves its previous model and adds a notice. `modelsNote` says why an endpoint's models could not be
listed, or is `null`.

### Described UI

Use the stable `NodeId` and the module's `instance` from `ui.describe` to address an item.
The response's `caps` describe the desktop host the agent is driving. Visible modules use
the last module frame's settled trees. Hidden modules are described on demand. The trees
keep their message IDs and arguments. Look up an ID in `strings` for the text in the current
locale, with its arguments applied. If the returned trees use the same ID with different
arguments, its entry is the translated template and each occurrence carries its own arguments.
Label-keyed handles such as `dialog:<label>` will be retired over time.

With the status bar enabled and a design open, read the status line, activate its Units
action using the reported instance, then read the updated tree.

```jsonl
{"id":1,"method":"ui.describe","params":{"module":"status"}}
{"id":2,"method":"ui.intent","params":{"node":"status/units","instance":{"module":"status","instance":0},"act":"activate","phase":"commit"}}
{"id":3,"method":"ui.describe","params":{"module":"status"}}
```

Wait for each reply. The second reports `{"results":[{"node":"status/units","outcome":"handled"}],"effects":[],"frame":12}`
if frame 12 routed the activation to the module. A module can ignore an activation after
checking current state. A disabled catalog command and a command that starts can both
return `handled` with no effects. To confirm execution, check the resulting UI or command state.
In the third reply the `status/units` action has
`pressed: true` while the Units menu is open. Sending the activation again closes it.

An obsolete instance reports `stale`, an unknown target reports `unroutable`, and an
invalid module description reports `invalid`. Malformed input produces an error before
any member of the batch is posted. Adjacent live sets for the same node and instance
coalesce across producers. Earlier previews report `handled` with no effects.

### The Assistant bridge

Six desktop-only methods let an external client (the MCP tools `assistant_list`, `assistant_read`,
`assistant_send`, `assistant_stop`, `assistant_reset` and `assistant_wait`, a script) delegate small
local work to the built-in Assistant of a design tab and read back what it did. They are the app's
own methods: no engine command, so no plugin reaches them, and none is in the Assistant's gate, so
it can never call them. There is no method to answer a question the Assistant asks: approvals stay
in the window, under the permission mode and the organization's policy. Nothing here goes to a
`design.changed` subscriber. With the Assistant off (Preferences → AI features) all six are refused.

| Method | Params | Reply |
| --- | --- | --- |
| `assistant.list` | none | `tabs`: each with `document` (and `document_id`), `tab_id`, `title`, `path`, `active`, `connected`, `running`, `state`, `queued`, `waiting_approvals_count`, `revision`, `shared_session`; and `shared_session`. A tab whose design lies outside the request's `allow_paths` is left out. |
| `assistant.read` | `document?` (a document id, tab id, path or title; the active tab when left out), `since?` (the first transcript item to return, by monotonic `index`), `limit?` (1 to 500, 100 by default), `summary_only?` (default false), `include_model_summary?` (default false) | the tab as `assistant.list` gives it, and `total`, `since`, `next`, `has_more`, `truncated` (true when items ahead of `since` were evicted from the transcript buffer), `items` (the transcript: user, agent, tool, plan, permission, approval, changes and notice items, long texts cut; with `summary_only: true`, only the latest assistant reply, error notices and pending approvals in the slice), `changes` (each turn's `summary` lines, `steps`, `features`, `undone`), `waiting_approvals`, `failures` (failed tool calls and error notices: `command`, `params`, `error`, `document_id`, `revision` now), `feature_errors` (`feature`, `name`, `error`, `error_code`), and when `include_model_summary: true`, `model` (`document_revision`, `bodies_count`, `features_count`, `failed_features`: `[{id, name, error}]`). Without `since`, the newest `limit` items. |
| `assistant.send` | `prompt` (not empty, at most 100000 characters), `document?` | the tab as above and `status`: `started`, `queued` (behind a running turn), `waiting_for_agent` or `connecting` (the agent was started). The message box, its picks and the files on the next message are left alone. Refused while the person has messages waiting in that Assistant, while it needs a sign-in or its queue is full, when the agent cannot start (nothing is sent), and for a tab other than the active one when Preferences › Keep one chat across design tabs is on. A client must not send it twice for one prompt: the MCP server never retries it. |
| `assistant.stop` | `document?` | the tab as above, `stopped` (a running turn was asked to stop, as Stop does) and `dropped_queued` (a prompt still waiting for the agent to start was taken back). The MCP server never retries it on a lost reply so a stale stop cannot cancel a later turn. |
| `assistant.reset` | `document?`, `agent?` (configured agent id or display name) | stops any running turn, declines pending approvals and clears the tab's conversation, evicted cursor and queues to a fresh zero-context session (leaving the person's unsent composer draft, picks, attachments and the design geometry/undo history untouched, except that a script or batch it stops halfway is undone, or keeps its steps when the design was changed in the meantime; the new conversation says which); if `agent` is given, switches the tab's selected agent profile to it (refusing unknown names with the available list before mutating anything). Returns the tab info plus `reset: true` and `agent`. The MCP server never retries it on a lost reply. |
| `assistant.wait` | `document?` (single tab; active tab when neither `document` nor `documents` is given), `documents?` (1 to 64 tabs, mutually exclusive with `document` and `since`), `since?` (single-tab transcript cursor), `timeout_ms?` (0 to 120000, default 30000), `limit?` (1 to 500, single-tab only), `summary_only?` (single-tab only, default false), `include_model_summary?` (default false) | waits without blocking the UI thread until a watched tab settles (idle, failed, exited, sign-in required, or paused awaiting approval), emits items past `since`, closes, or `timeout_ms` elapses. Single-tab returns the `assistant.read` snapshot (with `model` included automatically when settled or when `include_model_summary: true`) plus `timed_out`, `closed` and `awaiting_approval` (or `{timed_out: false, closed: true, document, document_id}` if the tab closed). Multi-tab returns `{timed_out, shared_session, tabs}` (each open row includes `model` when `include_model_summary: true`) as soon as any watched tab settles, asks for approval or closes. |

A `document` that names no tab, or a tab outside the request's folders, is refused as `no Assistant
tab matches …`, without naming the tab.

### `ui.prefs` settings

- `library_open` (default false): show the parts library at the window's left; also available in Preferences → Layout → Panels and through the app bar's documents button (`|||`, Show/Hide parts library). It replaced the document browser (#8206): that browser's `show_document_browser`, `library_thumbnail_size` and saved `document_library` state are read past and no longer written.

`render_previous_geometry_budget` (Graphics, default false) restores the previous fixed Render preview geometry budget: 512 MiB on 64-bit desktop, 128 MiB elsewhere. With it off, desktop uses the device-based budget.


One setting per line, sorted by name. A change that adds a setting adds its own line in order, so two such changes only meet when their settings are neighbours.

- `accent` (retired: a `#rrggbb` is folded into the accent option of the theme in use as a Custom hue and vividness inside that theme's limits, `""` resets it; a theme that opted out or offers no Custom keeps its own colours; anything else is an error. Set the accent with `theme_options` instead: `{"theme_options": {"onyx": {"accent": 1}}}` picks a swatch by position, `{"accent": {"hue": 212, "vividness": 55}}` a Custom colour, and the reply's `theme_accent` is the resolved `#rrggbb`)
- `angle_decimals`
- `ask_import_options` (default true: ask for available file import options, including SVG placement when opening from the desktop File menu or its shortcut. False opens those files with their default import settings. Preferences → General → Dialogs, handle `prefs:ask_import_options`.)
- `auto_operation` (default true: feature windows choose Join, New Body or Cut from what their material touches until one is picked; false: each keeps the operation it opens with, Extrude its own Join or Cut)
- `axis_orbit_keys` (default false: X, Y or Z pressed during a mouse orbit drag turns the model about that world axis alone while the key is held, the last one pressed when several are; let go, the drag is an ordinary orbit again; no shortcut sees a key pressed during the drag, and at any other time the keys keep their shortcuts; #5398)
- `background_image` (string, default empty: a picture's file, shown behind the model and covering the window from its centre; a photo stored turned by its EXIF orientation is shown upright, #19138).
- `background_shader` (string, default empty: none; `plugin-id/shader-id` draws that installed plugin's background effect behind the model, `shaders@0.1`).
- `browser_arrow_keys` (default true: while the Browser has the keyboard, which a click on one of its rows gives it and a click elsewhere takes back, the arrow keys stop on every row: Up/Down step to the next row, Left closes an open row or goes out to the row holding it, Right opens a closed row or goes in to its first row, Enter opens the row and F2 renames it, and the arrows, with or without Shift, Ctrl or Alt, do not move the view; nor does that Enter run a command bound to it. An item is selected when a key reaches it, as a plain click selects it; the rows whose click picks something of their own (components and the design row, joints, motion links, canvases, named views, notes, History folders, sketch groups, projections and patterns, the Render workspace's settings) are items, which a key picks alone but never unpicks (a key on a Render shot selects it without switching to it). A folder, or another row that is no item, takes the keyboard with an outline and selects nothing (a click on it gives it the keyboard too); false: the arrows always turn the view, as before #17931; the Browser also lets them go while its name editor is open)
- `browser_bodies_folders` (`several` (default): a component with one body and no groups lists it straight under the component in the browser, without a Bodies folder; `always`; `never`: components list their bodies and groups straight under them, and the folder's menu items are on the component's menu; the design's own Bodies folder, and one hidden with its eye, always show; #4217)
- `browser_color_tabs` (default false: true draws a coloured vertical tab beside each Browser item, shared by each component and its nested rows; independent of `browser_indent_guides`; Preferences › Layout, #27671)
- `browser_components_open` (default false: each component placement in the browser starts closed until it is opened, by its fold arrow, Expand All or Find in Browser; true: every placement starts open, as before #9274)
- `browser_eye_left` (default false: each browser and History tree row's eye, handle `eye:<name>`, sits in a column at the rows' right end, clear of the fold arrow and the radio; true: between them, as before #8718)
- `browser_hover_shows_origin` (default true: an Origin plane, axis or point row under the pointer in the browser, the design's or a part's, shows that item in the view, and a hidden one only while the pointer is on its row, its eye and saved visibility unchanged and not pickable, #15658; false: only an origin plane already drawn lights up, as before; Preferences › Design › Origin)
- `browser_indent_guides` (default false: true draws faint vertical indentation guide lines along nested Browser rows under each parent's fold arrow; Preferences › Layout, #27671)
- `browser_open_to_pick` (default true: a body or component picked in the 3D view opens the browser's rows down to it; false: a pick leaves the rows as they are, and the closed row that holds it is marked; also "Open rows to what is picked in the view" in the browser's ⋯ menu)
- `browser_scroll_wheel` (`automatic` default, `always_zoom` or `always_pan`; shown on desktop and in the browser, with `always_pan` in the browser only; small vertical steps pan in automatic and always pan, and in the browser automatic shows a one-time notice offering always zoom when the first scrolls look like a steady smooth-scroll mouse wheel; always zoom treats unmodified vertical scroll as a wheel on Windows, macOS and in the browser, so two-finger pan needs Shift or the navigation modifiers)
- `browser_wheel_hint_dismissed` (default false; browser only: true once the one-time scroll-wheel notice was answered "Don't ask again"; no control in Preferences)
- `catia_edge_roll` (boolean, off by default) lets a CATIA two-button drag roll outside the central circle until it first enters the circle. The circle spans 80% of the shorter side of the view.
- `check_updates` (default true; [updates](book/src/guide/updates.md)). When the organization's policy sets it ([managed deployment](book/src/guide/managed-deployment.md)), the reply has `policy: {locked: ["check_updates"], check_updates: bool, settings: {check_updates: bool}}` with the value in force (any policy adds that object, with `organization` when it names one; `locked` lists every setting it sets, `settings` their values in force and `off` the features it turns off: `crash_reports`, `easyprint`, `problem_reports`), `check_updates` itself stays the person's stored choice, and a request that changes it is refused
- `color_vision` (`off` (default), `protan`, `deutan`, `tritan`: colour vision modes, #778)
- `constraint_glyph_scale` (1…3, default 1: how large the open sketch's constraint glyphs are drawn, a multiple of their 15-pixel badge, letter and icon included; Preferences › Sketch › Constraint glyph size, #10794)
- `default_units`
- `default_units_for_imports` (default false: a STEP, mesh, DXF or other file the person opens becomes a design in mm; true: in `default_units`, except for a file an importer plugin opens and with `split_to_files`. Such a file is in mm when a program opens it, unless `doc.open` gets `design_units`. A saved design always keeps its own units and refuses `design_units`; #43384)
- `design_reopen_views` (default false: a design opens with only its Model view; true opens it with the views it had when it was last closed, folded into its tab if they were, each with its camera as it was left. They are kept for the user, never in the design file: the desktop app keeps them in its data folder, the web app in the browser's storage, where a page closed or reloaded keeps them too)
- `design_reuse_views` (default true: opening a sheet or workspace that a view already shows activates that view; false makes a new view each time)
- `design_sub_tab_render` (default true: Render and Animate open as views of their design; false: they replace the current view)
- `design_sub_tab_sheets` (default true: a drawing sheet opens as a view of its design; false: it replaces the current view)
- `design_views_as_tabs` (default false: each design keeps one tab, with a view switcher menu while it has more than one view; true: a design's views are tabs inside its tab, and a chevron right after the shown design's + folds them into the tab, which then shows the design's name and how many views it has, handle `tab:view_collapse`, command `tab.view.collapse`; a view added shows them again)
- `designs_folder` (string, default empty: Save and Save As open in the folder last used; otherwise the folder they open in for a design that has never been saved. Save As for a saved design still opens beside it. Desktop app only; [default folders](book/src/guide/files.md#default-folders), #5522)
- `dialog_buttons` (`bottom` (default), `top`: a feature dialog's OK, Cancel and Apply sit in its title row instead of under its inputs, #6708; the buttons keep their handles, and `dialog:close` is then Cancel's; the Sketch panel's Finish Sketch row moves above its options, #9860)
- `dimension_colour` (`null` (default) or `[r, g, b]` numbers 0…255: the colour a sketch dimension draws its lines, arrows and value in; null uses the theme's dimension colours. Selection, hover and conflicts keep their own colours, #14121)
- `dimension_rim` (default true: dimension lines and arrows, and fully constrained sketch lines, are drawn over a rim in the theme's halo colour so they read on a lit face in the Dark theme; false draws them bare, #17575)
- `dimension_input` (`view` (default): a sketch dimension's value is typed in a box on the dimension; `window`: placing a dimension with the Dimension tool, or double-clicking one, opens a small window at it with the value field (handle `dimwin:value`), arrows that step the value (`dimwin:up`, `dimwin:down`), a check (`dimwin:ok`, also Enter) and a cross (`dimwin:cancel`, also Esc), #7246)
- `dimension_step_deg` (default 1, 0.001…180: what the dimension window's arrows, Up/Down and the wheel over its field add to an angle, in degrees)
- `dimension_step_mm` (default 1, 0.001…1000: what the window's arrows, Up/Down and the wheel over its field add to a length, in millimetres, written in the unit the value is written in)
- `dimension_text_scale` (default 1, 0.5…2.5: how far a sketch dimension's text is scaled; it applies in the open sketch and to Show Dimensions, #14121)
- `dimension_values_centred` (default false; a mode of the Dimension tool, set in the Sketch Palette under More, not on a Preferences page. True: each new dimension's value goes halfway between the ends of its dimension line, halfway round an angle or arc, at the pointer's distance; a radius or diameter stays at the pointer; values already placed or dragged afterwards stay; #26661)
- `drag_arrow_scale` (1…2, default 1: how large the arrows that drag a value in the view are drawn and how near a press takes them, a multiple of their usual size; Preferences › Tools › Drag arrow size, #38924)
- `driven_dimension_auto_names` (default false; a mode of the Dimension tool, set in the Sketch Palette while it runs, not on a Preferences page: a driven (reference) dimension has no parameter name until it is given one, and a click on it while a value is typed asks for the name. True: the tool gives each driven dimension it places the readable name the prompt suggests, such as `sketch1_length`, and such a click names the dimension without asking; #37434)
- `driven_dimension_name_prefix` (default false; with `driven_dimension_auto_names`, a name that does not start with `sketch` gets `sketch_` in front: `sketch_base_plate_length`)
- `escape_twice_finishes_sketch` (default false: Esc only cancels the tool, dialog or selection and the sketch stays open until Finish Sketch; true: in a sketch, two quick presses of Esc (0.4 s apart or less) with no tool or dialog left to cancel finish it, #12069. Preferences saved before the default changed read it as false once)
- `export_name` (string, default empty: each export offers the design's name, or a mesh its body's; otherwise the name File › Export and Save As Mesh offer, with `{design}`, `{body}` (the exported body's name), `{source}` (the name of the file it was imported from) and the design properties (`{project}`, `{part_number}`, `{revision}`, `{author}`, `{organization}`, `{description}`, `{license}`) replaced; [export file names](book/src/guide/files.md#export-file-names))
- `exports_folder` (string, default empty: export dialogs open in the folder last used; otherwise the folder File › Export, Save As Mesh and other saved files open in, until another folder is chosen in one of them. Desktop app only; [default folders](book/src/guide/files.md#default-folders), #5522)
- `extrude_arrow_face_stops` (default true: dragging Extrude's distance arrow stops at flat faces parallel to the profile that lie over it, takes their exact distance and outlines them, #2398; false: the drag moves in round steps only, as before)
- `extrude_auto_to_object` (default true: in the Extrude dialog, with a profile picked, a face, vertex or parallel plane picked off its plane switches the extent to To Object, unless the Profiles box was clicked into; it applies to Extrude dialogs opened afterwards)
- `extrude_custom_distance` (string, default `10 mm`: the length a new Extrude starts at when `extrude_start` is `custom`; any length expression, and one that doesn't read as a length gives the fixed 10)
- `extrude_last_distance` (string, default empty: the distance, with its unit, the last new extrude was applied with; set by the app, kept when defaults are restored, read by `extrude_start` `last_used`)
- `extrude_start` (`fixed` (default: a new Extrude opens at 10 in the design's unit, as before), `last_used` (the distance of the last new extrude applied, not through-all or to-object extents; 10 until there is one), `custom` (`extrude_custom_distance`); editing an extrude keeps its own distance)
- `fillet_legacy_radius` (default false: a new Solid Fillet opens at the radius the tool ships with, 2 mm, shown in the design's units ("0.07874 in" in an inch design); true: it opens at the number 2 read in the design's units ("2 in"), as before, #12418)
- `fine_step_key` (`alt` (default), `shift` or `ctrl`: the key held for steps ten times smaller while `step_values` is on, and in the dimension window; Shift makes them ten times larger, or Alt where Shift is the fine key; Preferences › Design › Key for fine steps, #37117)
- `forget_stand_up: true` (action: forget all remembered stand-up answers; also available beside the memory checkbox in Preferences › Design)
- `forms_drag_feedback` (Design, default true): show the submitted snapped move, rotation angle or scale factors in the frozen gesture axes. Every phase labels these as request values; acceptance and CAD fitting status are separate. Symmetry, pinned constraints and soft weights can change individual point motion, so accepted requests are not measured cap or CAD displacement. False restores the previous viewport display.
- `forms_preserve_selection` (Design, default false): enable to keep the selected entities and custom pivot when changing a Form selection filter. With the preference off, clicking a filter button clears the selection and pivot. The Form summary counts selected points, edges, faces and whole surfaces independently of the active filter.
- `frame_rate_details` (default false: with the frame rate, a frame-time graph of the frames drawn with the triangles over it, a frame-time histogram and what the GPU drew; clicking the readout switches it)
- `free_orbit_key` (`none` (default), `alt`, `ctrl`: holding this key when a mouse orbit drag starts makes that drag the other orbit style, free where the orbit is turntable and turntable where `free_orbit` is on, for the whole drag while `nav_drag_keeps_mode` is on (off: the keys held at each moment decide); a key the mouse mapping already needs for the orbit, such as Alt in the Maya mapping, does nothing; #20917)
- `freecad_edge_roll` (boolean, off by default) uses the same circle as `catia_edge_roll` for `freecad` only. Releasing Left or Right while holding Middle resumes pan.
- `roll_key` (`none` (default), `alt`, `ctrl`: holding this key when a mouse orbit drag starts makes that drag roll the view about the line of sight through the orbit point, as far as the pointer goes around that point, like a dial, for the whole drag while `nav_drag_keeps_mode` is on; a key the mouse mapping already needs for the orbit does nothing; while it is the same key as `free_orbit_key`, the free-orbit key wins and this does nothing; #22691)
- `level_key` (`none` (default), `alt`, `ctrl`, or a key's name, such as `K`, `7`, `Space` or `F7`: while this key is held during a free orbit mouse drag or a two-finger trackpad orbit, the orbit turns sideways about the world's up axis and keeps the horizon level, easing out a roll the view had as the pointer moves; up and down still go on over the top; let go, it is a free orbit again, whatever `nav_drag_keeps_mode` says; a key that the mouse mapping needs, that is a command's shortcut (alone or with Shift), or that `free_orbit_key` or `roll_key` has is refused with an error naming what has it, and one taken later does nothing; #29141)
- `graphics_adapter` (exact card name, or empty for Automatic; applies after restart; `WGPU_ADAPTER_NAME` takes precedence)
- `graphics_backend` (native Graphics API: `auto` by default; Windows: `dx12`, `vulkan`, `gl`; macOS: `metal`; Linux: `vulkan`, `gl`. Saved before graphics initialization and applied on restart. Existing manual comma lists are preserved until an explicit API change. `{"button":"restart_graphics"}` asks about unsaved designs, then restarts with the saved API; unavailable in the browser or under an explicit launch override.)
- `ground_shadow_follows_model` (Graphics, default false): raised models cast their ground shadow on the origin ground plane; true restores the shadow below the lowest visible body. Both modes keep the shadow below bodies extending beneath the origin, and follow the selected up axis.
- `heal_tolerance_defects` (Design, default true: a STEP part SMLib's check fails is healed of its tolerance-scale defects, edges shorter than their tolerance, slivers between coincident edges and curve pieces of no length, in the background once it is imported, and `body.repair` heals a part first; false: the part stays as read with its check's warning, and Repair does not heal first, as before). It applies to the files read from now on, and an open design's imports and Repairs follow it the next time the design is evaluated; a saved model or cached import made with it set the other way is not reused.
- `hidden_toolbar_tabs` (default `[]`: all existing tabs, including Sheet Metal and Weldments, stay visible; lists tabs to hide, each once, e.g. `["SURFACE", "SHEET METAL"]`; hidden tabs stay hidden regardless of the design's features; [ribbon layout](ribbon-layout.md))
- `hide_origin` (default `"automatic"`: the Origin shows until the first sketch starts or the design has a body; `false` (or `"shown"`): it shows; `true`: it is hidden; a setting saved as `false` or `true` before Automatic existed keeps that choice; a design whose Origin was shown or hidden keeps its own choice, and tools that pick a plane still show it; `"hidden"` is also accepted)
- `history_in_browser` (default false): list each component’s features in the Browser and hide the separate History panel.
- `history_sketches` (`in_order` (default), `under_feature`: vertical History lists a sketch under the first feature built from it, #6489. The bottom strip keeps creation order.)
- `hole_group` (default false: the holes one Hole command makes, two or more, go into a feature folder in History, closed at first)
- `hole_last` (default null: the settings of the last new Hole applied with `hole_remember` on, in a Hole preset's form, without geometry references; set by the app, kept when defaults are restored; a row this version can't read is dropped)
- `hole_moves` (default false: a placed Single hole has a drag handle (`hole:<n>`), and a pick on a face that has a hole moves it there)
- `hole_off_face_points` (default false; a mode of the Hole tool, set in the Options of its dialog, not on a Preferences page: a Single hole's pick near a sketch point off the picked flat face, such as a point of a sketch on another plane or a projected circle centre, takes the point where it lands on the face along its normal, and the hole follows it; false: such a pick stays where it was clicked; kept across restarts)
- `hole_remember` (default false; a mode of the Hole tool, set in the Options of a new Hole's dialog, not on a Preferences page: a new Hole opens with `hole_last`, the type, sizes, extent and thread or clearance of the last new hole applied, never its picks; kept across restarts; settings that don't evaluate in the open design are left out)
- `hole_several` (default false: a face takes several Single holes; a pick elsewhere on a face that has a hole adds another, and a pick on a hole takes it out)
- `hole_snaps` (default false: a Single hole snaps to its face's middle and round edges' centres)
- `home_fit_size` (0.1…1, default 1: how much of the view the model fills when Home, Fit, an opened design or a navigator view change frames it, with `navigator_fit` on or off; 1 fills the room between the panels, the compass and the navigation bar, as before; #10091)
- `insert_design_folder` (string, default empty: the file dialog of Insert Design opens in the folder last used; otherwise the folder it always opens in. Desktop app only; [default folders](book/src/guide/files.md#default-folders), #23906)
- `insert_mesh_folder` (string, default empty: the file dialog of Insert Mesh opens in the folder last used; otherwise the folder it always opens in. Desktop app only; [default folders](book/src/guide/files.md#default-folders), #23906)
- `insert_step_folder` (string, default empty: the file dialog of Insert STEP opens in the folder last used; otherwise the folder it always opens in. Desktop app only; [default folders](book/src/guide/files.md#default-folders), #23906)
- `joint_drag_trackball` (default true: dragging a part that a ball joint holds to a part fixed in place turns it by the smallest turn about the joint, like a trackball the size of the part; false: the grabbed point follows the pointer and the part may spin about it, as before #13262)
- `joint_rotation_coarse` (default 10°): coarse Assembly Move rotation step, in 0.001…180°.
- `joint_rotation_fine` (default 0.1°): fine Assembly Move rotation step, in 0.001…180°.
- `keep_hover_while_navigating` (default true: the face under the pointer keeps its highlight while the view moves under it; off: the highlight goes off while the view moves, as before, #2130)
- `keep_unsaved_also_asks` (default true; web app, with `keep_unsaved_in_browser` on: the browser's "leave site?" box still appears when the tab closes with unsaved work; off, it appears only while a copy isn't current yet, #10220)
- `keep_unsaved_in_browser` (default false; web app: each open design's unsaved changes are kept current in the browser's private storage, and the next visit offers them back in a "Restore unsaved design?" window with Restore, Open saved version and Discard; off, nothing is kept, #10220)
- `kernel` (default empty: solidcore, or the kernel `--kernel` / `SOLIDCRAFT_KERNEL` chose at start; `solidcore` or the name of another kernel this build has, `solidcraft_kernel::held_kernel::offered`: the designs are built on it, the open ones rebuilt when it changes, and what it does not make runs on solidcore. Only a build with more than one kernel shows it, on the General page; the title names the kernel when it is not solidcore)
- `keep_work_on_tab_switch` (default false: each design tab keeps its open dialog or tool, with what was picked and typed in it, and its toolbar tab while another design is shown, and has them back when it is shown again; off, a switch cancels them and `remember_toolbar_tab` decides the toolbar tab, #9360)
- `keyboard_profile` (`solidcraft` (default), `fusion`, `inventor`, `nx`, `onshape`, `solidworks`: the keys of another CAD tool under the user's own; a name this version doesn't know keeps SolidCraft's keys; [keyboard profiles](book/src/guide/shortcuts.md#keyboard-profiles), #15302)
- `language` (`en`, `ar`, `ja`, `de`, `fr`, `he`, `ko`, `ms`, `ru`, `uk`, `zh`; see [localization](localization.md))
- `length_decimals`
- `library_favorites` (default empty: the material library entries the user starred with `library.entry.favorite`, by qualified id `<library id>/<entry id>`, at most 256; a starred appearance entry is in `render_library_favorites`, by its look; an entry that can't be read today stays kept; `ui.prefs` refuses a list with a row that is no qualified id or more than 256; no page reset clears them, #12982)
- `library_places` (default empty: the user's library places, used after the built-in library and My Library in this order, at most 64, each `{"place": {"kind": "library" | "folder", "path": "…"}, "read_only": bool}`; `library.places.*` changes them one at a time and checks each change, and `ui.prefs` refuses a list that breaks the same rule (a row that doesn't read, more than 64, a folder listed twice or as My Library, the built-in library); a folder outside the caller's allowed folders is refused; no page reset clears them, #12982)
- `library_recent` (default empty: the library entries copied into a design with `material.assign` or `appearance.assign` `entry`, newest first, by qualified id, at most 32; `ui.prefs` refuses a list with a row that is no qualified id or more than 32; no page reset clears them, #12982)
- `line_arc_by_direction` (default false; a mode of the Line tool, set in the Sketch Palette while it runs, not on a Preferences page: the way the pointer leaves the chain's last point says how an arc starts there, tangent to the last line or square to it, and `sketch.line.segment_kind` switches the chain between arcs and lines; off, every arc of the chain is tangent, #41399)
- `line_drag_draws_one` (default false: in the Line tool, a press, a drag and the release draw one line from the press to the release and end there, snapping as clicks do; clicks still chain, and a drag under 24 points is a click; off, a drag places a point where it is let go, #7247)
- `line_hover_tangent_arc` (default false: in the Line tool, after a segment, moving away from the chain's last point and resting back on it for about a third of a second makes the next click a tangent arc, and the same again goes back to lines; off, resting there does nothing, #9489)
- `logo_accent` (bool, default false: the application bar's logo in shades of the theme's accent instead of the theme's logo colours)
- `look_at_anim`
- `look_at_speed`
- `mark_orbit_point` (default true: while an orbit turns about the origin or the model point under the cursor (`orbit_around` `origin` or `cursor`), a small dot, like a sketch point, marks that point; false draws nothing)
- `max_design_file_mb` (default 256): the largest design file opened, in MB, from the default up to 16384 (16 GB) (Preferences › General › Largest file to open, #4086; a `--max-file-size` launch flag overrides both for that run; the web app keeps the defaults and refuses other values; [large files](book/src/guide/files.md#large-files))
- `max_step_file_mb` (default 512): the largest STEP or import file opened, in MB, from the default up to 16384 (16 GB) (Preferences › General › Largest file to open, #4086; a `--max-file-size` launch flag overrides both for that run; the web app keeps the defaults and refuses other values; [large files](book/src/guide/files.md#large-files))
- `maya_horizontal_zoom`: Maya Alt+right drag zooms horizontally (right in, left out), default `true`; `false` restores vertical drag zoom. Other presets and the fixed Zoom tool are unchanged.
- `mcp_compact` (default false): compact tool output for agents bridged to this app through the MCP server (Preferences › AI › Agents through MCP; the server reads it with `mcp.options`; [MCP compact output](mcp.md#compact-output))
- `middle_double_click` (`home` (default), `fit`, `off`)
- `msaa`
- `my_library_folder` (default the `libraries` folder in SolidCraft's data folder; empty in the web app, which has no My Library): the folder new libraries are saved to, used right after the built-in library; a folder outside the caller's allowed folders is refused, #12982
- `nav` (`fusion`, `right-drag-orbit`, `solidworks`, `creo`, `catia`, `inventor`, `alias`, `maya`, `blender`, `tinkercad`, `openscad`, `freecad`, `freecad-gesture`, `touchpad`)
- `nav_bridge_enabled` (default false) and `nav_bridge_port` (default 8765: a device's own app on this computer moves the view, [the navigation bridge](3d-mouse.md#device-apps-the-navigation-bridge))
- `navigator_arrows` (default true: the custom view navigator has orbit and roll arrows around its body; also `view.navigator {arrows}`)
- `navigator_fit` (default false: a view chosen on a view navigator also looks at the middle of the model from the one distance that fits its bounding sphere in the free part of the view, at `home_fit_size`; Home and an opened design use the same zoom and centre while it is on, so views chosen after them only turn; #10091)
- `navigator_home` (default true: the custom view navigator has a Home button beside it; also `view.navigator {home}`)
- `navigator_size` (`small`, `normal` (default), `large`, `extra_large`: how large the view navigator is drawn, also in its right-click menu; a size the view has no room for is drawn one or two steps smaller, down to `normal`, and a value this version doesn't know loads as `normal`; #38988)
- `navigator_style` (`axes` (default), `custom`: the body chosen with `view.navigator`, the signed axes until one is chosen; a value this version doesn't know loads as `axes`)
- `navigator_turn_around` (default true: show the axes navigator's Turn Around button; false restores the previous layout)
- `navigator_texture` (`themed` (default): the custom view navigator in the theme's navigator colours; `modeled`: in its body's own appearance and edge colour)
- `number_pad` (default true: a value field tapped with a finger or a pen, and the sketch dimension box, show a number pad; false: no pad, and a tapped field asks for the system keyboard, #33837)
- `offer_stand_up`
- `orbit_around` (`view_centre` (default: what Pan moves and Fit frames), `origin` (the world origin stays still on screen), `cursor` (the model point under the pointer when the drag began); the older `orbit_cursor` boolean still sets `cursor` when true)
- `orbit_cursor_wrap` (default true: an orbit drag that reaches the edge of the view moves the cursor to the opposite edge and keeps turning)
- `orbit_reverse` (default false: Shift with two-finger scrolling orbits the other way)
- `origin_axes_across_view` (default false: short axes as before; opt in through Preferences → Design → Origin or the bottom bar's Display menu. The command `view.origin_axes_across_view {enabled: bool}` sets the same preference. When true, the X, Y and Z origin axes run through the origin to the edges of the view, both ways, #11123; away from the origin they are picked only in an open sketch or by a dialog input that takes axes, after anything else under the pointer, and not where a body hides them; false: short axes from the origin, solid then dashed, as before)
- `origin_plane_names` (`xyz` (default) or `top_front_right`: the browser, dialogs and lists call the origin planes Top, Front and Right; their ids, commands and saved designs keep XY, XZ and YZ; the names follow the standard views, so with `up_axis` `y` Front is XY and Top is XZ)
- `origin_plane_scale` (default 1, 0.5…4: how large the origin planes' squares are drawn, as a factor of the size they take on screen by default; the origin axes keep their length, #21191)
- `pan_reverse_x` (default false: horizontal scrolling pans the other way)
- `pan_reverse_y` (default false: vertical scrolling pans the other way)
- `panel_shader` (string, default empty: none; `plugin-id/shader-id` draws that installed plugin's panel shader under every see-through panel, `shaders@0.2`).
- `parameters_apply_live` (default true: the Parameters dialog applies an expression when its field is left; false: edits wait for Apply or OK, which set them together in one rebuild and one undo step)
- `pencil_mode` (web app, default false: a pen tap adds or removes a model or sketch item, a pen double-tap selects its whole body or sketch, and a pen tap in empty space clears the selection; finger touches that start in the view don't click there, and a finger double-tap on a planar face starts a sketch on it)
- `perspective_fov` (Perspective view's vertical field of view in radians, 0.2618…1.5708 (15°…90°), default 0.6; when it changes, the camera's distance scales so the view keeps its size)
- `placement_handles` (default false: handles on the preview of a Rest, Boss, Snap Fit, Emboss, Box, Cylinder, Cone, Sphere, Torus or Coil that move it across the model and turn it where it can turn)
- `plugin_grants` (default `{}`): approved command groups and named folder grants by plugin id, at most 256 ids, four groups and 32 folders each; `plugin.install` validates and stores its optional `approve` object, and `plugin.remove` and `plugin.revoke` delete the record. The app also keeps the records in the plugins folder's grant store, shared with the command line and headless MCP when they run with `--keep-plugin-approvals` ([Headless use](plugins.md#headless-use)). Approval folders use `{name, path, read, write}`; stored folder grants use `folder` for the local path. Omitting `approve` grants nothing, including on replacement; explicit approvals replace the set, dropping stale grants. Package permissions still limit every run. Stored grants and removal survive closing or resetting Preferences. `dry_run: true` validates and describes the package without writing files or grants.
- `plugin_max_deadline_ms` (positive integer, default 30000): command plugins' guest compute deadline ceiling in milliseconds. Native host work does not consume guest time. Importers use the greater of this value and 600000 ms. This ceiling does not change a manifest's request or approve its content.
- `plugin_max_fuel` (positive integer, default 100000000000): plugin fuel ceiling; the package must also request its budget and receive content approval.
- `plugin_max_host_calls` (positive integer, default 256): command plugins' host-call ceiling; importers keep their separate fixed host-import count. This ceiling does not increase a manifest's request.
- `plugin_max_memory_mib` (integer 1…4096, default 128): plugin memory ceiling in MiB, subject to memory approved for an exact package at install. Plugin ceilings persist as user preferences, never design data. The guest time, fuel and host-call fields accept exact integers through `u64::MAX`; `ui.prefs` checks each supplied value before applying it. See [host ceilings](plugin-runtime.md#change-the-host-ceilings-without-rebuilding).
- `preview_reselect_modifier` (`primary_at_least` (default: Command on macOS or Control elsewhere, with extra modifiers allowed), `control` (physical Control alone), `primary` (Command on macOS or Control elsewhere, alone), `alt`, `shift`, or `disabled`: temporarily hide the feature preview for geometry reselect; see Preview Reselect Modifier below)
- `print_face_highlight` (0…1, default 0.2: how strongly a print face is tinted and outlined in the view, #8429; 0 draws no highlight)
- `quick_measure` (default false) shows measurements for the selection in the bottom right corner of the view (`measure:quick`). `view.quick_measure {"on":true}` enables it, `{"on":false}` disables it and `{}` toggles it. The Measure checkbox (`measure:quick_measure`) and Display menu (`view:quick_measure`) share the same preference.
- `radial_tools`: custom context-ring tools as `{model: [id, ...], sketch: [id, ...]}`. Missing or null lists use the shipped tools. Each ring keeps up to eight distinct known tools clockwise from the top; an empty list removes them all. Mouse gesture lists are separate.
- `region_pick_takes_holes` (default false: a click inside a closed profile for the Entities of Sketch Transform, Move/Copy, Scale, Mirror and the sketch patterns picks the curves of its outline, and a shape inside it is picked by a click inside that shape, #14496; true also picks the curves of its holes, as before)
- `remember_stand_up` (default true: reuse the stand-up or Leave it answer per SHA-256 of the original file bytes, at most 500 answers with oldest-first eviction; false restores asking on every open)
- `remember_toolbar_tab` (default true: each design tab comes back on the toolbar tab it showed when it was left, with its contextual tab and the tab a sketch returns to, also when `keep_work_on_tab_switch` is off; a new design starts on MODEL, and a tab no longer shown falls back as usual; false: a switch shows MODEL unless `keep_work_on_tab_switch` keeps the tab, as before)
- `render_legacy_memory_admission` (Graphics, default false): Use previous render memory checks. True skips native available-RAM/cgroup fit refusals for future CPU/GPU admissions; shared/host software limits, device limits, checked allocation and all held reservations remain enforced. It is a machine preference, not saved image quality. The CLI equivalent is `solidcraft-cli render --legacy-memory-admission`.
- `reuse_imports` (default true: reopen unchanged STEP and IGES files using the local saved-model cache; false imports each time). `doc.open {reuse_import: false}` bypasses reading and writing this cache for one open; its reply includes `import_reused` and `content_sha256`. `file.import_cache_clear {}` removes cached imports and returns `{removed}`, keeping stand-up answers. `SOLIDCRAFT_IMPORT_CACHE_DIR` overrides the default `imports` folder under SolidCraft's per-user data folder; `SOLIDCRAFT_NO_MODEL_CACHE` also bypasses import reuse.
- `ribbon_menus_follow_hover` (default false). Click a ribbon panel label to open its menu. Hover another panel label to switch, or move outside the ribbon and open menu to close it.
- `ribbon_reveal` (default false: hovering a result in Search commands switches the ribbon to the command's tab and marks its button, or opens the panel drop-down that holds it on its row, handle `ribbon:reveal`; leaving the results goes back to the tab before; a command started from the search blinks there, and a running command from a drop-down marks its panel label, `ribbon:running_section:<TAB>:<SECTION>`, #7287)
- `legacy_surface_toolbar` (Layout, default false): restore the Surface tab's Convert section with Thicken and Convert Mesh. Off puts Thicken in Create and mesh commands in Mesh.
- `right_drag_orbits` (default true; false: a right drag the mouse preset would orbit leaves the camera alone, #6492)
- `nav_button_map` (default `{}`: every button follows the mouse mapping): what dragging a button does, by `left`, `middle`, `right`, `extra1` (side back), `extra2` (side forward) or `button6` to `button16` (the further buttons of a mouse with many), as `orbit`, `pan`, `zoom` or `none`, after any keys held (`shift+`, `ctrl+`, `alt+`), e.g. `{"extra1": "orbit", "extra2": "shift+pan"}`. A mapped button replaces the preset's bindings for it; a plain click on a side button still goes Back
- `save_prompt_one_at_a_time` (default false: closing several tabs or quitting with more than one unsaved design asks once, in one "Save changes to N designs?" list; true restores one "Save changes?" prompt per design, #11680)
- `saved_model_compression` (`balanced` (default), `fastest` or `smallest`: how hard a save from the window compresses the saved model, Deflate level 6, 1 or 9; a save that gives `cache_level` keeps its own; nothing is shown on a save, #19988)
- `scale_bar` (default false: a bar in the view's bottom left corner and the length it stands for, a round number in the design's units that changes with the zoom; in a perspective view the label says the length holds at the view's centre; the rect `view:scale_bar`; #375). Not in Preferences: the navigation bar's View menu turns it on and off (its row's handle `view:scale_bar_toggle`), and `view.scale_bar {enabled: bool}` sets the same preference.
- `select_hidden_edges` (default false: v0.30.1 visible-only edge picking; true allows ordinary edge picks through faces in any visual style, including Fillet and Chamfer inputs; hidden bodies and section-clipped edges stay excluded)
- `select_other_hidden` (default true: Select Other includes hidden geometry near the pointer; false restores the original visible-only list under the pointer)
- `selection_distance` (1…20 pixels at 100% scaling, default 6: how near the pointer must be to an edge or a sketch curve to pick it; points reach a little further and axes a little less, in proportion; Preferences › Sketch › Selection distance)
- `shader_settings` (default `{}`: plugin shaders' slider values, keyed `plugin-id/shader-id/setting-id`; a missing or out-of-range value reads as the setting's default or its nearest end)
- `show_design_view_switcher` (default false: a design tab shows no view switcher until the design has a second view the user opened, and editing a sketch or opening Render stays in the view shown; true: every design tab shows its view switcher (handle `tab:switcher`), even with one view, and Render opens a view of its own as in 0.43.0; `design_views_as_tabs` true overrides it)
- `show_frame_rate` (default false: frames per second in the view's bottom-right corner, counting the frames the view draws anyway; it reads 0 FPS once the view is idle)
- `sign_saved_designs` (default false: every save from the app adds a GnuPG OpenPGP signature to the design's provenance; `file.save`'s `sign` is accepted only from the app's own Save, because a script or agent must not make GnuPG sign with the user's keyring; the key may be on a smartcard, where GnuPG uses it and asks for its PIN; [signing](formats/cose-provenance.md))
- `signing_key` (string, default empty: the GnuPG key a signed save uses, a fingerprint or user id; empty asks GnuPG for its default signing key)
- `sketch_arc_tangent_snap` (default false; a mode of the 3-Point Arc tool, set in the Sketch Palette while it runs, not on a Preferences page: the third point snaps on the curve and the tool shows only the pointer's coordinates, as it always has. True: the third point has Radius and Sweep boxes and a cross marks the arc's centre; when the arc starts or ends on a line or arc, the third point snaps to the arc tangent to it, labelled T, and the click adds the Tangent constraints; #20719)
- `sketch_auto_dimensions` (default false: each shape drawn in a sketch gets all its dimensions at the sizes drawn, as `sketch.draw.dimensioned` with `as_drawn`; typed values win)
- `sketch_auto_locate` (default false; with `sketch_auto_dimensions`, new shapes are also placed from the sketch origin until fully constrained, as `sketch.draw.dimensioned` with `locate`)
- `sketch_conflict_colour` (default true: while the open sketch's constraints conflict, the curves and points a failing constraint holds are drawn in the theme's `sketch_conflict` colour too, not only its glyph or dimension; false: only the glyphs and dimensions are red, in `error`, as before, #7244)
- `sketch_construction_lines` (default true: show the Construction Line tool family in Sketch CREATE; false restores the earlier menu)
- `sketch_exit_view` (`keep` (default: the view stays where it is when a sketch ends), `previous` (back to the view from before the sketch), `unless_rotated` (back unless the sketch view was turned))
- `sketch_infer_constraints` (default true, set in the Sketch Palette under Feature Options while Line is active). Turn it off to snap line endpoints to geometry without adding automatic direction or alignment constraints. Typed dimensions and the Snap checkbox are independent.
- `sketch_line_scale` (1…3, default 1: how thick sketch curves are drawn, a multiple of their usual width, in the open sketch and in finished ones; selected and hovered curves are as much wider; Preferences › Sketch › Sketch line thickness, #12374)
- `sketch_mirror_auto_line` (default true: opening Sketch Mirror uses the only preselected straight construction line of the active sketch as its reference; unselected lines do not count; false keeps manual reference selection)
- `sketch_move_classic` (default false: Move/Copy Sketch Entities shows its X/Y/Z triad, and a drawn 3D point drags freely; true: only its X Distance arrow, and a clicked drawn 3D point gets its own arrows, as before)
- `sketch_open_look_at` (default true: creating or editing a sketch turns the view to face it; false leaves the view as it is, and Look At faces the sketch when asked)
- `sketch_recent_snap` (default false: while drawing, the cursor snaps where the horizontal guide of one recent circle or arc centre or straight-edge midpoint meets the vertical guide of another; a free coordinate, with no constraint and no construction geometry. Off: those guides stay visual and the cursor does not move. The references come from `sketch_tracking_guides`, #8694)
- `sketch_snap_step_mm` (default 0: a point in a sketch snaps to the grid, whose step follows the zoom; 0.001…1000: it snaps to multiples of this length in millimetres at every zoom, from the sketch origin; set in the Sketch Palette under More, not on a Preferences page, #2604)
- `sketch_snap_to_point_clouds` (default false: while drawing, a sketch point snaps to a shown point-cloud sample near the cursor and lands where the sample projects straight onto the sketch plane; the point keeps plain coordinates; a drawing mode set in the Sketch Palette under Snap, not on a Preferences page, [point clouds](point-clouds.md#tracing-a-scan-in-a-sketch), #14352)
- `sketch_snap_to_visible_grid` (default true: a point in a sketch snaps to the nearest crossing of the lines the grid draws, #7114; false: the point snaps to a lattice ten times finer)
- `sketch_square_rectangles` (default false: Shift keeps its usual midpoint behavior. True: Shift makes Two-Point, Center, Rounded and 3-Point Rectangles square and adds an Equal constraint between adjacent straight sides. Two-Point and Rounded Rectangles use the larger cursor extent. Center Rectangles use twice the larger center-to-corner offset for their side length. 3-Point Rectangles keep the first edge and use an equal perpendicular side. For Two-Point, Center and Rounded Rectangles, a single width or height entered while Shift is held keeps the square after Shift is released. Two explicit sizes override the square action.)
- `sketch_state_icons` (default true: a sketch's icon in History and the browser takes the colour of its solve state, `sketch` under constrained, `sketch_fixed` fully constrained, `error` while its constraints conflict, and its tooltip names the state; false: every sketch row's icon and tooltip as before, #7245)
- `sketch_state_marks` (default false: a sketch's name in History and the browser follows `(-)` while it is under constrained and `(+)` while its constraints conflict, as some CAD trees mark them; fully constrained and empty sketches keep the name alone; the row's handles, search and rename keep the name; Preferences › Sketch, handle `prefs:sketch_state_marks`)
- `sketch_tab_always` (default false: the SKETCH tab stays in the ribbon right after MODEL while no sketch is open; a tool in its CREATE or REFERENCE section then opens Create Sketch, on the selected plane or planar face or else on the plane picked next, and starts in the new sketch, #7904)
- `slicer_file_name` (string, default empty: Send to Slicer names its file after the design, followed by a code, as before; otherwise the name of the file Send to Slicer writes, with the placeholders of `export_name` replaced, #16440; [export file names](book/src/guide/files.md#export-file-names))
- `smooth_wheel_zoom` (default true)
- `space_mouse_horizon_lock` (default false: the cap's twist rolls the view; true keeps the horizon level, so Tilt turns the view up and down, Roll and Spin turn it about the world's up axis, and a view already rolled is eased level; when the 3D mouse orbits freely too (`space_mouse_orbit_style`) the tilt goes on over the poles, the horizon still level)
- `space_mouse_model_pivot` (default false: Classic orbit around the view's centre; true opts into Traced orbit around the model for the 3D mouse and navigation bridge)
- `space_mouse_motion` (default `"object"`: the 3D mouse's cap moves the model the way it goes; `"target_camera"` moves the camera that way around the point the view turns about, so every axis moves the view the other way. The navigation bridge is not affected)
- `space_mouse_orbit_style` (default `"same_as_mouse"`: the 3D mouse and navigation bridge orbit as `free_orbit` says for the mouse; `"free"` turns on through the top and bottom views and `"turntable"` stops at them, whatever the mouse does)
- `space_mouse_sketch_orbit` (default false: the 3D mouse and navigation bridge pan and zoom a sketch seen square on and turn it only after the view is tilted; true lets them turn it too, as the mouse can)
- `stand_up_unknown` (`note` (default: a file whose header names no program known to save Y up and whose bodies seem to lie on their back (their flat area across Y outweighs their flat area facing down Z) gets a small note over the view, "Did this part open the wrong way up?", with Stand it up and Don't ask again as the handles `stand_up:stand` and `stand_up:never`, and its close (×) as `toast:stand_up:close` (also `stand_up:dismiss`); it goes by itself after 10 seconds and never blocks input), `ask` (the "Stand this part up?" dialog for every file from another program, SolidWorks too, without looking at how it rests, as before #7717), `off` (no offer); otherwise a SolidWorks file gets the dialog, or the note when its bodies clearly stand on Z already)
- `status_bar` (default false: a thin bar along the window's bottom edge, below History, handle `status:bar`: what is being edited (`status:editing`), the open sketch's state in its colour (`status:sketch`) and the design's units (`status:units`, a click opens the Units menu, whose rows run `document.units`); the sketch's state then leaves the view's top-left corner, #7243)
- `step_values` (default false) adds arrow buttons and Up/Down stepping to plain numbers in expression fields. Focused drag fields retain their own Up/Down handling when off. Setting it alone also sets wheel stepping for compatibility.
- `step_values_wheel` (boolean or null) controls wheel stepping over plain numbers, subject to `wheel_focused_only`. Null (the default) follows `step_values`. Send both fields to choose independently.
- `tab_double_click_renames` (default true: a double-click on the selected design's tab edits its name in the tab, handle `tab:rename`; Enter or a click elsewhere keeps the name through `component.rename` with `component: 0`, Esc cancels, and a name left as it was or blank changes nothing. A double-click on a view's sub-tab (`tab:view:<n>`) shows the view and edits its name in the sub-tab the same way, as the view's Rename row and F2 do, kept through `tab.view.rename`; false: a double-click on a tab maximizes the window, as the bar's empty space does, and one on a sub-tab only shows the view, as before; either way a tab's right-click menu offers Rename, handle `tab_menu:ui.renameTab`, which shows that design and edits its name the same way)
- `theme` (`dark`, `light`, `system` or a theme file's id: a built-in one such as `gruvbox-dark`, or an imported one; the reply's `theme_ids` lists them)
- `theme_export: true` (the reply's `theme_file` is the active theme, including a followed file; themes with options retain their authored definitions, defaults and overlays, while older themes keep the complete snapshot shape; saved option values are excluded; see [colour themes](book/src/guide/window-reference.md#colour-themes))
- `theme_follow` (desktop only, default `""`: a `solidcraft-theme/1` file's path to follow as the theme, reloaded within about a second whenever it changes and when the window gains the focus; the file is read at once, and a file that doesn't read keeps the last good theme; `""` stops following, as does setting `theme`; in the browser it is an error; the launch flag `--theme-file PATH` follows a file for one run without saving it; the reply's `theme_followed` is the path followed now or null, and `theme_follow_error` why its last read was not applied, or null)
- `theme_import` (a `solidcraft-theme/1` file's JSON or text: adds the theme and turns it on; the reply's `theme_imported` is its id)
- `theme_options` (default `{}`): a map of theme id to option-id/value map, merged per theme; `{"theme_options":{"my-theme":{"enabled":true,"amount":5}}}` changes those options, `null` resets one option, and an empty map resets that theme. Unknown themes or option ids, wrong types, unknown choices and out-of-range numbers refuse the entire call and name the key, before imports, removals, dialogs or other preference effects occur.
- `theme_remove` (an imported theme's id; also removes its saved option values)
- `timeline_2d` (default false: the History at the bottom is raised to the 2D Timeline, with a row for each component in a Modeling track and an Assembly track; false lowers it to the 1D strip. It follows the row's height, so dragging the row or the header chevron changes it too)
- `timeline_2d_cell_dots` (default true: empty cells in the 2D Timeline show a small alignment dot)
- `timeline_2d_component_activation` (default true: a click on a component's row label or radio dot in the 2D Timeline makes that component active)
- `timeline_2d_unsuppress_mode` (`restore_state` (default), `unsuppress_all`: unsuppressing a feature in the 2D Timeline keeps the dependents suppressed separately there in this session suppressed, or unsuppresses all dependents)
- `timeline_origin_bodies` (default false: the History on the left or under the browser starts with the active component's Bodies folder and the Origin, the browser's rows with their eyes, folds and menus; the bottom History is unchanged)
- `tint_shader` (string, default empty: none; `plugin-id/shader-id` colours the ribbon's icons, button blocks and panels with that installed plugin's tint, `shaders@0.2`)
- `toast_place` (`corner` (default: notices and offers stack in one column in the view's bottom-right corner, each 360 points wide, buttons right-aligned with the main action right-most, #7893), `centre` (at the bottom centre above the view toolbar, each as wide as its text, as before))
- `trackpad_pan` (default true: two-finger scroll pans, except Touchpad always zooms; pinch zooms)
- `trackpad_zoom_modifier` (`off` default, `cmd`, `alt`, or `ctrl`: hold this key alone for vertical scroll to zoom)
- `trusted_signing_keys` (string, default empty: fingerprints of signing keys whose signatures the app shows as verified, separated by commas; spaces inside a fingerprint, as `gpg --fingerprint` prints them, are ignored; any other valid signature is shown in grey with its fingerprint and names no user id; a user id inside a file is not proof)
- `ui_font` (an installed font family or a font file for the interface; empty for the built-in font; a `Family-Weight.ttf` file also takes its heavier sibling files for bold text, see [interface fonts](fonts.md))
- `ui_scale`
- `unlock_opened_assemblies` (Design, default false: a STEP, IGES or other CAD assembly opened from the window has its parts locked together until Unlock Contents. True: they are free and the design starts in Assemble mode, so each can be dragged at once, #25335). `doc.open` over the control channel takes its own `unlocked`, whatever this says.
- `up_axis` (`z`, `y`)
- `verify_opened_designs` (default false: opening a design verifies its signature and reports it, `doc.open {verify: true}`; off: opening does not read every payload again, and `file.verify` checks on request)
- `view_confirm_corner` (default false: while a dialog or a sketch is open, a check and a cross at the view's top right, handles `view:confirm:ok` and `view:confirm:cancel`, do what the dialog's OK and Cancel do, or Finish Sketch and Cancel Sketch; the axis view or cube moves down below them, #6709)
- `viewport_theme` (`theme` (default: the theme's own), `light`, `dark`: the 3D view in the Light or Dark theme's colours whatever the window uses, #4146)
- `wheel_focused_only` (default false). With wheel stepping on (`step_values_wheel`), set this to true to require keyboard focus and the pointer over the same field.
- `wheel_zoom_speed` (0.25 to 4, default 1: how far each wheel step zooms; the 3D mouse keeps its own speed)
- `window_system` (Linux: `auto` (default: XWayland whenever there is an X display, native Wayland on niri and Hyprland), `wayland`, `x11`; saved in `graphics.json`, applies at the next start; `SOLIDCRAFT_WAYLAND` overrides it)
- `windows_smooth_window_drag` (Windows only, default false: true draws nothing while the window is dragged by its title bar, so the window follows the pointer smoothly; animations and progress pause and the picture catches up when the drag ends; false keeps drawing during the drag, every move step rendering a frame, as the window moved before; applies at once; on other systems it is not listed and setting it is an error)
- `zoom_reverse`
- `zoom_stop_at_model` (default false: the 3D mouse and navigation bridge stop zoom at the surface in the middle of the view; drag-zoom holds its press point; independent of `zoom_to_cursor`)
- `zoom_to_cursor`

The built-in `gruvbox-dark` and `gruvbox-light` themes each expose the `contrast`
choice (`soft`, `standard` default, `hard`). For example:
`{"theme":"gruvbox-dark","theme_options":{"gruvbox-dark":{"contrast":"soft"}}}`.
The former `gruvbox-dark-soft`, `gruvbox-dark-hard`, `gruvbox-light-soft` and
`gruvbox-light-hard` ids remain accepted for compatibility and select the matching
family and contrast; replies and `theme_ids` expose only the two canonical families.
An explicit canonical option change or reset in the same call wins over the legacy
selection. Legacy option-map keys are also accepted; canonical keys take precedence
when both occur in a call. Imported themes cannot claim the retired built-in ids.

Theme option values persist per theme, including a followed file's own id, through the same
preference store in the browser and on desktop. Switching themes restores their saved values;
Interface's Restore page defaults clears them. Preference exports and settings profiles carry values;
`theme_export` carries the author's defaults. Saved entries that no longer fit a definition remain
stored and use the default with a notice; unknown ids have a notice and no effective value.

For the active theme, `theme_option_defs` lists the declared options in `ordered_options` order:
`id`, `type`, `default`, type-specific `min`, `max`, `step`, `unit` or choice `values` (each with
`id` and `label`), `parent`, `advanced`, `section`, `label`, `help`, `standard` and `available`.
Labels, help and choice labels use the current language with English fallback. Unavailable
definitions include `reason`; standard options currently have `available: false` and
`reason: "not implemented"`. `theme_option_values` contains the effective values, including
defaults and values of inactive children. `theme_option_notices` contains `{id, kind}` entries,
where `kind` is `unknown_option`, `wrong_type`, `unknown_choice`, `non_finite` or `out_of_range`.
Without an active theme file these fields are `[]`, `{}` and `[]`. Portable input
and output schema types live in `solidcraft_engine::schema::ui_prefs` (`PrefsParams`, `PrefsReply`).

Other `ui.prefs` parameters:

- `open` opens Preferences at General; Look: Appearance, Layout, Graphics; Work: Design, Sketch, Tools; Input: Navigation, 3D mouse, Shortcuts; or Extend: Assistant, Plugins, Privacy. Names are case-insensitive. Legacy aliases remain accepted: Interface → Appearance, Interface/navigation bar → Layout, Keyboard Shortcuts → Shortcuts, AI → Assistant, and Selection, Sketch & selection or Sketch and selection → Sketch. Replies use the canonical page name. The corresponding legacy `prefs:page:<name>` scenario handles also remain aliases of the canonical page rows.
- `button`: `ok`, `cancel`, `apply`, `defaults`
- Removed preferences a request may still send are accepted and ignored, and the rest of the request applies; the reply lists them in `ignored`. Removed this way: `cosmetic_threads` (cosmetic thread markings are always shown, 2026-12-14), `forms_compact_editor` (Form mode has one layout, the shared environment card, 2026-12-15). Other names this version doesn't have are refused.
- `stand_up: true` stands up a just-opened Y-up file, `stand_up: false` leaves it as it is ("Leave it": the offer, dialog or note, closes and `offer_stand_up` stays on). Both answer the offer of the active design. An offer belongs to the design its file opened in, and waits in that design's tab while another design is active. When the active design has no offer, `stand_up: true` is refused
- the dialog's buttons are the handles `stand_up:stand`, `stand_up:leave` and `stand_up:never`

`ui.workspace {workspace?: "design" | "render" | "drawing" | "plugin:<plugin-id>/<workspace-id>"}`
reads or changes the active workspace. Enabled plugins that declare `runtime.ui.workspaces` add their own
workspaces to the same switcher. Unknown, disabled or inapplicable workspaces return an error;
programmatic switching opens no dialogs. See [Plugin workspaces](plugins.md#plugin-workspaces).
Entering Render requires finishing the current modelling operation; returning restores
the Design camera. See [the integrated Render workspace](render-workspace.md).
Drawing currently exposes the native UI scaffold with a blank canvas. Planned
operations refuse engine execution; `ui.start` can inspect the agreed Base View,
Projected View, Dimension, Note and Revision Tag option layouts. `ui.prefs` accepts
`drawing_sheet_dock` (`top`, `bottom`, `under_browser`), `drawing_panel_side`
(`left`, `right`), `drawing_panel_width` (240–560) and `drawing_dimension_card`
(boolean, default `false`). Enable the latter to place dimensions with a card and
Finish instead of the docked panel and Cancel. Editing stays docked. These
preferences do not edit the source design.
See [Drawing UI implementation](drawing-workspace-ui.md).

`ui.inspect.render.live` reads automatic image feedback without launching or pumping
work. It includes enabled/paused, pending/running, capture generation, isolated job,
completed passes, target, sequence, current/stale image and error. These job
identities belong to the live scratch session and cannot be exported or selected as
completed results through the original document session. `view.render_live {paused:
true|false}` pauses/resumes feedback through the registered command; its headless
form validates and echoes the request without changing a document.

GPU adaptive checkpoints include optional `preview.adaptive` metadata in
`render.status` and `ui.inspect.render.live.adaptive`: `stage` is `pilot` or
`production`, `completed` and `target` count that phase's iterations, and
`pilot_samples`, `minimum_production_samples`, `maximum_production_samples` retain
the captured allocation bounds. The compatibility field `samples_per_pixel` is an
absolute completed pilot-plus-production iteration when this metadata is present;
it represents uniform SPP only when `adaptive` is absent. The checkpoint target is
the validated pilot count plus maximum production count. Pilot images never enter
the final image or raw master, and production iteration counts are not uniform
per-pixel sample counts.

### Sketch alignment guides

`ui.prefs {sketch_tracking_guides: true}` enables temporary horizontal and vertical dotted
alignment guides from hovered circle/arc centres and straight-edge midpoints (default true).
The guide spans the reference and cursor projection, including positions inside a circle.
The two most recent references are kept, and both guides can be drawn. A single guide does
not move the cursor. Set the preference to `false` to hide the guides. Snap suppression
(Alt, unless rebound) does the same for that gesture. Snapping the cursor to where those
guides cross is separate, and off unless `sketch_recent_snap` is true. While a drawing tool
waits for a point, `sketch_tracking_points` (default true) makes every shown sketch point
other than the origin a reference too (line and arc ends, rectangle corners, free points);
`false` keeps centres and midpoints only.

### Continuous camera motion

Continuous camera motion is also available through `engine.execute` with command
`view.navigate`: pass `camera` (from `ui.inspect`) and `motion: "pan" | "orbit" | "zoom"`.
Pan and orbit take `delta: [dx,dy]` in screen points (each within ±10000); pan also requires
`viewport: [width,height]` (each 1..1000000). Orbit accepts a world-space `pivot` with the
viewport size. Zoom takes `factor` (0.05..20, below 1 zooms in) and an optional world-space
`anchor`. The returned `camera` is applied immediately by the UI, without animation,
document edits, undo steps or a success-log entry per movement.

### Preview Reselect Modifier

Preferences > Keyboard Shortcuts > Modifier Keys controls **Hide preview for reselect**.
The default keeps the old platform-primary behaviour: Command on macOS or Control elsewhere
hides the preview even when extra modifiers are held. The modifier temporarily hides an active
feature preview so obscured geometry can be selected; it does not suppress the saved feature.
Manipulator drags prevent rollback for every choice.

`ui.prefs {"preview_reselect_modifier":"primary_at_least"}` selects the default, labelled
**Cmd + modifiers** or **Ctrl + modifiers**. It retains the old interaction with macOS
screenshot chords. To avoid that interaction, select `control` (physical Control alone),
`primary` (Command on macOS or Control elsewhere, alone), `alt` (Option on macOS), `shift`,
or `disabled`. These opt-in key choices require an exact match: extra modifiers, including
physical Control with Command on macOS, prevent rollback.

The setting follows Apply/OK/Cancel, the per-row Reset button and Restore page defaults, and
is included in shortcut exports. Older settings without it retain `primary_at_least`.

## MCP

`solidcraft-cli mcp --connect 127.0.0.1:PORT` bridges an MCP client (an AI agent) to this
channel; see [mcp.md](mcp.md).

## Example

```text
{"id":1,"method":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}}
{"id":2,"method":"engine.execute","params":{"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[40,30]}}}
{"id":3,"method":"engine.execute","params":{"command":"solid.extrude","params":{"distance":20}}}
{"id":4,"method":"engine.execute","params":{"command":"solid.fillet","params":{"edges":[[0,0,10]],"radius":3}}}
{"id":5,"method":"ui.screenshot","params":{"path":"/tmp/part.png"}}
```

Preferences → Navigation → View navigator offers **Signed axes** (the default) and **Custom**; a
right-click anywhere on the navigator offers the same two. This choice is saved independently of
the mouse preset. The control channel selects it with `ui.prefs {"navigator_style":"axes"}` or
`"custom"`. A saved style this version doesn't know loads as signed axes; `ui.prefs` and
`view.navigator` refuse one with an error. Existing settings without this field keep signed
axes. Signed-axis tips choose principal views; clicking an aligned tip again reverses the view.

Custom draws a body in place of the signed axes; a click on one of its faces looks straight at it,
and with `navigator_fit` on it also frames the model. Picking Custom from the navigator's menu
opens the Custom View Navigator panel, with OK and Cancel: pick the body in the view, then its
texture (`themed`: the theme's navigator colours; `modeled`: the body's own appearance and the
view's edge colour) and whether the rotation arrows and Home button go around it. The navigator
previews the panel's choices while it is open. OK runs `view.navigator`, which scripts and
`engine.execute` run too without opening anything:
`{"style": "custom", "body": "Body1", "texture": "modeled", "arrows": true, "home": false}` (any
subset; `"body": null` goes back to the signed axes) returns the whole navigator. A body of up to
10,000 triangles is kept exactly. A body with more is thinned to fit when it can be: its outlines
lose their collinear points and its flat faces are triangulated again, which often is enough;
if not, the outlines are moved by at most 0.025%, then 0.05%, then 0.1% of the body's longest
side (far under a pixel at the navigator's size), whichever is the least that fits. Every face
stays, so its colour does, and the surface stays closed. A body that cannot be brought to
10,000 triangles that way (a mostly curved one, say) is refused. So is a long or flat one:
measured across the axes and the diagonals, its thinnest width must be at least a fifth of its
widest. The body is kept as a
snapshot with the preferences and in settings profiles (`settings.profile.*`, as `view_gizmo`), so
it stays across runs and designs and travels with an exported profile.

Hold Shift during an orbit gesture to snap to the nearest standard or diagonal view. This applies to
right-drag, the Orbit navigation tool, and dragging either view navigator. Under the default preset,
Shift+middle also orbits with snapping; middle alone pans. The custom navigator's inward-pointing
arrows orbit by 90 degrees; the curved arrows at the upper right roll the view by 90 degrees, and
its Home button at the upper left returns to isometric. View changes ease through intermediate
orientations when Navigation animated view changes is enabled (the default), at the configured
animation speed.

`view.navigate` runs through the command engine. Programmatic callers pass `camera`
and either `direction: [x,y,z]` in the camera's up-axis frame or `action` (`left`, `right`, `up`,
`down`, `clockwise`, `counterclockwise`, `turn_around`, `home`, `fit`). `turn_around` turns
180° about the screen's vertical axis, keeping screen up, the camera target, zoom and projection.
The axes navigator exposes this action beside Home. Preferences › Navigation can hide its
Turn Around button (`navigator_turn_around`, enabled by default).
`fit: true` with a `direction` or a
turn asks for the whole model to be framed from the new direction as well, as `home` does. The
result contains `camera` and `fit`. A `direction` turns the view the shortest way, so a
rolled view keeps how the screen is turned (squared to a quarter turn along an axis); an
upright view, looking neither straight up nor down, stays upright. UI callers apply the camera with their animation
preference, without editing the design. The Navigation preference `navigator_fit` (off by
default) makes every view chosen on a view navigator frame the model this way:
looking at its middle from the one distance that fits its bounding sphere, which Home then shares.

Shift-orbit snapping includes 45-degree edge views and isometric corner views, with a
lightly damped spring transition and a small boundary margin to prevent flicker.

### Command search

`ui.palette {text?, open?}` opens command search under the ribbon search field; `open: false`
closes it. `ui.start {command: "ui.palette"}`, clicking `ribbon:search`, and S open the same
popup. This is UI routing: `engine.execute` continues to run commands without opening dialogs.
The query is limited to 4096 Unicode characters, with at most 80 visible results.

`shortcut:search` and `palette:search` identify the editor; `ribbon:search_popup` and
`palette:outer` identify the popup. Command rows retain `menu:<command id>`; design rows use
`menu:search:design:<index>`. Up/Down choose an enabled row, Enter runs it, Tab fills its id or
name, and Esc closes. Typing `command.id {"parameter": value}` validates JSON live and runs
through the same engine entry as `engine.execute`. Shift+Enter runs JSON and keeps the query
open. Invalid JSON stays editable and reports the parser's error. Feature results open their
existing edit tools; parameter results open Change Parameters filtered to that name.

### Saving several designs before closing

`ui.documents {"action":"close_all"}` (or `close_others` with the tab `index` to keep,
or `quit`) returns one `save_prompt` list when more than one target design has unsaved
changes. Only tabs in the addressed window participate. Each row starts selected.
Read with `ui.documents {}`; change all ticks and answer in one call:
`ui.documents {"save_indices":[0,2],"answer":"save"}`. Indices must belong to the
pending list; invalid lists return an error without answering. An empty list saves
nothing and still closes every target, discarding their unsaved changes. Without `save_indices`, `answer:"save"` saves the current ticks.

Answer an individual row with `ui.documents {"save_row":0}` or
`ui.documents {"discard_row":0}`, using its current tab `index` from `save_prompt`.
Save asks for a location if needed and closes only that tab after a successful write;
a cancelled picker or failed save leaves the row and prompt unchanged. Discard closes
only that tab without saving. Remaining tab indices shift after a tab closes, so read
the returned list before answering another row. The grouped prompt stays open even
with one row left; answering the last row completes the pending close or quit.

Selected designs save in tab order through the existing interactive save flow;
never-saved designs ask for a location. Cancelling a picker or failing a save stops
the close and keeps every remaining tab open, including tabs already saved successfully.
`answer:"dont_save"` discards all target changes and completes the close;
`answer:"cancel"` keeps every remaining tab open. This is an explicit UI workflow;
`engine.execute` save commands continue to require paths and never open pickers.
With `ui.prefs {"save_prompt_one_at_a_time":true}`, the previous individual prompts
are used instead (default: false). One unsaved target always uses the original prompt.

Command catalogue entries (`engine.commands`, `solidcraft-cli commands`, and MCP
`list_commands` with `compact: false`) include `ribbon`, a list of default built-in
placements `{tab, group, label, in_menu}`. Names are English captions; `in_menu`
marks a group menu entry rather than a promoted button. For example, `sketch.create`
includes Model › Sketch › New Sketch, and `parameters.change` includes Configure.
An empty list means the command has no ribbon placement. These defaults precede
user customisation and responsive overflow. The existing `label`, `tab`, and
`panel` fields retain the command's own label and legacy categories; they do not
describe ribbon placement. MCP field projections can omit `ribbon`.
