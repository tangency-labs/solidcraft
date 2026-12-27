# Tolerance studies

`tolerance.study.evaluate` works out what the tolerances of single sizes add up to and checks the
result against a lower and an upper limit. It is read-only. The request holds the whole study, or names
one that is [saved with the design](#saved-studies). Replies are in millimetres.

A housing of 30 ±0.3 mm takes an insert of 29.6 ±0.4 mm. The gap between them should be 0 to 1 mm:

```json
{
  "definition": {
    "name": "Insert in housing",
    "variables": [
      {"id": "housing", "name": "Housing span", "nominal": {"expression": "30 mm"},
       "limits": {"deviations": {"lower": "-0.3 mm", "upper": "0.3 mm"}}},
      {"id": "insert", "name": "Insert", "nominal": {"expression": "29.6 mm"},
       "limits": {"deviations": {"lower": "-0.4 mm", "upper": "0.4 mm"}}}
    ],
    "measures": [
      {"id": "gap", "name": "Assembly gap",
       "equation": {"linear": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": -1}]},
       "requirement": {"lower": "0 mm", "upper": "1 mm"}}
    ]
  }
}
```

The gap is 0.4 mm at nominal size and lies between -0.3 and 1.1 mm at worst. Its margins to the
requirement are -0.3 mm and -0.1 mm. Negative means violated, here on both sides. The reply names the
sizes behind each violated limit, the one that moves the gap most first: the lower limit is passed with
the insert at 30 mm and the housing at 29.7 mm, the upper one with the insert at 29.2 mm and the housing
at 30.3 mm.

## Variables

A variable is one physical size that differs from build to build. Two parts made to one drawing are two
variables. Its nominal size is an `expression` (a value with its unit, a design parameter or a formula) or
a `drawing_dimension` (`{"drawing": id, "dimension": id}`, with `member` for one of a chain). A number
without a unit is in mm, whatever unit the design is in.

`limits` says what the drawing allows, and must be given:

- `{"deviations": {"lower": "-0.05 mm", "upper": "-0.02 mm"}}`: signed deviations from the nominal size.
- `{"sizes": {"lower": "9.9 mm", "upper": "10.2 mm"}}`: the smallest and the largest size.
- `"exact"`: the size does not vary.

Sizes are turned into deviations. They are refused if the nominal size is so far from them that the
difference cannot be worked out to 1e-9 mm.

A coating is a variable of its own. Two coated faces give it a factor of -2.

## Measures

A measure is a resulting gap, overlap or offset, the closing dimension of the chain. Its equation is
`constant` plus the sum of the `linear` rows. A positive factor opens the gap, a negative one closes it.
A variable in several rows is one size, so its factors add up before its limits apply: x - x is exactly 0.
`reading` may label a measure as `diametral` or `radial`. It changes no number; a factor of 1/2 belongs in
the equation.

A requirement has a `lower` limit, an `upper` limit or both. The `status` is then `met`, `at_limit` or
`violated`; without a limit it is `open`. Reaching a limit meets it, also where only the rounding of the
computer's numbers could tell on which side of the limit the value is. A `target` is reported as a
distance from the nominal value and decides nothing.

`nominal_outside` in a violation says that the nominal value is past the limit too. If the limits of every
variable enclose its nominal size, tighter tolerances alone cannot meet the requirement then.

## Repeating a result

The reply lists the `inputs` with the values used, the `configuration` of the design, the `method`, the
`calculation_version` and an `input_checksum`. Evaluations with the same checksum give the same result, so
a saved report can be checked later.

## Saved studies

`tolerance.study.create` takes the same `definition` and saves it with the design.
`tolerance.study.evaluate` then needs only `{"study": "Insert in housing"}` (its name or id).

| Command | What it does |
|---|---|
| `tolerance.study.create` | saves a `definition`, or a copy of a saved study (`copy_of`) |
| `tolerance.study.edit` | makes a list of `changes`, all or none |
| `tolerance.study.list` | lists the studies and how many rows of each lost a source |
| `tolerance.study.inspect` | shows a study's definition and how each row stands |
| `tolerance.study.remove` | removes a study |

Each create, edit and remove is one undo step, and none rebuilds the model. An id is permanent: equations
keep to it, so a row can be renamed or moved.

```json
{
  "study": "Insert in housing",
  "changes": [
    {"op": "edit_variable", "variable": "insert",
     "set": {"limits": {"deviations": {"lower": "-0.2 mm", "upper": "0.2 mm"}}}},
    {"op": "add_variable", "variable": {"id": "shim", "nominal": {"expression": "0.1 mm"}, "limits": "exact"}}
  ]
}
```

The other changes are `rename`, `move_variable`, `remove_variable`, `add_measure`, `edit_measure`,
`move_measure`, `remove_measure`, `add_case`, `edit_case`, `move_case` and `remove_case`. The study has to
be complete after the last change, not after each: a variable can be removed first and its equation
replaced after that.

The design saves where a size comes from, never what it came to, so a study cannot answer with an old
value. `inspect` gives each row a state:

| State | Meaning |
|---|---|
| `fixed` | typed values only |
| `linked` | read from the design now |
| `lost` | the parameter, the drawing dimension or the geometry it measured is gone |
| `suppressed` | the feature it measures is suppressed |
| `ambiguous`, `inexact` | the dimension's reference fits several places, or none exactly |
| `other_state` | the dimension's view keeps a configuration, position or exploded view of its own |
| `unreadable` | the source gives no length, such as a parameter with an error |

Only `fixed` and `linked` rows can be evaluated. Otherwise the refusal names the study, the row and what
to do. The study can still be edited, and choosing another source repairs the row. An edit is refused only
for what it makes wrong itself.

All rows are read in one state of the design. A view that keeps a configuration, position or exploded
view of its own could mix two assemblies in one sum, so its dimensions are refused, also while its
position is the design's. Only a view fixed to the configuration that the design is in is read.

Renaming a parameter renames it in the studies that read it. A parameter a study reads is not deleted:
the refusal names the study and the row. When a feature is deleted, its own parameters (`d5`) go with it
and the row is lost. SolidCraft gives the name to no other dimension while a study reads it. A parameter
you name so yourself is read by the row again.

A design holds at most 200 studies.

## Cases

The saved study itself is the base case, so a simple check needs none. A case saves only what differs: a
`configuration` (a row of the configuration table), a `pose` (joints at values of their own, or a step of
a motion study), and `changes` to the nominal size or the limits of single variables. The rest follows
the study, so a correction is made once. `create` takes up to 64 `cases` beside the definition:

```json
"cases": [
  {"id": "tighter", "name": "Tighter insert",
   "changes": [{"variable": "insert", "limits": {"deviations": {"lower": "-0.2 mm", "upper": "0.2 mm"}}}]},
  {"id": "open", "name": "Long, lid open", "configuration": "Long",
   "pose": [{"joint": "Hinge", "values": [90]}]}
]
```

`{"study": "Insert in housing", "case": "tighter"}` evaluates one case. For the example at the top the gap
is then -0.1 to 0.9 mm: the upper limit is met, and the lower one is still missed by 0.1 mm.

A configuration and a pose are put on a copy, so the design never changes, and all rows are read on that
copy. A joint value past its limit is read at the limit; the reply's `case` has the `joints` with the
values used, and `errors` for features that fail in the configuration and not in the design.

`inspect` with a `case` shows how the rows stand in it. A case whose configuration, joint, motion study or
source is gone is `lost` and cannot be evaluated; the study and its other cases still can.

A drawing dimension that a case names is judged in the case's own configuration and pose, so it may
measure geometry that only they have. `create`, `edit` and `inspect` look there. `list` builds no copies:
it counts such cases in `unchecked_cases`, beside the `lost_cases`.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics. It calls parts that can just touch binding, where a study calls them at the limit.
