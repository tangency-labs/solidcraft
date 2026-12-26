# Plugin shaders: view backgrounds and tints (`shaders@0.2`)

A plugin can draw the background behind the model in the 3D view: a sky, a picture that turns with
the camera, a pattern that moves. It ships a small WGSL fragment shader as text. SolidCraft checks the
shader when the plugin is installed and again when it is drawn, wraps it in its own entry points
and bindings, caps how long any pixel may loop, and compiles it for the graphics card. If anything
fails, the theme's own background stays and the status bar says why.

A shader plugin needs no WebAssembly component and runs no code on the CPU. It can also live in
the same plugin as commands (`commands@0.1`). [RFC 0015, amendment 1](rfcs/0015-plugin-ui-workspaces.md#amendment-1-shaders)
gives the design and the reasons for it.

## Using one

1. Install the plugin's `.zip` from Preferences › Plugins › Install plugin…, or with
   `plugin.install {"path": "dusk.zip"}`.
2. Turn it on under its plugin's card in Preferences › Plugins: each background the plugin offers
   has a switch there. One background is on at a time, so turning one on turns any other off.

The choice is the `background_shader` preference, `"<plugin-id>/<shader-id>"`, so a script or agent
sets it with `ui.prefs {"background_shader": "dusk/dusk"}`. `""` (the default) is none. Turning
the plugin off in Preferences › Plugins, or removing it, stops it being drawn.

The background is drawn over the theme's background and under the model, the grid and everything
else, like the Background picture preference. It is desktop only for now, as plugins are.

## Worked example 1: Dusk, a sky in the theme's colours

[`plugin-examples/dusk/`](plugin-examples/dusk/) holds two files.

`plugin.json`:

```json
{
  "id": "dusk",
  "name": "Dusk",
  "version": "1.0.0",
  "description": "A sky in the theme's colours behind the model, with a glow drifting along the horizon.",
  "capabilities": ["shaders@0.1"],
  "shaders": [
    {
      "id": "dusk",
      "name": "Dusk",
      "kind": "background",
      "source": "dusk.wgsl",
      "animated": true
    }
  ]
}
```

`dusk.wgsl`:

```wgsl
fn background(px: ScPixel) -> vec4<f32> {
    // How far above the horizon this pixel looks: -1 straight down, 1 straight up.
    let height = px.ray.z;
    let sky = mix(sc.bottom.rgb, sc.top.rgb, smoothstep(-0.2, 0.6, height));
    // A band of the theme's accent just above the horizon, moving round it once a minute.
    let heading = atan2(px.ray.y, px.ray.x);
    let drift = 0.5 + 0.5 * cos(heading - sc.time * 6.2831853 / 60.0);
    let offset = (height - 0.05) / 0.08;
    let band = exp(-offset * offset) * mix(0.15, 0.4, drift);
    return vec4<f32>(mix(sky, sc.accent.rgb, band), 1.0);
}
```

Zip the two files (at the top of the `.zip`, or in one folder) and install the `.zip`. The sky
uses the theme's view colours and accent, so it suits light and dark themes alike, and the horizon
tilts as you orbit because it follows the world's Z axis.

## Worked example 2: Panorama, a picture that turns with the view

[`plugin-examples/panorama/`](plugin-examples/panorama/) adds a texture. Put a 360° picture
(equirectangular, twice as wide as tall, horizon across the middle) beside the files as
`panorama.jpg`.

```json
"shaders": [
  {
    "id": "panorama",
    "name": "Panorama",
    "kind": "background",
    "source": "panorama.wgsl",
    "textures": [{"name": "picture", "file": "panorama.jpg"}]
  }
]
```

```wgsl
const TAU: f32 = 6.2831853;
const PI: f32 = 3.1415927;

fn background(px: ScPixel) -> vec4<f32> {
    let ray = px.ray;
    let uv = vec2<f32>(atan2(ray.y, ray.x) / TAU + 0.5, 0.5 - asin(clamp(ray.z, -1.0, 1.0)) / PI);
    // Pick the mip level by hand: where u wraps from 1 back to 0 the GPU's own choice is a tiny
    // level and draws a seam.
    let texels = f32(textureDimensions(picture, 0).y);
    let view = 2.0 * atan(length(sc.up.xyz));
    let level = max(log2(texels / PI * view / max(sc.size.y, 1.0)), 0.0);
    return vec4<f32>(textureSampleLevel(picture, sc_repeat, uv, level).rgb, 1.0);
}
```

The texture's `name` is the name the shader uses. The host loads the picture, scales it down to at
most 8192 pixels on a side (or the graphics card's limit), and builds its mipmaps.

## The manifest

`capabilities` must list `"shaders@0.2"` (or `"shaders@0.1"`, for backgrounds with no settings, chosen
pictures or state grid, as before). Each entry of `shaders`:

| Field | Required | Meaning |
|---|---|---|
| `id` | yes | Lowercase letters, digits and `-`, unique in the plugin. The preference names it `<plugin-id>/<id>`. |
| `name` | yes | What people pick it by, 1 to 80 characters. |
| `kind` | yes | `"background"`, or `"tint"` ([Tints](#tints), 0.2). |
| `source` | yes | A `.wgsl` file name in the plugin's folder (lowercase, no folders). |
| `textures` | no | Up to 4 pictures: `{"name": "<wgsl name>", "file": "<file>.png"}` or `.jpg`, and/or `"choose": "<label>"` for a picture the person picks (see below). |
| `animated` | no | `true`: redrawn at the display's rate while shown (up to about 250 times a second; two Plugins preferences can limit it to 30, or to 10 behind another window), with `sc.time` running. `false` (the default): drawn again only when the view turns or resizes or the theme changes; `sc.time` is 0. |
| `settings` | no | 0.2: up to 4 sliders on the plugin's card, `{"id", "name", "min", "max", "default"}`; the shader reads their values, in order, as `sc.settings.x` to `.w`. |
| `state` | no | 0.2, backgrounds: `{"width": w, "height": h}`, 1 to 1024 texels a side: a grid the shader keeps from frame to frame. Needs `animated: true`, and then a `fn state` (below). |

A plugin declares at most 8 shaders. A plugin with shaders and no `runtime` is fine.

### Pictures the person chooses

A texture with `choose` is picked by the person, not only shipped. The label (1 to 40 printable
characters) is shown on the plugin's card under the background's switch, with the picked file's
name (or "Default") and Choose… and Clear buttons:

```json
"textures": [{"name": "picture", "choose": "Picture", "file": "default.png"}]
```

`file` is optional for a chosen texture: it is the picture used until the person picks one, and
a chosen picture that cannot be read or decoded falls back to it, with one status line naming it. A texture needs `file`,
`choose`, or both. The pictures are kept in the preferences as `background_shader_pictures`
(`"plugin/shader/<texture name>"` to an absolute path, at most 64 entries, paths of at most 1024
characters), and `ui.prefs` sets them the same way, except from a request whose file access is
confined: the picture is read again on later frames, so such a request can only remove pictures.
A picture belongs to the texture's name, so reordering the textures in an update keeps each
picture with its texture. Choosing a picture loads the background again. Removing a plugin, or
deleting its folder, drops its pictures; turning it off keeps them.
A chosen picture needs `shaders@0.2`, and only a background's textures may be chosen.

## What a shader can use

Write one function:

```wgsl
fn background(px: ScPixel) -> vec4<f32>
```

It returns a colour with alpha. The host clamps it to 0..1 and blends it over the theme's
background on the screen's values, so alpha below 1 lets the theme show through as it does in any
picture editor.

**Colours are linear.** The theme colours in `sc` and every texture sample are linear light, not the
sRGB numbers you see in a colour picker, and the colour you return is linear too. The host converts
for the screen. To do maths on screen values, raise to `1.0 / 2.2` first and to `2.2` at the end.

`px: ScPixel`, the pixel being drawn:

| Field | Type | Meaning |
|---|---|---|
| `uv` | `vec2<f32>` | 0..1 across the view, from its top left. |
| `position` | `vec2<f32>` | Pixels from the view's top left. |
| `ray` | `vec3<f32>` | The direction this pixel looks along in world space (Z up), unit length. It turns with the camera and ignores zoom and pan. |

`sc: ScHost`, the host's uniforms:

| Field | Type | Meaning |
|---|---|---|
| `size` | `vec2<f32>` | The view's size in pixels. |
| `time` | `f32` | Seconds, for an animated shader (comes back to 0 each hour); 0 otherwise. |
| `scale` | `f32` | Pixels per point (the display's scaling). |
| `right`, `up`, `forward` | `vec4<f32>` | The camera's axes in world space (`.xyz`). `right` and `up` are scaled to half the view's width and height at distance 1; `px.ray` is `normalize(forward + x * right + y * up)`. |
| `top`, `bottom` | `vec4<f32>` | The theme's view background at its top and bottom. |
| `accent`, `text` | `vec4<f32>` | The theme's accent and text colours. |
| `dark` | `f32` | 1 for a dark view background, 0 for a light one. |
| `frame` | `f32` | 0.2, with a `state` grid: the step this frame, 0 on the first and after a reset; 0 without a grid. |
| `state_size` | `vec2<f32>` | 0.2: the `state` grid's size in texels; 0 without a grid. |
| `settings` | `vec4<f32>` | 0.2: the values of the shader's `settings` sliders, in order; 0 past the last. |

Samplers: `sc_clamp` (clamps at the edges) and `sc_repeat` (wraps), both linear with mipmaps.
Textures: each `textures` entry is a `texture_2d<f32>` by its `name`.

Constants, helper functions, structs and `var<private>` variables of your own are fine. Names
starting with `sc` and `Sc` belong to the host.

## Rules and limits

The host refuses a shader, at install and at draw time, that:

- is over 64 KiB, or is not UTF-8 WGSL that parses and validates;
- has no `fn background`;
- declares an entry point (`@vertex`, `@fragment`, `@compute`): the host supplies them;
- declares a binding or a `uniform`, `storage` or `workgroup` variable: it reads only `sc`, the two
  samplers and its own textures;
- declares an `override`, or needs a WGSL extension (`enable`);
- declares a function whose name starts with `sc_`: those names belong to the host.

Errors name the file and the line, for example
`invalid manifest field shaders.dusk: dusk.wgsl: line 3: ...`.

**Loops and calls.** Every pixel gets a budget of 1024, spent by each loop iteration and each
call of a function of your own, nested or not. A loop that reaches the cap ends as if its
condition had failed, and a call returns zero. Write loops with a fixed count that fits
(`for (var i = 0; i < 16; i++)`) and keep helper calls out of deep loops; an ordinary shader
spends well under 100. The cap bounds the work per pixel; it cannot promise that a slow
graphics card never resets. If the graphics device is lost while a plugin background is drawn,
SolidCraft turns the background off before it restarts and says so when it starts again.

**Sampling in a loop.** Use `textureSampleLevel` inside loops and in code that only some pixels
run. `textureSample` needs every neighbouring pixel to take the same path, which WGSL's uniformity
rules check and refuse there.

**Pictures.** `.png` or `.jpg`, at most 16 MiB each, 4 per shader; scaled down to 8192 pixels on a
side.

**When it fails.** A shader that this graphics card will not compile, a picture that does not
decode, or a plugin that is removed or turned off leaves the theme's background, writes one line in
the status bar ("Couldn't draw the background effect dusk/dusk: ...") and is not tried again until
the choice changes, the app restarts, or (when it was turned off) its plugin is turned on again.
Nothing is drawn halfway.

## A grid that remembers: `state`

A background that needs memory (drops that slide, trails that fade, anything that depends on the
last frame) asks for a grid with `"state"`. The host keeps two copies of the grid, both starting
zeroed, and every frame it runs your `fn state` over every texel:

```wgsl
fn state(px: ScStatePixel) -> vec4<f32>
```

`px.texel` is the texel's integer position (`vec2<u32>`, from the top left) and `px.uv` its centre,
0..1 across the grid. Read last frame's grid with `textureLoad(sc_state_prev, vec2<i32>(px.texel), 0)`
and return this frame's value (four floats, stored as half floats, not converted). `sc.frame` is
the step: 0 on the first frame and after a reset, counting up after that. `sc.state_size` is the
grid's size.

Then `background` reads the new grid with `textureLoad(sc_state, ...)`, the same way, and draws
from it. The order each frame is: step, then background, then the grids swap. Both grids are
cleared when the shader is chosen again or turned off and on, or when the graphics device is lost;
a resize of the view keeps them, since they are in grid coordinates.

`fn state` is budgeted like `background`: every loop and call
spends the same 1024 per pixel. With a grid, the names `sc_state` and `sc_state_prev` belong to the host, and a `"state"` without
`fn state` is refused. A shader with no `"state"` is unchanged: `fn state` and `sc_` names are its
own, and using `ScStatePixel` or `sc_state` without declaring them is refused with a note to add `"state"`.

The step runs once per frame the shader is drawn, so its speed depends on the frame rate (up to
about 83 a second, whatever the display; 30 with the limit preference on, and 10 behind another
window if the keep-full-speed preference is off). Write the rules per frame, not per second, and use
`sc.time` for anything that must keep pace with the clock.

[`plugin-examples/trails/`](plugin-examples/trails/) is the smallest state shader: a spot circles
the view and leaves a trail that fades.

## Testing a shader

- `plugin.install {"path": "dusk.zip", "dry_run": true}` checks the package and compiles the
  shader without installing it; a refusal names the line.
- A test copy of SolidCraft started with `SOLIDCRAFT_SETTINGS_DIR` and `SOLIDCRAFT_RECOVERY_DIR`
  set to scratch folders tries a background without touching your own preferences.
- `wgsl-analyzer` or `naga` on the command line catch most mistakes before you zip; they will not
  know `ScPixel` and `sc` unless you paste the declarations from
  [`crates/craft-plugin/src/shader.rs`](../crates/craft-plugin/src/shader.rs) (`PRELUDE`) after
  your source.

## Tints

A shader of kind `tint` colours the ribbon's command icons, its button blocks and the panels each
frame. The host draws nothing of its own: with no tint switched on (`tint_shader`, empty by
default), they look as they always do and no shader runs. Each tint has a **Tint** switch on its
plugin's card; one tint is on at a time, and only while its plugin is.

```wgsl
fn tint(r: ScRegion) -> vec4<f32>
```

The host asks about every region it draws and calls `tint` once for each, in a compute shader (so
sample textures with `textureSampleLevel`):

| `ScRegion` field | Type | Meaning |
|---|---|---|
| `kind` | `u32` | `SC_ICON`, `SC_BUTTON` or `SC_PANEL`. |
| `rect` | `vec4<f32>` | Left, top, right, bottom, in points from the window's top left. |
| `position` | `vec2<f32>` | The point asked about: an icon's or button's centre, or a point on a panel's grid (at most 48 points apart, its corners included). |
| `base` | `vec4<f32>` | The region's own colour, linear: the theme's accent for an icon, the fill for a button or panel. |
| `enabled` | `f32` | 1 for an enabled control, less for a disabled one. |

`sc` is the same `ScHost`, with `size` the window's size in pixels and no camera (`right`, `up`
and `forward` are 0).

It returns a linear colour and how strongly it shows, alpha 0 to 1. Alpha 0 leaves the region as
it is. An **icon**'s coloured parts take the colour at that strength, keeping their shading, and its
whites and greys stay as they are; a **button** gets the colour filled over its block; a **panel**
gets it laid over its fill, blended smoothly between the points asked about, inside its corners.

The answers are read back for a later frame, so a tint follows a region a frame late; a region not
answered yet (just opened or scrolled) takes the nearest answer of its kind. At most 8192 regions
are asked about in a frame. An animated tint runs at the display's rate, like a
background (the same two Plugins preferences limit it); a still one runs when what it colours moves
or changes.

[`plugin-examples/accent-sweep`](plugin-examples/accent-sweep) sweeps a band of the theme's accent
across the icons and buttons, with its width and speed as settings.

## Panels

`"kind": "panel"` (`shaders@0.2`) draws the background of every see-through panel from what is
behind it: the 3D view and the panels under it, sharp and blurred. The app draws no look of its own
there, and with none chosen the panels draw as before. See [plugin panels](plugin-panels.md).

## Screens

`"kind": "screen"` (`shaders@0.2`, with `screen@0.1`) draws the picture of a plugin's live screen
on a face of the model: from each frame the plugin's runtime draws (a CRT look on a game), or alone
for a screen with no runtime (an animated pattern). The screen names it with `"shader"`; see
[live screens](plugins.md#a-screens-shader) for the manifest. The source defines one function:

```wgsl
fn screen(px: ScScreen) -> vec4<f32> {
    let rows = px.frame_size.y;
    let band = 0.75 + 0.25 * cos(px.uv.y * rows * 6.2831853);
    return vec4<f32>(sc_frame(px.uv).rgb * band, 1.0);
}
```

| Name | What it is |
|---|---|
| `px.uv` | 0 to 1 across the picture, from its top left. |
| `px.position` | In the picture's pixels from its top left. |
| `px.frame_size` | The frame's size in pixels; 1 x 1 for a screen drawn alone. |
| `sc_frame(uv)` | The frame at `uv`, linear colour, filtered between its pixels; transparent black outside it. |
| `sc_frame_texel(p)` | The frame's pixel `p` (`vec2<i32>`, 0, 0 top left) as it is; transparent black outside it. |
| `sc.size` | The picture's size in pixels: the frame's times the screen's `scale`. |
| `sc.time` | Seconds the screen has run (paused time doesn't count). |
| `sc.settings` | The shader's settings, as for a background. |

The colour returned is linear, straight alpha, and is shown as it is. The theme's colours, the
camera and `sc.scale` mean nothing to a screen (black, white, zero and 1). Textures, settings and
the loop budget work as for a background; a screen shader has no state grid and no chosen pictures.
The picture is drawn on the graphics card when the frame changes, when a setting changes, and
(`"animated": true`) at the screen's rate; it is read back for the face and for ray-traced renders.
[`plugin-examples/plasma`](plugin-examples/plasma) is a screen drawn by its shader alone.

## Versions

`shaders@0.2` adds tints, panels, screens, settings, chosen pictures and state grids; `shaders@0.1` plugins install and draw as before.
`shaders@0.1` is version 0.1 of the capability. While it is 0.x, a later minor version may change
it, and SolidCraft then asks you to update the plugin rather than drawing it wrongly. The amendment
in RFC 0015 lists what is planned next (glass panel materials).
