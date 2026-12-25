# Tolerance studies

`tolerance.study.evaluate` works out what the tolerances of single sizes add up to and checks the
result against a lower and an upper limit. It is read-only: the request holds the whole study, and
nothing is saved in the design. Replies are in millimetres.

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

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
