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

An equation of the kind `chain` is a list of steps from a base to the measured point. A `move` goes
along x, y or z, a `turn` turns about one axis by the right-hand rule, and each is seen from where the
steps before it have led. Every amount is a fixed number (mm or degrees) or a variable, with a
`coefficient` if needed. An angle is a variable with `"unit": "deg"`.

Two arms of 3 ±0.1 and 4 ±0.1 mm, joined at 90 ±1°, and the distance between their free ends:

```json
{
  "variables": [
    {"name": "arm_1", "nominal": 3, "tolerance": 0.1},
    {"name": "knee", "nominal": 90, "tolerance": 1, "unit": "deg"},
    {"name": "arm_2", "nominal": 4, "tolerance": 0.1}
  ],
  "closing_dimensions": [
    {
      "name": "Reach",
      "equation": {
        "kind": "chain",
        "plane": "xy",
        "steps": [
          {"move": {"x": {"variable": "arm_1"}}},
          {"turn": {"about": "z", "by": {"variable": "knee"}}},
          {"move": {"x": {"variable": "arm_2"}}}
        ],
        "read": "distance"
      },
      "requirement": {"max": 5.18}
    }
  ]
}
```

The distance is 5 mm at nominal size and lies between 4.819 and 5.183 mm at worst, so the requirement
is violated, with long arms at 89°. The straight-line estimate ends at 5.182 mm and misses that.

- **`plane`** makes the chain flat: a step that leaves the plane is refused with its number. Without it
  the same list of steps is free in space.
- **`read`** is `"distance"` from the base, or `{"along": [x, y, z]}` for the position along a direction
  of the base.
- **To turn about another point,** move there, turn and move back.
- **`min` and `max`** are guaranteed: no sizes within the limits go past them. **`found`** holds the
  worst values that real sizes gave, at the `at_min` and `at_max` of each variable. These may lie
  between a variable's limits: a 100 mm link at 0 ±1° reaches farthest at 0°.
- **`undecided`** lists the limits between `found` and the guaranteed value. The search for the worst
  case may cost only so much work. Such a limit counts as not met: `satisfied` is false. Smaller
  tolerances or fewer variables make the search shorter.
- **`sensitivity`** is the effect at nominal size, for an angle in mm per radian. `linear_estimate` adds
  these up, starting from `constant`, with angles in radians. It is an estimate and never decides a
  requirement. A distance of 0 has no direction, so it has a range but neither of these.
- **`to_min` and `to_max`** are what a variable does alone, so they need not add up to the whole way.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
