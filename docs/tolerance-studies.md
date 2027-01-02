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
