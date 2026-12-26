# Tolerance studies

`tolerance.study.evaluate` works out what the tolerances of single sizes add up to and checks the
result against a lower and an upper limit. It is read-only: the request holds the whole study, and
nothing is saved in the design. Replies are in millimetres and degrees.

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
variables. Its nominal size is an expression: a value with its unit, a design parameter or a formula.

`limits` says what the drawing allows, and must be given:

- `{"deviations": {"lower": "-0.05 mm", "upper": "-0.02 mm"}}`: signed deviations from the nominal size.
- `{"sizes": {"lower": "9.9 mm", "upper": "10.2 mm"}}`: the smallest and the largest size.
- `"exact"`: the size does not vary.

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

## Chains in a plane or in space

Where parts are turned against each other, a small angle moves a distant point a long way. The equation
is then a `chain`: a list of steps from a base to the measured point. A `move` goes along x, y or z, a
`turn` turns about one axis by the right-hand rule, and each is seen from where the steps before it have
led. An amount is fixed (`"100 mm"`, `"90 deg"`) or a variable, with a `factor` if needed. A variable whose
nominal size is an angle is an angle.

Two arms of 3 ±0.1 and 4 ±0.1 mm, joined at 90 ±1°, and the distance between their free ends:

```json
{
  "definition": {
    "variables": [
      {"id": "arm_1", "nominal": {"expression": "3 mm"},
       "limits": {"deviations": {"lower": "-0.1 mm", "upper": "0.1 mm"}}},
      {"id": "knee", "nominal": {"expression": "90 deg"},
       "limits": {"deviations": {"lower": "-1 deg", "upper": "1 deg"}}},
      {"id": "arm_2", "nominal": {"expression": "4 mm"},
       "limits": {"deviations": {"lower": "-0.1 mm", "upper": "0.1 mm"}}}
    ],
    "measures": [
      {"id": "reach",
       "equation": {"chain": {
         "plane": "xy",
         "steps": [
           {"move": {"x": {"variable": "arm_1"}}},
           {"turn": {"about": "z", "by": {"variable": "knee"}}},
           {"move": {"x": {"variable": "arm_2"}}}
         ],
         "read": "distance"}},
       "requirement": {"upper": "5.18 mm"}}
    ]
  }
}
```

The distance is 5 mm at nominal size and lies between 4.819 and 5.183 mm at worst, so the requirement is
violated, with long arms at 89°.

- **`plane`** (`xy`, `yz` or `zx`) makes the chain flat: a step that leaves the plane is refused with its
  number. Without it the same steps are free in space.
- **`read`** is `"distance"` from the base, or `{"along": [x, y, z]}` for the position along a direction of
  the base.
- **To turn about another point,** move there, turn and move back.
- **`worst_case`** is guaranteed: no sizes within the limits go past it. **`found`** holds the worst values
  that real sizes gave, at each variable's `size_at_lower` and `size_at_upper`. Such a size may lie between
  the variable's limits: a 100 mm link at 0 ±1° reaches farthest at 0°.
- **Long chains** add up rounding with every turn that is not a right angle. A chain whose result is not
  known to a millionth of a millimetre is refused, for example after some 45 turns of 45°.
- **`undecided`** is the status of a limit between `found` and the guaranteed value. The search for the
  worst case may cost only so much work. Such a limit does not count as met. Smaller tolerances or fewer
  variables make the search shorter.
- **`factor`** in the reply is the effect at nominal size, for an angle in mm per radian. `linear_estimate`
  adds these up from `constant`, with angles in radians. For the arms it ends at 5.182 mm and misses the
  worst case, so it never decides a requirement. A distance of 0 has no direction to change in: it has a
  range, but neither of these.
- **`to_lower` and `to_upper`** say how far the worst value comes back when one variable alone returns to
  its nominal size. In a chain variables act together, so these need not add up to the whole way.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
