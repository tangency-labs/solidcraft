# Plugin shaders: panels (`shaders@0.2`)

A plugin can draw the background of the app's see-through panels: frosted glass, a lens at the
rim, a tinted sheet. It ships one small WGSL function as text. SolidCraft checks the shader when the
plugin is installed and again when it is drawn, wraps it in its own entry points and bindings, caps
how long any pixel may loop, and compiles it for the graphics card. If anything fails, the panels
keep the app's plain blur and the status bar says why.

SolidCraft draws no glass of its own, and a theme file's `glass` key is not read. A glass look is a
plugin that uses this hook.

A panel shader needs no WebAssembly component and runs no code on the CPU. It works the same way
as a view background ([`plugin-shaders.md`](plugin-shaders.md)), and one plugin may ship both.

## Using one

1. Install the plugin's `.zip` from Preferences › Plugins › Install plugin…, or with
   `plugin.install {"path": "frost.zip"}`.
2. Turn it on under its plugin's card in Preferences › Plugins: each panel shader the plugin
   offers has a switch there. One panel shader is on at a time, so turning one on turns any other
   off. All are off by default.
3. Its settings are sliders on the same card.

The choice is the `panel_shader` preference, `"<plugin-id>/<shader-id>"`, so a script or agent
sets it with `ui.prefs {"panel_shader": "frost/frost"}`. `""` (the default) is none. The sliders
are stored in the `shader_settings` preference that every plugin shader shares, as
`{"<plugin-id>/<shader-id>/<setting-id>": value}`; a setting that is missing uses its default. The card's switch and sliders are the handles
`prefs:panel_shader:<key>`. Turning the plugin off in Preferences › Plugins, or
removing it, stops it being drawn.

## Which panels get it

Only panels with a see-through fill: the theme's panel colours must have alpha below 1 (most themes
are opaque, and their panels are drawn as before). The shader draws
each such panel's background, a bar, a docked panel, a window or dialog, one panel at a time.
The dimmed backing behind a modal dialog covers the whole window, so it keeps the plain blur.

The app then draws the panel's own theme fill over what the shader returned, and the panel's text
and controls over that. So a fill with little alpha shows most of the shader, and a nearly opaque
fill hides it.

It is drawn only where the app's panel blur can run: on the graphics card, not in safe-graphics
mode, and not when the operating system asks to reduce transparency. Otherwise the panels are
drawn plain. It is desktop only for now, as plugins are.

## Worked example: Frost

[`plugin-examples/frost/`](plugin-examples/frost/) holds two files.

`plugin.json`:

```json
{
  "id": "frost",
  "name": "Frost",
  "version": "1.0.0",
  "description": "Frosted glass behind see-through panels, tinted towards the theme's text colour, with a light rim.",
  "capabilities": ["shaders@0.2"],
  "shaders": [
    {
      "id": "frost",
      "name": "Frost",
      "kind": "panel",
      "source": "frost.wgsl",
      "blur": 16,
      "settings": [
        {"id": "tint", "name": "Tint", "min": 0, "max": 1, "default": 0.2}
      ]
    }
  ]
}
```

`frost.wgsl`:

```wgsl
fn panel(px: ScPanel) -> vec4<f32> {
    let tint = sc.settings.x;
    let behind = sc_blurred(px.position).rgb;
    // Towards white on a light theme and towards the text colour (light) on a dark one.
    let towards = mix(vec3<f32>(1.0), sc.text.rgb, sc.dark);
    var colour = mix(behind, towards, tint);
    // edge runs from 0 at the panel's edge to negative inside; the last pixel gets the rim.
    let rim = 1.0 - smoothstep(0.0, 1.0, -px.edge);
    colour = mix(colour, vec3<f32>(1.0), 0.35 * rim);
    return vec4<f32>(colour, 1.0);
}
```

Zip the two files (at the top of the `.zip`, or in one folder) and install the `.zip`. Turn on
Frost on its card, pick a theme with see-through panels, and move the Tint slider.

A fuller shader can bend the backdrop like a lens near the rim, using `px.normal` and `px.edge` to
sample a few pixels past the edge, and frost more towards the rim.

## The manifest

`capabilities` must list `"shaders@0.2"`. Each panel shader is an entry of `shaders`:

| Field | Required | Meaning |
|---|---|---|
| `id` | yes | Lowercase letters, digits and `-`, unique in the plugin. The preference names it `<plugin-id>/<id>`. |
| `name` | yes | The switch's label on the card, 1 to 80 characters. |
| `kind` | yes | `"panel"`. |
| `source` | yes | A `.wgsl` file name in the plugin's folder (lowercase, no folders). |
| `blur` | no | The blur radius of `sc_blurred`, 1 to 60 pixels. Default 12. |
| `settings` | no | Up to 4 settings, shown as sliders on the card: `{"id", "name", "min", "max", "default"}`. `id` is lowercase letters, digits and `-`, unique in the shader; `name` is 1 to 40 characters; `min` < `max`, and `default` lies between them. |
| `textures` | no | Up to 4 pictures: `{"name": "<wgsl name>", "file": "<file>.png"}` or `.jpg`. |
| `animated` | no | `true`: redrawn at the display's rate while shown (up to about 250 times a second; two Plugins preferences can limit it to 30, or to 10 behind another window), with `sc.time` running. `false` (the default): `sc.time` is 0. |

A plugin declares at most 8 shaders in all. A plugin with shaders and no `runtime` is fine.

## What a shader can use

Write one function:

```wgsl
fn panel(px: ScPanel) -> vec4<f32>
```

It returns a colour with straight (not premultiplied) alpha. The host clamps it to 0..1, masks it to
the panel's rounded rectangle with a smooth edge, premultiplies it and encodes it for the screen.
Alpha below 1 lets what is behind the panel show through, sharp.

**Colours are linear.** `sc.accent`, `sc.text`, `sc_backdrop`, `sc_blurred` and every texture
sample are linear light, and the colour you return is linear too. To do maths on screen values,
raise to `1.0 / 2.2` first and to `2.2` at the end.

`px: ScPanel`, the pixel being drawn:

| Field | Type | Meaning |
|---|---|---|
| `position` | `vec2<f32>` | Pixels from the window's top left. `sc_backdrop` and `sc_blurred` take this. |
| `local` | `vec2<f32>` | Pixels from the panel's top left. |
| `size` | `vec2<f32>` | The panel's size in pixels. |
| `uv` | `vec2<f32>` | 0..1 across the panel. |
| `normal` | `vec2<f32>` | The outward normal of the panel's rounded edge nearest this pixel, unit length, y down. |
| `radius` | `f32` | The corner radius nearest this pixel, in pixels. |
| `edge` | `f32` | The distance to the panel's edge in pixels: 0 on it, negative inside. |
| `hovered` | `f32` | 1 while the pointer is over the panel, else 0. |
| `focused` | `f32` | 1 while the keyboard focus is in the panel, else 0. |
| `floating` | `f32` | 1 for a window or dialog over the others, 0 for a docked panel or bar. |
| `blur` | `f32` | The blur radius of `sc_blurred`, in pixels. |

`sc: ScHost`, the same uniforms backgrounds and tints get ([plugin shaders](plugin-shaders.md)); a panel uses these:

| Field | Type | Meaning |
|---|---|---|
| `size` | `vec2<f32>` | The window's size in pixels. |
| `time` | `f32` | Seconds, for an animated shader (comes back to 0 each hour); 0 otherwise. |
| `scale` | `f32` | Pixels per point (the display's scaling). Multiply lengths in points by it. |
| `accent`, `text` | `vec4<f32>` | The theme's accent and text colours, alpha 1. |
| `dark` | `f32` | 1 for a dark theme, 0 for a light one. |
| `settings` | `vec4<f32>` | The card's settings in the manifest's order: `sc.settings.x` is the first, then `.y`, `.z`, `.w` (`sc.settings[i]` for setting `i`). Unused ones are 0. |

Functions:

- `sc_backdrop(p: vec2<f32>) -> vec4<f32>`: what is behind the panels at window pixel `p`, sharp
  and linear: the 3D view and everything drawn before the panel.
- `sc_blurred(p: vec2<f32>) -> vec4<f32>`: the same, blurred by `px.blur` pixels. It is valid
  within about two blur radii of the panel; further out it may show the plain backdrop or nothing.

Samplers: `sc_clamp` (clamps at the edges) and `sc_repeat` (wraps), both linear with mipmaps.
Textures: each `textures` entry is a `texture_2d<f32>` by its `name`, bound from binding 3 on in
manifest order (bindings 7 to 9 are the host's panel data).

Sample anywhere in the window, not only under the panel: a lens at the rim can show what lies a few
tens of pixels beyond the edge. Samples outside the window clamp to its edge.

Constants, helper functions, structs and `var<private>` variables of your own are fine. Names
starting with `sc` and `Sc` belong to the host.

## Rules and limits

The host refuses a shader, at install and at draw time, that:

- is over 64 KiB, or is not UTF-8 WGSL that parses and validates;
- has no `fn panel(px: ScPanel) -> vec4<f32>`;
- declares an entry point (`@vertex`, `@fragment`, `@compute`): the host supplies them;
- declares a binding or a `uniform`, `storage` or `workgroup` variable: it reads only what the
  host binds and its own textures;
- declares an `override` (use a `const`), or needs a WGSL extension (`enable`);
- declares a function whose name starts with `sc_`: those names belong to the host.

It also refuses a manifest whose `blur` is outside 1 to 60, with more than 4 `settings`, or with a
setting whose id repeats or whose `default` is outside `min` to `max`.

Errors name the file and the line, for example
`invalid manifest field shaders.frost: frost.wgsl: line 4: ...`.

**Loops and calls.** Every pixel gets a budget of 1024, spent by each loop iteration and each call
of a function of your own, nested or not. Calls to the host's `sc_backdrop` and `sc_blurred` do not
spend it. A loop that reaches the cap ends as if its condition had failed, and a call returns zero.
Keep loops small and fixed (`for (var i = 0; i < 8; i++)`): a panel covers many pixels, and every
sample costs time on each one. A few dozen samples a pixel is plenty.

**Sampling.** Use `textureSampleLevel`, not `textureSample`. `textureSample` needs every
neighbouring pixel to take the same path, which WGSL's uniformity rules check and refuse in loops
and branches.

**When it fails.** A shader that this graphics card will not compile, a picture that does not
decode, or a plugin that is removed or turned off leaves the panels with the app's plain blur,
writes one line in the status bar and is not tried again until the choice changes or the app
restarts. Nothing is drawn halfway.

## Testing a shader

- `plugin.install {"path": "frost.zip", "dry_run": true}` checks the package and compiles the
  shader without installing it; a refusal names the line.
- A test copy of SolidCraft started with `SOLIDCRAFT_SETTINGS_DIR` and `SOLIDCRAFT_RECOVERY_DIR`
  set to scratch folders tries a panel shader without touching your own preferences.
- `naga` or `wgsl-analyzer` catch most mistakes before you zip, if you paste the declarations from
  [`crates/craft-plugin/src/shader.rs`](../crates/craft-plugin/src/shader.rs) (`PANEL_PRELUDE`)
  after your source.

## Versions

`shaders@0.2` is a superset of `shaders@0.1`: backgrounds work the same under it, and 0.1
plugins keep working unchanged. While it is 0.x, a later minor version may change it, and SolidCraft then asks you to update the plugin rather than drawing it wrongly.

### Undoing an entry's own step

A panel button may call an edit entry that lists `plugin.undo_own` in
`runtime.commands` and declares `undo-own@0.1` in its capabilities. The entry
calls `plugin.undo_own` with `{}` through the existing command interface. No
additional command group is needed. The reply is `{"requested": true}`; the
host applies the request only after the entry succeeds. The entry must make no
other design edits and may request only one undo per run.

The host undoes only the newest step, and only if that step was made by an
entry of the same plugin. A user edit or another plugin's step blocks it with
a plain refusal. It never searches older history or accepts a caller-supplied
plugin identity. Close an active sketch editor before requesting it. Ordinary
Redo restores the step, including its ownership. Ownership is transient history
state, so loading a design grants no ownership over earlier work.

The capability appears alongside the plugin's other requested capabilities on
installation. Older hosts refuse it through the existing unsupported-capability
message; existing manifests do not need to change. No new WIT interface is needed.

Own-step undo requests from background plugin runs are checked against the live
session when the window accepts the result. A newer user step causes refusal,
and the reply says why; a successful request does not append another edit. Redo
brings the undone step back first, then the steps that were undone before it.

Panel data and user settings the entry writes in the same run are kept with the
undo. When the undo is refused, neither is.

### Initial panel data

A manifest panel may declare `"on_show": "refresh"` with the required
`panel-on-show@0.1` capability (shown during installation). The entry must exist
and be a read-only command. Hosts without this capability refuse the package
before running code.

The host invokes the entry when the panel first opens, and again after it has
been closed and reopened. No button press is needed. It runs only for a plugin
the user has approved. If something else changes while it runs, its answer is
dropped and it runs again. The input is
`{"panel":"<panel id>"}`. The entry follows panel listener restrictions: it may
run permitted read commands and call `ui.set-data` for that panel only. It cannot
edit the design, clear data, or change panel visibility. Each invocation has its
own bounded listener budget. An error appears in the panel and leaves it open.
Existing panels without `on_show` retain their behaviour.

## Reading the view

`view.camera {}` is a read command available to MCP and plugin entries. It returns
`camera` (the complete existing camera state), `eye`, `target`, and `up` as world-space
three-number arrays, and `projection` (`orthographic` or `perspective`). The camera
contains distance, field of view in radians, yaw, pitch, roll, the world up axis,
and any design view frame. In a headless session without a camera, it reports the home view.

A panel can request `view@0.1` and declare
`"listeners": [{"entry": "refresh", "on": ["view.changed"]}]` in `runtime`.
Installation review says that the entry refreshes when the view comes to rest. Older hosts refuse it through the
usual unsupported-capability message. The listener entry must have `effect: "read"`;
it can query `view.camera` and update its own panel data, but cannot edit or write files.
View changes settle for 100 ms before delivery. Only open panels or workspaces
receive these events. One worker runs at a time, with changes during that call
folded into one pending notification. A listener failure stays in its own diagnostics
and never cancels camera navigation. Existing design listeners keep their subscriptions.
Design and linked-file notifications keep their own delivery deadline and publish
independently of camera movement. Settled view notifications run in a separate call.
