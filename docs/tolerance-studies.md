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

`all_normal: false` says that the numbers are not exact. With `limits_only` variables they are an upper
bound, as long as every other variable is normal. A uniform or triangular process makes them an estimate,
also together with `limits_only` variables: more parts can fail than they say.

Without shared effects or a correlation table the study assumes independent processes. The
root-sum-square estimate then has no covariance terms. It can overestimate the spread of a
difference and underestimate that of a sum when the parts move together.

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

## Using measured correlations

If measurements show that two dimensions vary together, supply one `correlation` table in the
definition. Both commands return the table with its source. For the two seats above the input is

```json
"correlation": {
  "source": "Paired measurements from fixture 1",
  "variables": ["seat_a", "seat_b"],
  "matrix": [[1, 0.5], [0.5, 1]]
}
```

Rows and columns follow the same list of 2 to 256 distinct variable ids. Use a separate id for
each part, even if two parts have the same nominal size. Each member needs a normal process with
positive standard deviation. Variables outside the group remain independent. Choose either this
table or `shared_effects` for one study, since both describe variation already in the spreads.

The entries are dimensionless Pearson correlations of sizes in the same assembly. The matrix must
be square and exactly symmetric, with a diagonal of ones and finite entries from −1 to 1.
The pivoted Cholesky check accepts positive semidefinite matrices, including singular ones.
For n rows the factorization allows roundoff of 64 n times double precision epsilon (2⁻⁵²),
up to twice that in the final remainder. For example, two sizes can move in perfect unison.
Three sizes cannot each have a correlation of −0.9 with both others.

For a linear measure using the table, `prediction.variance_terms` lists (aᵢ σᵢ)² for each
factor aᵢ and standard deviation σᵢ, then one signed term 2 aᵢ aⱼ σᵢ σⱼ ρᵢⱼ per correlated pair.
The two seats contribute 0.0004 and 0.0001 mm². Their pair contributes −0.0002 mm² to A − B
and +0.0002 mm² to A + B. The total comes from the factorization to avoid subtracting nearly
equal terms. The pair belongs to both sizes, so `variance_shares` stays empty for these measures.
A reply can report up to 65,536 terms across all measures. Split larger requests by measure.
Neither the worst case nor the requirement check uses the table.

The simulation draws one joint normal vector per attempt and uses it for all measures.
It orders the table by the variables' draw numbers, derived from their ids by default.
Reordering the variables or permuting the table's ids and both axes together preserves a seeded run.

## Simulating assemblies

`tolerance.study.simulate` takes the same `definition`, draws parts from their processes, builds all
measures from the same parts and counts how the attempts end. A variable they use cannot be
`limits_only`. `trials` is 10,000 by default and at most 500,000.

Repeating a study with the same `seed` (default 42) gives the same counts. Each variable's id sets
its `draw_number` unless you supply one. Keep the draw numbers and the correlation table unchanged
to compare runs on the same sampled parts. You can rename a variable without changing its id or
add a variable outside the table. Adding a member to the table can change the samples for existing
members, even if every correlation with the new member is zero.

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
