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

The limits of a drawing say which parts are accepted. A variable's `process` says which parts are
made, and the two are kept apart: a process changes neither the worst case nor `satisfied`. Its values
are sizes in mm.

- **`{"kind": "normal"}`** is a normal distribution. Give the measured `mean` and `sigma`. Without them
  the mean is the middle of the limits and the limits are 3 standard deviations (`sigma_level`) away.
- **`{"kind": "bounded"}`** never leaves `min` to `max`, by default the limits. `shape` is `uniform` (the
  default) or `triangular`.
- **`{"kind": "limits_only"}`**, or no process, says that nothing but the limits is known.

`processes` in the reply lists the numbers used. `from_limits` marks those that were assumed from the
limits and not given.

With `"process": {"kind": "normal"}` on both parts of the example, the gap gets a `spread`: σ is
√(0.1² + 0.1333²) = 0.166667 mm, so 99.73 % of the gaps lie within ±3σ, from -0.1 to 0.9 mm. The insert
makes 64 % of the variance and the housing 36 %. About 8,198 of a million gaps are below 0 and 159 above
1 mm.

A variable known only by its limits is counted at its worst: it moves the mean (`mean_min`, `mean_max`)
by its whole range, and the failure rate on each side is the one at the worse end. `all_normal: false`
says that other shapes took part, so the failure rate is an estimate. The variables are taken as
independent of each other unless `shared_effects` says otherwise.

## Parts that vary together

Two parts from one batch, or two bores machined in one setup, tend to be off to the same side.
`shared_effects` lists groups of variables that vary together, with the `correlation` of every two of
them: 1 always the same way, 0 independent, -1 always opposite ways.

```json
"shared_effects": [{"variables": ["A", "B"], "correlation": 0.5}]
```

For A - B with standard deviations of 0.02 and 0.01 mm, σ is 0.022361 mm when the two are independent
and 0.017321 mm with this correlation: part of the variation cancels. In a sum it adds up instead. Two
equal spreads with a correlation of 1 cancel completely in a difference and double in a sum.

- The worst case and `satisfied` stay as they are: each part may still be at its worst limit.
- Each variable needs a `process` of kind `normal`. Other shapes are refused here, because they would
  not keep their shape.
- A pair may be in one group only. A pair in no group is independent.
- Not every set of correlations can exist: three parts cannot all move against each other. Such a set
  is refused.
- `variance_shares` splits what two variables add together evenly between them. A share can then be
  below 0: that variable takes back variation the others bring.

`tolerance.study.simulate` takes `shared_effects` too and draws these parts together.

## Means that drift, and a planning factor

A tool wears and a machine is set up again, so the mean of a long run is not where a sample put it.
`shift_share` on a normal process gives the mean a share of half the limits' width, 0 to 1: it may be
anywhere within that share to each side of the middle, or of the given `mean`. The rest of the width is
left to the spread around it. A measured `sigma` stays as given.

Drifts add up as in a worst case and spreads statistically. For the housing of ±0.3 mm and the insert of
±0.4 mm at 3σ, the gap's range reaches this far to each side of 0.4 mm:

| `shift_share` of both | drift | 3σ | range |
|---|---|---|---|
| 0 (default) | 0 | 0.5 mm | 0.5 mm |
| 0.5 | 0.35 mm | 0.25 mm | 0.6 mm |
| 1 | 0.7 mm | 0 | 0.7 mm, the worst case |

`drift` in the reply is this part of `mean_min` and `mean_max`. The failure rate on each side is the one
with every mean at the worse end. `tolerance.study.simulate` refuses a drifting mean, because nobody knows
how often it is where; give the shifted `mean` to try one.

`planning_factor` (1 to 10) is something else: a margin from experience. It adds a `planning` range to
each dimension with a spread, `factor` times 3σ beyond the mean. Without drift, a factor of 1.5 turns the
0.5 mm above into an `allowance` of 0.75 mm. The factor widens neither the drift nor `spread`, and no failure
rate reads it.

## Simulating assemblies

`tolerance.study.simulate` takes the same study, draws parts from their processes, builds each closing
dimension from them and counts how the attempts end. Each variable it uses needs a `process` of kind
`normal` or `bounded`. `trials` is 10,000 by default and at most 1,000,000. The same `seed` (default 42)
gives the same counts.

An attempt ends in one of four ways, counted apart:

- **`good`**: built, and within the requirement.
- **`outside`**: built, and outside it.
- **`not_assembled`**: the parts do not go together.
- **`unsolved`**: the calculation found no answer, so nobody knows whether the attempt is good.

A sum always has an answer, so with `linear` equations the last two stay 0. Unsolved attempts make the
yield a range: of 100 attempts with 90 good, 5 outside, 3 not assembled and 2 unsolved, between 90 % and
92 % are good.

No failure among 10,000 attempts does not prove that none ever fails. `failed_ppm_at_most` says how high
the failure rate can still be, here 299.5 in a million, and `failed_ppm_at_least` how low, each with the
one-sided `confidence` (default 0.95).

`max_failure_ppm` asks for a `verdict` on the whole assembly: `pass` when `failed_ppm_at_most` is accepted,
`fail` when `failed_ppm_at_least` is not, and `undecided` in between, where more trials may help. A
cancelled run ends with an error and has no verdict.

A refusal names the row, counted from 0, and its name:
``closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt` ``.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with coatings, statistics and
links to design parameters or drawing dimensions.
