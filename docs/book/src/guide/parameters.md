# Parameters and expressions

Every dimension and feature input is a **model parameter** (`d1`, `d2`, …). **User parameters**
are ones you add yourself, with a unit, an expression and an optional comment. Change them in
**Change Parameters** (`parameters.change`). The timeline rebuilds from the first feature that
uses them. Called from a script or an agent, the command's reply lists the features that now fail
(`errors`) and the features whose warning the change gave, changed or ended (`warnings`, each with
its warning now, or `null` when it ended), such as an extrude whose sketch outline comes to cross
itself. Rest the pointer on a parameter's name to read its comment, even while the table is too
narrow to show it.

When creating or editing a sketch dimension, its value editor shows its model parameter
name (`d1`, `d2`, …). Double-click another dimension to edit it: the current value is applied,
as **Enter** does (if it is not valid, the box stays open with its error), and the clicked
dimension opens with its value selected. Single-click another driving dimension to insert its
name: when the value is just a number (such as `10` or `10 mm`) the name replaces it; otherwise
it goes in at the cursor, replacing selected text and keeping what you typed, so typing `10 + `
and clicking `d1` gives `10 + d1`. The name goes in a moment after the click, once it is clear
the click was not the first of a double-click. Add arithmetic such as `/ 2` to build a dependent
dimension. Press **Enter** to apply the expression or **Escape** to cancel the edit.
Add and edit user parameters through the existing **Change Parameters** command.

<img class="dark-ui" src="../media/parameters/dialog.png" alt="The Parameters dialog, numbered 1 to 5">
<img class="light-ui" src="../media/parameters/dialog.light.png" alt="The Parameters dialog, numbered 1 to 5">

**1** Apply each change as you leave its field · **2** User parameters, and **Add parameter** ·
**3** Model parameters, grouped by the sketch or feature they belong to · **4** An expression ·
**5** The value it works out to

To reorder user parameters, drag a name onto another user parameter in the same section.
Drop on the top half of the row to place it above, or the bottom half to place it below.
The line shows where it will go. One **Undo** reverses the move. You can also use **Move up**
or **Move down** in the row menu.

If **Name** shows a sort arrow, click the heading until the arrow disappears to restore manual
order. When **Select cell ranges** is on, dragging selects cells. Turn it off to drag names.

## Organize user parameters with groups

The Parameters window switches between **Favorites**, **Groups**, and **Dimensions**. In **Groups**, choose **New Parameter Group** and enter a group name. Use **+ Add parameter** inside a group (or the group header's inline **+** button) to create and assign a parameter in one undo step, or use a numeric or text user parameter's row menu to assign it to a group, duplicate it, or remove its assignment. Starring a parameter keeps it inside its group on **Groups** and collects it on **Favorites**.

Click a group heading to collapse or expand it, or use **Expand all** and **Collapse all**. Drag a group heading onto the top or bottom edge of a sibling group—or choose **Move group up** / **Move group down** (`parameters.group.reorder`)—to reorder sibling groups without rebuilding geometry; drop it onto the center of a compatible sibling group to nest it as a child group. Right-click a group heading or click its inline **…** button to add a parameter, create a subgroup, focus the table on that subtree, move the group, rename it, or delete it. Move child groups first. Deleting an ordinary group keeps its parameters and returns them to **Ungrouped**. Empty groups are saved with the design. Expressions continue to refer to parameters by name across groups.

Select a parameter row (or click its kind badge) to inspect it in the **contextual inspector**, which docks on the right on wide windows or below the table on narrower windows. When the contextual inspector is hidden (such as on a narrow first opening or after toggling it off), enable **Inspector** from the header first; selecting a row updates the inspected parameter without reopening a hidden inspector. The contextual inspector shows the full qualified path with one-click copy, editable expression with autocomplete, evaluated result, a live numeric slider for literal user parameters using dot-decimal numbers (not sketch dimensions or comma-decimal literals), clickable **Dependencies** and **Used by** chips that navigate directly to related parameters or features (expanding collapsed groups automatically), **Tags**, and **Comment**.

## Classify parameters with parameter tags

**Parameter tags** classify parameters across groups and namespaces without changing names, formulas, or geometry. Assign or remove parameter tags from the contextual inspector, apply them in bulk from the **…** header menu when multiple rows are selected, or manage them document-wide with **Manage tags…** (rename or delete across every parameter in one undo step). Headless scripts and agents can use `parameters.tags.set`, `parameters.tags.rename`, and `parameters.tags.delete`, and request tags in `parameters.list` with `{"include_tags": true}`.

When a design has parameter tags, the **Tags** dropdown filters by one or more tags using **Match all** (AND) or **Match any** (OR) mode. Parameter tag edits are saved with the design and recorded in undo history without triggering a geometry rebuild.

## Use a group name in expressions

Choose **New Parameter Group**, enter `servo` and select **Use group name in
expressions**. Add `width` and `clearance` inside it. Type `servo.` in a value
box to see its contents. Use arrows and Enter or Tab to choose a name, or
click a suggestion. Escape dismisses the list. Try
`servo.width + 2 * servo.clearance`. A subgroup inherits this setting, so
`servo.mounting.width` and `servo.width` can have different values.

Names are case-sensitive. Use letters, digits and underscores, starting with
a letter or underscore. Reserve unit, function and constant names, and keep
`.x` and `.y` for sketch coordinates. A full parameter name fits in 64 UTF-8
bytes with up to eight groups. Existing groups keep ordinary names such as
`servo_width`. To convert a parameter, rename it to its full name in an
existing namespace or choose that name from the row menu. Moving or renaming
a namespace updates references in the design. Move its parameters out before
deleting it. Update any external scripts separately.

Save the design to keep the hierarchy. Structured JSON (`solidcraft.parameters/v3`) and marked structured CSV (`# solidcraft.parameters/v3`) exports carry groups, namespaces, sibling order, empty groups, and parameter tags across designs. Older versions cannot evaluate qualified namespace names.

## Naming a value as you type it

Any value input can name its value: type `width = 40` (or `#width = 40`) for a dimension, a
value box while drawing a shape (a line's length, a rectangle's width and height, a circle's
diameter: the shape is drawn at that size and its dimension uses the parameter), an extrude
distance, a fillet radius, a hole diameter, a sheet metal rule, a joint's offset and so on.
SolidCraft adds the user parameter `width` with the expression `40`, and the input uses
`width` from then on, so editing it again shows `width`. A bare number reads as it would in that
input (the design's units for a length, degrees for an angle), and the parameter keeps that
unit. The right-hand side can be any expression, such as `width = depth * 2`. The command and
its parameter are one undo step.

Editing a value that already has its own parameter (a dimension's `d7`, a feature input's) with
`height = 12` renames that parameter to `height`, references following, and sets it to 12; no
other parameter is made. When the value is just a parameter's name (`width`), `width = 50` sets
that parameter instead. A name that is already taken, a unit, function or constant name, or a
value that refers to itself is refused with the reason, and nothing changes. A parameter's own
expression and a configuration cell can't define another parameter.

Scripts, the control channel and MCP tools take the same form in any expression parameter
(`"distance": "depth = 15"`); the result names what it made in `defined` (the first name) and
`definitions` (`[{name, expression, unit}]`).

In the MANAGE tab's PARAMETERS section, click **Parameters** to open the user and model
parameter editor. The **Configurations** button in CONFIGURATIONS opens the configuration table;
**Configure** remains in the dropdown for configuring columns.

The **Search** box (`Ctrl+F`) lists parameters whose name, expression, comment, group, or tags contain what
you type, in any case, and supports prefix qualifiers (`g:` group, `t:` or `tag:` tag, `fx:` formulas, `lit:` literals, `text:` text parameters, `fav:` favorites, `u:` unit, `unused:`, and `err:` errors) alongside the **Type** filter dropdown. It also finds a name by the starts of its words, in order: `toodia`,
`toofla` and `outdia` all find `tooth_outward_flange_diameter`. Underscores, hyphens and
camelCase (`boltHoleDepth`) separate the words. Autocomplete offers parameters the same way. With no sort active and a single numeric user parameter selected, **Alt+Up** and **Alt+Down** reorder it within its band.

Press **Enter** in the new parameter's name, expression or comment field to add it. While the table is too narrow
for its Unit and Comment columns, both fields sit below the new row.
Valid entries return focus to the name field for the next parameter; invalid entries remain
editable. In expression fields, type a parameter or dimension name for autocomplete,
or press **Ctrl+Space** to open suggestions, including in an empty field.
**Up/Down** selects an autocomplete suggestion,
**Enter/Tab** accepts it, and **Escape** dismisses the suggestions. Accepting a suggestion
does not also submit the parameter. When what you typed is already a complete name
(`width`), longer names such as `width_extra` stay listed without a selection: **Enter**
applies what you typed, and **Up/Down** picks one of them first. A unit right after a number
(`10 mm`) is left alone; anywhere else a unit is a prefix like any other, so `rad` followed by
**Enter** gives `radius`.

With **Preferences › Design › Step values with the arrow keys and the wheel** on (it is off
by default) and no suggestions open, **Up/Down** step a plain number in any value field (a dialog's rows,
the value box beside the geometry, a sketch dimension, a parameter's expression) by 1 in the
unit it is written in: `20 mm` becomes `21 mm`, `2,5 mm` becomes `3,5 mm`. Hold **Shift** for 10
or **Alt/Option** for 0.1. The mouse wheel over the focused field does the same, a step a notch,
and the preview follows each step. An expression such as `width / 2` is left as typed.

Expressions are unit-aware: `2 * width + 5 mm`, `angle / 2`, `sqrt(area)`, `1 in + 3 mm`, using
`+ - * / ^ %`, parentheses, `sin cos tan asin acos atan atan2 sinh cosh tanh asinh acosh atanh sqrt
abs sign min max floor ceil round trunc mod exp ln log log10 pow hypot if lt le gt ge eq ne` (`log` is base 10;
`if(condition, then, else)` takes `then` when the condition is not 0, and evaluates both branches; `lt`, `le`,
`gt`, `ge`, `eq` and `ne` compare two values with the same units and give 1 or 0, so `if(gt(width, 30 mm), 2 mm, 1 mm)`
is 2 mm when `width` is over 30 mm) and unit conversion. A number and the unit after it are one value: `10 mm / 2 mm` is 5
and `90 deg / 1 rad` is π/2, and a fraction of numbers before a unit is one value too (`1/2 in`
is half an inch; after a `/` only written without spaces: `1 in / 1/2 in` is 2, while
`width / 10 / 2 mm` divides by 10 and then by 2 mm). A decimal comma works too: `2,5 mm` is
`2.5 mm`, and `-(width-0,5)/2` is `-(width-0.5)/2` (directly in a function's parentheses the
comma separates its arguments, so write `max(2.5, 3)` there). A mixed number is one value, as imperial sizes are written: `2 1/8"` and
`3 7/16 in` are 2.125 in and 3.4375 in (a whole number, a space, then a proper fraction of whole
numbers). Full-width digits, `．`, `，`, operators and parentheses, as Japanese, Chinese and
Korean input methods type them, count as their ASCII forms: `１２．５ mm` is `12.5 mm` (units and
parameter names keep their spelling, so a unit such as `mm` is typed in ASCII letters). A length where an angle is expected, or a mass where a length is (any value of
another kind), is an error, not a silent conversion. Cycles are reported with their path
(`a → b → a`), renaming a parameter updates every expression, dimension and feature input that
uses it, and a parameter in use can't be deleted (the error lists its users).

A text parameter (unit `text`) holds a text, such as a part number. When its expression names a
parameter and also has a text in quotes or a `number()` in it, the text parameter is built from
that expression and follows it. With a count `k` of 5, `"STRIP-" + k` reads `STRIP-5`, and so does
`'STRIP-' + number(k, 0)`. This is the language a sketch text's words use: `+` joins quoted texts
and parameters, and `number(value, decimals)` shows a number without its unit. `number()` takes
an expression too, so `'STRIP-' + number(if(gt(k, 9), k, 0), 0)` works. The Parameters list shows
the expression and the text it reads now, a rename follows into the expression, and a parameter
it reads can't be deleted. Any other text, a bare name such as `k` included, stays the text as
typed. To keep a text that looks like an expression, put quotes round all of it (`'"A" + k'`).

Masses, volumes and areas have units too: `50 g`, `0.5 kg`, `1 lb`, `500 ml`, `2 cm³`, `1 m³`,
`3 mm²`, `1.5 m²` (`cm^3` works as well as `cm³`). A parameter can be a mass, a volume or an
area, and a density times a volume is a mass: `7.85 g/cm³ * (10 mm)^3` is 7.85 g. A new mass
parameter shows in kg, and a volume or an area in the cube or square of the design's length unit
(`in³` and `in²` in an inch design). A bare number in a parameter is in its
unit (`2` in a g parameter is 2 g), and otherwise in the unit its kind shows in: `kit + 1` beside a
mass is 1 kg more, and `3` where a mass is expected is 3 kg. `l`, `L`, `t` and `oz` are not units
(they are common names, or could be a mass or a volume), and neither is `m3` (an M3 screw).

The units are:
- lengths: `mm`, `cm`, `m`, `km`, `um` (or `µm`), `nm`, `in` (or `inch`, `"`), `ft` (or `'`),
  `yd` and `mil`;
- angles: `deg` (or `°`) and `rad`;
- masses: `g`, `kg` and `lb`;
- volumes: `ml`, `mm³`, `cm³`, `m³`, `in³` and `ft³`;
- areas: `mm²`, `cm²`, `m²`, `in²` and `ft²`.

No parameter can be named after a unit. When a design saved before these units opens, a
parameter or feature input called `g`, `kg`, `lb`, `ml`, `mm³`, `cm³`, `m³`, `in³`, `ft³`, `mm²`, `cm²`, `m²`,
`in²` or `ft²`
is renamed (`g` becomes `g_param`), everything that uses it follows, and its comment says why.
Its value doesn't change.

The design's units (Document Settings in the browser: mm, cm, m, in or ft) set how a bare number
or unitless arithmetic expression typed into a length field is read. In an inch design `0.25`
and `1 / 4` mean 0.25 in. A new user parameter given no unit (`parameters.add` or
`parameters.import` without `unit`) is a length in the design's units, as the Parameters dialog
makes it: `40/2` is 20 in. Operation dialogs start with lengths in the design's units, including
secondary distances, wall thicknesses, gaps, offsets and radii. One is the exception: a new Solid
Fillet's radius opens at the 2 mm the tool ships with, shown in the design's units ("0.07874 in" in
an inch design), because a radius is bound by the faces beside its edges. Canvas handles and live
sketch values use the same units as the operation. Angles, counts and scale factors keep their own
units. Preferences selects the default units for new designs; existing designs use their own
Document Settings.

Explicit units override that choice: `2 mm` is still two millimetres in an inch design.
Parameter expressions such as `width / 2` remain driving expressions. Editing a saved feature
preserves its physical size; an existing millimetre expression can still show `mm` so accepting
an unchanged field cannot reinterpret it. Computed sizes and tolerances keep their full
precision when written back into editable fields, independently of display precision.

By default, headless `parameters.export` writes flat user parameters to CSV or JSON (`"structured": false`) for script compatibility. Pass `"structured": true` to export hierarchical JSON (`"schema": "solidcraft.parameters/v3"`) containing nested groups, namespace flags, sibling order, empty groups, and tags, or lossless structured CSV with explicit `kind=group` records (preserving empty groups, namespace flags, and sibling order) plus `group` and `tags` columns using backslash escaping for `/` and `;` literals. In the Parameters window, **Export JSON** exports structured JSON automatically whenever the design has any groups or tags (and flat otherwise); **Export flat JSON** and **Export structured CSV** remain in the **…** header menu.

`parameters.import` accepts legacy flat JSON arrays, structured v3 JSON objects, and flat or structured CSV files in one atomic undo step. Import reads the `favorite` column or field too: `true` marks the parameter, `false` clears the mark, and a table without it leaves marks alone. Re-importing is idempotent, while group/parameter path collisions or depths beyond eight levels are rejected atomically without modifying the design. When importing a flat JSON file with dot-notated names whose namespace groups do not yet exist, the Parameters window asks before creating those groups automatically and applies the exact file contents reviewed in the prompt; headless callers can opt in explicitly with `{"create_namespace_groups": true}` (default `false`).

Tags are stored by parameter name in the design file (mirroring parameter group membership); older versions preserve the `parameter_tags` block opaquely when saving untouched files, while scripts exported with `parameters.group.reorder` or `parameters.tags.set` require a SolidCraft release that supports those commands.


For a report that also includes sketch dimensions, named driven dimensions and feature inputs,
call `parameters.export` with `{"include_model": true}`. Add `"format": "json"` for JSON.
Each row then includes its `source` (`user`, `sketch`, `driven` or `feature`), its `owner` (the
sketch or feature name) and its `input` label where applicable. The value uses the row's unit.
A driven dimension shows `(driven)` as its expression and gives its measured value.

Use this report for inspection. For import, use the default export or keep only rows whose
`source` is `user`. `parameters.import` ignores the `source` column and processes every row.
A matching feature parameter name can change an existing input, and a read-only driven dimension
can cause the entire import to fail.

Without `include_model`, the reply counts the feature inputs and sketch dimensions it left out
(`not_exported`), and when it wrote no parameter at all it says why (`note`), which the
Parameters window shows.

In a CSV, a value that a spreadsheet would run as a formula is written with a `'` before it, so the
spreadsheet shows it as text. That is a value that starts with `=`, `+`, `-` or `@`, their full-width
forms, a tab or a line break, after any spaces and `'`; a plain number such as `-5` is left as it is.
The import takes the `'` off again. A spreadsheet that saves the file again as CSV can drop the `'`
(Excel does), so export again from SolidCraft instead of passing that file on. Earlier versions of
SolidCraft wrote every value unchanged, so in a CSV from one of them, a value whose first character
really was a `'` typed before a formula character (`'=x`) now imports without it (`=x`).
**Configurations** (`config.*`) keep a table of rows, each with its own parameter values and
suppressed features, physical materials and body appearances, switched with `config.activate`.
The table's Library picker selects material or appearance values. Choose **Follow material**
to clear an appearance override. Custom looks retain their colour and opacity across
activation, undo and save/reopen. See
[configuration commands and examples](https://github.com/tangency-labs/solidcraft/blob/main/docs/configurations.md).

## Using what a driven dimension measures

A driven (reference) dimension only shows what the sketch measures. Give it a name
(`sketch.toggle_driven` with `name`, or `name` when you place it with `sketch.dimension`) and that
name is a read-only parameter: other expressions can use it, such as `width / 2`, and its value
is what the dimension measures each time the sketch is solved. Nothing can set it.

Later sketches and features can use it. So can the other dimensions of the same sketch, when
they don't change what it measures: a slot's length set to half the measured span of the plate
it sits in, for example. The sketch is solved again with the value it measures until that
settles. A dimension that would change what it uses (the plate's own width set from its
diagonal) would depend on itself, and is refused as a circular reference. Points placed by
expressions, patterns, texts and equation curves of the sketch can't use its own driven
dimensions.

While a dimension's value is typed, clicking a named driven dimension inserts its name, as it
does for a driving one. Clicking a driven dimension that has no name yet, in the sketch you are
editing, asks for a name first, suggesting one from the sketch and what the dimension measures
(`sketch1_length`, for example). Press Enter or OK to give the dimension that name and insert
it, or Esc to go back to the value without it.

## Checking a design across a parameter's range

**Parameter Sweep** (`inspect.parameter_sweep`) rebuilds a copy of the design at each of a
parameter's values and reports what no longer holds, so a design meant to be driven by its
parameters (one template, many sizes) can be checked before it is trusted. The design itself is
not changed.

```json
{"command": "inspect.parameter_sweep", "params": {"parameter": "Width", "from": 300, "to": 510, "steps": 21}}
```

`values` lists the values instead (numbers or expressions). For each value it gives the rebuild's
time and what changed from the design as it is now: features that fail (`failed`) or warn
(`warned`), joints whose origin is no longer found (`joints_lost`) or turned over on its own part
(`joints_flipped`, more than 90°), sketch planes that turned over (`sketches_flipped`) and sketch
solves that fail or only hold by flipping a triangle's turn or an offset's side (`sketches_failed`).
`summary` counts the values that show each.

Use **Compare Parameter Variants** when several parameters must change together. Each
named variant starts from the same open design, so values from one variant never carry
over to the next. For example, compare a pair of bracket sizes:

```json
{"command": "inspect.parameter_variants", "params": {"variants": [
  {"name": "Compact", "set": {"Width": "40 mm", "Thickness": "4 mm"}},
  {"name": "Wide", "set": {"Width": "60 mm", "Thickness": "6 mm"}}
]}}
```

The command accepts up to 12 variants with up to 16 existing parameters each. It returns
the baseline's volume, mass and body counts, then one result per variant in input order.
The result reports new feature, joint or sketch regressions using the same checks as
Parameter Sweep. A refused expression is an error for that variant; later variants still
run. A variant with a rebuild regression has no metrics. Open bodies do not count toward
volume or mass. The design and its undo history are unchanged.
