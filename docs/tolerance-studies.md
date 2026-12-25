# Tolerance studies

`tolerance.study.evaluate` works out what the tolerances of single dimensions add up to and checks
the result against a lower and an upper limit. It is read-only: the request holds the whole study,
and nothing is saved in the design. All lengths are in millimetres.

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
- **`closing_dimensions`** are the dimensions that result. A study may have several over the same
  variables. A variable named twice in one equation is one dimension of one part, so its coefficients
  add up before its limits apply.
- **`requirement`** may leave out `min` or `max`. Reaching a limit meets it. Without a requirement the
  dimension is evaluated and not checked.
- **`nominal_outside`** says that the nominal value is past the limit too, so tighter tolerances alone
  cannot meet the requirement.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.

## Solving for one variable

`tolerance.study.solve` takes the same study and finds one variable from a closing dimension's
requirement, in the worst case. It changes nothing: the answer is a reply, never a study's new value.
Add `solve` to the request:

| `find` | Answers | What counts of the variable itself |
|---|---|---|
| `setting` | the one nominal value that serves every assembly | its tolerance |
| `travel` | the shortest way it must adjust when it is set anew in each assembly | its tolerance, as the setting error |
| `tolerance` | how far it may deviate | its nominal value |

A shim closes a gap of 0.40 to 0.60 mm, 0.15 to 0.35 mm must stay, and three shims are in stock:

```json
{
  "variables": [
    {"name": "Gap", "nominal": 0.5, "tolerance": 0.1},
    {"name": "Shim", "nominal": 0, "tolerance": 0}
  ],
  "closing_dimensions": [
    {
      "name": "Play",
      "equation": {
        "kind": "linear",
        "terms": [{"variable": "Gap"}, {"variable": "Shim", "coefficient": -1}]
      },
      "requirement": {"min": 0.15, "max": 0.35}
    }
  ],
  "solve": {
    "find": "setting",
    "variable": "Shim",
    "available": {"kind": "list", "values": [0.2, 0.25, 0.3]}
  }
}
```

Only 0.25 mm works, and only when it is exact: with ±0.01 mm on the shim `possible` is false and
`misses_by` is 0.01. `{"kind": "steps", "from": 0.2, "to": 0.3, "step": 0.05}` tries the same three.

- **`misses_by`** is how far the best answer still passes the requirement on its worse side. A gap of
  0.50 ±0.40 mm that must stay in 0.20 to 0.80 mm misses it by 0.10 mm, whatever its nominal value.
- **`travel`** ends where the requirement is just met in the two extreme assemblies. A real adjuster
  needs some reserve on top.
- **`tolerance`** gives `plus` and `minus` with their signs and the smaller of them as `symmetric`.
  When none is possible, `fits_when_moved` says whether another nominal value would leave some.
- **`closing_dimension`** names the one to solve when the study has several. The others are not
  checked with the answer; put it into the study and evaluate that.
