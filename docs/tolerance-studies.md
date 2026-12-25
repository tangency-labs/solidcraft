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
failure rate is an estimate. The variables are taken as independent of each other unless `shared_effects`
says otherwise.

## Parts that vary together

Two seats machined in one clamping tend to be off to the same side. A shared effect names such a cause,
its standard deviation in mm and the variables it moves:

```json
"shared_effects": [
  {"name": "Same clamping", "std_dev": 0.01, "acts_on": [{"variable": "Seat A"}, {"variable": "Seat B", "factor": 1}]}
]
```

The effect is part of the spread given for each variable and not added to it, because a measured spread
already contains it. For seat A with a σ of 0.02 mm and seat B with 0.01 mm:

| σ of | independent | with the shared 0.01 mm |
|---|---|---|
| A - B | 0.0224 mm | 0.0173 mm, the shared part cancels |
| A + B | 0.0224 mm | 0.0265 mm, the shared part counts twice |

This is the same as a correlation of 0.5. Seats of equal spread that share all of it cancel completely in a
difference and double in a sum.

- `factor` (default 1) says how strongly the effect moves a variable. A negative one moves it the
  opposite way.
- In `variance_shares` the effect has a row of its own, named by `shared_effect`. A variable's row holds
  what it varies by on its own. All rows are positive and add up to 1.
- The worst case and `satisfied` stay as they are: each part may still be at its worst limit.
- An effect larger than the spread of one of its variables is refused, also when only several effects
  together are. Each variable needs a normal process,
  known or assumed from the limits.
- One dimension that appears twice in a chain is no shared effect: name the same variable in both terms.

`tolerance.study.simulate` takes `shared_effects` too and draws each effect once an attempt. The
random values belong to the effect's name.

`effective_count` says how many sources of equal variance would spread the dimension as widely: 4 for four
equal parts, 1 when a single one makes all of it. It shows how concentrated the variance is. A high count does
not prove that the result is normal.

## Means that drift

A tool wears and a machine is set up again, so the mean of a long run is not where a sample put it. `drift` on a
normal process, known or assumed from the limits, says how far the mean may move to each side, in mm. Nobody knows how often it is where, so drifts
add up in full, as in the worst case, and only the spreads add up statistically.

A drift of ±0.1 mm on the insert widens the gap's 3σ range from -0.1…0.9 to -0.2…1.0 mm. The share below 0 rises
from 0.8 % to at most 3.6 %: each failure rate is the one with every mean at the worse end. `drift` in the reply
is the drifts' part of `mean_min` and `mean_max`.

`shift_share` on `from_limits` is for a drift that is not known in mm. It gives the mean a share of half the limits' width, 0 to 1,
and leaves only the rest to the spread. With the same share on both parts, the gap reaches this far to each side
of 0.4 mm:

| `shift_share` | drift | 3σ | together |
|---|---|---|---|
| 0 | 0 | 0.5 mm | 0.5 mm |
| 0.5 | 0.35 mm | 0.25 mm | 0.6 mm |
| 1 | 0.7 mm | 0 | 0.7 mm, the worst case |

Known production has a spread of its own, which the limits do not divide; give `drift` there. A `std_dev` measured
over a long run already contains the drift, so give none beside it. `tolerance.study.simulate` refuses a drifting mean;
give a `mean_offset` to try one.

## A planning factor

`planning_factor` (1 to 10) is a margin from experience, not a statement about parts. It adds a `planning` range to
each dimension with a spread, that many times 3σ beyond the mean. For the gap, a factor of 1.5 turns 0.5 mm into an
`allowance` of 0.75 mm, from -0.35 to 1.15 mm. That is wider than the worst case of -0.3 to 1.1 mm, so
`wider_than_worst_case` is true and the worst case is the better number. No failure rate reads the factor, and it
does not widen a drift.

## Simulating assemblies

`tolerance.study.simulate` takes the same study, draws parts from their processes, builds all closing
dimensions from the same parts and counts how the attempts end. A variable they use cannot be
`limits_only`. `trials` is 10,000 by default and at most 500,000.

The same `seed` (default 42) gives the same counts. The random values belong to the variable's name, so
reordering the variables or adding one changes no part that is drawn. Give a variable a `draw_number` to
keep its values when its name changes.

An attempt ends in one of four ways, counted apart:

- **`good`**: built, and within the requirement.
- **`outside`**: built, and `below` or `above` it.
- **`not_assembled`**: the parts do not go together.
- **`unsolved`**: the calculation found no answer, so nobody knows whether the attempt is good.

A sum always has an answer, so with `linear` equations the last two stay 0. Unsolved attempts make the
yield a range: of 100 attempts with 90 good, 5 outside, 3 not assembled and 2 unsolved, between 90 % and
92 % are good. `assembly` counts whole assemblies: one that fails two closing dimensions counts once.

No failure among 10,000 attempts does not prove that none ever fails. `failed_ppm_at_least` and
`failed_ppm_at_most` are the range of failure rates that the counts leave possible, with a `confidence` of
0.95 by default. 81 failures in 10,000 mean 0.64 % to 1.01 %. With none, the rate can still be 299.5 in a
million; the upper end then has the whole confidence (`one_sided`). The range covers chance only, not a
wrong process. `min` and `max` are the values seen and no limits.

A cancelled run ends with an error and has no counts.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
