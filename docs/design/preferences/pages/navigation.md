# Navigation

Board: `Prefs2_Navigation` (1920x1584). Heading: Input. Subtitle "Mouse and trackpad. The 3D mouse has
its own page." Tag: In profile. Source today: Navigation page (`prefs/navigation.rs`).

## Mouse

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Mouse mapping | Dropdown (220 wide, "Fusion style"), with "Custom" always last | `Prefs.nav` (preset id), `Prefs.nav_custom` (Custom in use; `nav` is then its starting preset) with `Prefs.mouse_gestures` | `"fusion"` | the mapping's help (the row's own note only for the Touchpad); Custom: "Your own bindings. The wheel direction and other settings follow …" (before there is one: "Your own bindings: starts with none, for you to add.") | `mouse-mapping` | Switching never asks: Custom stays, to be chosen again. Choosing Custom before there is one starts it from the mapping in use with no bindings but Select and Context menu. |
| Select, Context menu, Orbit, Pan, Zoom, Roll | A table like the Keyboard Shortcuts page's, headed Command and Shortcuts as that page is: per action a row with its icon and name, its bindings as centred keycaps, one per key or button ("Ctrl" "Right drag", "Middle" "Right drag", "Wheel"; a row too wide scrolls sideways), and Remove at the end | `Prefs.nav_bindings` (the Custom mapping's changes to `Prefs.nav_custom_base`; `nav_bindings.rs`) | `{}` | the action's help | none | The page has no note above the table. A row without bindings shows "＋ Not assigned"; one with bindings shows ＋ beside them while the pointer is over them. ＋ opens a new binding under the row with nothing chosen (for Zoom and Roll, Using on Drag), shown as the primary "New binding" button; it is made once a button or wheel is chosen; a keycap opens its binding, outlined, its text unchanged, and the row is selected. The editor: Using (Drag / Wheel / Side wheel, for Zoom and Roll), Buttons (Left, Middle, Right, Forward, Back; two or more drag together), Keys (Shift, Ctrl/Cmd, Alt/Option, and for a drag Space; keycaps name them the same way), Only on empty space (forced for a plain left drag), for a zoom drag Direction (Vertical / Horizontal / Both); Remove, with the last change's message and its buttons beside it. Each change applies at once (a binding another action has, or one that waits for "Overwrite Custom", stays as it was until answered; Cancel there puts the editor back); the open keycap closes the editor, and so does choosing another mapping. The editor sits under its row, inset like the cells' contents. Remove takes all of the action's bindings; there is no Reset, since a changed preset becomes the Custom mapping, which has nothing to go back to. The first change makes the Custom mapping from the one in use; a change on a preset while a Custom one exists shows, in red, "Custom preset will be overwritten" with the primary "Overwrite Custom" first, then Cancel. A binding another action has offers the primary "Move Right drag from Orbit to Pan", then Cancel, as the Keyboard Shortcuts page does. Select and Context menu are shown but can't change, noted "Non-editable", with no Remove. Keycaps don't show a zoom drag's direction. |
| Radial context menu | Checkbox | `Prefs.radial_context_menu` | `false` | "Hold or flick the right button for a ring of tools." | none | |
| Middle double-click | Dropdown (220 wide, "Home view") | `Prefs.middle_double_click` | `"home"` | none | none | |

## Orbit around

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Origin / View centre / Under the cursor | Three picture cards (196 x 133.5) | `Prefs.orbit_around` (`OrbitAround`: Origin, ViewCentre, Cursor); `Prefs.orbit_cursor` is the older boolean for the cursor choice | ViewCentre | none | `orbit-origin`, `orbit-centre`, `orbit-cursor` | |

## Orbit style

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Orbit: Turntable / Free | Segmented | `Prefs.free_orbit` (Free = `true`) | Turntable (`false`) | "Mouse and 3D mouse rotate through both poles and preserve roll." | none | |
| Turn about the world's up axis | Checkbox | `Prefs.free_orbit_upright` | `false` | "With Free." | none | Dimmed unless Free is chosen. |
| Switch orbit style while holding | Dropdown (No key, Shift, Alt/Option, Ctrl/Cmd; the snap key's greyed) | `Prefs.free_orbit_key` (`OrbitKey`) | `"none"` | "Hold this key when an orbit drag starts to orbit the other way for that drag (while \"A drag keeps the navigation it started with\" is on)." | none | Mouse drags only. A key the mapping already needs for the orbit does nothing. |
| Snap while holding | Dropdown (No key, Shift, Alt/Option, Ctrl/Cmd; the orbit style key's greyed) | `Prefs.orbit_snap_key` (`OrbitKey`) | `"shift"` | "Hold this key during an orbit drag to snap the view direction and roll. …" | none | Mouse drags only. A key the mapping already needs for the orbit does nothing; OpenSCAD's Shift is box select's. |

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
| Scroll wheel in the browser | Dropdown: Automatic / Always zoom / Always pan | `Prefs.browser_scroll_wheel` (`BrowserScrollWheel`) | Automatic | Explains the automatic choice, which asks once about a smooth mouse wheel, and modifier-assisted two-finger pan | none | Browser only; desktop scroll phases remain authoritative. `browser_wheel_hint_dismissed` (the notice's "Don't ask again") has no control. |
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
* The board's key-cap table is replaced by the per-action bindings table, laid out like the Keyboard Shortcuts page's, which follows the chosen mapping and the user's changes.
