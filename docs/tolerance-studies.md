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

## Temperature

Parts grow when they warm up, and parts of different materials grow by different amounts.
`tolerance.study.temperature` takes the same definition, which then says for every variable how it grows,
and a `case` with the temperatures. A 100 mm bore and a 99.95 mm shaft, both measured at 20 °C, at 70 °C:

```json
{
  "definition": {
    "variables": [
      {"id": "bore", "nominal": {"expression": "100 mm"}, "limits": "exact",
       "expansion": {"per_k": 0.000012}},
      {"id": "shaft", "nominal": {"expression": "99.95 mm"}, "limits": "exact",
       "expansion": {"per_k": 0.000023, "note": "supplier sheet"}}
    ],
    "measures": [
      {"id": "gap",
       "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "shaft", "factor": -1}]},
       "requirement": {"lower": "0 mm"}}
    ]
  },
  "case": {"temperature": {"value": 70, "unit": "C"}}
}
```

The bore grows to 100.06 mm and the shaft to 100.0649425 mm, so the gap of 0.05 mm becomes
-0.0049425 mm. The reply also says that the gap reaches 0 at about 65.50 °C and is too small above.

In a variable of the definition:

- **`expansion`** is `{"per_k": 0.000012}` for 12 µm/(m·K), with an optional `note` that says where the
  value comes from, or `"none"` for a dimension that does not grow. It is typed in: the part's material
  is not read. A missing entry is never taken as zero growth. It stops every request with a temperature
  other than the reference temperature.

In the definition:

- **`reference_temperature`** is where the sizes hold: 20 °C unless you give another. The dimension and
  its limits grow by the same factor, `1 + per_k × (temperature - reference_temperature)`. A `constant` in
  an equation does not grow.

In the case:

- **`temperature`** is `{"value": 70, "unit": "C"}` or a range, `{"from": 20, "to": 70, "unit": "C"}`. The
  unit is `C`, `F` or `K`; the reply is in °C. A range warms the variables together, so it never pairs a
  hot shaft with a cold bore.
- **`other_temperatures`** gives single variables, by their ids, another temperature, as
  `[{"variables": ["bore"], "temperature": {"value": 70, "unit": "C"}}]`. Heating only the bore opens the
  gap to 0.11 mm. The variables of one entry warm together: name all dimensions of a part in one entry.
  Ranges of two entries are independent, and any combination may occur. With 20 to 70 °C for each
  variable the gap lies between -0.0649425 and 0.11 mm; with one shared range it lies between -0.0049425
  and 0.05 mm. Without `temperature`, all other variables stay at the reference temperature.

In the reply:

- **`bound`** is `proven`: the gap is a straight line in every size and temperature, so the ends of the
  ranges cover everything between.
- **`crossings`** are the temperatures at which a limit is reached, by the worst case with its tolerances
  and by the nominal value. They may lie outside the temperatures of the request. With several
  temperatures there is one entry for each, and the others stay where they are in the worst case.

A `target` is not evaluated here. A negative gap means that the parts would overlap. It says nothing
about force or stress. The parts grow freely and evenly: heat flow, clamping and creep are not
considered.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
