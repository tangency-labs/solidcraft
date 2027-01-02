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

`all_normal: false` says that the numbers are not exact. With `limits_only` variables or drift they are an
upper bound, as long as every other variable is normal. A uniform or triangular process makes them an
estimate, also together with `limits_only` variables or drift: more parts can fail than they say.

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

A linear equation has no physical assembly constraint. A result outside finite precision counts
as `unsolved`. With 90 good, 5 outside, 3 not assembled and 2 unsolved in 100 attempts, the overall
yield lies between 90% and 92% before sampling uncertainty. A build that misses two requirements
counts once in `assembly.failed`. Physical non-assembly takes priority over a missed limit. Either
establishes a failure even if another measure was unsolved.

Read the counts for the whole assembly in `assembly` and for each measure in `measures[].counts`.
The same attempt can have a known outcome for one measure and no answer for another.

| What the reply reports | Which attempts it uses | Count in the example above |
|---|---|---|
| Overall yield, failure rates and confidence limits on failure | `attempts`, including unsolved attempts | 100 |
| `good_percent_of_solved` | `solved`, including physical failures to assemble | 98 |
| A measure's mean, standard deviation, extrema and percentiles | `measures[].value_count`, the good and outside values for that measure | 95 |

For a single measure with these counts, 90 of 98 solved attempts passed. Only 95 gave a value.
Between 8 and 10 of the 100 attempts failed, depending on how the two unsolved attempts ended.
With no solved attempts, `good_percent_of_solved` is absent. With no values, `value_count`
is zero and `values` is absent. Each set of counts repeats the run's `confidence` beside its own
failure limits and `one_sided` flag.

No failure among 10,000 attempts does not prove that none ever fails. `failed_ppm_at_least` and
`failed_ppm_at_most` are the range of failure rates that the counts leave possible, with a `confidence` of
0.95 by default and at least 0.8. 81 failures in 10,000 mean 0.64 % to 1.01 %. With none, the rate can still
be 299.5 in a million. With no certain failure, the lower limit is zero. If every attempt could have
failed, the upper limit is a million. In either case `one_sided` is true. Otherwise the two tails
share the remaining probability equally. Choosing the tails after counting can reduce coverage.
With 10,000 attempts and `confidence` 0.95, a true rate of 300 in a million falls inside the range
in 93.8% of runs.

Choose a tail convention before the experiment. `upper_one_sided_ppm` gives the exact upper
binomial limit. `two_sided_lower_ppm` and `two_sided_upper_ppm` split the tail probability
equally, including at zero failures. For zero in 10,000, the 95% upper limits are 299.53 ppm
and 368.82 ppm respectively. The lower bound counts only certain failures, and the upper
includes every unresolved build.

The limits describe sampling uncertainty for independent, identically distributed attempts
with a budget fixed in advance. They exclude errors in the model and process assumptions.
Stopping on a favourable count invalidates the fixed-sample interpretation. `min`, `max` and
the interpolated percentiles describe observed values. Use the arithmetic study for limits.

### Running in batches

Keep the original definition with the result. The report records the effective processes, draw
numbers in variable order, shared effects, unit, seed, generator, trial budget, solver revision
and reduction order. `trials` is the requested budget. Each `attempted` build is counted in
`completed` once its outcome is classified, including an unsolved outcome.

By default a single call returns the complete report, including on the desktop window and
the web. A stop from the host returns a cancellation error without a report.

To receive intermediate results, choose one start option.

- `"progress": true` starts a background worker on native platforms. On the web it advances a
  cooperative slice on each call.
- `"batch": 100` advances up to 100 attempts per cooperative call on any platform. The work per
  call is also capped for expensive studies.

While `status` is `running`, repeat the study inputs with the latest `resume` token in the same
session. Omit `progress` when resuming. Only cooperative runs accept a new `batch` size from
1 to 1024. Return to the event loop between calls. Each reply reports new and cumulative
outcomes. After sampling, each cooperative call reduces one measure. Wait for `complete`
even when all attempts have been counted.

To discard an unfinished run, send the same inputs with `resume` and `"cancel": true`.
Omit both start options. If the last reply was lost, omit `resume` too. A stale token is rejected.
The `cancelled` reply counts discarded attempts and gives no verdict. You can then start a new run.
Closing the session drops the run. There is no on-disk checkpoint.

Each session holds at most one pending run. Changing the definition, resolved inputs, trial budget, seed or
confidence on continuation invalidates it. A token can only advance its own run once.

The final `convergence` entries are cumulative assembly counts at up to 16 fixed checkpoints.
Compare the shares using each entry's `attempts`. These observations supply no interim confidence
claim. The random stream and the final counts, moments and quantiles are independent of batch
boundaries. The existing caps of 500,000 attempts, two billion work steps and eight million
retained values still apply. The last cap allows at most 64 MB of sample values for exact
quantiles, plus bounded working storage.

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
