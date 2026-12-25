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
  A variable takes its nominal size from a number (`nominal`), a design parameter
  (`"parameter": "bore"`) or a drawing dimension (`"drawing_dimension": {"drawing": id, "dimension":
  id}`, with `member` for one of a chain). Linked sizes are read each time; `linked_values` in the
  reply lists them.
- **`closing_dimensions`** are the dimensions that result. A study may have several over the same
  variables. A variable named twice in one equation is one dimension of one part, so its coefficients
  add up before its limits apply.
- **`requirement`** may leave out `min` or `max`. Reaching a limit meets it. Without a requirement the
  dimension is evaluated and not checked.
- **`nominal_outside`** says that the nominal value is past the limit too, so tighter tolerances alone
  cannot meet the requirement.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

## Saved studies

`tolerance.study.create` takes the same `variables` and `closing_dimensions`, with a `name`, and saves
them in the design. `tolerance.study.evaluate` then needs only `{"study": "Gap"}` (its name or id).

| Command | What it does |
|---|---|
| `tolerance.study.create` | saves a study; every source it names must give a length now |
| `tolerance.study.edit` | changes the name, or replaces the whole list of variables or closing dimensions |
| `tolerance.study.list` | lists the studies, each with the variables whose source the design no longer has |
| `tolerance.study.inspect` | shows one study and how each variable stands |
| `tolerance.study.remove` | removes a study |

Each create, edit and remove is one undo step.

The design saves where a linked size comes from, never the size, so a study cannot answer with an old
one. `inspect` gives each variable a state: `fixed` (a number), `linked` (read now), `lost` (the
design no longer has the source, or the geometry it measured) or `unreadable` (the source is there and
gives no length, such as a parameter with an error). A study with a lost or unreadable variable is not
evaluated, and the refusal names the row. It can still be edited, and the row linked again.

Renaming a parameter renames it in the studies that read it. A parameter a study reads is not deleted:
the refusal names the study and the variable.

A design holds at most 200 studies, and every saved number is below 1e9.

## Cases

A study may also be checked in other states of the design. Each of up to 32 `cases` has a name and a
`configuration` (a row of the configuration table), a `pose` (joints at values of their own, or a step
of a motion study), or both:

```json
"cases": [
  {"name": "Long, lid open", "configuration": "Long", "pose": [{"joint": "Hinge", "values": [90]}]}
]
```

`evaluate` first reads the study with the design as it is, then once in each case on a copy, so the
design never changes. `satisfied` at the top is true only when every case meets every requirement.

- Parameters have the values the case's configuration gives them.
- A drawing dimension is measured where its view draws the parts in that case. A view set to a
  configuration or position of its own keeps it, so its dimensions are the same in every case.
- A joint value past its limit is checked at the limit; `joints` in the reply has the values used.
- `errors` lists the features that fail in the configuration and not in the design.

A case whose configuration, joint or motion study was deleted is `lost`: `inspect` and `list` say so,
and `evaluate` refuses the study and names the case. A case is never left out silently.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings and statistics.
