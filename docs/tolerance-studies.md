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

## Chains in a plane or in space

An equation of the kind `chain` is a run of links. A `shift` moves along an axis by a length, a `turn`
turns about an axis by an angle, and each is given in the frame the link before it leaves. A flat chain
needs no axes: a shift goes along x and a turn is about z. An angle is a variable with `"unit": "deg"`.

A 100 mm link that turns by ±1°:

```json
{
  "variables": [
    {"name": "Turn", "nominal": 0, "tolerance": 1, "unit": "deg"},
    {"name": "Link", "nominal": 100}
  ],
  "closing_dimensions": [
    {
      "name": "x",
      "equation": {
        "kind": "chain",
        "links": [{"kind": "turn", "variable": "Turn"}, {"kind": "shift", "variable": "Link"}],
        "measure": {"kind": "along", "direction": [1, 0, 0]}
      },
      "requirement": {"max": 99.99}
    }
  ]
}
```

x is 99.985 mm at both limits of the angle and 100 mm at 0° between them, so the requirement is
violated. `at_max` gives the angle where that happens.

- **`measure`** is what is read at the end: `{"kind": "distance"}` from the start, or the coordinate
  `along` a direction of the frame the chain starts in. A chain that ends on its start at nominal size
  has no distance to read; measure it along a direction.
- **`sensitivity`** to an angle is in mm per radian. In a chain, `to_min` and `to_max` are what a
  variable does alone, so they need not add up to the whole way.
- **`undecided`** lists the limits that are neither proved kept nor shown passed. The worst case of a
  chain is searched for, and a request may cost only so much work. Such a limit counts as not met:
  `satisfied` is false. `reached` then says how far the closing dimension is known to go, while `min`
  and `max` are never passed. Smaller tolerances or fewer variables make the search shorter.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
