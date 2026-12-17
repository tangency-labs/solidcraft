# Docking protocol

**Status:** draft, open for review. This document is version 2 of the protocol of `craft-dock`,
the crate that docks one Craft app inside another app's window: the design. The code speaks version
2's transport, envelope and session on the desktop, with what version 1, the prototype, did moved
onto them ([Version 1](#version-1-the-prototype) says what that was); the rest of version 2 is not
built yet.

## Revisions

The document's own changes, newest first; each commit is on SolidCraft's `dock` branch.

| Date | Commit | Change |
|---|---|---|
| 2026-12-15 | | Web undocking built: the session moves to a window the host opens, the state over a channel the host brokers between the two pages (not storage); the bootstrap's `resume` and move port, the `Move` offer, `session.bad_resume`; the undo history does not move on the web |
| 2026-12-15 | | Web: `document` agreed in the page sessions: the host's Save saves the guest's work, and a save pressed in the guest comes to the host |
| 2026-12-15 | | Web: `look` and `keys` agreed in the page sessions too, handed to the app through the desktop's handoff; `keys.pressed` from the `iframe` |
| 2026-12-15 | | Web: the host clips the `iframe` around its own overlays and takes its pointer under a modal; a reloaded guest page is docked again once, then shown as left; `session.close` on the web; the token is the gate where `frame-ancestors` cannot be sent; the clipboard always allowed |
| 2026-12-14 | | Web, as measured: the guest asks for its bootstrap (`Ready`), the host answers once; the `iframe`'s clipboard is allowed at its creation; `frame-ancestors` needs a header GitHub Pages cannot send; an `iframe` over a canvas-drawn host takes only the part its controls leave free |
| 2026-12-14 | | `keys`: the host's keyboard shortcuts for the actions both apps have, which the guest follows while docked, and a key of an action the host owns pressed in the guest goes to the host (`keys.pressed`); the host keeps its own keys while the guest has the keyboard; `look` carries every table a theme file sets (radii, borders, icon palette besides the colours) |
| 2026-12-14 | | `commands` version 2 built: catalogues both ways (`commands.list`, `commands.changed`), runs both ways, long commands with `core.progress` and `core.cancel`; `commands.unknown`, `commands.disabled`, `commands.failed` |
| 2026-12-14 | | `clipboard` built (paste into the guest, its copies to the host); `session.presentation` and `session.ended`; `layer3d` version 1 has no depth texture, version 2 adds it; `look.refused`, `look.replaced` |
| 2026-12-14 | | Version 2's transport, envelope and session built on the desktop; version 1's messages moved onto their version 2 methods and notes (`commands` at version 1: `commands.run` without the catalogue); the version 2 session is the one the test reads |
| 2026-12-14 | | Version 2 in layers: transport (desktop IPC, web iframe), envelope (requests, notes, cancel, progress, failures), session (handshake, web token, liveness, undocking), presentation (desktop textures, web iframe), features; command catalogue, long commands, commands both ways, agents (`mcp`, tools `fieldcraft_*`) |
| 2026-12-14 | `7ca9c9a13f` | Embedding is called docking: `craft-dock`, `CRAFT_DOCK_CHANNEL`, `app.dock.*` |
| 2026-12-13 | `4eae65ceff` | Look: the host's colours by name and `LookTaken`, as built |
| 2026-12-13 | `fa335d55b7` | What it looks like (screenshots) and Examples (host code, guest code, a session on the wire, checked by a test) |
| 2026-12-13 | `d060a67899` | Shared view: the grid's `bounds`, and line widths in pixels |
| 2026-12-13 | `72568a8f9c` | Popups: the part's room, `PopupsShown`, `Surface::Popups`, as built |
| 2026-12-13 | `cd0bfd238c` | Size: `Resize` carries `clear`, the part of the panel the host's controls leave uncovered |
| 2026-12-13 | `c5bb73ba49` | Shared view built: `View` and `ViewChanged` in version 1 |
| 2026-12-13 | `14096bbd1c` | Shared view: one camera, projection, style and grid in both apps |
| 2026-12-13 | `e1ac48bf3a` | Commands the host owns, by role |
| 2026-12-13 | `f04e2e57b6` | Tool sets: several shown as one workspace, their tabs in one row |
| 2026-12-13 | `580e0782a4` | Preferences: the expertise level |
| 2026-12-13 | `a7adf55247` | Settings: the guest's own settings in the host's settings window |
| 2026-12-13 | `42b104fb97` | One app to the user: shared look, preferences and notices |
| 2026-12-13 | `0b3cc2b355` | 3D layer: lock-step with the host's camera |
| 2026-12-11 | `1765cbf907` | 3D layer: the camera's `clear`, where the guest may annotate |
| 2026-12-11 | `d14d185d82` | Commands the host owns: the guest leaves out the tools the host provides |
| 2026-12-11 | `b35e20e757` | Design link and 3D layer built in version 1 |
| 2026-12-11 | `5a28003622` | Surfaces, tool sets and commands built; FieldCraft's ribbon in SolidCraft's |
| 2026-12-11 | `e51bc68049` | Surfaces, the 3D layer, document and design |
| 2026-12-11 | `ae86cd7fae` | Frames name the part of the texture they fill |
| 2026-12-11 | `a97f5f556e` | First version: transport, handshake, textures, frames, input, ending |

## What it is for

A SolidCraft user opens FieldCraft from SolidCraft's Workspace menu to set up a simulation of the
design and see its results on it; a FieldCraft user opens SolidCraft inside a FieldCraft panel to
change the geometry. The app inside (the **guest**) is its own program: its own process on the
desktop, its own page in a browser. It runs its own code and draws its own interface. The app
outside (the **host**) shows the guest in its window, owns the window, and decides what of the
guest it shows. Either app can be host or guest.

Six rules shape the protocol:

1. **Two programs, always.** Neither app is linked into the other. They share a protocol and a
   few crates of plain code (the theme, the grid's rules), never a running process or a page.
2. **Pixels never travel through the channel.** On the desktop the guest draws into GPU textures
   both processes open; on the web the browser composites the guest's own page. The channel only
   carries messages.
3. **The channel is private to the two apps.** On the desktop the host starts the guest and hands
   it one end of a channel no other process can reach. On the web, where any page can post to any
   window, the two pages check each other's origin and the guest proves itself with a token
   ([Session](#session)).
4. **Design data does not travel through this protocol.** Geometry and models stay in the apps'
   own files: the protocol names a file ([Design](#design)), never its contents. Each app saves its
   own work in its own file ([Document](#document)).
5. **One app, as far as the user can tell.** Inside the host the guest looks and behaves like the
   host: the host's theme, language, units and navigation, and its messages where the host shows
   its own ([Shared look and preferences](#shared-look-and-preferences)). An agent driving the
   host reaches the guest's tools through the host ([Agents](#agents)).
6. **The host decides what it shows of the guest.** The guest offers its surfaces and tool sets;
   the host places the ones it wants and keeps its own menu, workspace switcher and way back. The
   guest never takes the host's controls into its own interface. Docking and undocking are the
   host's call too ([Undocking](#undocking)).

The model is Wayland's: the host plays the compositor and the guest plays the client. The
protocol keeps Wayland's rules (textures as separate objects, a frame is one atomic commit, a
texture goes back to the guest only when the host's GPU is done with it, frames are drawn when the
host asks for them, a resize is answered by a frame that names it, features have their own
versions). It does not speak Wayland itself. Wayland's libraries are Unix-only, and its
texture-sharing extensions carry Linux buffers only, so each platform would need private
extensions anyway. Sections name the Wayland interface they follow, for readers who know it.

## What it looks like

SolidCraft hosting FieldCraft, as version 1 runs it. The user designs a bracket in SolidCraft's
Design workspace and picks Simulation from the Workspace menu.

![SolidCraft's Design workspace: a bracket, 120 mm long, with a bolt hole and a rounded end, shaded with edges on the workspace grid, under SolidCraft's floating ribbon.](docking-protocol/1-design.png)

The Simulation workspace is FieldCraft, running in its own process. SolidCraft keeps its app bar,
its menu and its workspace switcher; FieldCraft's tabs and buttons sit in SolidCraft's ribbon card
(the `Ribbon` part, [Surfaces](#surfaces)), and the rest of FieldCraft (its browser, its viewport,
its stages bar) fills the panel under it. FieldCraft has opened SolidCraft's design as its geometry
([Design](#design)) and meshed it.

![The Simulation workspace: SolidCraft's app bar and workspace switcher, FieldCraft's Geometry, Mesh, Materials and other tabs in SolidCraft's ribbon card, and below it FieldCraft's browser, view, Study card and stages bar, showing the bracket meshed in 9,406 tetrahedra from the same camera.](docking-protocol/2-simulation.png)

Back in Design, FieldCraft's results lie on SolidCraft's own view of the design: FieldCraft draws
them from SolidCraft's camera into the `Layer3d` part ([3D layer](#3d-layer)) and SolidCraft
composites it over its view, so they turn with the design as the user orbits.

![SolidCraft's Design workspace again, the bracket coloured by FieldCraft's von Mises stress results, highest at the bolt hole, with FieldCraft's legend in the corner SolidCraft's controls leave free.](docking-protocol/3-results-on-the-design.png)

Both workspaces show one view of the design ([Shared view](#shared-view)): the same camera,
projection, style and grid, and the same area of the window, so switching between them changes the
tools and not the picture.

![The same wireframe view of the bracket twice, side by side: on the left in SolidCraft's Design workspace, on the right in the Simulation workspace drawn by FieldCraft, with the same camera, the same grid and the bracket at the same place and size.](docking-protocol/4-one-view.png)

## Layers

Five layers. Each knows nothing of the ones above it, and only the bottom two differ between the
desktop and the web.

| Layer | Owns | Desktop | Web |
|---|---|---|---|
| 1. [Transport](#transport) | moving whole messages, in order, between the two apps; seeing the other side go | a private socket pair (Linux, macOS) or standard input and output (Windows), each message behind its length; handles beside it | an `iframe` and a `MessageChannel` port; each message one `postMessage` |
| 2. [Envelope](#envelope) | requests and their answers, notes, cancelling, progress, failures | the same | the same |
| 3. [Session](#session) | the handshake, the features both speak, liveness, undocking, ending | no token: the channel is private | the token, its renewal every 5 minutes, origins |
| 4. [Presentation](#presentation) | where the guest shows in the host's window, its frames and its input | shared GPU textures; the host forwards input | the guest's `iframe`, placed by the host; the browser gives it its input |
| 5. [Features](#features) | what the two apps do together: the document, the design, the view, the look, commands, agents | the same | the same |

A feature never depends on how messages travel or how pixels reach the screen, so every feature
works on both, except where its section says it needs a desktop presentation (the 3D layer:
[On the web](#on-the-web)).

## Transport

A transport moves whole messages between the two apps, in order, without loss, and tells each side
when the other is gone. It does nothing else: it does not look inside a message.

### Desktop

| Platform | Channel | How the guest finds it |
|---|---|---|
| Linux, macOS | a Unix socket pair; the guest inherits one end | `CRAFT_DOCK_CHANNEL=<descriptor number>` |
| Windows | the guest's standard input and standard output | `CRAFT_DOCK_CHANNEL=stdio` |

- The host starts the guest with the variable set; its presence is what makes an app start as a
  guest. A guest on Windows never writes to standard output: logs go to standard error.
- A message is a 4-byte little-endian length followed by that many bytes of UTF-8 JSON, one
  [envelope](#envelope). A message longer than 4 MiB is a protocol error.
- Handles (texture memory, fences, a file's bytes) are not in the message's JSON. They travel
  beside it, in the platform's own way ([Handles](#handles)), in the order the message lists them;
  on Windows a frame goes on with them after its JSON.
- Either side closing the channel, including by crashing, is end of stream for the other: for the
  host the guest is gone, for the guest it means the same as `session.close`.
- No other process can reach the channel, so the desktop transport needs no token
  ([Session](#session)).

### Web

The host page shows the guest page in an `iframe` and gives it one port of a `MessageChannel`:

1. The host creates the `iframe` with the guest's URL, from an origin it is configured to dock
   (`https://fieldcraft.example`). The URL comes from the host's build, never from its page's
   address, so no link can make the host hand its port to another site.
2. The guest page, once it listens for the bootstrap, asks for it:
   `window.parent.postMessage({ craftDock: 2 }, hostOrigin)` for each host origin it accepts (the
   browser drops the ones that are not its parent's). A page in a window of its own that a host
   opened ([Undocking](#undocking)) asks its `window.opener` the same way. A wasm page listens long after its `iframe`
   fires `load` (FieldCraft: `load` at 0.3 s, the app running at 12.6 s), so a bootstrap posted at
   `load` would be lost.
   While its app loads, before it can ask, a page may say how far it is:
   `window.parent.postMessage({ craftDock: 2, loading: { done, total? } }, "*")`, the bytes of its
   app it has and the whole when known. It carries nothing but those two numbers, so it needs no
   origin; the host takes it only from its `iframe`'s window and the guest's origin, as an ask.
3. The host answers an ask whose `event.source` is the `iframe`'s window and whose
   `event.origin` is the guest's with one bootstrap and a fresh random token of 32 bytes:
   `iframe.contentWindow.postMessage({ craftDock: 2, token }, guestOrigin, [port2])`, the exact
   guest origin as the target, never `"*"`, so no other page receives the token or the port. It
   answers the first ask and one more, the page loaded again ([Web token](#web-token)); any ask
   after that gets nothing.
4. The guest accepts a bootstrap only when `event.source` is the window it asked (its parent, or
   its opener) and `event.origin` is one of the host origins it is configured to accept, with
   exactly one port beside it (two when it resumes a session, [Undocking](#undocking)), and takes
   the port. It ignores every other message posted to its window but the host's offer of a move's
   port.
5. From then on every message is one `port.postMessage([envelope, ...handles])`: the envelope, a
   JSON value, then the handles beside it, `ArrayBuffer`s transferred with it (a design's file);
   nothing goes through `window.postMessage` again.

- The only handles on the web are bytes (`ArrayBuffer`): no texture or fence handle exists there.
- A browser does not tell a port that the other side is gone, so liveness is the session's
  ([Liveness](#liveness)). A guest page that is being unloaded sends `session.goodbye` from its
  `pagehide` handler, as far as the browser lets it.
- The guest page is served with `Content-Security-Policy: frame-ancestors <host origins>`, so no
  other site can frame it. It must be a header: browsers ignore `frame-ancestors` in a `<meta>`
  tag, and GitHub Pages, where both apps' web builds are served today, sends no headers of a
  site's choosing, so a guest served there can be framed by any site. There the token check is
  the gate: the bootstrap goes only to an accepted host, and a host takes only the hello that
  carries its token.
- The host's `iframe` carries `sandbox="allow-scripts allow-same-origin allow-downloads"` and
  `allow="clipboard-read; clipboard-write"`. The browser reads an `iframe`'s permissions policy
  when its page loads, before any session, so the host gives the clipboard to every guest it docks
  (it chose the guest's origin), and the guest's page uses it itself ([Clipboard](#clipboard)).
  The clipboard is always allowed: the `iframe` cannot wait for the features to be agreed.

## Envelope

Every message is one of three kinds, the same on every transport:

```
request   { "req": u64, "method": String, "params": Json, "timeout_ms"?: u32 }
response  { "res": u64, "result": Json }
          { "res": u64, "error": Failure }
note      { "note": String, "params": Json }
```

- A **request** asks for an answer: exactly one **response** with the same id comes back, its
  `result` or its `error`. Ids are chosen by the sender, unique among its open requests, rising
  from 1; each side has its own.
- A **note** asks for nothing back.
- Either side may send requests: the host asks the guest to save, the guest asks the host to run
  one of the host's commands.
- `method` and `note` names are `feature.verb` (`design.open`, `frame.ready`). A side never sends a
  method or note of a feature the two did not agree ([Features](#features)), so an unknown one is
  a bug: a request is answered `core.unknown_method`, a note is a protocol error.
- `timeout_ms` says how long the sender will wait. The receiver may refuse at once with
  `core.timeout` when it cannot answer in time; past it, the sender treats the request as failed
  and sends `core.cancel`.
- Unknown fields are ignored, so a field may be added to a message in a later feature version
  without breaking an older peer. A field is never removed or retyped inside a major version.

### Cancel and progress

```
note  core.cancel    { "req": u64 }
note  core.progress  { "req": u64, "done": f64, "total"?: f64, "message"?: String }
```

- `core.cancel` asks the receiver of a request to stop working on it. It still answers, with its
  result if it finished first, or with a `Failure` of class `Cancelled`.
- `core.progress` is sent by the side working on a request, about it, as often as the user
  can notice (at most 10 a second). `done` and `total` are in the request's own unit (elements
  meshed, iterations solved); without `total` the work's size is unknown.
- Both work in either direction.

### Failures

```
Failure { "class": Class, "code": String, "message": String, "remedy"?: String }
```

| `class` | Meaning | Example |
|---|---|---|
| `Refused` | the request was understood and declined: bad parameters, a state that does not allow it | a design file the guest cannot read |
| `Unavailable` | the side cannot do it now or at all: a feature not agreed, a command it does not have | `commands.run` of an unknown command |
| `Cancelled` | stopped by `core.cancel` | |
| `Timeout` | not answered within `timeout_ms` | |
| `Defect` | a bug on the side that answers: an invariant broken, a panic caught | |

- `code` is stable and machine-readable (`core.unknown_method`, `core.bad_params`,
  `design.unreadable`), `message` is for a person, in the language the host set, and `remedy`
  says what the user can do, when there is something.
- The protocol's own codes are `core.unknown_method`, `core.bad_params`, `core.timeout`,
  `core.cancelled`, `core.not_agreed`, `core.unwritable` (a `Defect`: the side's own answer did not
  serialize), and the session's (`session.*`, [Session](#session)).

### JSON-RPC and MCP

The envelope maps one to one onto JSON-RPC 2.0, and so onto the Model Context Protocol, without
being either (its failures carry a class and a remedy, which JSON-RPC's error object does not):

| Docking | JSON-RPC / MCP |
|---|---|
| request `{req, method, params}` | request `{id, method, params}` |
| response `result` | `result` |
| response `error` | `error`; for an MCP tool call, a tool result with `isError: true` and the failure as its structured content; `core.unknown_method` and `core.bad_params` are -32601 and -32602 |
| note | notification |
| `core.progress` | `notifications/progress` |
| `core.cancel` | `notifications/cancelled` |

## Session

### Handshake

The guest speaks first, with one request; the host's answer is the session's start.

```
guest  request  session.hello  { protocol: 2, app: AppInfo, features: {String: u32},
                                 token?: String, resume?: String }
host   response                { app: AppInfo, features: {String: u32}, display: Display }
host   error                   Failure            (the host refuses the guest)
```

- `AppInfo` is `{ id, name, version, icon? }`: `id` the app's lowercase identifier, which also
  prefixes its tools ([Agents](#agents)) (`"fieldcraft"`, `"solidcraft"`), `name` the name a person
  reads, `version` its release (`"0.10.1"`), and `icon` its app icon as an asset, `{ media_type,
  text }` (`media_type` `"image/svg+xml"`, `text` the SVG), taken from the app's own master icon.
  The other side shows it for the app (SolidCraft: on the workspace card and the Workspace menu's
  row) and keeps the last one it got, so it shows it before the app runs next time; a later hello's
  icon replaces it.
- `features` maps each feature a side speaks to the highest version of it it speaks
  ([Features](#features)). The host answers with the agreed ones: each feature both list, at the
  lower of the two versions.
- `token` is the web bootstrap's token, sent back to prove this page is the one the host framed. It
  is absent on the desktop. A web host that gets a missing or wrong token refuses the guest with
  `session.bad_token` and removes its `iframe`.
- `resume` names an earlier session this guest continues ([Undocking](#undocking)).
- `display` is what the guest needs before its first frame: `{ size: Size, scale: f32, dark: bool,
  shown: bool, adapter?: Adapter }`. `adapter` is present on the desktop only ([Textures](#textures)).
- The host refuses with `session.protocol` when `protocol` is not one it speaks, with
  `session.core` when `core` is missing on either side or its versions differ, and with
  `session.presentation` when the guest lacks the presentation the host requires (`frames` on the
  desktop, `iframe` on the web).

Each feature that has an initial state sends it right after the handshake (the tool sets, the
parts the host places, the look, the design), in that feature's own messages.

### Web token

On the web the session has a secret: the token the host made for this `iframe`. It is what lets a
guest page prove it is the one the host framed when it says hello (and, undocked, when it says
hello again from another window), and the only thing a page that was given a port by mistake
would lack.

```
host  request  session.renew  { token: String }      → {}
```

- The host sends a fresh token every 5 minutes. The guest answers once it holds it, and the old
  token stops being accepted at that answer. A guest that misses the renewal keeps its session,
  since the port stays theirs.
- A guest page that loads again (a reload, a crash of its page) loses its port and its token:
  its session ends. The host docks it again once, by itself: the fresh page asks, and gets a
  fresh bootstrap and token (when the old session ends first, the host loads the page again
  itself). If that docking fails or its session ends too, the host removes the `iframe` and shows
  that the guest left, offering to open it again.
- A token is 32 random bytes from `crypto.getRandomValues`, written as 64 lowercase hex digits. The
  host accepts the token in force and, while a renewal waits for its answer, the fresh one; a
  renewal unanswered for as long as liveness waits for a quiet peer (20 seconds) fails, and the
  old token stays.
- The token never leaves the two pages: it is not written to storage the guest's origin shares
  with other pages, not put in a URL, not logged.
- The desktop has no token and no renewal: the channel is inherited by the guest process alone.

### Liveness

```
either  request  session.ping  {}      → {}
```

- On the web each side pings every 5 seconds while the other is quiet; three pings unanswered
  mean the other side is gone, as end of stream does on the desktop.
- A page answers and sends pings from the port's message event and a timer, never from its
  drawing: a hidden `iframe` may draw no frames.
- On the desktop end of stream already says it; a side may still ping, for example to measure the
  other's delay.

### Ending

```
host   request  session.close    {}      → {}
guest  note     session.goodbye  { reason: Reason }
either note     session.error    { message: String }
```

- `session.close` asks the guest to end. It keeps unsaved changes for recovery, the way its own
  forced quit does, answers, and exits (on the web its page stops drawing; the host removes the
  `iframe` at the answer, the guest's `session.goodbye` or the session's end). A guest that has
  not ended 5 seconds after `session.close` is ended: a desktop guest is killed, a web guest's
  `iframe` removed.
- `session.goodbye` is a guest closing by itself: `reason` is `Closed` (the user closed it from
  inside) or `Crashed` (it is about to stop on an error it caught). The host shows that it stopped
  and offers to start it again.
- `session.error` says what was wrong, for the log, and the sender closes the channel. Nothing
  unexpected is ignored silently.
- A request still open when the session ends, either way, fails on the side that sent it with a
  `Failure` of class `Unavailable` and code `session.ended`: a save the guest never answered is
  reported as lost.

### Undocking

Feature `undock`. The two apps split into two windows and come together again, the guest keeping
everything it was doing: its model, its selection, its undo history, a job it runs. To the user it
is one move of a panel.

```
guest  note     undock.wanted  { docked: bool }
host   request  undock.out     { rect?: Rect }   → {}
host   request  undock.in      {}                → {}
guest  note     undock.closed  {}
```

- **Who decides.** The host (rule 6). The user asks from either side: the host's "Open in own
  window" on the guest's panel, or the guest's own (an undocked guest's "Dock in SolidCraft", a
  button its window shows while it has a host). The guest's asks arrive as `undock.wanted`; the host
  then sends `undock.out` or `undock.in`, or does nothing.
- **Out.** `undock.out` makes the guest its own top-level window, at `rect` in screen points when
  given (where its panel was), with its own window chrome: title bar, its own menu and status bar
  as when it runs alone. The host stops showing every surface of the guest (panel and parts) and
  sends nothing for them until `undock.in`. The guest answers once its window shows.
- **The session stays.** Undocked, the channel and every feature that does not draw into the host
  carry on: the design still comes from the host, the host's Save still saves the guest's work, the
  look and preferences still follow the host, the host's agents still reach the guest's tools. The
  user sees two windows of one app.
- **In.** `undock.in` takes the guest back: it closes its own window and draws into the host's
  surfaces again, which the host places as before ([Surfaces](#surfaces)). The guest answers once
  its first frame for them is ready.
- **The guest's window is the one it has alone.** Undocked, the guest opens the window it opens
  on its own, built from the same description (its title bar or the system's, its app id, icon and
  sizes), and shows its own title bar, menu and window controls in it. Only its place and size come
  from the host's `rect`.
- **The host's workspace while the guest is out.** The host stops showing the guest's workspace:
  it shows the one it showed before it, with none of the guest's surfaces or controls. Choosing
  the guest's workspace docks the guest back. While the guest is out, the host's workspace menu
  holds the guest's Dock and Close. SolidCraft: Workspace › Simulation docks FieldCraft back, and
  Workspace › Dock FieldCraft and Close FieldCraft sit under it; docked, the Simulation ribbon ends
  with "Open FieldCraft in its own window".
- **Closing the undocked window** keeps the guest, docked again and hidden, on both platforms: the
  guest says `undock.closed`, the host stays in its own workspace with none of the guest's
  surfaces, and choosing the guest's workspace again shows the guest as it was. On the desktop the
  guest process stays: the note carries nothing, and the host docks it back at once (`undock.in`),
  hidden. On the web the page goes with its window: the note carries what it holds, as a move does
  (`{ kept: { state, blobs } }`, `blobs` the lengths of the bytes beside the note), and the host
  keeps those bytes, with no page running for them, until the guest's workspace is chosen (below).
- **Desktop.** The guest process is the same before and after: it opens a window of its own and
  moves its drawing there, its GPU device and state untouched.
- **Web.** A page cannot move to another window, so the session moves, with the same messages:
  1. The host opens the guest's URL in a new browser window or tab, an ordinary one as a link opens
     (`window.open` with no window features, so never a chromeless popup, and without
     `noopener`), inside the user's click: a browser opens a window only within a click's activation, so
     `undock.out` is the host's own move, and a guest's `undock.wanted { docked: false }` may meet
     a blocked window. It hides the `iframe` at once: nothing done there from then on would move.
  2. The host makes a move's channel and bootstraps the new page as in [Web](#web), from its
     opener, with `{ craftDock: 2, token, resume }` and two ports beside it: the new session's and
     one end of the move's channel. `resume` is the session's id. The new page says
     `session.hello` with that `resume` and its new token; the host refuses any other with
     `session.bad_resume`, and a `resume` where it starts a new session the same way.
  3. The host sends `undock.out` over the old page's session. Once the new page's session runs it
     offers the old page the move's other end: `{ craftDock: 2, moving: true }` and the port,
     posted to the guest's origin. The two arrive in either order; the old page waits for both.
  4. The old page sends the guest's whole working state over the move's channel, once:
     `{ craftDock: 2, state, blobs }`, `state` a JSON value the guest reads and `blobs` its bytes,
     each `ArrayBuffer` transferred. Nothing goes through storage, which the browser partitions by
     the page on top: a framed page and the same origin's window do not share it. The new page
     opens it and answers `{ craftDock: 2 }`, or `{ craftDock: 2, error }`.
  5. At that answer the old page answers `undock.out`; the host makes the new page's session the
     session and removes the `iframe`. A move that fails or takes too long (the host waits a
     minute: the new page loads the whole app first) is undone: the new window closes, the host
     sends `core.cancel`, and the `iframe` shows again.

  The new page does not download or compile the app again: the host names its window (or, docking
  back, its `iframe`) `craft-dock-move`, and the page asks its host, before it loads its app, for
  the app compiled already: `{ craftDock: 2, compiled: "ask" }`. The host makes a channel and posts
  one end to the old page (`{ craftDock: 2, compiled: "give" }`) and the other to the new one
  (`{ craftDock: 2, compiled: "port" }`); with no old page it answers `{ craftDock: 2, compiled:
  "none" }`. The old page posts `{ module, wasm }` over its end: its `WebAssembly.Module` and the
  address of the app's file it was compiled from. The new page starts the app from that module
  when the address is its own app's file, and loads its own otherwise: a module from another build
  is not its app. The two pages are of one origin, so the browser lets the module pass between
  them; a page that cannot take it hears `messageerror` and loads its own. A page that took a move
  clears its window's name, so loaded again it loads its own app.

  Docking back is the same move the other way: a new hidden `iframe`, bootstrapped from its
  parent with `resume` and the move's port, `undock.in` over the window's session; at its answer
  the host closes the window and shows the `iframe`. Work in progress that cannot move (a solve
  running in the page) makes the guest refuse the move with the reason (`undock.refused`). A page
  a session moved to is not docked again by itself when it loads again.
- **Closing the undocked window on the web** ends the session, as any page that goes. On
  `pagehide` the page says `undock.closed` with its state (its model and files, as a move carries
  them, `ArrayBuffer`s transferred), then `session.goodbye`; a page that cannot ask its app at that
  moment says the state it kept the last time its model changed. `window.closed` is only a hint:
  the session ends at the goodbye, or when its pings go unanswered. The host keeps the state as
  bytes. When the guest's workspace is chosen again the host makes a new `iframe` and bootstraps it
  resuming the session (step 2) with a move's channel, over which the host itself sends the state
  it kept, as the page a session leaves does; the page opens it and the session runs there. With
  nothing kept (the page went without saying it), the new page starts afresh, and the guest's
  autosave offers the work for recovery.
- The session's id is the host's answer to `session.hello`'s request id, joined to the app's id
  (`"fieldcraft-1"`); the host keeps it for as long as the session lives.
- **Known limits (web).** The undo history does not move with the state: the new page starts with
  an empty one, and says so. A sample's design, built in memory rather than read from a file, does
  not move either, as it is in no saved file.
- **Known limits (desktop).** While the user drags or resizes the undocked window, macOS and
  Windows hold the guest in their own move loop: the host's messages wait until the drag ends, and
  a save or a command asked meanwhile is answered then.

## Features

| Feature | Version | Required | Layer | Messages |
|---|---|---|---|---|
| `core` | 3 | yes | session, envelope | `session.*`, `core.cancel`, `core.progress`, `surface.resize`, `surface.shown`, `surface.drawn` (version 3; version 2 had no `surface.drawn`, and its `surface.resize` and `surface.shown` were `frames`'s) |
| `undock` | 1 | no | session | `undock.*` |
| `frames` | 1 | desktop | presentation | `texture.*`, `frame.*`, `input.*`; with `core`'s `surface.resize`, `surface.shown`, `display.changed` |
| `iframe` | 1 | web | presentation | `core`'s `surface.resize`, `surface.shown`, `display.changed` |
| `popups` | 1 | no | presentation | `part.placed`'s room, `popups.shown` |
| `ime` | 1 | no | presentation, desktop | `input.ime`, `input.caret` |
| `fences` | 1 | no | presentation, desktop | `fence.*`, `ready_at`, `free_at` |
| `surfaces` | 1 | no | presentation | `parts` in `session.hello`, `part.placed`, `part.removed`; `surface.resize`'s and `part.placed`'s `at` on the web |
| `layer3d` | 2 | no | presentation, desktop | `layer3d.camera`, depth textures (version 1: none, the layer in front) |
| `document` | 2 | no | features | `document.save`, `document.modified` |
| `design` | 2 | no | features | `design.open`, `design.change`, `design.close` |
| `commands` | 2 | no | features | `commands.list`, `commands.changed`, `commands.run` |
| `mcp` | 1 | no | features | `mcp.tools`, `mcp.tools_changed`, `mcp.call` |
| `view` | 1 | no | features | `view.set`, `view.changed` |
| `look` | 1 | no | features | `look.set` |
| `preferences` | 1 | no | features | `preferences.set` |
| `keys` | 1 | no | features | `keys.set`, `keys.pressed` |
| `settings` | 1 | no | features | `settings.*` |
| `notices` | 1 | no | features | `notices.show` |
| `clipboard` | 1 | no | features | `clipboard.copied`, `clipboard.paste` |
| `tool_sets` | 1 | no | features | `tool_sets` in `session.hello`, `tool_sets.set`, `tool_sets.changed` |
| `roles` | 1 | no | features | `roles` in `session.hello`, `roles.host_owns` |

Each side lists the features it speaks with the highest version of each. The agreed version is
the lower of the two; a feature only one side lists is off. A host on the desktop requires
`frames`, on the web `iframe`; a guest lists the presentation features it can do where it runs.

Fields a feature adds to `session.hello` are present only when that side lists the feature.

## Presentation

How the guest shows in the host's window. The host has one **panel** for the guest's whole
interface, and with `surfaces` places **parts** of it elsewhere ([Surfaces](#surfaces)). Each is a
`Surface`: `Panel`, `Part(Role)`, or with `popups` `Popups(Role)`, a placed part's open menus and
tooltips.

A `Rect` is `{ x: f32, y: f32, width: f32, height: f32 }` in points of the surface it belongs to.
A `Size` is `{ width: u32, height: u32 }` in physical pixels.

### Size and visibility

Both bindings. Wayland: `xdg_surface.configure` and `ack_configure`.

```
host  note  surface.resize   { serial: u32, size: Size, scale: f32, clear?: Rect }
host  note  surface.shown    { shown: bool }
host  note  display.changed  { scale: f32, dark: bool }
guest note  surface.drawn    {}
```

- `surface.drawn` says the guest has drawn the host's surfaces once since the session began: the
  panel and every part the host placed. The guest sends it once, after that first frame. A host
  does not show a guest it is starting before it: until then it stays where the user was and says
  how far the guest is (SolidCraft: "Loading FieldCraft… 42%" in the status line, the percentage
  from the page's load on the web, [Transport › Web](#web); none on the desktop, "Starting
  FieldCraft…"), so its user never sees an empty panel or ribbon.

- The host sends `surface.resize` as soon as the panel's size changes, with a serial one higher
  than the last. While a splitter is dragged this is once per host frame.
- On the desktop the guest answers with a `frame.ready` whose `size_for` is that serial and whose
  `size` is the new size. Until then the host shows the last frame at its own size, unstretched,
  with the background filling the rest of the panel. On the web the host sizes the `iframe` itself
  and the browser shows the guest's page as it redraws.
- `clear` is the part of the panel the host's own controls leave uncovered, in the panel's points;
  the whole panel when absent. A host whose controls float over its view (SolidCraft's ribbon
  cards) gives the guest the whole area its own view takes and lays the same controls over the
  panel, so the guest's view has the size and centre the host's has and the same camera draws the
  same picture in both. The guest's view fills the panel; everything the guest draws over its view
  (its cards, bars, compass and legend) keeps inside `clear`. The host sends `surface.resize` again
  when only `clear` changes (a ribbon folded or unfolded). On the web the host's controls are drawn
  in its own page, the `iframe` clipped around them, so the same rule holds.
- `at`, on the web, is where the panel lies in the guest's page, in the panel's points from the
  page's top-left: the page holds the panel and every placed part ([Surfaces](#surfaces)), so it
  can be larger than the panel. The guest lays its window's interface out in the panel's rectangle
  there. Absent: the panel is the whole page. Wayland's `xdg_toplevel` has no
  such hint; Android's window insets and CSS's `env(safe-area-inset-*)` are the same idea.
- `surface.shown { shown: false }` means the panel is hidden (another tab or workspace is in front).
  The guest keeps its state current and draws nothing into the panel until it is shown again. On
  the web the host hides the `iframe` (`visibility: hidden`, never removed, which would end the
  page).
- Once the panel is shown again, the frame on show is the one the guest drew before it was hidden
  (another design, another view). A host that has its own picture of the same view shows that until
  the guest's first frame drawn since (SolidCraft: its Design view stands in for the Simulation
  workspace's first frames), so the user never sees the stale frame or the view turn to the new
  one.
- `display.changed` is sent when the panel moves to a monitor of another scale or the host's theme
  turns dark or light. Wayland: `wl_output`. Not built yet: a desktop host gives the scale in each
  `surface.resize` and the theme in the [look](#look).

### Desktop: textures and frames

Feature `frames`.

#### Textures

Wayland: `zwp_linux_dmabuf_v1.create_immed` and `wl_buffer`.

```
guest  note  texture.added     { id: u32, size: Size, format: Format, handle: Handle }
guest  note  texture.removed   { id: u32 }
host   note  texture.released  { id: u32, free_at?: FencePoint }
```

The guest creates textures and gives each an id of its choosing, unique among its live textures.
Every texture is used as a render target by the guest and sampled by the host. `Format` is
`Bgra8Unorm` (colour, alpha premultiplied) or, with `layer3d`, `R32Float` (depth,
[3D layer](#3d-layer)). There is no fixed pool: the guest adds textures when it needs them (three is
the usual number) and removes them when it is done.

`display.adapter` in the handshake is `{ backend: String, vendor: u32, device: u32, name: String }`,
the GPU the host draws on. A texture can only be shared within one GPU and one graphics API, so the
guest opens that same adapter. When it cannot, it sends `session.error` and exits. There is no copy
through the CPU, by decision.

Textures are larger than the panel, and a frame fills the top-left part of its texture. A resize
that stays inside the textures therefore needs no new ones: the next frame just fills more or less
of them. The guest makes larger textures when the panel outgrows them, and smaller ones when it
shrinks well under them. The prototype rounds each side up to the next multiple of 256 pixels with
a quarter to spare.

Each texture belongs to one side at a time:

```
          guest draws into it
 [guest] ─────────────────────► frame.ready ─────► [host]
    ▲                                                  │
    └──────────── texture.released ◄───────────────────┘
          the host's GPU no longer reads it
```

- The guest draws only into a texture it owns. Naming a texture the host owns in `frame.ready` is a
  protocol error.
- The host sends `texture.released` only when no work on its GPU reads the texture any more: it
  waits for the queue work of the last frame that sampled it to complete
  (`Queue::on_submitted_work_done` in wgpu). With `fences` agreed it may instead send it at once
  with `free_at`, and the guest's GPU waits on that point before it writes.
- `texture.removed` may name a texture either side owns. When the host owns it, the host keeps
  showing it until a newer frame arrives, because its own copy of the handle keeps the memory
  alive, and then drops it without sending `texture.released`. The id may be used again at once.

#### Frames

Wayland: `wl_surface.attach`, `damage_buffer`, `commit` and `frame`.

```
guest  note  frame.ready    { surface: Surface, texture: u32, size: Size, changed?: Rect,
                              size_for: u32, ready_at?: FencePoint, depth?: u32, camera: u32 }
guest  note  frame.request  {}
host   note  frame.next     { time_ms: u32 }
```

- `frame.ready` is one atomic change: from the host's next drawn frame on, the surface shows this
  texture. `size` is the part of the texture the frame fills, from its top-left corner; it is never
  larger than the texture, and the host shows exactly that part at one texture pixel per screen
  pixel, never stretched. `changed` is the part that differs from the previous frame (all of it
  when absent); the host may use it to redraw less. `size_for` is the serial of the last
  `surface.resize` (or `part.placed`) the guest drew for, 0 before any.
- Without `fences`, the guest has waited for its GPU work to finish before it sends `frame.ready`.
  With `fences`, it sends at once and `ready_at` is the point its GPU signals when the frame is
  done; the host's GPU waits on it before it samples.
- `frame.request` asks for one `frame.next`. The host answers at the start of its next frame. While
  the panel is hidden it still answers: the guest's pass then draws only its placed parts, or
  nothing, so it keeps up with what the host sends it (a design to load, a view to take) and its
  first frame once shown is current. While the window is minimized the host does not answer, so
  the guest stops. A guest that animates sends `frame.request` with each frame; a guest that
  changes after input sends one when the change happens.
- A guest may send `frame.ready` without a `frame.next` when it must, for example to answer a
  resize, but it does not draw on a timer.
- `time_ms` is the host's frame time in milliseconds of an arbitrary start, for animation.
- `depth` and `camera` belong to `Part(Layer3d)` ([3D layer](#3d-layer)); on every other surface
  they are absent and 0.

#### Input

Wayland: `wl_seat`, `wl_pointer`, `wl_keyboard`. Input uses no egui types, so the two apps need not
be built on the same egui.

```
host   note  input.pointer  { surface: Surface, event: PointerEvent, modifiers: Modifiers }
host   note  input.key      { code: String, key: String, pressed: bool, repeat: bool,
                              modifiers: Modifiers }
host   note  input.text     { text: String }
host   note  input.focus    { focused: bool }
guest  note  input.cursor   { shape: String }
```

- `PointerEvent` is one of `Enter { pos }`, `Leave`, `Move { pos }`,
  `Button { pos, button, pressed }` (`button`: `Primary`, `Secondary`, `Middle`, `Back`,
  `Forward`), `Scroll { delta, unit }` (`unit`: `Points`, `Lines`, `Pages`) and
  `Pinch { factor }`. Positions are points in the surface.
- `code` is the physical key and `key` the logical key, as the W3C UI Events
  [KeyboardEvent.code](https://www.w3.org/TR/uievents-code/) and
  [KeyboardEvent.key](https://www.w3.org/TR/uievents-key/) values: `"KeyA"` and `"a"`, `"Enter"`
  and `"Enter"`.
- `Modifiers` is `{ shift, ctrl, alt, meta }`. The guest maps them to its own command key (meta on
  macOS, ctrl elsewhere).
- `input.text` is typed text that is not part of an input method composition.
- `input.focus` says whether the guest has the keyboard. The host gives it on a click in the guest
  and takes it on a click elsewhere. Keys and text arrive only while it is focused.
- `input.cursor` uses the CSS cursor keywords (`default`, `pointer`, `text`, `grab`, `grabbing`,
  `move`, `crosshair`, `not-allowed`, `ew-resize`, `ns-resize`, …), the same names as Wayland's
  `wp_cursor_shape_v1`. The host shows that cursor while the pointer is over a guest surface.

The host does not act on a key it sends to a focused guest. Keys the host keeps for itself are not
sent, and the host acts on them: its window's (close, settings) and those of the commands it owns
([Commands the host owns](#commands-the-host-owns)), so its Save saves while the guest has the
keyboard. With `keys`, the guest's shortcuts for the actions both apps have are the host's
([Keys](#keys)). A hidden guest has no keyboard.

#### Input methods

Feature `ime`. Wayland: `zwp_text_input_v3`.

```
host   note  input.ime    { event: ImeEvent }
guest  note  input.caret  { surface: Surface, rect?: Rect }
```

- `ImeEvent` is `Enabled`, `Preedit { text, cursor?: (u32, u32) }`, `Commit { text }` or
  `Disabled`.
- `input.caret` says where the text caret is, so the host places the input method's window next to
  it. Absent `rect` means no text field has focus, and the host turns the input method off.

#### Fences

Feature `fences`. Wayland: `wp_linux_drm_syncobj_v1`.

```
guest  note  fence.added    { id: u32, handle: Handle }
guest  note  fence.removed  { id: u32 }
```

`FencePoint` is `{ fence: u32, value: u64 }`: a point on a GPU timeline that both processes share.
The guest creates the fences. `ready_at` in `frame.ready` is signalled by the guest's GPU and waited
on by the host's; `free_at` in `texture.released` is signalled by the host's GPU and waited on by
the guest's. Neither side waits on its CPU.

#### Handles

| Platform | Texture `Handle` | Fence `Handle` | How it travels |
|---|---|---|---|
| Linux (Vulkan) | `VulkanMemory { allocation_size: u64, memory_type_index: u32 }` | `VulkanSemaphore` (timeline semaphore, opaque fd) | the file descriptor, by `SCM_RIGHTS` on the message |
| Windows (Direct3D 12) | `Dx12Resource { handle: u64 }` | `Dx12Fence { handle: u64 }` | the NT handle's value in the guest; the host duplicates it out of the guest process, which it started |
| macOS (Metal) | `IoSurface { port: u32 }` | `MetalSharedEvent { port: u32 }` | a Mach port; `port` is its index in the ports sent beside the message |

Bytes beside a message (a design's file, [Design](#design)) travel as a handle too: on Linux and
macOS an unlinked file's descriptor, by `SCM_RIGHTS`; on Windows, whose channel passes no handle,
the bytes themselves after the frame (a 4-byte count of the handles, then each one's 8-byte length
and bytes); on the web a transferred `ArrayBuffer`. The message says how many bytes to expect.

On Vulkan the host imports a texture with exactly the creation parameters the guest exported it
with. Each texture's ownership is transferred between the two processes' queues with
`VK_QUEUE_FAMILY_EXTERNAL` barriers, so its contents are never discarded by a layout change.

**Open question, macOS.** A Unix socket cannot carry Mach ports. The Mach channel next to the socket
is not designed yet: the candidates are a bootstrap service the host registers under a name it
passes in the environment (Chromium's `MachPortRendezvous` does this), and an XPC connection, which
`MTLSharedEvent` needs for sharing. Until it exists, version 1's lookup by global IOSurface id
(`IoSurfaceGlobal { id: u32 }`) stays on macOS. Apple deprecated it as insecure: any process of the
same user that guesses an id can read the guest's frames, and sandboxed builds (Mac App Store)
cannot use it. A named Mach service is reachable by other processes of the user, so when it comes
the session needs a secret there too, handed down the inherited socket. Docking does not ship on
macOS before the Mach channel replaces the global ids.

### Web: the iframe

Feature `iframe`. The guest's whole interface is its own page in the host's `iframe`; the browser
composites it and gives it its input.

- The host places the `iframe` over the panel's rectangle in its page, and moves and sizes it with
  the panel. It sends `surface.resize` (for `serial`, `scale` and `clear`) as on the desktop; the
  guest takes its size from its own window, as any page does.
- The browser sends the pointer, the keyboard and the input method to the `iframe` directly: there
  are no `input.*` notes on the web, and the cursor the guest sets shows as it would on its own.
  The host does not see the guest's input and keeps no shortcut from it, except what the browser
  keeps (its own shortcuts). With `keys`, a key of an action whose command the host owns comes to
  the host from the guest as `keys.pressed` ([Keys](#keys)).
- The session, the look, the keys and the document are the desktop's: the page sessions hand
  `look.set`, `keys.set` and `document.save` to the app through the same handoff as the desktop's
  guest (`craft_dock::handoff`). The guest saves to its own storage, as its File › Save does in the
  browser. With `document` the host owns Save there too, so a save pressed in the guest's `iframe`
  comes to the host as `keys.pressed`, and the host's Save saves both.
- The host's controls that float over the panel are elements of the host's page above the
  `iframe` (`z-index`), and `clear` tells the guest to keep its overlays out from under them. A
  host that draws its whole interface in one canvas (SolidCraft, egui) has no element to put
  above the `iframe`. It places the `iframe` over the whole panel, as the desktop's panel takes
  the whole view area, and clips it around its own controls over the panel (cards, panels, bars)
  and its overlays there (menus, dialogs, tooltips, the pop-out ribbon): the `iframe`'s
  `clip-path` is its rectangle with a hole for each (`evenodd`), so the host's canvas shows
  through. It changes the clip only when they change. While the host shows a modal dialog, the `iframe` takes no
  pointer (`pointer-events: none`).
- A hidden `iframe` may get no animation frames, so each side answers `session.ping` from the
  port's own message event, never from its drawing.
- A guest canvas is transparent where the guest draws nothing, so a host may lay the `iframe` over
  its own view; the browser blends the two, without depth ([On the web](#on-the-web)).

### Surfaces

Feature `surfaces`. Wayland: `wl_subsurface`, whose position the compositor decides.

```
guest  request  session.hello  { …, parts: [Part] }
host   note     part.placed    { role: Role, serial: u32, size: Size, scale: f32, room?: Rect, at?: [f32; 2] }
host   note     part.removed   { role: Role }
```

The host decides what of the guest it shows and where. Without this feature the guest is one
surface, the panel, and draws its whole interface into it. With it, the guest offers parts of its
interface that it can draw on their own, and the host places the ones it wants in its own window:

| `Role` | What the guest draws into it | Where a host puts it |
|---|---|---|
| `Ribbon` | the tools of the tool set the host shows: the guest's tabs and buttons for it, with no workspace switcher, which is the host's | in the host's ribbon card, beside the host's switcher |
| `Layer3d` | its 3D scene only (a mesh, results), on a transparent background, with depth, from the host's camera | over the host's own 3D view |

- `Part` is `{ role: Role, name: String }`, `name` the line a person or an agent reads.
- `part.placed` says the host shows that part, at `size` in physical pixels and `scale` pixels per
  point. From the guest's next frame on, the part is drawn into its own textures, named by
  `Part(role)` in `frame.ready`, and no longer inside the panel. A later `part.placed` with a higher
  `serial` resizes it, answered by a `frame.ready` with that serial in `size_for`.
- On the web the guest has one page, in one `iframe`. The host places the `iframe` over the panel
  and every placed part (their bounding rectangle) and clips it to the panel and the parts, each
  less the host's own layers drawn above it there (its cards over the panel, its menus over a
  part): a part shows through the host's card it lies on. `at` says where the part lies in the
  page, in the part's points from the page's top-left, and the guest draws it there, over its
  panel; the browser gives the page its input there.
- `part.removed` takes it back: the guest draws it inside the panel again, and removes its textures.
- Each part has its own textures, frames, pointer input (`input.pointer { surface: Part(role) }`)
  and popups. The keyboard goes to the guest as a whole.
- The tool sets the host shows ([Tool sets](#tool-sets)) decide what `Ribbon` holds; the host's
  workspace switcher is where the user picks them.
- `Layer3d` is drawn from the host's camera and composited with the host's depth: it needs
  `layer3d` agreed besides `surfaces` ([3D layer](#3d-layer)).

A guest draws a part as an egui viewport of its own (`craft_dock::surfaces`), so one egui context
draws every surface and the app's state stays in one place.

### Popups

Feature `popups`. Wayland: `xdg_popup` and `xdg_positioner`.

```
guest  note  popups.shown  { role: Role, rect?: Rect }
```

Menus, combo boxes and tooltips can reach past the surface that opens them: a ribbon's menu drops
below the ribbon card, over the host's view. Without this feature they are cut at the surface's
edge.

- `room` in `part.placed` is where the part's popups may go, in the part's points from its top-left
  corner: the host's window around the part. The guest lays the part's whole interface out in it,
  so its menus open and flip as they would in its own window, and draws the part itself at the
  part's rectangle as before.
- What the part puts on its popup layers (egui's Foreground and Tooltip layers) the guest also draws
  to `Popups(role)`, a surface of its own sized to them, and says where in `popups.shown` (in the
  part's points; absent when none is open), before the frame that draws them there.
- The host shows that surface over everything else in its window, at the part's corner plus
  `rect`, and sends the pointer over it to the part, in the part's points. While a part has a popup
  open, every click goes to the part as well, so a click elsewhere closes the popup as it would in
  the guest's own window.
- The guest places its popups itself, inside the room the host gave; the host does not move them.
- On the web the room is the guest's page, and the popups are drawn in it: `popups.shown` says
  where, and the host's clip shows the page there too, over its own cards. The page's popups are
  one set, said for each placed part.
- The panel's popups stay inside the panel: the panel takes the host's whole view area, so they
  have room there already.

![FieldCraft's Inspect menu, opened from its ribbon in SolidCraft's ribbon card, dropping below the card over FieldCraft's browser: Bodies, Centre of Selection, Feature Graph, Check Geometry, Check Surface and Tessellate.](docking-protocol/5-ribbon-menu.png)

### 3D layer

Feature `layer3d`, with `surfaces`, desktop. Wayland has no equivalent: a compositor never mixes
depth. Version 1, built, has no depth texture: the host lays the layer in front of its view.
Version 2 adds the depth texture and the composite below.

```
host  note  layer3d.camera  { serial: u32, view: [f32; 16], projection: [f32; 16],
                              reversed_z: bool, clear?: Rect }
```

The guest's 3D scene drawn over the host's own 3D view, as if both apps drew one scene: a
simulation's mesh and results on the design they belong to.

- The host sends `layer3d.camera` whenever its view moves. It also grants a frame, as `frame.next`
  does: the guest draws the layer for it at once. `view` and `projection` are column-major 4 × 4
  matrices: `view` maps the design's coordinates, in millimetres, to the host's eye space, and
  `projection` maps eye space to clip space exactly as the host draws (wgpu's 0 to 1 depth).
  `reversed_z` says the host's near plane is at depth 1. A guest whose model is in other units
  scales to millimetres itself.
- The guest draws its scene only (no grid, no background, no interface) from that camera into the
  `Layer3d` part, at the part's size, which is the host's view's size: colour into a `Bgra8Unorm`
  texture, alpha premultiplied and 0 where nothing is drawn, and its depth into an `R32Float`
  texture, in the same depth convention as the host's projection. `frame.ready` names the colour
  texture in `texture`, the depth texture in `depth`, and in `camera` the serial it was drawn from.
- The host composites after its own opaque pass: for each pixel, the guest's colour is blended over
  the host's where the guest's depth is in front of the host's (nearer, by `reversed_z`), and
  dropped where it is behind. The host's own transparent and overlay drawing (selection, labels)
  goes on top. A host that cannot read its depth composites without the test, the layer in front.
- Lock-step: when its camera moved, the host waits, up to a limit, for the layer frame whose
  `camera` is that serial before it draws its own frame. The guest's layer and the host's view are
  then drawn from one camera and the layer does not trail an orbit. Past the limit the host
  composites the newest layer it has (SolidCraft waits 30 ms).
- While the host shows only the layer, it hides the guest's panel (`surface.shown { shown: false }`)
  and the guest draws nothing into the panel, only its placed parts.
- `clear` is the part of the layer the host's own controls leave uncovered. The guest draws what it
  adds to its scene there, such as a results legend; the whole layer when absent.
- The layer takes no pointer input: the host's navigation moves the camera.

### On the web

What the web's presentation cannot do, by the browser's own limits, and what a host does instead:

| Desktop | Web | Why |
|---|---|---|
| each surface its own textures (`surfaces`) | one page over the panel and the parts, clipped to them, each part drawn in it at `at` | a second `iframe` would be a second guest |
| popups drawn to a surface of their own (`popups`) | popups drawn in the page, which the clip shows where they are | a page cannot draw outside its frame |
| results on the host's view, tested against its depth (`layer3d`) | not offered in version 2; a transparent `iframe` over the host's view would show them in front of everything, never behind the design | two pages share no depth buffer |
| input forwarded by the host | the browser gives the `iframe` its input | the browser owns input |

Every feature is the same on both platforms: each side lists the same features, except the
presentation's own. On the web the guest lists `iframe` for `frames`, and none of what goes with
`frames`: `clipboard`, `ime` and `fences` (the browser gives the page its input and its clipboard,
and draws it itself), and not `layer3d` (two pages share no depth). `mcp` is not built on the web
yet. `surface.resize` and `surface.shown` belong to every presentation, so to
`core`.

## Document

Feature `document`. No Wayland equivalent.

```
host   request  document.save      {}                 → SaveOutcome
guest  note     document.modified  { modified: bool }
```

The host owns File › Save. When the user saves in the host, the guest's work is saved too, in the
guest's own file (rule 4).

- `document.save` asks the guest to save its own work as its own File › Save would: to its file,
  or, when it has none yet, asking for one in its panel (Save As). `SaveOutcome` is
  `Saved { path: String }` or `Cancelled` (no file was chosen); a save that fails answers a
  `Failure` (`Refused`, `document.write_failed`) with the reason. The host says the outcome where
  it reports its own save.
- A guest whose panel is hidden still saves: it handles `document.save` without drawing. A save that
  needs a file chosen waits until the panel shows, and the host sends no `timeout_ms` for it.
- `document.modified` says whether the guest has changes its file does not hold, sent when that
  changes. The host counts them as unsaved work: its close and quit prompts ask about the guest's
  work with the design's own, and their Save saves both (`document.save`). A save answered `Saved`
  put the guest's work on disk: the host counts none until the guest says `modified: true` again,
  which a guest still holding changes after its save does. While a save it asked for is
  unanswered, the host counts that work as being saved, and a quit waits for the answer.
- The host never sends `document.save` to a guest that did not list `document`; it tells the user
  that this version of the guest cannot save from it.
- On the web, "its file" is where the guest's page keeps documents (the browser's download, or its
  origin's storage); the host does not see it.

## Design

Feature `design`. No Wayland equivalent.

```
host   request  design.open    { name: String, bodies: [String], size: u64, path?: String }  → {}   + the file's bytes beside it
host   request  design.change  { bodies: [String], size: u64, path?: String }                → {}   + the file's bytes beside it
host   note     design.close   {}
```

One design open in both apps: the host's open design is the guest's geometry (SolidCraft's design
is what FieldCraft meshes and simulates). The design's file travels with the request, the same on
every platform: its `size` bytes beside the message as one handle ([Handles](#handles): an unlinked
file's descriptor on Linux and macOS, the bytes after the frame on Windows, a transferred
`ArrayBuffer` on the web), never inside the JSON. The guest opens the design from those bytes,
through one loader on every platform. `path`, on the desktop, is where the host keeps that file (the
saved design; absent for unsaved changes): the guest's model refers to it, so the model opens again
from the same file on its own.

- `design.open` gives another design than the last (or the first), with `name`, the design's name
  as the host shows it, which the guest shows for it. The guest opens it as its geometry, the way
  its own Open would, keeping its model (mesh, loads, steps, results) in its own file that refers to
  the design. The answer says it took it; a `Failure` (`Refused`, `design.unreadable`) says why it
  could not, and the host shows that.
- `design.change` gives the same design again after it changed: after every host save, and after an
  edit settles. The guest takes it as one change of the design it has, never as another opening:
  its history shows one entry for a run of changes. An edit that moves a saved design
  to its copy, and the save that moves it back, are changes of the same design, never another
  `design.open`: the host tells its designs apart by its own identity of each, not by their files.
  The host sends it while the guest runs, its panel shown or hidden: an edit made in another
  workspace goes to the guest once the user pauses (SolidCraft: half a second), so the guest has
  taken it, in the background, by the time its workspace shows. The guest takes the new geometry
  and keeps what still applies to it, as it does when the design file it
  refers to changes on disk. A newer `design.change` sent while one is still being taken cancels the
  older one (`core.cancel`).
- `bodies` names the bodies the host's user is working on, as the guest names them after opening
  the design (an assembly's part: its bodies). The guest shows them alone and works on them; the
  rest of the design stays as context. Empty: the whole design.
- `design.close`: the host's design is gone (closed, or another tab took the host's window). The
  guest keeps its model and shows that its geometry is not live.
- Before any `design.open` the guest shows a new, empty model, as the host shows none; it never
  shows its own start page while docked.
- With a design given, the guest leaves its own ways of bringing geometry or another model in (New,
  Open, Open design, Import mesh, Read deck, samples) out of its interface: the geometry comes from
  the host. Likewise, with `document` agreed, its own Save and Save As.
- The bytes are the design's container with its model cache of the final state only
  (`docs/design-container.md`, "A live sender's model"): the bodies the host shows now, in the
  native B-rep encoding with their face names, and every feature's outcome, its error included.
  The host is live and vouches for them: the guest works on them whichever build computed them (a
  released guest links an older SolidCraft than the host it docks into). So the guest takes that
  model whenever it reads the cache's format and encoding and the cache is of exactly the document
  that came with it (`solidcraft_io::read_design_with_live_model`,
  `Model::adopt_final_from_live_sender`), evaluates nothing the cache left out, and evaluates the
  timeline only when the model is refused. A design file the guest opens from disk keeps the file
  rule, which trusts only its own build's result (`docs/design-container.md`, "Model cache").
- The host writes the container as a job of small steps (`solidcraft_io::LiveDesign`): the desktop
  runs it on a worker to its end; the browser, which gives the page no thread, runs it from the
  frame loop a slice of a few milliseconds at a time, so the window never waits for it. A newer
  change cancels the job and starts another, which keeps the bodies already encoded. The host logs
  each design it gives: the write's time, its bytes, the longest slice and the longest frame while
  it ran.
- Version 2 named the file (`path`) and sent no bytes, which no page could read.

### Design note: sending only what changed (not built)

Each `design.change` carries the whole container. The cache already holds what a smaller message
needs: `cache/bodies.bin` stores every distinct body once as a slice keyed by the SHA-256 of its
encoding, and `cache/model.json` lists the slices and which body each state holds.

- **Step 2, changed slices only.** The guest keeps the slices of the last container it took, by
  their SHA-256. A `design.change` would carry `document.json`, `cache/model.json` and only the
  slices whose SHA-256 the guest does not hold; the guest rebuilds `cache/bodies.bin` from the
  slices it kept and the new ones, in the order `model.json` lists, and checks the payload digest
  `model.json` records before it opens anything. A slice it was told it holds and does not, or a
  digest that does not match, is a `Failure` that asks for the whole container again. The guest
  says which slices it holds in its answer to the last `design.open` or `design.change`, so the
  host never guesses. Nothing new is hashed: the SHA-256 per slice and the payload digest are the
  cache's own.
- **Step 3, the same index elsewhere.** A collaborator's copy or a webhook consumer that holds an
  earlier version is in the guest's place: it names the slices it holds and takes the rest. The
  slice index is the one exchange format; this protocol, collaboration and webhooks differ only in
  how the bytes travel.

## Commands

Feature `commands`. No Wayland equivalent. Version 2 is built (`crates/craft-dock/src/commands.rs`);
version 1, the prototype's, was `commands.run` alone, host to guest.

```
either  request  commands.list     {}                                   → { commands: [CommandSpec], revision: u32 }
either  note     commands.changed  { revision: u32 }
either  request  commands.run      { name: String, params: Json, origin?: Origin, roots?: [String] }  → Json
```

One control layer for both apps. Each side publishes its catalogue of commands and runs commands
from it, so the host's scripts and agents drive the guest, and the guest can ask the host to do
what only the host can (select a body, show a parameter), without a second connection.

- `CommandSpec` is `{ name, title, description, params: JsonSchema, result: JsonSchema, effect,
  long, enabled: { ok: bool, reason?: String } }`:
  - `name` is the command's id in its own app (FieldCraft: `mesh.generate`, `solve.run`);
  - `params` and `result` are JSON Schemas of what it takes and what it answers;
  - `effect` is what it may change: `Read` (nothing), `Work` (the app's own work: FieldCraft's
    study), `Design` (the shared design), `Export` (files outside the app);
  - `long` says it runs as a job: its request stays open until the job ends, with
    `core.progress` on the way and `core.cancel` to stop it;
  - `enabled` says whether it can run now, and if not why: a disabled command is data, not a grey
    button.
- `commands.changed` says the catalogue or an `enabled` state changed; the other side lists again
  when it needs to.
- A run of a command the side does not have fails `Unavailable` with `commands.unknown`; of one it
  has but cannot run now, `Unavailable` with `commands.disabled` and `enabled`'s reason; of one that
  ran and failed, `Refused` with `commands.failed`. Whether a command can run is judged when it
  runs, not by the catalogue last published: a run may enable the next one.
- `roots`, host to guest, are the folders the caller's files are kept to, by the rule of
  `mcp.call`'s `roots` ([Agents](#agents)); the guest refuses any other path with `Refused`.
- `commands.run` runs one command of the side it is sent to, by its name, with its parameters,
  exactly as that side's own control channel, scripts and buttons run it. The answer is the
  command's reply, or its `Failure`. It runs in the next pass of the app, also while the guest's
  panel is hidden, and keeps that app's own rules: undo, refusals, the confirmation it would ask for.
- Every state change a person can make in an app's interface is a command, and so is reading its
  state (`effect: Read`). That is what makes the same layer serve the ribbon, a script and an agent.
- `origin` is `Ui`, `Script` or `Agent`, for logs and undo labels only; a command never behaves
  differently by origin.
- **What a guest may run on the host.** The host lists to the guest only the commands it lets a
  guest run, and refuses others with `Unavailable`. SolidCraft lists, by each command's
  own definition, those that only read (`Read`) and those that change only what the user sees of
  the design (the camera, the selection: `shows_only`) and leave no undo step; never one that
  switches the design shown (`switches_design`: another tab, an edit in place). A command the
  session does not allow when it runs is `commands.disabled`. A guest's `Design` change to the
  host's design runs as one undo step labelled with the guest's name.
- The host exposes the guest's commands as its own (SolidCraft: `app.dock.run { command, params,
  timeout_ms? }`, and the catalogue under `app.dock.commands`), so a script mixes both apps'
  commands in order by sending them as separate requests; a batch cannot hold them, since the guest
  answers on a later frame. The caller's folder scope goes to the guest as `roots`, and its
  `param_check` applies. Its window does not wait for the guest: such a control request is delegated to the guest
  (control-protocol.md, Cancelling a request) and answered when the guest answers; the guest's
  `core.progress` shows in `control.pending` and the host's operations (`ui.operations`), and the
  control channel's `control.cancel` of it is the guest's `core.cancel`.

## Agents

Feature `mcp`. An agent connected to the host's MCP server sees the docked guest's tools beside the
host's, and drives the guest through them, without knowing the guest is a second program and
without a second MCP server, connection or token.

```
host   request  mcp.tools          {}                                      → { tools: [Tool] }
guest  note     mcp.tools_changed  {}
host   request  mcp.call           { name: String, arguments: Json, roots?: [String] }  → CallToolResult
```

- `Tool` and `CallToolResult` are the Model Context Protocol's own (`name`, `description`,
  `inputSchema`, `annotations`; `content`, `structuredContent`, `isError`), passed through
  unchanged: the guest's tools are the tools of its own MCP server, with the same descriptions,
  schemas and results (pictures included).
- **The prefix.** The host lists each guest tool as `<id>_<name>`, `<id>` the guest's app id from
  `session.hello` (`fieldcraft_execute`, `fieldcraft_screenshot`), and passes a call to a
  `fieldcraft_` tool to the guest as `mcp.call` with the name without the prefix. The host's own
  tools never start with a docked app's id and `_`. A prefixed name longer than MCP's 64
  characters, or with characters MCP does not allow, is left out and logged.
- The description of each guest tool gets one leading line, `FieldCraft (docked in SolidCraft):`,
  so an agent knows which app answers.
- The host lists the guest's tools while the guest is docked or undocked, and drops them when the
  session ends; either way it sends its MCP client `notifications/tools/list_changed`, as it does
  on `mcp.tools_changed`.
- A call's progress and cancellation travel as `core.progress` and `core.cancel` on the `mcp.call`
  request, which the host maps to MCP's `notifications/progress` and `notifications/cancelled`.
  A host gives the guest 5 s to stop a call it cancelled; past it the host settles the call as
  cancelled itself, and the guest's late answer goes to nobody. Every call has a deadline: the
  agent's own timeout, else the host's ceiling for a long request.
  A long call answers in the host's own way (SolidCraft: `still running:`, then `pending`).
- The guest checks every call as its own MCP server does (schemas, read and write roots, limits):
  the host passes calls through, it does not vouch for them. Arguments it refuses are a `Refused`
  failure with code `core.bad_params`, which the host's MCP server answers as -32602.
- **Roots.** The host sends with each call, as `roots`, the folders its agent may reach: the MCP
  client's roots, or, when the client gave none, the host's own agent folder scope (SolidCraft: its
  `--allow-path` folders and its recovery folder; not the folders of the designs the agent opened
  or saved, which reach only names that are not hidden, as `roots` cannot say: a later version
  may add a "visible names only" kind of root for them). The guest keeps
  every file the call reads or writes inside them, and refuses any other path with `Refused`.
  Without `roots` the host's agent is not confined, and neither is the call.
- `mcp` serves agents; `commands` serves the apps and their scripts. A guest that has both lists
  the same actions in each, from one table.

## Shared view

Feature `view`. Wayland: none.

```
host   note  view.set      { serial: u32, view: ViewState }
guest  note  view.changed  { serial: u32, view: ViewState }   (serial: the last view.set the guest took)
```

One view of the design, whichever app shows it: going from the host's design to the guest's
workspace and back keeps the orientation, zoom, projection, visual style and grid, as switching
between two of the host's own workspaces does. The [3D layer](#3d-layer)'s camera already makes the
layer match the host's view while the host draws; `view` covers the guest's own viewport, shown when
it takes over the view (SolidCraft's Simulation workspace), and the style the layer is drawn in.

`ViewState`, in the host's length unit (`unit`, metres per unit: 0.001 for millimetres):

| Field | What | SolidCraft | FieldCraft |
|---|---|---|---|
| `target` | the point the view orbits about, `[x, y, z]` | camera `target` | `Camera::target` (scaled to metres) |
| `yaw`, `pitch`, `roll` | the orientation, radians: yaw about the up axis from the front, pitch above the ground plane, roll about the line of sight | camera `yaw`, `pitch`, `roll` | the same fields |
| `distance` | target to eye | camera `distance` | `Camera::distance` (scaled) |
| `fov` | the vertical field of view, radians; 0: orthographic, the view half as high as 0.4 × `distance` | camera `fov`, perspective on or off | `Camera::fov`, `UiState::perspective` |
| `up` | `Z` or `Y`: which axis is up | the design's up axis | Z (a `Y` view is turned) |
| `style` | `ShadedWithEdges`, `Shaded`, `Wireframe`, `ShadedWithHiddenEdges` | `ui.visual_style` | `Style::ShadedEdges`, `Shaded`, `Wireframe`; hidden edges drawn as `ShadedEdges` until FieldCraft has it |
| `grid` | `{ shown, plane, follows_view, bounds }`: whether the workspace grid shows, the origin plane it was last drawn on (`Ground`, `Xz`, `Yz`), whether it turns upright when the ground is seen edge-on, and the box the host's picture keeps in view (`[min, max]` in `unit`s) | `show_grid`, the grid plane, Grid follows the view, the picture's bounds | drawn by the same rules, faded out at the same distance |
| `unit` | metres per length unit | 0.001 | converts to metres |

- Spacing, levels, fading and line weights of the grid are not sent: both apps compute them from
  the view with one set of rules, `solidcraft_viewport::grid`, so the grid at a given view and zoom
  is the same grid in both. The guest takes its far plane from `bounds` and its camera as the host
  does, so the grid fades out at the same place. Its colours come with the [look](#look).
- Lines are as wide in both: SolidCraft gives a model's lines in physical pixels on every screen,
  and the guest draws the design's edges and the grid the same way.
- One view, owned by where the user works. The host sends `view.set` when the guest's viewport is
  about to show and whenever the host changes the view while it shows. The guest sends
  `view.changed` when the user changes the view in its viewport, at most once a frame; the host
  takes it as its own view.
- No echoes: a side never answers a `view.set` or `view.changed` with one of its own. A host
  that takes a `view.changed` sends no `view.set` until its own view is the guest's: a view it
  had before would put the guest's camera back where it was, a round trip ago, while the user
  drags (on the web the message arrives between the host's frames, before the host has drawn it).
  `view.changed` names the last `view.set` the guest took; one naming an older one than the host's
  last is dropped.
- Each app keeps its own navigation: how a drag orbits is the user's navigation preference.
- While the host shows only the layer, `view.set` still comes on changes of style.

## Shared look and preferences

Rule 5: inside the host the guest takes the host's look and the preferences both apps have, so the
user sees one app. While docked the host's values win; when the guest runs on its own again, its
own come back. Five features: `look` (what things look like), `preferences` (how things behave and
read, for what both apps have), `keys` (the keyboard shortcuts of the actions both apps have),
`settings` (the guest's own settings, shown in the host's settings window), `notices` (where
messages show). There is one settings window: the host's.

- The host sends the whole current state once after the handshake, and again whenever any part of
  it changes. There are no deltas: each message replaces the last.
- The guest applies it for this session only. It never writes the host's values into its own saved
  settings, and does not offer them in its own settings window while docked.
- Settings only the guest has are the guest's own: it keeps and saves them, and offers them to the
  host's settings window. Settings only the host has stay the host's and are not sent.

### Look

Feature `look`. Wayland: none; a compositor never themes its clients.

```
host  request  look.set  { look: Look }   → {}
```

`Look` is the host's look as it resolved it, never a theme name the guest would have to resolve on
its own. It holds every table a theme file sets, in the theme file's own form
(`solidcraft_ui_kit::theme_files`), so whatever the user's theme sets reaches the guest: a built-in
theme, one the user imported or follows on disk, a plugin's, a settings profile's.

| Field | What |
|---|---|
| `dark` | whether the interface is dark |
| `colors` | every colour of the shared kit's tokens (`solidcraft_theme::Tokens`) by the name a theme file gives it (`accent`, `panel`, `text`, `grid`, …), each `#rrggbb` or `#rrggbbaa` (alpha not premultiplied) as a theme file writes it, a list for the tokens that hold several: the host's tokens after its theme file, the user's accent and the colour vision mode |
| `radii` | every corner radius a theme file may set, by its name (`radius_sm`, `radius_md`, `radius_lg`, `radius_xl`, `control_radius`, `sketch_mode_radius`), a whole number of points |
| `borders` | the border roles the theme draws (`primary`, `secondary`, `tertiary`, `container`, `control`, `primary_inset`, `bevel`), each as a theme file writes it; a role absent is not drawn |
| `icon_palette` | the theme's icon colours (its SVG roles and semantic ramps) as a theme file writes them; empty for the built-in icon colours |

- The host sends it once the guest has said hello and whenever any of it changes, never the same
  look twice. The guest installs it as its own look the way it installs a theme file, and answers;
  a `Failure` says why it could not: `look.refused`, or `look.replaced` when a newer look arrived
  before it took this one (it takes the newer).
- Everything travels by name, so neither side needs the other's build of the token set: a guest
  takes the names it knows, keeps its own value for one it was not sent, and ignores a name it does
  not know. A value it knows that does not read (a colour that is not one, a radius that is not a
  whole number up to the kit's largest, a border without its width) refuses the whole look, which the guest then does not take.
- The other sizes (spacing, fonts) are not sent: a theme file cannot set them, and both apps take
  them from the same theme crate.
- Colours a guest has of its own and the kit has no token for (FieldCraft's result scale) stay the
  guest's.
- `scale` is not in `Look`: it belongs to where a surface is shown.

### Preferences

Feature `preferences`. Wayland: none.

```
host  request  preferences.set  { values: {String: Json} }   → { applied: [String], refused: {String: String} }
```

A preference is a well-known key and its value; a guest applies the keys it knows and lists the
rest in `refused` with why. New keys are added here, never renamed:

| Key | Value | FieldCraft applies it as |
|---|---|---|
| `language` | a BCP 47 tag (`"en"`, `"de"`, `"ja"`) | its interface language, falling back to English as it does on its own |
| `units.length` | `"mm"`, `"cm"`, `"m"`, `"in"`, `"ft"` | the length unit of its display system |
| `units.angle` | `"deg"`, `"rad"` | the angle unit of its display system |
| `units.decimals` | integer 0–10 | the decimals it shows lengths with |
| `navigation.preset` | the host's navigation preset id, from the ids both apps share (`"fusion"`, `"solidworks"`, `"creo"`, `"catia"`, `"nx"`, `"inventor"`, `"blender"`, …) | its `nav_preset` |
| `navigation.zoom_reversed` | bool | its `reverse_zoom` |
| `navigation.zoom_to_cursor` | bool | zooming toward the pointer |
| `navigation.orbit_around_pick` | bool | orbiting about the point under the pointer |
| `ribbon.labels` | `"labels"` or `"icons"` | its ribbon's labels |
| `tooltips` | bool | whether hover help shows |
| `space_mouse` | the host's 3D mouse settings | the host owns the device; the guest takes its settings for what the host forwards |
| `expertise` | once both apps have one: how much guidance and how many tools are shown | its workspace mode |

### Keys

Feature `keys`. Wayland: none; the nearest is a desktop's global shortcuts portal, which goes the
other way.

```
host   request  keys.set      { bindings: {String: [Chord]} }   → { applied: [String], refused: {String: String} }
guest  note     keys.pressed  { action: String }
```

The host's keyboard shortcuts for the actions both apps have, so a key does the same thing in
whichever app has the keyboard, with the user's own keys and keyboard profile included. An action
is a well-known id; the host sends the keys it gives each action it has, and the guest binds its
own command for that action to them, listing in `refused`, with why, the actions it has no command
for. New actions are added here, never renamed:

| Action | What it does |
|---|---|
| `edit.undo`, `edit.redo` | undo, redo |
| `edit.delete` | delete the selection |
| `edit.select_all` | select everything |
| `edit.copy`, `edit.cut`, `edit.paste` | the clipboard |
| `file.new`, `file.open`, `file.save`, `file.save_as` | the document's file |
| `view.fit` | fit the model in the view |
| `view.home` | the home view |
| `view.front`, `view.back`, `view.left`, `view.right`, `view.top`, `view.bottom`, `view.isometric` | the standard views |
| `commands.search` | open the command search |

- `Chord` is `{ key: String, command?: bool, ctrl?: bool, alt?: bool, shift?: bool }`. `key` is
  the W3C [KeyboardEvent.key](https://www.w3.org/TR/uievents-key/) value of the key pressed with
  no modifier (`"z"`, `"1"`, `"Delete"`, `"F2"`, `"ArrowLeft"`, `"+"`), as `input.key` writes it.
  `command` is the platform's command key: Command on macOS, Control elsewhere. `ctrl` is the
  Control key where it is not the command key (macOS), held with Command or without it. A modifier
  left out is not held, and a chord is taken only with exactly its modifiers. A shortcut names the command key, never `meta`: the two apps read it alike on every
  platform, and on the web, where the guest may not know the platform as the host does.
- An action's list is all its keys, the first the one menus and tooltips show; an empty list means
  the user took its key away.
- The host sends every action it has once after the handshake, and the whole set again whenever a
  key changes (the user rebinds or resets one, picks another keyboard profile or settings profile).
  There are no deltas.
- While docked, an action the guest applied runs from the host's keys only: its own keys for it no
  longer do it. An action the host did not send keeps the guest's own keys. On its own again the
  guest's own keys come back; it never saves the host's. An action none of whose keys the guest
  can read is refused, with why.
- The feature changes what a key does, never where it goes: on the desktop the keys reach the
  guest as `input.key` while it has the keyboard ([Input](#input)), and on the web the browser
  gives them to the `iframe`.
- An action whose command the host owns ([Commands the host owns](#commands-the-host-owns)) is the
  host's: the guest refuses it and does not run it, whenever the host comes to own it. On the
  desktop the host keeps its keys ([Input](#input)). A key of it that reaches the guest all the
  same (on the web, where the browser gives every key to the focused `iframe`) goes to the host as
  `keys.pressed`, and the host runs the action as if the key had been pressed in its own window: a
  save pressed in the guest saves the host's document and, through `document.save`, the guest's.

### Settings

Feature `settings`. Wayland: none; the nearest is a desktop's settings portal.

```
guest  note     settings.offered  { groups: [SettingGroup] }
guest  note     settings.changed  { key: String, value: Json }
host   request  settings.set      { key: String, value: Json }   → Json (the value taken)
```

The guest's own settings, the ones the host has no counterpart for, shown in the host's settings
window. The guest describes them as data and the host draws them with its own controls: no guest
interface runs in the host's settings window.

- `SettingGroup` is `{ id, name, description, advanced, settings: [Setting] }`; a group becomes a
  section of the host's settings window under the guest's name (SolidCraft: Settings › FieldCraft).
- `Setting` is `{ key, label, help, kind, value, default, advanced }`. `kind` is one of `Bool`;
  `Choice { options: [(String, String)] }`; `Number { min, max, step, unit? }`;
  `Integer { min, max }`; `Text { max_len }`; `Path { directory: bool }`. Labels and help come in
  the language the host set, so the guest offers again after a language change.
- The guest offers after the handshake, and again when its set of settings changes.
- The user changes one in the host: the host sends `settings.set`; the guest checks the value as its
  own settings window would, applies it, saves it in its own settings, and answers the value it
  took, or a `Failure` the host shows beside the control.
- A setting changed inside the guest is reported with `settings.changed`.

### Notices

Feature `notices`. Wayland: none.

```
guest  note  notices.show  { text: String, level: Level, action?: { label: String, command: String, params: Json } }
```

The guest's status messages and toasts show where the host shows its own, in the host's style.

- `level` is `Info`, `Done`, `Warning` or `Error`. `text` is already in the host's language.
- `action` is an optional button: clicking it makes the host send `commands.run` with that command
  of the guest's.
- A guest that sends notices draws no status bar or toasts of its own while docked.

## Clipboard

Feature `clipboard`. Wayland: `wl_data_device` (the selection only).

```
guest  note  clipboard.copied  { text: String }
host   note  clipboard.paste   { text: String }
```

The host owns the system clipboard on the desktop. The guest sends what the user copied or cut;
when the user pastes into a focused guest, the host reads the clipboard and sends
`clipboard.paste`. On the web the browser gives the `iframe` the clipboard itself when the host
allows it (`allow="clipboard-read; clipboard-write"`), and the feature is not needed there.

## Tool sets

Feature `tool_sets`. No Wayland equivalent.

```
guest  request  session.hello      { …, tool_sets: [ToolSet] }
host   note     tool_sets.set      { enabled: [String] }
guest  note     tool_sets.changed  { enabled: [String] }
```

A tool set is a named group of the guest's tools: on its own, one of the guest's workspaces
(FieldCraft: Mesh, Model, Results), each with its own ribbon tabs. `ToolSet` is
`{ id, name, description }`, the description one line an agent or a person reads to choose. The
host chooses how much of the guest to show; the user can open more from inside the guest, which
the guest reports.

- **One set enabled:** the guest shows that workspace, its tabs only.
- **Several enabled: one workspace.** One tab row with every tab of every set enabled, in the order
  the sets were offered and each set's own order, a tab several sets have once, at the end.
  Choosing a tab makes its set the one the guest works in. `tool_sets.changed` is not sent for that.
- With `surfaces`, the `Ribbon` part holds that tab row, and the host's workspace switcher shows the
  guest as one workspace of the host's, named by the host for what it does (SolidCraft:
  Simulation). The guest's own workspaces are not rows of the host's switcher.
- On its own, and undocked, the guest keeps its workspaces apart.

### Commands the host owns

Feature `roles`. Wayland: none.

```
guest  request  session.hello     { …, roles: [CommandRole] }
host   note     roles.host_owns   { roles: [CommandRole] }
```

Some of the guest's commands do what the host already does for the whole window: open a file,
bring geometry in, save, close. The host says which of these it owns, by role, and the guest takes
those commands out of its interface. The host never names the guest's commands.

- `CommandRole` is one of `Open`, `Import`, `Save`, `Export`, `Close`, `Quit`, `Preferences`. New
  roles are added, never renamed.
- The guest lists in `session.hello` the roles its commands are tagged with; it tags each command
  with at most one. The host sends `roles.host_owns` after the handshake, and again when what it
  owns changes.
- A command whose role the host owns is not shown: not in the guest's ribbon, menus, context menus
  or command search, and its keyboard shortcut does nothing. The host may still run it with
  `commands.run`.
- Roles follow from features: a host that agreed `document` owns `Save`; one that sent a design
  owns `Open` and `Import`. Undocked, the guest shows its window's own Close again; what the host
  owns stays the host's.

## What it does not do

Some protocols for apps inside apps (one is Dagger's add-in design for SolidCraft,
`docs/craft/PROTOCOL-DESIGN.md` on `dudedagger42/craft-platform-sc`) go further in directions this
one leaves out on purpose:

| Not here | Why |
|---|---|
| A guest interface described as data and drawn by the host (panels as node trees) | the guest is a whole app; redrawing it from a description would be a second implementation of its interface, always behind |
| Results or overlays sent as data for the host to draw | the guest draws its own results ([3D layer](#3d-layer)); the host does not need to know a simulation's data |
| The guest's data saved inside the host's design file | each app saves its own work in its own file (rule 4); simulation results run to tens of gigabytes |
| Bulk data on the channel (meshes as buffers) | design data goes by file (rule 4), pixels by texture or by the browser (rule 2) |
| An install manifest, signatures, permissions per add-in | both apps are installed on their own and trusted as programs of the user's; a manifest is for third-party add-ins, and would be a packaging layer beside this protocol, not a message of it |

## Open questions

- **macOS channel.** The Mach channel ([Handles](#handles)), and with it the session secret for a
  named endpoint.
- **Results on the host's view on the web.** A transparent `iframe` has no depth test. Doing it
  would need the guest to send its layer as an image the host draws with its own depth
  (`OffscreenCanvas` transfer), or the host to draw it from data, which rule 4 excludes.
- **SolidCraft as an undockable guest.** FieldCraft undocks from SolidCraft; SolidCraft docked in
  another app does not offer `undock` yet.
- **Undocking on macOS, Windows and GNOME.** Tested on Linux (Wayland and X11). Not yet run: macOS
  (the guest's window is one more window of the host's app, with no Dock icon of its own, and may
  open behind the host), Windows, and GNOME's Wayland (no server-side decorations: the guest's
  window may have no title bar).
- **A docked guest's catalogue before it runs.** An agent could find `fieldcraft_` tools before
  FieldCraft starts if the host kept a copy of the catalogue from the last session; version 2 lists
  them only while the guest runs.

## Examples

The code as SolidCraft and FieldCraft use it, shortened to the calls the protocol needs.

### The host: SolidCraft

`crates/ui-egui/src/dock_workspace.rs`. Opening FieldCraft starts it with a first guess of the
panel's size; the panel tells it the real size on the first frame it shows.

```rust
let config = HostConfig {
    app: AppInfo::new("SolidCraft", env!("CARGO_PKG_VERSION")),
    width: 800,
    height: 600,
    pixels_per_point: ctx.pixels_per_point(),
    dark_mode: ctx.global_style().visuals.dark_mode,
    tool_sets: Vec::new(), // the guest's own default
};
let host = Host::spawn(Command::new(&program), &device, &queue, &adapter, config, move || ctx.request_repaint())?;
// One panel for the guest's interface, and the two parts SolidCraft places on their own.
let panel = GuestPanel::default();
let ribbon = GuestPanel::part(Role::Ribbon);
let layer = GuestPanel::part(Role::Layer3d);
```

Each frame of the Simulation workspace, the panel takes the area SolidCraft's own view takes, and
the host says which part of it its floating cards leave uncovered:

```rust
let rect = ui.max_rect();
let clear = uncovered(rect, &crate::shell::covered_rects(app)); // [x, y, width, height] in points
host.set_clear(clear);                                          // sends the resize when it changed
host.set_view(view_of(app));                                    // sends the view when it changed
panel.show(&mut child_ui, &mut host, &render_state);           // the frame, and the input to it
ribbon.show(&mut ribbon_card_ui, &mut host, &render_state);    // the guest's tabs, in the ribbon card
```

In Design, the results go over SolidCraft's view, drawn from its camera; the host waits up to
30 ms for the layer drawn from a camera that moved, so the results never trail an orbit:

```rust
let moved = host.set_camera(Camera { serial: 0, view, projection, reversed_z: false, clear });
layer.place_layer(ui, &mut host, rect);
if let Some(serial) = moved {
    host.wait_for_frame(Surface::Part(Role::Layer3d), serial, LOCKSTEP_WAIT);
}
layer.paint_layer(ui, &host, &render_state, rect);
```

### The guest: FieldCraft

`apps/fieldcraft/src/main.rs`. With `CRAFT_DOCK_CHANNEL` set, FieldCraft runs the same app it runs
in its window, on craft-dock's runner, and lists what it speaks:

```rust
let options = craft_dock::eframe_guest::Options {
    document: true,                              // the host's Save saves the model
    parts: fieldcraft_ui_egui::docked::parts(),  // Ribbon and Layer3d
    commands: true,                              // the host runs FieldCraft's commands
    design: true,                                // the host's design is the geometry
    view: true,                                  // one view of the design
    ..
};
let me = craft_dock::AppInfo::new("FieldCraft", env!("CARGO_PKG_VERSION"));
craft_dock::eframe_guest::run(&me, fieldcraft_ui_egui::docked::tool_sets(), options, app)
```

The app draws each part where it would draw it in its window; while the host shows the part on its
own, `surfaces::show` draws it there and returns true (`crates/ui-egui/src/toolbar.rs`):

```rust
let shown = craft_dock::surfaces::show(&ctx, Role::Ribbon, |ui| {
    start = ribbon_body(app, ui, ui.max_rect(), labels, t, false);
});
if shown {
    app.shell.cards = Vec::new(); // no ribbon card of its own in the panel
}
```

### A version 2 session

A session as the code speaks it (`guest` and `host` say who sends it). A test reads every line as
the method or note it names, a response as the result of the request it answers, and writes it
again unchanged (`crates/craft-dock/src/protocol.rs`, `the_examples_in_the_document_are_messages`).
The agents' messages join it when they are built.

<!-- wire-examples -->
```
guest {"req":1,"method":"session.hello","params":{"protocol":2,"app":{"id":"fieldcraft","name":"FieldCraft","version":"0.10.1"},"features":{"core":3,"frames":1,"tool_sets":1,"clipboard":1,"surfaces":1,"popups":1,"layer3d":1,"document":2,"design":3,"commands":2,"view":1,"look":1,"keys":1,"undock":1,"mcp":1},"tool_sets":[{"id":"mesh","name":"Mesh","description":"Mesh the geometry"},{"id":"model","name":"Model","description":"Materials, loads, steps"},{"id":"results","name":"Results","description":"Solve and see the results"}],"parts":[{"role":"Ribbon","name":"The tools of the workspace shown: its tabs and buttons"},{"role":"Layer3d","name":"The results, drawn over the host's view of the design"}]}}
host  {"res":1,"result":{"app":{"id":"solidcraft","name":"SolidCraft","version":"0.64.0"},"features":{"core":3,"frames":1,"tool_sets":1,"clipboard":1,"surfaces":1,"popups":1,"layer3d":1,"document":2,"design":3,"commands":2,"view":1,"look":1,"keys":1,"undock":1,"mcp":1},"display":{"size":{"width":3200,"height":1840},"scale":2.0,"dark":true,"shown":true,"adapter":{"backend":"Vulkan","vendor":4318,"device":8708,"name":"the host's GPU"}}}}
host  {"note":"tool_sets.set","params":{"enabled":["mesh","model","results"]}}
host  {"note":"part.placed","params":{"role":"Ribbon","serial":1,"size":{"width":2780,"height":176},"scale":2.0,"room":{"x":-52.0,"y":-30.0,"width":1600.0,"height":1000.0}}}
host  {"note":"surface.resize","params":{"serial":1,"size":{"width":3200,"height":1840},"scale":2.0,"clear":{"x":0.0,"y":96.0,"width":1600.0,"height":824.0}}}
guest {"note":"texture.added","params":{"id":1,"size":{"width":4096,"height":2304},"format":"Bgra8Unorm","handle":{"VulkanMemory":{"allocation_size":37748736,"memory_type_index":1}}}}
host  {"req":1,"method":"design.open","params":{"name":"bracket","bodies":[],"size":48213,"path":"/home/me/bracket.solidcraft"}}
guest {"res":1,"result":{}}
host  {"note":"view.set","params":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.75,"pitch":0.5,"roll":0.0,"distance":230.0,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
guest {"note":"frame.request","params":{}}
host  {"note":"frame.next","params":{"time_ms":5120}}
guest {"note":"frame.ready","params":{"surface":"Panel","texture":1,"size":{"width":3200,"height":1840},"size_for":1,"camera":0}}
host  {"note":"input.pointer","params":{"surface":{"Part":"Ribbon"},"event":{"Button":{"pos":[212.0,40.0],"button":"Primary","pressed":true}},"modifiers":{"shift":false,"ctrl":false,"alt":false,"meta":false}}}
guest {"note":"popups.shown","params":{"role":"Ribbon","rect":{"x":212.0,"y":84.0,"width":236.0,"height":180.0}}}
host  {"note":"texture.released","params":{"id":1}}
guest {"note":"commands.changed","params":{"revision":1}}
host  {"req":2,"method":"commands.list","params":{}}
guest {"res":2,"result":{"commands":[{"name":"mesh.tet.generate","title":"Tetrahedral mesh","description":"body: the body to mesh; size: the element size","params":{"type":"object"},"result":{},"effect":"Work","long":true,"enabled":{"ok":true}},{"name":"solve.run","title":"Solve","description":"Solve the study","params":{"type":"object"},"result":{},"effect":"Work","long":true,"enabled":{"ok":false,"reason":"mesh the geometry first"}}],"revision":1}}
host  {"req":3,"method":"commands.run","params":{"name":"mesh.tet.generate","params":{"body":"Bracket","size":3},"origin":"Agent"}}
guest {"note":"core.progress","params":{"req":3,"done":0.25,"total":1.0,"message":"Meshing: 5,038 elements"}}
guest {"res":3,"result":{"elements":20154,"nodes":4630}}
guest {"note":"view.changed","params":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.0,"pitch":0.0,"roll":0.0,"distance":154.25,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
guest {"note":"document.modified","params":{"modified":true}}
host  {"note":"clipboard.paste","params":{"text":"Bracket"}}
guest {"note":"clipboard.copied","params":{"text":"20154 elements"}}
host  {"note":"surface.shown","params":{"shown":false}}
host  {"note":"layer3d.camera","params":{"serial":1,"view":[1.0,0.0,0.0,0.0,0.0,0.0,-1.0,0.0,0.0,1.0,0.0,0.0,-60.0,-5.0,-154.25,1.0],"projection":[2.25,0.0,0.0,0.0,0.0,4.0,0.0,0.0,0.0,0.0,-1.0,-1.0,0.0,0.0,-0.125,0.0],"reversed_z":false,"clear":{"x":8.0,"y":104.0,"width":1584.0,"height":808.0}}}
host  {"req":4,"method":"look.set","params":{"look":{"dark":true,"colors":{"accent":["#3d7eeaff"],"panel":["#1e1f22ff"]}}}}
guest {"res":4,"error":{"class":"Refused","code":"look.refused","message":"the colour `panel` does not read"}}
host  {"req":5,"method":"mcp.tools","params":{}}
guest {"res":5,"result":{"tools":[{"name":"execute","description":"Run one FieldCraft engine command.","inputSchema":{"type":"object"}}]}}
host  {"req":6,"method":"mcp.call","params":{"name":"execute","arguments":{"command":"solve.run","params":{}},"roots":["/home/me"]}}
guest {"note":"core.progress","params":{"req":6,"done":120.0,"total":400.0,"message":"Iteration 120"}}
guest {"res":6,"result":{"content":[{"type":"text","text":"solved: 400 iterations"}],"isError":false}}
host  {"req":7,"method":"undock.out","params":{"rect":{"x":0.0,"y":48.0,"width":1600.0,"height":872.0}}}
guest {"res":7,"result":{}}
guest {"note":"undock.wanted","params":{"docked":true}}
host  {"req":8,"method":"undock.in","params":{}}
guest {"res":8,"result":{}}
host  {"req":9,"method":"undock.out","params":{}}
guest {"res":9,"result":{}}
guest {"note":"undock.closed","params":{}}
host  {"req":10,"method":"undock.in","params":{}}
guest {"res":10,"result":{}}
host  {"req":11,"method":"look.set","params":{"look":{"dark":false,"colors":{"accent":["#c0562fff"],"panel":["#f4efe6ff"]},"radii":{"control_radius":2,"radius_md":3},"borders":{"control":{"width":1.0,"color":"#8a7f70"}},"icon_palette":{"solid":["#c0562f","#a8461f","#e08a63"]}}}}
guest {"res":11,"result":{}}
host  {"req":12,"method":"keys.set","params":{"bindings":{"edit.undo":[{"key":"u","alt":true}],"edit.redo":[{"key":"y","command":true},{"key":"z","command":true,"shift":true}],"edit.select_all":[{"key":"a","command":true}],"commands.search":[{"key":"s"}]}}}
guest {"res":12,"result":{"applied":["commands.search","edit.redo","edit.undo"],"refused":{"edit.select_all":"FieldCraft has no command for it"}}}
guest {"note":"keys.pressed","params":{"action":"file.save"}}
host  {"req":13,"method":"document.save","params":{}}
guest {"res":13,"result":{"Saved":{"path":"/home/me/bracket.fieldcraft"}}}
host  {"req":14,"method":"session.close","params":{}}
guest {"res":14,"result":{}}
```

## Version 1, the prototype

Version 1 is the prototype in `crates/craft-dock` (protocol version 1, one exact-match number). It
has no envelope: each message is one variant of `GuestToHost` or `HostToGuest`, a JSON object
named by its variant, and requests and answers are pairs of messages joined by a `serial`. It
already has, in that form:

- frame pacing (`RequestFrame` / `DrawNext`);
- textures larger than the panel, with the drawn size in each frame, made exactly the panel's size
  once it holds still for 300 ms;
- textures handed back only after the host's GPU has read them;
- feature lists in `Hello`, and these features: `document` (`Save` and `Saved`), `surfaces`,
  `layer3d` (no depth texture yet: the host lays the layer in front of its view), `design`,
  `commands` (`Run` and `Ran`, no catalogue), `view`, `popups` for placed parts, `look`, and
  `Resize` with `clear`.

Not yet: the envelope, the web transport and presentation, `undock`, `mcp`, the command catalogue
and commands from guest to host, `preferences`, `settings`, `notices`, `roles`, `fences`, `ime`,
`clipboard`. Its two-process tests (`tests/paths.rs`) pass on Linux (Vulkan); Windows is not
compiled yet.

| Version 1 | Version 2 | Why |
|---|---|---|
| a message per variant, answers joined by a `serial` per feature | one envelope: requests with ids, responses, notes | one way to answer, cancel, time out and fail, for every feature; maps to JSON-RPC and MCP |
| `Ran { result: Result<Json, String> }`, `Saved { outcome }`, `DesignRefused`, `LookTaken` | the request's response, a `Failure` with class, code and remedy | a refusal is the same thing everywhere |
| commands host to guest only, by name | `commands.list` with schemas, `effect`, `long`, `enabled`; both ways | scripts and agents need to know what a command takes and returns |
| agents reach the guest through `app.dock.run` only | `mcp`: the guest's tools as `fieldcraft_*` in the host's MCP server | an agent sees one app |
| the desktop only | transport and presentation for the web (`iframe`, `MessageChannel`, token) | docking in the browser |
| the guest lives and dies in the host's panel | `undock` | the user splits the two apps into two windows and back, the guest keeping its state |
| `FrameRelease` for the previous frame as soon as a new one arrives | `texture.released` after the host's GPU is done reading | the guest could overwrite a texture the host's GPU still reads |
| `SurfaceSet` pools with generation numbers | `texture.added` / `texture.removed`, `frame.ready { size }` | a resize redraws at once instead of stretching the last frame |
| `Resize` with no answer | `surface.resize { serial }` answered by `size_for` | the host knows which frame has the new size |
| one `PROTOCOL_VERSION`, exact match | features with versions | an older and a newer release can still work together |
| `egui::Event` input | W3C key names, its own pointer events | both apps needed the same egui build |

Version 1's session on the wire, as the prototype sent it.

```
guest {"Hello":{"protocol":1,"app":"FieldCraft","tool_sets":[{"id":"mesh","name":"Mesh","description":"Mesh the geometry"},{"id":"model","name":"Model","description":"Materials, loads, steps"},{"id":"results","name":"Results","description":"Solve and see the results"}],"features":[["document",1],["surfaces",1],["layer3d",1],["commands",1],["design",1],["view",1]],"parts":[{"role":"Ribbon","name":"The tools of the workspace shown: its tabs and buttons"},{"role":"Layer3d","name":"The results, drawn over the host's view of the design"}]}}
host  {"Welcome":{"protocol":1,"adapter":{"backend":"Vulkan","vendor":4318,"device":8708,"name":"the host's GPU"},"width":800,"height":600,"pixels_per_point":2.0,"dark_mode":true,"tool_sets":[]}}
guest {"SurfaceSet":{"surface":"Panel","generation":1,"width":1024,"height":768,"textures":[{"VulkanOpaqueFd":{"allocation_size":3145728,"memory_type_index":1}},{"VulkanOpaqueFd":{"allocation_size":3145728,"memory_type_index":1}}]}}
host  {"ToolSetsSet":{"enabled":["mesh","model","results"]}}
host  {"PartPlaced":{"role":"Ribbon","width":2780,"height":176,"pixels_per_point":2.0,"room":[-52.0,-30.0,1600.0,1000.0]}}
host  {"Resize":{"width":3200,"height":1840,"pixels_per_point":2.0,"clear":[0.0,96.0,1600.0,824.0]}}
host  {"DesignOpened":{"serial":1,"path":"/home/me/bracket.solidcraft","name":"bracket","bodies":[]}}
guest {"DesignTaken":{"serial":1}}
host  {"View":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.75,"pitch":0.6,"roll":0.0,"distance":230.0,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
guest "RequestFrame"
host  {"DrawNext":{"time_ms":5120}}
guest {"FrameReady":{"surface":"Panel","camera":0,"generation":1,"index":0,"width":3200,"height":1840}}
guest {"FrameReady":{"surface":{"Part":"Ribbon"},"camera":0,"generation":1,"index":0,"width":2780,"height":176}}
guest {"PopupsShown":{"role":"Ribbon","rect":[212.0,84.0,236.0,180.0]}}
guest {"FrameReady":{"surface":{"Popups":"Ribbon"},"camera":0,"generation":1,"index":0,"width":472,"height":360}}
guest {"PopupsShown":{"role":"Ribbon","rect":null}}
host  {"Run":{"serial":1,"command":"engine.execute","params":{"command":"mesh.tet.generate","params":{"body":"Bracket","size":3}}}}
guest {"Ran":{"serial":1,"result":{"Ok":{"elements":20154,"nodes":4630}}}}
guest {"ViewChanged":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.0,"pitch":0.0,"roll":0.0,"distance":154.25,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
host  {"Shown":{"shown":false}}
host  {"PartPlaced":{"role":"Layer3d","width":3200,"height":1840,"pixels_per_point":2.0}}
host  {"Camera":{"serial":1,"view":[[1.0,0.0,0.0,0.0],[0.0,0.0,-1.0,0.0],[0.0,1.0,0.0,0.0],[-60.0,-5.0,-154.25,1.0]],"projection":[[2.25,0.0,0.0,0.0],[0.0,4.0,0.0,0.0],[0.0,0.0,-1.0,-1.0],[0.0,0.0,-0.125,0.0]],"reversed_z":false,"clear":[8.0,104.0,1584.0,808.0]}}
guest {"FrameReady":{"surface":{"Part":"Layer3d"},"camera":1,"generation":1,"index":0,"width":3200,"height":1840}}
host  {"FrameRelease":{"surface":{"Part":"Layer3d"},"generation":1,"index":0}}
host  {"Save":{"serial":1}}
guest {"Saved":{"serial":1,"outcome":{"Saved":{"path":"/home/me/bracket.fieldcraft"}}}}
host  "Close"
guest "Goodbye"
```
