# SolidScript 1 language reference

**Status** • Proposed semantics. The core below is the first implementation target. Sections marked extension describe the intended interfaces for later profiles. A consumer declares a language major and a list of supported profiles. A consumer must reject unsupported constructs with a location and a capability name. Dropping a feature during open, edit or export is an error.

## Text and statements

A source file contains UTF-8 text, a header and one root. The canonical writer uses LF, four spaces per indent and no trailing spaces. A patch preserves untouched bytes, including CRLF, whitespace, comments and unit spellings. Both LF and CRLF end a line. A double slash starts a comment through the next line break outside strings. Leading blank or comment lines are allowed.

`solidscript 1` ends at a physical newline. Within a block, a newline or a semicolon ends a statement. Newlines inside parentheses and square brackets are whitespace. A closing brace can end the preceding statement. To wrap a long expression, put it inside parentheses. A comma may trail the last argument or list member. Statements on one line need a separator. A semicolon after a block is optional.

Names match `[A-Za-z_][A-Za-z_0-9]*`. They are case sensitive. Keywords and a profile's standard constants are reserved. The language rejects implicit reassignment, loops over arbitrary code, callbacks, reflection, imports with executable initializers and recursion. An expression cannot observe a clock, active selection or process state. Every repetition has a finite bound checked before expansion.

## Core grammar

EBNF uses braces for repetition, brackets for optional grammar and quoted strings for terminals. `NL` is a physical line break outside parentheses and lists. The scanner omits whitespace and comments, keeping their spans. `end` may consume zero tokens only directly before a closing brace. Parentheses and lists contain no statement separators.

```ebnf
source     = { NL }, "solidscript", "1", [ ";" ], NL, { NL }, part, [ ";" ], { NL }, EOF ;
part       = "part", name, "{", { NL }, { statement, end }, "}" ;
end        = ( NL | ";" | before_close ), { NL } ;
statement  = "param", name, "=", expr
           | "let", name, "=", expr
           | [ identity ], name, "=", expr
           | "require", [ name, ":" ], expr ;
identity   = "@", "id", "(", uint, ")" ;
expr       = sum, [ comparator, sum ] ;
comparator = "<" | "<=" | "==" | "!=" | ">=" | ">" ;
sum        = product, { ("+" | "-"), product } ;
product    = unary, { ("*" | "/"), unary } ;
unary      = [ "+" | "-" ], primary, { ".", name } ;
primary    = number, [ unit ] | name, [ "(", [ args ], ")" ]
           | "(", expr, ")" | "[", [ list ], "]" ;
args       = arg, { ",", arg }, [ "," ] ;
arg        = [ name, ":" ], expr ;
list       = expr, { ",", expr }, [ "," ] ;
number     = uint, [ ".", uint ], [ ("e" | "E"), [ "+" | "-" ], uint ] ;
uint       = digit, { digit } ;
unit       = "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad" | "g" | "kg" ;
```

A sign belongs to a unary expression. A literal handle may include one adjacent sign. A suffix binds more tightly than arithmetic, including division. `12mm/3mm` is 4. `1/2in` is an inverse length. Write `0.5in` for half an inch. Unit case matters. Only spaces or tabs may separate a number from its suffix. Unknown suffixes are errors. Decimal points use a period. Use `0.5` and `1.0`. Trailing decimal points and numeric separators are outside the initial grammar.

## Binding and types

| Construct | Meaning and editing |
|---|---|
| `param` | Public input with its value or default formula. A literal can be changed in place. An expression requires editing a driver or explicitly replacing the formula. |
| `let` | Immutable local expression, retained symbolically. Re-evaluate when an input changes. |
| Named feature | A typed native history operation. The expression must produce a feature under the current profile. Its named output and roles can be used later. |
| `require` | Persistent Boolean predicate with no construction effects. Labeled predicates have unique stable diagnostic names. Unlabeled predicates use their source location for reporting. |
| `@id(n)` | Optional stable positive unsigned 64-bit identity for the feature within this definition. Decimal spellings with leading zeroes denote the same value. |

Names, including labels, are unique within a part. A reference to a local declaration must follow it. Resolve locals, then registered constants and catalog names. Reject a declaration which would hide a reserved name. A member access is a role lookup on a typed result. An identifier such as `stock.top` never implies global face search. Resolve each argument by position or name exactly once, positional arguments first. Reject unknown keywords, repeated arguments, missing required inputs and wrong lengths. Keep the original argument order for edits.

Primitive types are Boolean, dimensionless scalar, integral count, length, angle and mass. Derived dimensions include area, volume and density. Profiles add time, force, stress, temperature with affine units, currency metadata, labels and materials through explicit descriptors. In particular, `N` and `MPa` are outside the first scanner. A positive integral scalar can bind a count after range checking. Reject fractional or dimensioned counts. Points, direction vectors, frames, lists, sketches, features, bodies, occurrences, face sets and measurement intervals are distinct typed values.

Normalize lengths to mm, angles to rad and masses to g using [SolidCraft's unit definitions](../../crates/doc/src/expr.rs). A single inch is 25.4 mm. Preserve the authored spelling alongside the canonical value. A scalar in an explicitly length-valued feature slot takes millimeters. Untyped numeric expressions otherwise remain dimensionless. Two like dimensions can add, subtract or compare. Products and ratios compose exponents. A scalar multiplying a dimensioned value scales it. Reject incompatible dimensions, nonfinite values, invalid domains, division by zero and overflow. Unitless scalars never silently acquire the display unit of the currently open app.

Binary arithmetic groups to the left at its precedence level. A comparison has two operands. Equality of integers is exact. For measured geometry, compare bounds to a stated limit or use a tolerance predicate. Equality of raw approximations is insufficient evidence. Resolve math through the project's deterministic functions. Standard functions include `abs`, `min`, `max`, `sqrt`, `sin`, `cos`, `atan2`, `floor`, `ceil` and `round`. Trigonometric inputs must be angular, inverse functions return angles. Do not precompute away dependencies even if the current result is constant.

## Core construction

The initial native profile constructs a single body on right-handed axes with Z up. Stock is centered on XY with its base at Z = 0. Capture each operation's input state before it creates a new result. The receiver of an edit is the live descendant of the referenced body at that step. If a split or merge leaves several candidates, require an explicit reference. The part returns its last body-producing result. Additional roots require explicit output declarations in the multibody profile.

| Core operation | Contract |
|---|---|
| `box(x, y, z)` | Three finite positive lengths. Return one stock body and stable `top`, `bottom` and side roles. The top's local u, v axes follow +X and +Y with origin at its center. |
| `linear(count: n, pitch: p, center: [u,v])` | Ordered point pattern along local u. For zero-based i from 0 to n−1, place at `[u + (i − (n−1)/2) p, v]`. Require a positive integer count and positive pitch. For one point, pitch stays recorded. |
| `hole(face, at: positions, d: diameter)` | Through cut normal to a planar support, into the material. Positions take one 2D point, a list of 2D points or a pattern. Positive diameter. Preserve the generator, the body result, instance keys and wall roles. Initial profile requires distinct, disjoint holes strictly inside the rectangular support. Refuse partial failures. |
| `edge_margin(holes, stock)` | Minimum in-plane distance from any through-hole rim to the parent rectangle's exterior boundary. Exclude other holes and top or bottom planes. Initial profile requires the known unmodified rectangular outline and surviving cylindrical cuts. Unsupported provenance yields indeterminate evidence. |

For a hole of radius r centered at (x, y) in stock of width w and depth d, the independent reference is `min(w/2 − abs(x), d/2 − abs(y)) − r`. Take the minimum across all holes. This equation is a test oracle for the restricted case. The app obtains verified measurements through the kernel boundary.

## Extension profiles

These examples define the design intent for later profiles. They require a versioned schema and conformance cases before release. A reader must report unavailable capabilities before applying any edit. The complete operation set comes from the [coverage plan](coverage.md), including native constructs that lack short syntax.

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
    @id(33) bores = hole(blank.top, at: circular(count: 6, radius: pcd / 2), d: 5mm)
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

The [kernel proposal](kernel.md) defines ordinary pure queries, reusable editable features and explicit jobs. Separate function bodies from the top-level document. A file with these definitions still has exactly one published root. A library export set can instead be the root in a future library profile.
