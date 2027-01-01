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

In **Named**, choose **New Parameter Group** and enter a group name. Use
**Add parameter** inside a group to create and assign a parameter in one undo
step, or use a numeric or text user parameter's row menu to assign it to a
group or remove its assignment. A favorite appears in **Favorites** and keeps
its assignment.

Click a group heading to collapse or expand it. Right-click a custom group's
heading to create a subgroup, move the group, rename it or delete it. Move
child groups first. Deleting an ordinary group keeps its parameters and returns
them to **User Parameters** or **Favorites**. Empty groups are saved with the
design. Expressions continue to refer to parameters by name across groups.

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

Save the design to keep the hierarchy. Parameter CSV and JSON carry the full
names. Create the corresponding namespaces before importing into another
design. Older versions cannot evaluate these names.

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

The **Filter** box lists the parameters whose name, expression, comment or group contains what
you type, in any case. It also finds a name by the starts of its words, in order: `toodia`,
`toofla` and `outdia` all find `tooth_outward_flange_diameter`. Underscores, hyphens and
camelCase (`boltHoleDepth`) separate the words. Autocomplete offers parameters the same way.
The bar with the filter, import and export stays at the top while the list scrolls under it.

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

In **Preferences › Design**, turn on **Show arrow buttons in value fields**. Hover over or
focus a field containing a plain number to see buttons on the right when space allows.
**Up/Down** also step the number when no suggestions are open. In fields you can drag
to change the value, **Up/Down** still work with this option off.

Turn on **Change values with the mouse wheel** separately, with or without the buttons. Then choose
**On hover** to step the number under the pointer, or **Focused only** to require a click or
**Tab** into that field first. With **Focused only**, scrolling over another field leaves its value
alone. Both settings start off.

In an expression field, each step changes a plain number by 1 in its written unit. For example,
`20 mm` becomes `21 mm`. Hold **Shift** for 10 or **Alt/Option** for 0.1. **Key for fine steps**,
below the arrow buttons' setting, chooses another key for 0.1: with **Shift**, **Alt/Option** makes
the steps of 10. The preview follows each step. An expression such as `width / 2` stays as typed.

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
Document Settings. A STEP, mesh, DXF or other file you open becomes a design in mm, or in the units
of new designs when **Open STEP and other files in the units of new designs** is ticked in
Preferences (a script gives `design_units` to `doc.open`). Its parts keep their size. This does not apply
to files that an importer plugin opens, or to STEP files opened with **Save as separate files**.

Explicit units override that choice: `2 mm` is still two millimetres in an inch design.
Parameter expressions such as `width / 2` remain driving expressions. Editing a saved feature
preserves its physical size; an existing millimetre expression can still show `mm` so accepting
an unchanged field cannot reinterpret it. Computed sizes and tolerances keep their full
precision when written back into editable fields, independently of display precision.

By default, `parameters.export` writes user parameters to CSV or JSON for `parameters.import`.
Import reads the `favorite` column or field too: `true` marks the parameter, `false` clears the mark, and a table without it leaves marks alone.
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

To skip the prompt, turn on **Auto-name driven dimensions** in the Sketch panel while the
Dimension tool runs. It is off by default and stays as you set it. Each driven dimension the tool
places then gets the name the prompt would suggest, and clicking an unnamed one while you type a
value names it and inserts the name. Nothing else in a design is renamed, and you can rename any of
them at any time. A name that an expression still uses, though its dimension is deleted, is not given
to another dimension.

**Start names with sketch_** appears below it while it is on. It is for sketches you renamed: in a
sketch named `Base plate`, `base_plate_length` becomes `sketch_base_plate_length`. A name that
already starts with `sketch`, such as `sketch1_length`, stays as it is.

## Finding the value that gives a mass, a volume or a measurement

When you know the result you need but not the size that gives it (a tube of 900 g, a gap of 2 mm),
let SolidCraft look for the size:

1. In Change Parameters, open the parameter's **…** menu and choose **Find Value…**.
2. Choose the **Goal**: the mass or the volume of all bodies or of one, or a
   measurement kept with the design.
3. Type the **Target**, and the **Smallest value** and **Largest value** the parameter may have. A
   box takes any unit of its kind: `900 g` or `0.9 kg`.
4. Give a **Step** if the value has to be easy to make. With `0.1 mm` only multiples of 0.1 mm are
   tried, and the nearest one is the answer. A count, such as how many holes a pattern has, needs a
   step of 1.
5. Choose **Find**. SolidCraft rebuilds a copy of the design at each value it tries and gets closer
   each time. **Cancel** stops it.
6. **Apply** sets the parameter to the value found, as one step to undo. A formula in the parameter
   is replaced by the value. Until then the design isn't changed.

Find Value isn't in the web version, where a search could not be stopped.

If no value tried gives the target, the window says so and shows the nearest. A value at which a
feature fails doesn't count, nor one at which a joint or a sketch no longer holds, and the window
names what failed. If a feature fails at every value, repair or suppress it first. At most 40 values
are tried. Where a result rises and falls again over the range, one of the values that fit is given:
narrow the range to get another.

Scripts and agents use `inspect.parameter_goal`. The values are numbers in the parameter's own unit,
and the target is in g, mm³, mm, mm² or degrees:

```json
{"command": "inspect.parameter_goal", "params": {"parameter": "Wall", "from": 1, "to": 4, "goal": "mass", "item": "Tube", "target": 900, "step": 0.1}}
```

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

A variant can also switch features on or off, with `suppress` beside `set` or instead of it. Name
each feature, or give its id as text: `true` suppresses it, `false` brings it back. This tells you
whether a suppressed feature would build before you switch it on in the design:

```json
{"command": "inspect.parameter_variants", "params": {"variants": [
  {"name": "With the fillet", "suppress": {"Fillet3": false}},
  {"name": "Wide, no rib", "set": {"Width": "60 mm"}, "suppress": {"Rib1": true}}
]}}
```

A feature behind the history marker isn't built, so a variant can't switch it on: move the marker
past it first.

The parameters change first, so `suppress` wins over a configuration rule that switches the same
feature.

The command accepts up to 12 variants with up to 16 existing parameters and 16 existing features each. It returns
the baseline's volume, mass and body counts, then one result per variant in input order.
The result reports new feature, joint or sketch regressions using the same checks as
Parameter Sweep. A refused expression or feature switch is an error for that variant; later variants still
run. A variant with a rebuild regression has no metrics. Open bodies do not count toward
volume or mass. The design and its undo history are unchanged.

To export one variant as STL, 3MF or both, give `export` the variant's name and one or
two output paths. For example, add `"export": {"variant": "Wide", "paths": ["wide.stl",
"wide.3mf"]}` to the parameters above. Both files come from the same rebuild. The selected
variant reports which files were written and any write errors.
