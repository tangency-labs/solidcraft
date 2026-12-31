# Helper apps

A program on the same computer can start SolidCraft's commands by their id and hear what SolidCraft
is doing. It can stand behind any input: a macro pad, a keypad with a display, a foot switch, a
mouse with extra keys, a 3D mouse, or no device at all. A command started this way passes the same
check as one started from its toolbar button, a keyboard shortcut or a device button set in
Preferences.

## Connecting

The connection is the navigation bridge, which can also move the view ([3D
mouse](3d-mouse.md#device-apps-the-navigation-bridge)); an app uses the messages it needs and leaves
out the rest. It is off by default: turn on **Navigate with a device app on this computer** in
Preferences › Input › 3D mouse and set the port the app listens on (8765 unless the app says
otherwise). Starting commands does not need **Navigate with the 3D mouse** to be on.

The app is the server. SolidCraft's desktop app connects to `127.0.0.1:<port>`, tries again every
second while nothing answers, and first sends one line,
`{"t":"hello","app":"solidcraft","version":"<version>","run":1}`. Both sides send one JSON object
per line (UTF-8, `\n`-terminated, at most 4096 bytes). SolidCraft ignores anything else, and any
message it doesn't know.

## Starting commands and hearing the state

The app answers with a `hello` of its own, with its name in `server` (Preferences shows it) and
`"state":1` to start commands and hear the state: `{"t":"hello","server":"My macro pad","state":1}`.
An app with a display can then show a different screen for each place in SolidCraft (a sketch, a
ribbon tab, a workspace) and grey the keys whose command would do nothing now. Without `"state":1`
SolidCraft sends nothing after its own hello. With it, SolidCraft says where the user is after the
hellos, and again whenever that changes. To hear which commands would not start, the app names the
commands on its keys:

| The app sends | Meaning |
|---|---|
| `{"t":"watch","commands":["sketch.line","solid.extrude"]}` | The command ids on its keys. It replaces the list sent before; send it again whenever the keys change. Ids that are not strings of a command id's shape (`^[a-z][a-z0-9._-]{0,63}$`) are passed over, and so are ids past the first ones that an `unavailable` line naming them all can carry in 4096 bytes. |
| `{"t":"run","command":"sketch.line"}` | Runs a command by its id, as a click on its toolbar button does: a second `run` of the tool that is running ends it, unless Preferences say clicks don't. Send it only when SolidCraft's hello has `"run":1`. |

| SolidCraft sends | Meaning |
|---|---|
| `{"t":"context","ids":["sketch","sheetmetal","design"]}` | Where the user is, most specific first: `sketch` while a sketch is being edited; then the ribbon tab shown (in a plugin workspace, the tab of its own ribbon), then the tab a sketch or Assemble mode goes back to; then the workspace. Show the screen of the first id you have one for. |
| `{"t":"unavailable","commands":["sketch.line"]}` | Of the commands in the last `watch`, the ones that would not start now, as the toolbar greys them (for example the sketch tools while no sketch is open). A command SolidCraft does not know, or one that is planned but not there yet, never starts, so it is listed too. It replaces the list sent before; an empty list means all of them can start. It goes after each `watch` whose answer differs from the last, and whenever the answer changes; never before the first `watch`. |

The place ids are part of the protocol and stay when a tab is renamed or translated:

| Place | Id |
|---|---|
| Editing a sketch | `sketch` |
| Ribbon tabs | `model`, `surface`, `assemble`, `insert`, `inspect`, `annotate`, `manage`, `view`, `sheetmetal`, `weldments` |
| Tabs a mode opens | `assemblemode` (Assemble mode), `form` (a form) |
| Drawing tabs | `drawinglayout`, `drawingannotate`, `drawingparts`, `drawingreview` |
| Render | `render` (the workspace and its tab) |
| Workspaces | `design`, `drawing`, `render` |

A plugin's own tabs and workspaces get ids made from the names the plugin gives them, so they change
only when the plugin changes them: spaces are dropped, `:` and `/` become `.` and `_` becomes `-`
(the workspace `plugin:maker/cam` is `plugin.maker.cam`). Every id is lowercase and matches
`^[a-z][a-z0-9.-]{0,39}$`. A `context` line names at most 8 places.

`run` does nothing, and SolidCraft sends no answer, when the command cannot start (`unavailable`
names it), when its id is unknown or not of a command id's shape, before the app's hello asked for
the state, while a dialog, a menu or a text field has the keyboard, and while SolidCraft's window is
not in front.

`watch` is meant for an app that keeps its own key assignment and starts commands with `run`, or
with their keyboard shortcuts in a SolidCraft without it. Keys a 3D mouse's app sends as `button`
run the jobs set in the Buttons section of the 3D mouse settings, which SolidCraft does not report:
an app that uses them can name those jobs' commands in its `watch`.

The `unavailable` list is sorted and names each command once. Each kind of line goes at most ten
times a second, and the last state always goes. Every line is shorter than 4096 bytes, newline
included. When a line waits two seconds for an app that does not read, SolidCraft closes the
connection, and connects again a second later.
