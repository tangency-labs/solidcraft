# Tolerance studies

`tolerance.study.evaluate` works out what the tolerances of single dimensions add up to and checks
the result against a lower and an upper limit. The request holds the whole study, or names one that is
[saved with the design](#saved-studies). Evaluating changes nothing. All lengths are in millimetres.

A housing of 30 ±0.3 mm takes an insert of 29.6 ±0.4 mm. The gap between them should be 0 to 1 mm:

```json
{
  "variables": [
    {"name": "Housing", "nominal": 30, "tolerance": 0.3},
    {"name": "Insert", "nominal": 29.6, "tolerance": 0.4}
  ],
  "closing_dimensions": [
    {
      "name": "Gap",
      "equation": {
        "kind": "linear",
        "terms": [{"variable": "Housing"}, {"variable": "Insert", "coefficient": -1}]
      },
      "requirement": {"min": 0, "max": 1}
    }
  ]
}
```

The gap is 0.4 mm at nominal size and lies between -0.3 and 1.1 mm at worst, so the reply lists two
violations. The minimum is missed by 0.3 mm, with the insert at its upper limit (30 mm) and the
housing at its lower one (29.7 mm). The maximum is missed by 0.1 mm, with the insert at 29.2 mm and the
housing at 30.3 mm. The variable that moves the gap most comes first.

- **`variables`** are the input dimensions. Give `tolerance` for ±, or `plus` and `minus` with their
  signs: a shaft with -0.02/-0.05 has `"plus": -0.02, "minus": -0.05`.
  A variable takes its nominal size from a number of millimetres (`nominal`), an `expression` or a
  `drawing_dimension` (`{"drawing": id, "dimension": id}`, with `member` for one of a chain). An
  expression is a length with its unit (`"30 mm"`), a design parameter (`"span"`) or a formula
  (`"span / 2 + 1 mm"`). Linked sizes are read each time.
- **`closing_dimensions`** are the dimensions that result. A study may have several over the same
  variables. A variable named twice in one equation is one dimension of one part, so its coefficients
  add up before its limits apply.
- **`requirement`** may leave out `min` or `max`. Reaching a limit meets it. Without a requirement the
  dimension is evaluated and not checked.
- **`nominal_outside`** says that the nominal value is past the limit too, so tighter tolerances alone
  cannot meet the requirement.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

The reply lists the `inputs` with the values used, the `method`, the `calculation_version` and an
`input_checksum`. Two evaluations with the same checksum give the same result, so a saved report can be
checked later.

## Saved studies

`tolerance.study.create` takes the same `variables` and `closing_dimensions`, with a `name`, and saves
them in the design. `tolerance.study.evaluate` then needs only `{"study": "Insert in housing"}` (its
name or id). Every saved variable needs its tolerance: 0 for a size that does not vary.

| Command | What it does |
|---|---|
| `tolerance.study.create` | saves a study, or copies one (`copy_of`), and returns the ids |
| `tolerance.study.edit` | makes a list of `changes`, all or none, and returns the ids of the changed rows |
| `tolerance.study.list` | lists the studies and how many rows of each lost their source |
| `tolerance.study.inspect` | shows one study and how each variable stands |
| `tolerance.study.remove` | removes a study |

Each create, edit and remove is one undo step. None of them rebuilds the model.

Every row has a permanent `id`, given or made from its name. Equations keep to the id, so a row can be
renamed or moved. A row is named by its id or name:

```json
{
  "study": "Insert in housing",
  "changes": [
    {"op": "edit_variable", "variable": "insert", "set": {"name": "Insert, ground", "tolerance": 0.2}},
    {"op": "add_variable", "variable": {"name": "Shim", "nominal": 0.1, "tolerance": 0.01}}
  ]
}
```

The other changes are `rename`, `remove_variable`, `add_closing_dimension`, `edit_closing_dimension`,
`remove_closing_dimension`, `add_case`, `edit_case`, `remove_case` and `move`.

### Links

The design saves where a linked size comes from, never the size, so a study cannot answer with an old
one. `inspect` gives each variable a state:

| State | Meaning |
|---|---|
| `fixed` | a typed value |
| `linked` | read from the design now |
| `lost` | the parameter, the drawing dimension or the geometry it measured is gone |
| `suppressed` | the feature it measures is suppressed |
| `ambiguous`, `inexact` | the dimension's reference fits several places, or none exactly |
| `other_state` | the dimension's view is fixed to another configuration, position or exploded view |
| `unreadable` | the source gives no length, such as a parameter with an error |

Only `fixed` and `linked` rows can be evaluated. Otherwise the refusal names the study, the row and what
to do. The study can still be edited, and choosing another source repairs the row.

All rows are read in one state of the design. A view fixed to another state would mix two assemblies in
one sum, so its dimensions are refused.

Renaming a parameter renames it in the studies that read it. A parameter a study reads is not deleted:
the refusal names the study and the variable. When a feature is deleted, its own parameters (`d5`) go
with it, and the row is lost. The name stays reserved while the study reads it, so the row never follows
another dimension by accident.

A design holds at most 200 studies. Every saved length is below 1e9 mm and is saved with its unit.

### Cases

The study itself is the base case, so a simple check needs none. A case saves only what differs: a
`configuration` (a row of the configuration table), a `pose` (joints at values of their own, or a step of
a motion study), and `changes` to the nominal size or the limits of single variables. The rest follows
the study, so a correction is made once.

```json
"cases": [
  {"name": "Tighter insert", "changes": [{"variable": "insert", "tolerance": 0.2}]},
  {"name": "Long, lid open", "configuration": "Long", "pose": [{"joint": "Hinge", "values": [90]}]}
]
```

`{"study": "Insert in housing", "case": "Tighter insert"}` evaluates one case. For the example at the top
the gap is then -0.1 to 0.9 mm: the maximum is met, and the minimum is still missed by 0.1 mm.

A configuration and a pose are put on a copy, so the design never changes. All rows are read on that
copy. A joint value past its limit is read at the limit; `joints` in the reply has the values used.
`errors` lists the features that fail in the configuration and not in the design.

`inspect` with a `case` shows the variables as the case reads them. A case whose configuration, joint,
motion study or source is gone is `lost` and cannot be evaluated; the study and its other cases still can.
A study has at most 64 cases.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings and statistics.
