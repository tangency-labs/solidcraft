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

## At another temperature

Parts grow when they warm up, and parts of different materials grow by different amounts.
`tolerance.study.temperature` takes the same study, with a coefficient of expansion for every
variable, and evaluates it at the temperatures you give. A 100 mm bore and a 99.95 mm shaft, both
measured at 20 °C, at 70 °C:

```json
{
  "variables": [
    {"name": "Bore", "nominal": 100, "part": "Housing", "expansion": 12},
    {"name": "Shaft", "nominal": 99.95, "part": "Rotor", "expansion": 23}
  ],
  "closing_dimensions": [
    {
      "name": "Gap",
      "equation": {
        "kind": "linear",
        "terms": [{"variable": "Bore"}, {"variable": "Shaft", "coefficient": -1}]
      },
      "requirement": {"min": 0}
    }
  ],
  "temperature": {"at": 70}
}
```

The bore grows to 100.06 mm and the shaft to 100.0649425 mm, so the gap of 0.05 mm becomes
-0.0049425 mm. The reply also says that the gap reaches 0 at about 65.50 °C and is too small above.

- **`expansion`** is in µm/(m·K), which is 1e-6/K, and is typed in: the part's material is not read.
  Every variable needs one, also at the reference temperature. The dimension and its limits grow by
  the same factor, `1 + expansion × 1e-6 × (temperature - reference_temperature)`.
- **`reference_temperature`** is where the sizes hold: 20 °C unless you give another.
- **`temperature`** is `{"at": 70}` or a range, `{"min": -20, "max": 70}`. All variables share it, so a
  range warms them together.
- **`part_temperatures`** gives single parts their own, as
  `[{"part": "Housing", "temperature": {"at": 70}}]`. Heating only the bore opens the gap to 0.11 mm.
  Ranges of different parts are independent: any combination may occur. With 20 to 70 °C for each
  part the gap lies between -0.0649425 and 0.11 mm; with one shared range it lies between -0.0049425
  and 0.05 mm. Without `temperature`, all other parts stay at the reference temperature.
- **`crossings`** are the temperatures at which the worst case, tolerances included, reaches a limit of
  the requirement. They may lie outside the temperatures of the request. With several temperatures
  there is one entry for each, and the others stay where they are in the worst case.

## Refusals

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
