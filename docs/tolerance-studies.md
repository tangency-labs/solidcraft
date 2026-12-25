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

## How production spreads

The limits of a drawing say which parts are accepted. A `process` says which parts are made. The two are
kept apart: a process changes neither the worst case nor `satisfied`. Give a variable its own `process`, or
the study a `default_process` for all variables without one.

- **`from_limits`** (the default) assumes a process centred between the limits. `shape` is `normal`,
  `uniform` or `triangular`. For `normal`, the limits are `sigma_level` standard deviations (3) away.
- **`normal`** is known production: `std_dev` in mm, or a capability `cp`, which gives the width of the
  limits / (6 Cp). ±0.3 mm at Cp 1 gives 0.1 mm. `mean_offset` moves its mean away from the middle of the
  limits.
- **`bounded`** never leaves its own ends, the sizes `lower` and `upper`, as with bought or sorted parts.
  `shape` is `uniform` (the default) or `triangular`.
- **`limits_only`** says that nothing but the limits is known. It counts in full, as in the worst case.

`processes` in the reply lists what was used for each variable and its `source`: the variable, the study
or the default. A normal process also makes parts outside its limits. `outside_limits` states how many;
they are not cut off.

In the example, the gap's standard deviation is √(0.1² + 0.1333²) = 0.166667 mm, so 99.73 % of the gaps
lie within three of them, from -0.1 to 0.9 mm. The insert makes 64 % of the variance and the housing 36 %.
About 8,198 of a million gaps are below 0 and 159 above 1 mm.

A `limits_only` variable moves the mean (`mean_min`, `mean_max`) by its whole range, and the failure rate
on each side is the one at the worse end. `all_normal: false` says that other shapes took part, so the
failure rate is an estimate. The variables are taken as independent of each other.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
