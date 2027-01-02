# Design

Weld symbol standard is an app-wide default on this page. Key:
`weld_symbol_standard`; default: `iso2553_2019_a`. The dropdown offers ISO 2553 A,
ISO 2553 B (`iso2553_2019_b`), AWS A2.4 (`aws_a2_4_2020`), JIS Z 3021
(`jis_z_3021_2016`), GB/T 324 (`gb_t_324_2008`) and GOST 2.312-72 (`gost_2_312_72`). Help explains
that saved weld graphics retain their convention. Design Defaults restores ISO A;
the existing Preferences Apply/Cancel transaction and `ui.prefs` use the same key.

Board: `Prefs2_Design` (1920x1196). Heading: Work. Subtitle "What new designs start with." No "In
profile" tag. Source today: Design page (`prefs/design.rs`).

## Units and precision

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Units of new designs | Segmented: mm / cm / m / in / ft | `Prefs.default_units` | `"mm"` | none | none | |
| Length decimals | Stepper (56 wide, aria "Length decimals") with the live sample "12.50 mm" | `Prefs.length_decimals` | `2` | none | none | |
| Angle decimals | Stepper (aria "Angle decimals") with the live sample "45.0 deg" | `Prefs.angle_decimals` | `1` | none | none | |
| Parameter list rows | Stepper (aria "Rows") | `Prefs.parameter_list_rows` (5 to 200, `PARAMETER_LIST_ROWS`) | `50` | "The most parameters Down arrow lists in an empty expression box." | none | |
| Show arrow buttons in value fields | Checkbox | `Prefs.step_values` | `false` | Add buttons and Up/Down to plain numbers in expression fields. Draggable fields retain Up/Down when off. | none | |
| Key for fine steps | Segmented choice Alt, Shift, Ctrl, under the arrow buttons' row | `Prefs.fine_step_key` | `alt` | "Hold it for steps ten times smaller. Shift makes them ten times larger." | none | Shown with stepping off too, as the dimension window always steps. With Shift chosen, Alt makes the larger steps (#37117). |
| Change values with the mouse wheel | Checkbox and segmented choice | `Prefs.step_values_wheel`, `Prefs.wheel_focused_only` | follows `step_values` until set; `false` | Step the number under the pointer. With Focused only: only while its field has keyboard focus. | none | When enabled, choose On hover or Focused only, with or without the arrow buttons. |
| Show values beside their handles | Checkbox | `Prefs.value_boxes_in_view` | `true` | "Extrude's Distance, Fillet's Radius... as a box in the view." | none | |

## Orientation

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Z up (default), Y up | Two picture cards (150 x 146) | `Prefs.up_axis` (`"z"`, `"y"`) | `"z"` | none | `orientation-z-up`, `orientation-y-up` | The figures are copied from the app (`Settings_Pages`); the existing orientation figure in `ui_kit` stays as it is. |
| Offer to stand up Y-up files | Checkbox | `Prefs.offer_stand_up` | `true` | "After a STEP or IGES file opens with Z up, offer a quarter turn about X." | none | |

## Imported files

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Files from unknown programs | Dropdown (200 wide, "Ask" as drawn) | `Prefs.stand_up_unknown` (`StandUpUnknown`: Ask, Note, Off) | Note (the board sample shows Ask) | "How the offer is made when the file names no known program." | none | aria-label "Ask". |

## Origin

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Origin plane names | Segmented: "XY . XZ . YZ" / "Top . Front . Right" | `Prefs.origin_plane_names` (`OriginPlaneNames`: Xyz, TopFrontRight) | Xyz | none | none | Moves from Interface. |
| Origin visibility | Segmented: Shown, Automatic, Hidden | `Prefs.hide_origin` (`OriginDisplay`) | Automatic: hides as the first sketch starts or the first body is made | none | none | |
| Origin axes across the whole view | Checkbox | `Prefs.origin_axes_across_view` | `false` | "Draw the X, Y and Z origin axes through the origin to the edges of the view, in both directions. Off: short axes at the origin." | none | Off by default: short solid-then-dashed axes. Also available in the bottom bar's Display menu. |

## Drawings

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Say when an opened drawing uses the other projection | Checkbox | `Prefs.warn_other_projection` | `false` | "First and third angle put the side views on opposite sides. A drawing read the wrong way gives a mirrored part." | none | Compares with Projection of new drawings. Once for each drawing while its design is open. |

## Linked designs

| Label | Control | Edits | Default | Hover | Figure | Notes |
|---|---|---|---|---|---|---|
| Update changed links when a tab comes back | Checkbox | `Prefs.update_changed_links` | `true` | none | none | |
| Double-click a component to activate it | Checkbox | `Prefs.double_click_components` | `true` | "Or to edit a linked one in place." | none | |
| Insert Design lists open designs first | Checkbox | `Prefs.insert_lists_open_designs` | `true` | none | none | |

## Mismatches

* Hole, Extrude, Placement and Assembly Move controls (today on Design) move to Tools; network
  locations moves to General > Files; "Show moved parts' old place as a ghost"
  (`Prefs.drive_joints_ghost`) moves to Tools.
* `parameters_apply_live` has no control on this board either.
