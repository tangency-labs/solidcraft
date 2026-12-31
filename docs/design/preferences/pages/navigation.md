# Navigation

Board: `Prefs2_Navigation` (1920x1584). Heading: Input. Subtitle "Mouse and trackpad. The 3D mouse has
its own page." Tag: In profile. Source today: Navigation page (`crates/ui-kit/src/prefs_navigation_page.rs`).

## Mouse

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Mouse mapping | Dropdown (220 wide, "Fusion style") | `Prefs.nav` (preset id) with `Prefs.mouse_gestures` | `"fusion"` | none | `mouse-mapping` | The mouse figure (96x120) sits at the left of the list. Presets set `right_drag_orbits` and friends (`prefs.rs` preset block). |
| Middle drag: Pan; Shift + Middle drag: Orbit; Shift + Ctrl/Cmd + Middle drag: Zoom; Right drag: Orbit; Wheel: Zoom; Left click: Select; Right click: Menu | Key-cap table (gesture, then action) | the mapping's gestures (`Prefs.mouse_gestures`) | the mapping | none | `mouse-mapping` | Rows follow the chosen mapping; the board shows the Fusion style as the example. |
| Roll at the edge of the view | Checkbox | `Prefs.navigation.catia_edge_roll` | `false` | Start a two-button turn near the edge to roll. Move into the center circle to orbit for the rest of the turn. | none | CATIA only. |
| Roll at the edge of the view | Checkbox | `Prefs.navigation.freecad_edge_roll` | `false` | Start a two-button turn near the edge to roll. Move into the center circle to orbit for the rest of the turn. | none | FreeCAD mouse only. Releasing Left or Right while holding Middle resumes pan. |
| Right drag orbits | Checkbox | `Prefs.right_drag_orbits` | `true` | "Shown where the mapping orbits on a right drag." | none | |
| Mouse button drags | One row per button (Left, Middle, Right, Side back, Side forward): action dropdown (Preset, Orbit, Pan, Zoom, Nothing) and a key dropdown (No key, Shift, Ctrl/Cmd, Alt/Option), then "Reset to the preset" | `Prefs.nav_button_map` | `{}` (follow the mouse mapping; side buttons do nothing but go Back on a click) | "What dragging each mouse button does, with an optional key held. A side button still goes Back when you click it." | none | Shown after the Middle double-click row. |
| Radial context menu | Checkbox | `Prefs.radial_context_menu` | `false` | "Hold or flick the right button for a ring of tools." | none | |
| Middle double-click | Dropdown (220 wide, "Home view") | `Prefs.middle_double_click` | `"home"` | none | none | |

## Orbit around

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Origin / View centre / Under the cursor / Traced | Four picture cards (196 x 133.5) | `Prefs.orbit_around` (`OrbitAround`: Origin, ViewCentre, Cursor, Traced); `Prefs.orbit_cursor` is the older boolean for the cursor choice | ViewCentre | none | `orbit-origin`, `orbit-centre`, `orbit-cursor`, `orbit-traced` | Traced is the model point in the middle of the view when the turn begins. The 3D mouse follows this choice too, unless the checkbox below is on. |
| Use a different Orbit around for the 3D mouse | Checkbox | `Prefs.space_mouse_orbit_differs` | `false` | "Off: the 3D mouse turns about the same point as the mouse. On: choose the 3D mouse's own point below." | none | |
| 3D mouse: Origin / View centre / Under the cursor / Traced | Four picture cards (196 x 133.5) | `Prefs.space_mouse_orbit_around` (`OrbitAround`); `Prefs.space_mouse_model_pivot` is the older boolean for the Traced choice | Traced | none | `orbit-origin`, `orbit-centre`, `orbit-cursor`, `orbit-traced` | Shown only while the checkbox above is on. |

## Orbit style

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Orbit: Turntable / Free | Segmented | `Prefs.free_orbit` (Free = `true`) | Turntable (`false`) | "Free turns through both poles, with roll and no Shift axis snap." | none | |
| Turn about the world's up axis | Checkbox | `Prefs.free_orbit_upright` | `false` | "With Free." | none | Dimmed unless Free is chosen. |
| Free orbit while holding | Dropdown (No key, Alt/Option, Ctrl/Cmd) | `Prefs.free_orbit_key` (`FreeOrbitKey`) | `"none"` | "Hold this key when an orbit drag starts to orbit the other way for that drag (while \"A drag keeps the navigation it started with\" is on)." | none | Mouse drags only. A key the mapping already needs for the orbit does nothing. |
| Keep level while holding | Key recorder (click, then press a key; a cross goes back to No key) | `Prefs.level_key` (`LevelKey`) | `"none"` | "Hold this key while you orbit to keep the view level. …" | none | Any key nothing else has. A key the mouse mapping, a shortcut (alone or with Shift) or another "while holding" key has is refused with a message under the row. |

## Wheel and trackpad

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Zoom to the cursor | Checkbox | `Prefs.zoom_to_cursor` | `true` | none (today: "The wheel zooms toward the point under the cursor (off: toward the view's center)") | none | |
| Smooth wheel zoom | Checkbox | `Prefs.smooth_wheel_zoom` | `true` | none | none | |
| Reverse zoom direction | Checkbox | `Prefs.zoom_reverse` | `false` | none | none | |
| Two-finger scroll pans | Checkbox | `Prefs.trackpad_pan` | `true` | "Off: it zooms like the wheel. Pinch always zooms." | none | |
| Reverse horizontal pan | Checkbox | `Prefs.pan_reverse_x` | `false` | none | none | |
| Reverse vertical pan | Checkbox | `Prefs.pan_reverse_y` | `false` | none | none | |
| Reverse trackpad orbit | Checkbox | `Prefs.orbit_reverse` | `false` | none | none | |
| Stop zoom at the model | Checkbox | `Prefs.zoom_stop_at_model` | `false` | none | none | |
| Wheel zoom speed | Slider, "1.00x" readout (44 px) | `Prefs.wheel_zoom_speed` (0.25 to 4.0) | `1.0` | none | none | aria-label "Wheel zoom speed". |
| Scroll wheel | Dropdown: Automatic / Always zoom (plus Always pan in the browser) | `Prefs.browser_scroll_wheel` (`BrowserScrollWheel`) | Automatic | Browser explains the automatic choice (which asks once about a smooth mouse wheel) and Always pan; desktop explains Automatic and Always zoom | none | Shown on desktop and in the browser; `always_pan` and the one-time notice are browser-only. `browser_wheel_hint_dismissed` (the notice's "Don't ask again") has no control. |
| Two-finger zoom while holding | Dropdown (180 wide, "Ctrl / Cmd") | `Prefs.trackpad_zoom_modifier` (`TrackpadZoomModifier`: Cmd, Alt, Ctrl, Off) | Off | none | none | |

## View

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| View navigator: Signed axes / Custom | Two picture cards (190 x 149) | `Prefs.navigator_style` (`NavigatorStyle`: Axes, Custom) | Axes | none | `navigator-axes` | The cards have no ground rectangle. The Axes figure draws a disc with signed axis labels. Paint from the `Tokens` in the app's navigator (`axis_x`..`axis_z`). |
| Animate view changes | Checkbox | `Prefs.look_at_anim` | `true` | "Axis view, Look At, Home and Fit." | none | |
| Animation speed | Slider, "1.00x" readout | `Prefs.look_at_speed` (0.25 to 4.0; slider 0.5 to 3.0) | `1.0` | none | none | Disabled while Animate view changes is off. |
| Keep the highlight while the view moves | Checkbox | `Prefs.keep_hover_while_navigating` | `true` | "The face under the pointer keeps its highlight while the view moves under it (off: the highlight goes off while the view moves, as before, #2130)." | none | |

## Mismatches

* "Direct interaction" and "tool at cursor" move to Tools; all 3D mouse settings move to 3D mouse.
* The mouse mapping table is as drawn for Fusion only; rows must follow the chosen preset.
