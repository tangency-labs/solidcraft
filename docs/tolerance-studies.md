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

`tolerance.study.solve` works the same study backwards: which spring length, shim or tolerance makes
it fit in the worst case? It only answers. Nothing in a study or a design changes. Add `solve` to the
request:

| `find` | Question | What counts of the variable itself |
|---|---|---|
| `setting` | Which one size fits every assembly? | its tolerance |
| `travel` | How far must it adjust, if each assembly is set by itself? | its tolerance, as the setting error |
| `tolerance` | How much tolerance can it have if all others stay? | nothing |

A shim closes a gap of 0.40 to 0.60 mm, 0.15 to 0.35 mm must remain, and three shims are in stock:

```json
{
  "variables": [
    {"name": "Gap", "nominal": 0.5, "tolerance": 0.1},
    {"name": "Shim", "nominal": 0.25, "adjust": {"choices": [0.2, 0.25, 0.3]}}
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
  "solve": {"find": "setting", "variable": "Shim"}
}
```

Only exactly 0.25 mm works. Shims that vary by ±0.01 mm are `short_by` 0.02 mm. Picked after
measuring each gap (`"find": "travel"`), they have to go from 0.24 to 0.26 mm.

- **`adjust`** says which sizes the variable can be given: `choices`, or a travel such as
  `{"from": 8.5, "to": 10, "step": 0.5}`, with or without `step`. An evaluation takes no notice of it.
- **`short_by`** is how much wider the worst case is than the requirement allows. A gap of
  0.50 ±0.40 mm that must stay in 0.20 to 0.80 mm is short by 0.20 mm: at the best nominal size,
  `closest`, it still passes each limit by 0.10 mm.
- **`missing_low`** and **`missing_high`** are what the available sizes lack at either end. A spring
  that has to go from 8 to 10 mm and has 8.5 to 10 mm lacks 0.5 mm at its low end. `missing_between`
  says that two sizes next to each other are too far apart for an assembly between them.
- **`travel`** ends where the requirement is just met in the two extreme assemblies, and assumes a
  perfect measurement. Add the uncertainty as a variable of its own.
- **`tolerance`** gives the remaining width and the nominal size that uses it best. In the example at
  the top 0 to 1 mm is allowed and the insert uses 0.8 mm, so 0.2 mm is left: a housing of
  30.1 ±0.1 mm.
- **`decided_by`** lists the variables behind the answer, the widest first. **`kept_at_nominal`**
  names the other variables of the equation with an `adjust`: only one is solved at a time.
- With only one limit in the requirement the answer is open on the other side.
- **`closing_dimension`** names the one to solve when the study has several. The others are not
  checked.
