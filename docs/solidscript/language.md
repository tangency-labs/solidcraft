# SolidScript 1 language reference

The [standalone Rust reader](../../tools/solidscript/README.md) recognizes the syntax below. Each definition, statement and expression points back to the original text. The [native tool](../../tools/solidscript-native/README.md) binds and evaluates a defined single-part subset. Parsing alone executes no commands.

Start with [conveyor.solid](examples/conveyor.solid). A sketch defines a ring. Two parts use ordinary features. One assembly joins the sleeve to its frame. A second assembly patterns that subassembly and provides a longer configuration. A drawing references the resulting design. The whole file can be reviewed as one change.

## Text and ownership

A UTF-8 file has one version header and one or more named definitions. Definitions share one file namespace. The host selects which definition to build or display. If a consumer needs a single target and more than one matches, require a name. Never pick a root by declaration order. The single-part API accepts exactly one part.

Names match `[A-Za-z_][A-Za-z_0-9]*` and are case sensitive. The version keyword, native definition keywords, `param`, `let`, `check`, `require`, Boolean literals and control-flow words are reserved as bindings. Other words are contextual. For example, `frame = Frame()` binds an occurrence. Argument labels and members accept identifier spellings even when reserved. Use a named expression with `formula` for reuse. General function bodies, loops, callbacks and conditionals have no syntax inside native definitions. Use a pattern for repetition and a configuration for named alternatives.

A newline or semicolon separates statements and definitions. A closing brace may end the last statement. The version header ends at a physical newline. Each opening brace shares the line with its header. LF and CRLF are accepted. Inside parentheses and brackets newlines count as spaces. A trailing comma is legal. Outside double-quoted strings, `//` starts a line comment. Strings accept UTF-8 text and the escapes `\\`, `\"`, `\n`, `\r` and `\t`. Raw control characters in strings are errors. A patch preserves whitespace, line endings, comments and unit spelling. The proposed canonical writer uses LF and four spaces per indent.

## File and expression grammar

In this EBNF, braces repeat, square brackets mark optional syntax and quoted text is literal. `NL` is a newline outside parentheses and lists. `before_close` and `at_eof` are zero-width checks. `block` uses the enclosing scope's statement set in the tables below. The first argument of a link is a nonempty quoted path.

```ebnf
source      = { NL }, "solidscript", "1", [ ";" ], NL, { NL },
              definition, boundary, { definition, boundary }, EOF ;
boundary    = ( NL | ";" | at_eof ), { NL } ;
definition  = ( "part" | "assembly" ), name, block
            | "sketch", name, [ "on", expr ], block
            | "drawing", name, "of", reference, block
            | stub ;
block       = "{", { NL }, { statement, end }, "}" ;
end         = ( NL | ";" | before_close ), { NL } ;
reference   = name, { access } ;
access      = ".", identifier | "[", expr, "]" ;
expr        = and_expr, { "||", and_expr } ;
and_expr    = comparison, { "&&", comparison } ;
comparison  = sum, [ ( "<" | "<=" | "==" | "!=" | ">=" | ">" ), sum ] ;
sum         = product, { ( "+" | "-" ), product } ;
product     = unary, { ( "*" | "/" | "%" ), unary } ;
unary       = [ "+" | "-" | "!" ], primary, { access } ;
primary     = number, [ unit ] | string | "true" | "false" | name | call
            | "(", expr, ")" | "[", [ list ], "]" ;
call        = path, "(", [ args ], ")" ;
path        = head, { ".", identifier } ;
head        = name | "part" | "assembly" | "drawing" | "sketch" ;
args        = arg, { ",", arg }, [ "," ] ;
arg         = [ identifier, ":" ], expr ;
list        = expr, { ",", expr }, [ "," ] ;
number      = uint, [ ".", uint ], [ ( "e" | "E" ), [ "+" | "-" ], uint ] ;
uint        = digit, { digit } ;
unit        = "mm" | "mm2" | "mm3" | "cm" | "m" | "in" | "inch" | "ft" | "deg" | "rad" | "g" | "kg" ;
```

For a standalone sketch without a support, the instantiating part supplies placement. Only a static name or dotted path may be called. Both `solid.extrude(...)` and `extrude(...)` are legal spellings. Positional arguments precede named arguments. A label occurs once per call. Accesses such as `rollers[0].shaft` preserve both the index expression and the member path. Use `lo <= x && x <= hi` for two comparisons. Calls on returned functions or indexed values are errors. Direct `kernel.*` calls are reserved for future procedures.

A sign belongs to a unary expression. A literal edit can include one adjacent sign. A unit suffix binds before arithmetic. `12mm/3mm` is 4. `1/2in` is an inverse length. Write `0.5in` for half an inch. Unit case matters. Only spaces or tabs may separate a number from its suffix. Unknown suffixes fail in native definitions. Write `0.5` and `1.0` with digits on both sides of a decimal point.

## Native statements

These productions give the union of statement forms. Apply the scope and identity rules in the tables below. In particular, only a pattern body accepts an arbitrary bare call. An assembly accepts only the listed anonymous relations. `link_kind` is restricted by owner. A position after a plain assignment belongs to an assembly occurrence.

```ebnf
statement   = input_decl | requirement | binding | sketch_decl | constraint
            | group | link | model_item | assembly_item | variation
            | drawing_item | call ;
input_decl  = "let", name, "=", expr
            | "param", name, [ ":", ( "count" | "ratio" ) ], "=", expr,
              [ "in", signed, "..", signed, [ unit ] ], [ string ] ;
signed      = [ "+" | "-" ], number ;
requirement = ( "check" | "require" ), [ name, ":" ], expr ;
binding     = name, "=", ( "pattern", expr, "at", expr | expr, [ "at", expr ] ) ;
sketch_decl = "sketch", name, "on", expr, block ;
constraint  = "constrain", call | "keep", expr ;
group       = "pattern", name, "=", expr, block ;
link        = "use", name, "=", link_kind, "(", string, [ ",", [ args ] ], ")" ;
link_kind   = "sketch" | "part" | "assembly" ;
model_item  = "output", expr | "suppress", reference
            | ( "material" | "appearance" ), [ reference, "=" ], expr ;
assembly_item = "ground", reference
            | ( "joint" | "mate" | "relation" ), name, "=", call ;
variation   = ( "config" | "pose" ), name, block
            | "override", reference, "=", expr
            | "override", name, "[", uint, "]", "{", { NL }, "offset", "=", "[", list, "]", end, "}" ;
drawing_item = "standard", expr | "sheet", expr | "sheet", name, "=", expr, block
            | "view", name, ( position | placement, reference, [ position ] ), [ scale ]
            | "section", name, "through", expr, [ position ], [ scale ]
            | "detail", name, "of", expr, [ position ], [ scale ]
            | "dimension", expr, [ "tolerance", expr ], [ position ]
            | "note", expr, position | "bom", position | "annotation", expr ;
position    = "at", expr ;
scale       = "scale", expr ;
placement   = "above" | "below" | "beside" | "left_of" | "right_of" | "from" ;
```

In the tables, `n` is a new name, `r` a reference, `e` an expression and `f(...)` a call. Square brackets around a clause make it optional. A declaration uses its name within its enclosing block. The same name in two different parts is legal.

| Scope | Syntax | Meaning |
|---|---|---|
| Part, assembly, sketch, drawing, sheet | `param n = e`, `let n = e`, `check [n:] e`, `require [n:] e` | Input, local expression, measurement or advisory check, and required condition |
| Part | `n = e` | History feature, reference geometry, imported body or reusable sketch instance |
| Sketch | `n = e`, `constrain f(...)`, `keep e` | Entity, solver constraint or equation. A requirement checks the result after solving. |
| Part, assembly | `sketch n on e { ... }` | Local sketch supported by a plane or role. An assembly sketch can drive component placement. |
| Part, assembly, sketch | `n = pattern e at e` | Keep the seed and station generator as distinct expressions |
| Part, assembly, sketch | `pattern n = e { ... }` | Repeat a nonempty group of named bindings or bare calls. Only these seed statements are allowed inside. |
| Part, assembly, sketch | `override n[3] { offset = [2mm, 0mm] }` | Apply a local delta to one generated member |
| Part, assembly, sketch | `suppress r`, `output e` | Suppress a feature or station, or publish a named result or list |
| Part, assembly | `use n = sketch("path", ...)` | Link a reusable sketch |
| Part, assembly, config | `material e`, `material r = e`, `appearance e`, `appearance r = e` | Set the default or target a body, occurrence or role |
| Part, assembly | `config n { ... }` | Named dimension, suppression and finish choices |
| Config, pose | `n = e`, `override r = e` | Set a local or qualified value for this variant |
| Config | `suppress r` | Suppress only in this variant |

The compact pattern works for points, sketch entities, part features and assembly occurrences. For example, `bores = pattern cutter at circular(count: 6, radius: pcd/2)` and `rollers = pattern Roller() at stations` have the same structure. A rectangular grid, linear row, path, mirror or explicit list of placements is an expression. Pattern generators can also be ordinary arguments, as in the [rail](examples/rail.solid). Reading an instance override evaluates its source points to catch stale targets. Geometry expansion remains a separate operation.

### Editable point patterns

In [stations.solid](examples/stations.solid), `let station = formula(k, is: [(k - (count - 1) / 2) * pitch, 0mm])` defines one expression. A call supplies positional arguments. Up to 16 distinct formal names are local to `is:`. Other names refer to prior declarations at the definition site. `plot(i, from: 0, to: count - 1, count: count, at: station(i))` binds `i` only in `at:`. The bounds use the enclosing scope. The samples include both endpoints. A single sample takes the start. Nested plots can be indexed. A rename that captures a local fails.

Use `points` to inspect a named point list, the locations of a hole call or a pattern. The preview supports lists, indexing, scalar and length arithmetic, `sin`, `cos` and `tan` of angles, named formulas and these generators.

| Call | Order in the preview |
|---|---|
| `row(from: [0,0], to: [40mm,0], count: 3)` | Start to end, in two or three dimensions |
| `linear(count: 3, pitch: 20mm, center: [0,0])` | Centered along local X |
| `grid(center: [0,0], count: [3,2], step: [10mm,8mm])` | Centered, Y varies fastest |
| `ring(center: [0,0], d: 20mm, count: 4, start: 0deg)` | From positive X, counterclockwise by default. Optional `step` replaces the full-circle spacing. |
| `plot(t, from: 0, to: 1, count: 5, at: [20mm*t, 4mm*t*t])` | Increasing sample index |

An override identifies its owner by name in the same scope and its member by zero-based index. It adds a 2D or 3D local offset before any placement. An explicit source edit that reorders the generator keeps the same ordinal. There is no nearest-point search. Duplicate, missing, out-of-range and dimensionally invalid edits fail. The editor refuses to overwrite computed coordinates. Reset removes the override. The point preview does not solve sketches, apply configurations, suppress members, transform occurrences or check whether holes fit inside material.

Lists and counts are bounded at 4096, evaluation depth at 48 and the work budget at 131072 units per evaluation. An override triggers validation at read time. Other unsupported expressions can remain readable until a preview is requested.

### Partdown 3 input

The header selects the reader. `partdown 3` followed by one quoted `part` or `assembly` title keeps the original source. Use the exact title without surrounding quotes in an edit path, such as `Index strip.pitch`. Periods inside titles are allowed. The same expression arena carries bounds, labels and source spans. The reader recognizes Partdown forms such as frames, datums, tolerances, poses and physics declarations. It preserves `//off` lines as comments, so rename does not update references inside them.

The supported Partdown parameters take finite dimensioned literals or a unitless `: count` or `: ratio`. An optional inclusive `in 2..8` or `in 4..20 mm` range precedes an optional quoted label. Counts must be integral. Bounds use the same suffix as the default, written once at the end. In SolidScript, unannotated parameters may also contain expressions. The Partdown evaluator also tracks powers and compound units, including temperature intervals, stresses and revolutions. It checks dimensions at the consuming operation.

The source reader provides a bounded preview. The [native adapter](partdown.md) compiles supported parts and assemblies inside `.sc`. It does not certify Partdown conformance or evaluate arbitrary CAD operations. Multiple definitions and per-member offset blocks require `solidscript 1`. The editor refuses to insert an extension into Partdown text. The standalone legacy runner accepts the documented SolidScript subset.

### Assemblies

| Syntax | Meaning |
|---|---|
| `n = e [at e]` | Local part or subassembly instance with an optional initial placement |
| `use n = part("path", ...)`, `use n = assembly("path", ...)` | External occurrence with explicit overrides. Use `definition: Name` to disambiguate a linked file. |
| `ground r`, `override r = e` | Fix an occurrence or override a specific occurrence value |
| `joint n = f(...)`, `mate n = f(...)`, `relation n = f(...)` | Named joints, geometric constraints and motion relationships |
| `pose n { ... }` | Named set of joint values |

Anonymous assembly relations take a bare call. The recognized names are `rigid`, `revolute`, `slider`, `cylindrical`, `pin_slot`, `planar`, `ball`, `parallel`, `perpendicular`, `angle`, `point_on_plane`, `point_on_line`, `line_on_plane`, `gear`, `rack_pinion`, `screw`, `cam`, `motion_link`, `contact` and `rigid_group`. Name a joint when another relationship must reference it. See the native [joints](../../crates/doc/src/joints.rs) and [occurrences](../../crates/doc/src/assembly.rs).

### Drawings

A drawing references a part or assembly through `of`. The target remains the owner of the dimensions. Give a single sheet a format with `sheet A3` or use named sheets for separate layouts. A named sheet accepts the drawing statements below except `standard` and `sheet`. Reference a view by name within its sheet.

| Syntax | Meaning |
|---|---|
| `standard e`, `sheet e`, `sheet n = e { ... }` | Drafting standard, sheet format or named sheet |
| `view n at e [scale e]` | Place a base view |
| `view n placement r [at e] [scale e]` | Project relative to a view using `above`, `below`, `beside`, `left_of`, `right_of` or `from` |
| `section n through e [at e] [scale e]`, `detail n of e [at e] [scale e]` | Cut or detail target and optional placement |
| `dimension e [tolerance e] [at e]` | Reference a design value and optional tolerance and position |
| `note e at e`, `bom at e`, `annotation e`, `n = e` | Positioned text, parts list or general annotation |

### Reserved definitions

The reader recognizes these headers and stores the exact body range in the original file. It checks delimiters, comments and string escapes only inside those bodies. They may contain units or operators from a later profile. See [future.solid](examples/future.solid).

```ebnf
stub      = ( "feature" | "query" ), name, "(", [ inputs ], ")", "->", name, opaque
          | ( "study" | "setup" ), name, "of", reference, opaque
          | ( "job" | "scene" | "interface" | "field" ), name, [ "of", reference ], opaque ;
inputs    = input, { ",", input }, [ "," ] ;
input     = name, ":", name ;
opaque    = "{", balanced_text, "}" ;
```

A stub appears in the outline with its kind, name and location. The CLI returns a failure status and refuses edit previews for files containing stubs. Unknown top-level names and malformed headers are syntax errors. A future procedure profile can define logic inside `feature` without changing the declarative part or assembly grammar.

## Names and references

Name the feature once. In `stock = box(span, 36mm, gauge)`, `stock` is its name within the part. `stock.top` references one output role. Use `Plate.stock` to tell the refactoring tool which declaration to edit. For an occurrence such as `bracket = Plate()`, `bracket.stock.top` follows that same declaration.

The [rename operation](../../tools/solidscript/README.md) rewrites bound uses, including constructor arguments, configuration assignments, downstream dimensions and references through pattern members. It leaves unrelated names, native command names, strings and comments alone. A rename that would change which declaration another expression references fails.

The native tool maintains SolidCraft's numeric feature identities in [private revision state](document.md#identities-and-evaluation). Source files require no number allocation. To migrate early annotated source see [the upgrade command](../../tools/solidscript/README.md).

## Checks

A feature is validated when constructed. An inspection reads the finished design, including any later direct edits. A measurement such as `check volume(stock)` reports a quantity. A comparison such as `check economy: volume(stock) <= 45000mm3` reports both operands and a verdict. The same comparison after `require` guards publication. The [plate fixture](examples/plate.solid) uses both. The native tool can evaluate a one-off check without changing the file. It does not execute a second copy of the design for each check.

## Proposed binding and types

| Construct | Meaning and editing |
|---|---|
| `param` | Public input with its value or default formula. A literal can be changed in place. An expression requires editing a driver or explicitly replacing the formula. |
| `let` | Immutable local expression, retained symbolically. Re-evaluate when an input changes. |
| Named feature | A typed native history operation. The expression must produce a feature under the current profile. Its named output and roles can be used later. |
| `check` | Report a value or an advisory comparison. A failed advisory lets the designer continue with a warning. |
| `require` | Persistent Boolean predicate with no construction effects. Labeled predicates have unique stable diagnostic names. Unlabeled predicates use their source location for reporting. |

Names, including labels, are unique within their block. A reference to a local declaration must follow it. Resolve locals, then registered constants and catalog names. Reject a declaration which would hide a reserved name. A member access is a role lookup on a typed result. An identifier such as `stock.top` never implies global face search. Resolve each argument by position or name exactly once, positional arguments first. Reject unknown keywords, repeated arguments, missing required inputs and wrong lengths. Keep the original argument order for edits.

Primitive types are Boolean, dimensionless scalar, integral count, length, angle and mass. Derived dimensions include area, volume and density. Profiles add time, force, stress, temperature with affine units, currency metadata, labels and materials through explicit descriptors. In particular, `N` and `MPa` are outside the first scanner. A positive integral scalar can bind a count after range checking. Reject fractional or dimensioned counts. Points, direction vectors, frames, lists, sketches, features, bodies, occurrences, face sets and measurement intervals are distinct typed values.

Normalize lengths to mm, angles to rad and masses to g using [SolidCraft's unit definitions](../../crates/doc/src/expr.rs). A single inch is 25.4 mm. Preserve the authored spelling alongside the canonical value. A scalar in an explicitly length-valued feature slot takes millimeters. Untyped numeric expressions otherwise remain dimensionless. Two like dimensions can add, subtract or compare. Products and ratios compose exponents. A scalar multiplying a dimensioned value scales it. Reject incompatible dimensions, nonfinite values, invalid domains, division by zero and overflow. Unitless scalars never silently acquire the display unit of the currently open app.

Binary arithmetic groups to the left at its precedence level. A comparison has two operands. Equality of integers is exact. For measured geometry, compare bounds to a stated limit or use a tolerance predicate. Equality of raw approximations is insufficient evidence. Resolve math through the project's deterministic functions. Standard functions include `abs`, `min`, `max`, `sqrt`, `sin`, `cos`, `atan2`, `floor`, `ceil` and `round`. Trigonometric inputs must be angular, inverse functions return angles. Do not precompute away dependencies even if the current result is constant.

## Proposed core construction

The initial native profile constructs a single body on right-handed axes with Z up. Stock is centered on XY with its base at Z = 0. Capture each operation's input state before it creates a new result. The receiver of an edit is the live descendant of the referenced body at that step. If a split or merge leaves several candidates, require an explicit reference. The part returns its last body-producing result. Additional roots require explicit output declarations in the multibody profile.

| Core operation | Contract |
|---|---|
| `box(x, y, z)` | Three finite positive lengths. Return one stock body and stable `top`, `bottom` and side roles. The top's local u, v axes follow +X and +Y with origin at its center. |
| `linear(count: n, pitch: p, center: [u,v])` | Ordered point pattern along local u. For zero-based i from 0 to n−1, place at `[u + (i − (n−1)/2) p, v]`. Require a positive integer count and positive pitch. For one point, pitch stays recorded. |
| `hole(face, at: positions, d: diameter)` | Through cut normal to a planar support, into the material. Positions take one 2D point, a list of 2D points or a pattern. Positive diameter. Preserve the generator, the body result, instance keys and wall roles. Initial profile requires distinct, disjoint holes strictly inside the rectangular support. Refuse partial failures. |
| `edge_margin(holes, stock)` | Minimum in-plane distance from any through-hole rim to the parent rectangle's exterior boundary. Exclude other holes and top or bottom planes. Initial profile requires the known unmodified rectangular outline and surviving cylindrical cuts. Unsupported provenance yields indeterminate evidence. |

For a hole of radius r centered at (x, y) in stock of width w and depth d, the independent reference is `min(w/2 − abs(x), d/2 − abs(y)) − r`. Take the minimum across all holes. This equation is a test oracle for the restricted case. The app obtains verified measurements through the kernel boundary.

## Native integration examples

The reader parses both examples below. Their native behavior requires a versioned schema and conformance cases before release. A reader must report unavailable capabilities before applying any edit. The complete operation set comes from the [coverage plan](coverage.md), including native constructs that lack short syntax.

### Sketches, geometry and construction history

```solidscript
solidscript 1
part IndexPlate {
    param pcd = 60mm
    sketch profile on XY {
        outside = rectangle(center: [0mm, 0mm], size: [90mm, 90mm])
        axis = line([0mm, -45mm], [0mm, 45mm], construction: true)
        constrain vertical(axis)
    }
    blank = extrude(profile.outside, distance: 12mm)
    bores = hole(blank.top, at: circular(count: 6, radius: pcd / 2), d: 5mm)
    finish = fillet(bores.outer_vertical_edges, radius: 3mm)
    require centers: count(bores.walls) == 6
}
```

Store sketch entities and constraints separately with stable keys and driving or driven roles. A sketch reports remaining degrees of freedom and conflicts. An underconstrained sketch may build when a reproducible seed exists. Ambiguous profiles require an explicit loop. Store selectors as text plus verified naming information. Pattern suppression targets an occurrence. A full circular distribution omits a duplicate final angle. An open arc includes both endpoints for two or more stations. Formula sampling binds local indices with declared finite domains and produces data only. Nested expansions must satisfy the combined budget before allocation. A configurable source can change topology only through named, versioned variant, pattern or suppression constructs.

### Assemblies, shared interfaces and contracts

```solidscript
solidscript 1
assembly RailPair {
    param spacing = 100mm
    use lower = part("rail.solid", pitch: 24mm)
    use upper = part("rail.solid", pitch: 24mm)
    ground lower
    joint lift = slider(lower.mount, upper.mount, axis: Z, limits: [0mm, spacing])
    require travel: clearance(lower, upper, over: lift) >= 3mm
}
```

The assembly example assumes a rail revision exporting a `mount` frame per occurrence, with suitable placement. A concrete document referencing an absent frame must fail resolution. Resolve links relative to the contributing file within the project grant. Reject escapes, ambiguous case variants and cycles, with an import chain. Canonicalize local paths and pin asset and library revisions. Do not resolve an external resource implicitly. Separate a definition's shared geometry from each occurrence transform and local overrides. Every frame has an origin and right-handed orthonormal basis in its parent frame.

A joint names two frames, a type, limits, rest state, allowed contact and optional relations. Report constraints and remaining degrees of freedom. Closed chains specify drivers and closure conditions. A single pose, sampled trajectory and verified full domain are different evidence scopes. Never promote a few moves to a full-range check. A contact exemption names the exact pair, circumstances and permitted overlap.

An Interspace contract may exist before either component does. Preserve its immutable identity, units, frames, mating profiles, permitted volumes, keepouts and tolerances. Bind evidence to contract and candidate revisions and actual coverage. A replacement B-rep or field implementation can satisfy the same contract. Defer the cross-system decision to the pinned [Interspace exchange rules](https://github.com/tangency-labs/interspace/blob/main/SPEC.md).

### Fields, imported bodies and custom procedures

Fields declare a bounded domain, coordinate frame, units, scalar meaning, inside convention and accuracy. A generic implicit function is not assumed to be a signed distance. A B-rep cut by a field states a conversion or hybrid result policy and the error budget. Preserve analytic faces and provenance where available. Refuse a requested exact export if some geometry cannot be represented. A user can request an explicitly reported approximation. Imported geometry retains its source digest and units. Parametric reconstruction creates a separate candidate with two-way comparison and rebuild evidence.

The [kernel proposal](kernel.md) defines ordinary pure queries, reusable editable features and explicit jobs. Separate function bodies from the top-level document. Treat each as a separate definition. For a package containing multiple definitions, the manifest identifies the entry by file and name.
