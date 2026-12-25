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

## Solving for one variable

`tolerance.study.solve` works the same study backwards: which spring length, shim or tolerance makes
it fit in the worst case? It only answers. Nothing in a study or a design changes. The request adds the
question and the variable's id:

| `find` | Question | What counts of the variable itself |
|---|---|---|
| `setting` | Which one size fits every assembly? | its limits |
| `travel` | How far must it adjust, if each assembly is set by itself? | its limits, as the setting error |
| `tolerance` | How much tolerance can it have if all others stay? | nothing |

A shim closes a gap of 0.40 to 0.60 mm, 0.15 to 0.35 mm must remain, and three shims are in stock:

```json
{
  "definition": {
    "variables": [
      {"id": "gap", "nominal": {"expression": "0.5 mm"},
       "limits": {"deviations": {"lower": "-0.1 mm", "upper": "0.1 mm"}}},
      {"id": "shim", "name": "Shim", "nominal": {"expression": "0.25 mm"}, "limits": "exact",
       "adjust": {"choices": ["0.20 mm", "0.25 mm", "0.30 mm"]}}
    ],
    "measures": [
      {"id": "play", "name": "Remaining space",
       "equation": {"linear": [{"variable": "gap", "factor": 1}, {"variable": "shim", "factor": -1}]},
       "requirement": {"lower": "0.15 mm", "upper": "0.35 mm"}}
    ]
  },
  "find": "setting",
  "variable": "shim"
}
```

Only exactly 0.25 mm works. Shims that vary by ±0.01 mm are `short_by` 0.02 mm. Picked after
measuring each gap (`"find": "travel"`), they have to go from 0.24 to 0.26 mm.

- **`adjust`** says which sizes the variable can be given: `choices`, or a travel such as
  `{"from": "8.5 mm", "to": "10 mm", "step": "0.5 mm"}`, with or without `step`. The sizes need a
  unit. An evaluation takes no notice of it.
- **`short_by`** is how much wider the worst case is than the requirement allows. A gap of
  0.50 ±0.40 mm that must stay in 0.20 to 0.80 mm is short by 0.20 mm: at the best nominal size,
  `closest`, it still passes each limit by 0.10 mm.
- **`missing_low`** and **`missing_high`** are what the available sizes lack at either end. A spring
  that has to go from 8 to 10 mm and has 8.5 to 10 mm lacks 0.5 mm at its low end. `missing_between`
  says that two sizes next to each other are too far apart for an assembly between them.
- **`travel`** ends where the requirement is just met in the two extreme assemblies, and assumes a
  perfect measurement. Add the uncertainty of the measurement to the limits of the variable to set,
  divided by the size of its factor: a gap known to ±0.05 mm sets a shim of factor -2 to ±0.025 mm
  at best. As a variable of its own it would count as a size that is measured and set right.
- **`tolerance`** gives the remaining width and the nominal size that uses it best. In the example at
  the top 0 to 1 mm is allowed and the insert uses 0.8 mm, so 0.2 mm is left: a housing of
  30.1 ±0.1 mm.
- **`decided_by`** lists the variables behind the answer, the widest first. **`kept_at_nominal`**
  names the other variables of the equation with an `adjust`: only one is solved at a time.
- With only one limit in the requirement the answer is open on the other side.
- **`measure`** names the one to solve when the study has several. The others are not
  checked.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
