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
A variable in several rows is one size, so its factors add up before its limits apply: x - x is exactly 0, and so
is 0.1 x + 0.2 x - 0.3 x.
`reading` may label a measure as `diametral` or `radial`. It changes no number; a factor of 1/2 belongs in
the equation.

A requirement has a `lower` limit, an `upper` limit or both. The `status` is then `met`, `at_limit` or
`violated`; without a limit it is `open`. Reaching a limit meets it, also where only the rounding of the
computer's numbers could tell on which side of the limit the value is. A `target` is reported as a
distance from the nominal value and decides nothing.

`nominal_outside` in a violation says that the nominal value is past the limit too. If the limits of every
variable enclose its nominal size, tighter tolerances alone cannot meet the requirement then.

## How production spreads

The limits of a drawing say which parts are accepted. A `process` says which parts are made. The two are
kept apart: a process changes neither the worst case nor `satisfied`. Give a variable its own `process`, or
the definition a `default_process` for all variables without one. That one leaves `exact` variables alone,
as they do not vary.

- `{"from_limits": {}}` (the default) assumes a process centred between the limits. `shape` is `normal`,
  `uniform` or `triangular`. For `normal`, the limits are `sigma_level` standard deviations (3) away.
- `{"normal": {"std_dev": "0.1 mm"}}` or `{"normal": {"cp": 1}}` is known production. A capability Cp gives
  the width of the limits / (6 Cp): ±0.3 mm at Cp 1 is 0.1 mm. `mean_offset` moves the mean away from the
  middle of the limits.
- `{"bounded": {"lower": "29.5 mm", "upper": "29.8 mm"}}` never leaves its own two sizes, as with bought or
  sorted parts. `shape` is `uniform` (the default) or `triangular`.
- `"limits_only"` says that nothing but the limits is known. It counts in full, as in the worst case.

`processes` in the reply lists what was used for each variable and its `source`: the variable, the study
or the default. A normal process also makes parts outside its limits. `outside_limits` states how many;
they are not cut off.

A measure's `prediction` is what these processes are expected to give. In the example, the gap's standard
deviation is √(0.1² + 0.1333²) = 0.166667 mm, so 99.73 % of the gaps lie within three of them, from -0.1 to
0.9 mm. The insert makes 64 % of the variance and the housing 36 %. About 8,198 of a million gaps are below
0 and 159 above 1 mm.

A `limits_only` variable moves the `mean` by its whole range. Each number of `expected_outside` is then
taken at the worst mean for it, so `outside_ppm` may be less than the two sides added up.

When a requirement has limits, `prediction.expected_outside.basis` explains how to read each rate.

- `normal` applies when the processes that move the measure are normal with fixed means (`all_normal: true`).
- `upper_bound` applies when the residuals are normal and drift or `limits_only` lets the mean move.
  Each rate uses the least favourable mean for that rate.
- `estimate` applies when a uniform or triangular process moves the measure. The normal approximation
  can underestimate failures, even with drift or `limits_only`.

The variables are taken as independent of each other unless `shared_effects` says otherwise.

## Parts that vary together

Two seats machined in one clamping tend to be off to the same side. A shared effect in the definition
names such a cause, its standard deviation and the variables it moves:

```json
"shared_effects": [
  {"name": "Same clamping", "std_dev": "0.01 mm",
   "acts_on": [{"variable": "seat_a", "factor": 1}, {"variable": "seat_b", "factor": 1}]}
]
```

The effect is part of the spread of each variable and not added to it, because a measured spread already
contains it. For seat A with a standard deviation of 0.02 mm and seat B with 0.01 mm:

| Spread of | independent | with the shared 0.01 mm |
|---|---|---|
| A - B | 0.0224 mm | 0.0173 mm, the shared part cancels |
| A + B | 0.0224 mm | 0.0265 mm, the shared part counts twice |

This is the same as a correlation of 0.5. Seats of equal spread that share all of it cancel completely in a
difference and double in a sum.

- `factor` says how strongly the effect moves a variable. A negative one moves it the opposite way.
- In `variance_shares` the effect has a row of its own, named by `shared_effect`. A variable's row holds
  what it varies by on its own. All rows are positive and add up to 1.
- The worst case and `satisfied` stay as they are: each part may still be at its worst limit.
- An effect larger than the spread of one of its variables is refused, also when only several effects
  together are. Each variable needs a normal process, known or assumed from its limits.
- One part that appears twice in a chain is no shared effect: name the same variable in both rows.

`tolerance.study.simulate` draws each effect once an attempt. The random values belong to its name.

`effective_count` says how many sources of equal variance would spread the measure as widely: 4 for four
equal parts, 1 when a single one makes all of it. It shows how concentrated the variance is. A high
count does not prove that the result is normal.

## Means that drift

A tool wears and a machine is set up again, so the mean of a long run is not where a sample put it.
`drift` on a normal process, known or assumed from the limits, says how far the mean may move to each
side, in mm. Nobody knows how often it is where, so drifts add up in full, as in the worst case, and
only the spreads add up statistically.

A drift of ±0.1 mm on the insert widens the gap's 3σ range from -0.1…0.9 to -0.2…1.0 mm. The share below
0 rises from 0.8 % to at most 3.6 %: each side is counted with every mean at its worse end, and
`outside_ppm` with the means at one end at a time. Both parts are normal, so more cannot fail; beside a
uniform or triangular process the numbers are an estimate. `drift` in the reply is the drifts' part of
the `mean`.

`shift_share` on `from_limits` is for a drift that is not known in mm. It gives the mean a share of half
the limits' width, 0 to 1, and leaves only the rest to the spread. With the same share on both parts,
the gap reaches this far to each side of 0.4 mm:

| `shift_share` | drift | 3σ | together |
|---|---|---|---|
| 0 | 0 | 0.5 mm | 0.5 mm |
| 0.5 | 0.35 mm | 0.25 mm | 0.6 mm |
| 1 | 0.7 mm | 0 | 0.7 mm, the worst case |

To see where the 0.6 mm comes from, set `default_process` in the example to
`{"from_limits": {"shift_share": 0.5}}`. The gap's `prediction` gives the following values in mm.

- `drift_contributions` lists the housing (`half_width` 0.15) and insert (0.20). Each entry names
  the `variable` in `contributions`. Add its signed factors first. Multiply the absolute value of
  that sum by the variable's drift. A variable that cancels has no entry. The list is absent
  when no drift moves the gap.
- The two half widths add to `drift` 0.35. This is already in `mean`, from 0.05 to 0.75. A size
  in `limits_only` also moves the mean by its full range and contributes no drift or variance.
- `residual_half_width` is three standard deviations about a given mean. Here the remaining
  independent spreads give √(0.15² + 0.20²) = 0.25. With shared effects this uses the combined
  standard deviation. The gap's `range` runs from 0.05 − 0.25 to 0.75 + 0.25, or −0.20 to 1.00.
  Bounded processes can cap the range before it reaches three standard deviations. If the
  uncapped half width overflows, only that field is omitted.

Known production has a spread of its own, which the limits do not divide; give `drift` there. A
`std_dev` measured over a long run already contains the drift, so give none beside it.
`tolerance.study.simulate` refuses a drifting mean; give a `mean_offset` to try one.

## A planning factor

`planning_factor` (1 to 10) is a margin from experience, not a statement about parts. It adds a
`planning` range to each measure with a prediction, that many times 3σ beyond the mean. For the gap, a
factor of 1.5 turns 0.5 mm into an `allowance` of 0.75 mm, from -0.35 to 1.15 mm. That is wider than the
worst case of -0.3 to 1.1 mm, so `wider_than_worst_case` is true. The worst case is then the better
number, as long as the parts keep to their limits. It does not bound the parts that `outside_limits`
counts: with limits of ±0.01 mm and a standard deviation of 0.02 mm, 62 % are outside. No failure rate
reads the factor, and it does not widen a drift.

With the 0.5 shift share above, the same factor of 1.5 gives a `planning.allowance` of
1.5 × 0.25 = 0.375 mm per side. Of this, only 0.375 − 0.25 = 0.125 mm is extra
(`planning.extra_allowance`). Apply the 0.375 mm once to the ends of the mean range.
The planning range is −0.325 to 1.125 mm. The predicted failure rates stay the same.

## Simulating assemblies

`tolerance.study.simulate` takes the same `definition`, draws parts from their processes, builds all
measures from the same parts and counts how the attempts end. A variable they use cannot be
`limits_only`. `trials` is 10,000 by default and at most 500,000.

The same `seed` (default 42) gives the same counts. The random values belong to the variable's id, so
reordering or renaming the variables or adding one changes no part that is drawn. `draw_number` chooses
other values for a variable.

An attempt ends in one of four ways, counted apart:

- **`good`**: built, and within the requirement.
- **`outside`**: built, and `below` or `above` it.
- **`not_assembled`**: the parts do not go together.
- **`unsolved`**: the calculation found no answer, so nobody knows whether the attempt is good.

A sum always has an answer, so with `linear` equations the last two stay 0. Unsolved attempts make the
yield a range: of 100 attempts with 90 good, 5 outside, 3 not assembled and 2 unsolved, between 90 % and
92 % are good. `assembly` counts whole assemblies: one that fails two measures counts once.

No failure among 10,000 attempts does not prove that none ever fails. `failed_ppm_at_least` and
`failed_ppm_at_most` are the range of failure rates that the counts leave possible, with a `confidence` of
0.95 by default and at least 0.8. 81 failures in 10,000 mean 0.64 % to 1.01 %. With none, the rate can still
be 299.5 in a million. The upper end then has the whole confidence (`one_sided`); otherwise the two ends share
the doubt. Because this is chosen after counting, the range holds the true rate a little less often than the
confidence says: with a true rate of 300 in a million, 10,000 attempts and 0.95, in 93.8 % of runs.

The range covers chance only, not a wrong process. `min` and `max` are the values seen and no limits.

A cancelled run ends with an error and has no counts.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.

## Compare a clearance in Measure

Open **Tolerance budget** in Measure. Enter two nominal lengths and their symmetric
half widths. This manual case checks A − B ≥ 0 mm. For example, enter 30 mm and
29.6 mm with half widths 0.3 mm and 0.4 mm. Evaluate and keep the result as a
reference. Choose a bounded shift for each row and enter 0.5 for each fraction.
The reference stays at ±0.5 mm around 0.4 mm. The new prediction reaches ±0.6 mm.
The arithmetic half width stays 0.7 mm. Choosing **Limits only** for A with a normal B
also gives ±0.7 mm at this coverage. Only B contributes variance in that case.

The planning factor is optional. Give a reason when entering it in the form, for
example a Bender-style 1.5 margin during tooling trials. A command may omit
`definition.planning_reason` for compatibility. The reply then describes a
user-selected residual margin. A reason alone, blank text, control characters or
more than 200 characters are refused.

For other signed equations paste the JSON **definition** alone in the study field.
This replaces the manual inputs for that calculation. The copy button on each case
exports its request, result, model revision, units and method as JSON. Replay the
request with the same design parameters. Check the measure ids, signs, units and
requirements before comparing. The dialog discards the current result on an input
edit and both cases on a design change or close. It saves nothing in the drawing.

### Choose how the centre moves

- A normal process assumed from limits starts at their midpoint. `sigma_level`
  converts the remaining half width to σ. The reported coverage stays at 3σ.
- Set a variable's `centre` to `long_term_low` or `long_term_high` to study a
  fixed displacement of −1.5σ or +1.5σ from the midpoint. This convention is a
  scenario, separate from a 1.5 planning factor. It requires a normal process
  without bounded drift or an existing offset.
- For a normal standard deviation measured over the whole run, declare
  `"centre":"overall"`. A measured mean offset is allowed. Further drift is refused.
- For random motion, mark a named shared effect as `"random_drift":true`.
  Each name denotes one independent centred normal source included in the stated
  marginal spreads. One affected variable models independent drift. For dependence
  use one name with multiple signed loadings. Do not combine a tagged source with
  another centre assumption or a bounded shift on the same variable.

For example, add this field to the definition of the original gap with fixed means.

```json
{"shared_effects": [{
  "name": "Batch", "std_dev": "0.1 mm", "random_drift": true,
  "acts_on": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": 1}]
}]}
```

The covariance is +0.01 mm². The common part cancels in the difference.
Its 3σ half width is √(0.3² + 0.4² − 2 × 0.3²) = √0.07 mm.
Changing the second loading to −1 gives √0.43 mm. Compare `prediction.std_dev`
with `independent_std_dev` at the same marginal spreads. Only the former
enters the prediction. The latter is omitted if there are no shared sources or
the reference cannot be represented.

With `shared_sources`, the shares and effective count refer to independent residuals
and named sources. For independent input variances after weighting by the equation,
the count is (Σvᵢ)² / Σvᵢ². The first largest nonzero share appears in `dominant`.
Zero variance omits both diagnostics. Even four equal contributors establish
nothing about normality. Read `prediction.basis` even without a requirement.
Normal tails may leave the drawing limits. An upper bound uses adverse centres,
and an estimate for another shape can err in either direction.
