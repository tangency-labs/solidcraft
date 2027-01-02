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

`processes` in the reply lists what was used for each variable and its `source`: the variable, its part,
the study or the default. A normal process also makes parts outside its limits. `outside_limits` states how many;
they are not cut off.

A measure's `prediction` is what these processes are expected to give. In the example, the gap's standard
deviation is √(0.1² + 0.1333²) = 0.166667 mm, so 99.73 % of the gaps lie within three of them, from -0.1 to
0.9 mm. The insert makes 64 % of the variance and the housing 36 %. About 8,198 of a million gaps are below
0 and 159 above 1 mm.

A `limits_only` variable moves the `mean` by its whole range. Each number of `expected_outside` is then
taken at the worst mean for it, so `outside_ppm` may be less than the two sides added up.

For one measured contribution the failure fractions count the finite population exactly,
including when other terms cancel or add a fixed offset.
For other sums, `all_normal: false` flags a possible approximation. With `limits_only` variables or drift they are an
upper bound, as long as every other variable is normal. A uniform or triangular process makes them an
estimate, also together with `limits_only` variables or drift: more parts can fail than they say.

The variables are taken as independent of each other unless `shared_effects` says otherwise.

## Preview measured sizes

To check a column before choosing a process, add `measurement_preview` alongside `definition` in
`tolerance.study.evaluate`. The following example uses the insert from the study above.

```json
{
  "measurement_preview": {
    "variable": "insert",
    "column": "offset",
    "unit": "um",
    "kind": "deviation",
    "source": "inserts.csv",
    "csv": "part,offset\nA,-10\nB,missing\nC,10"
  }
}
```

Use the variable's id. With `deviation`, the command adds each signed reading to the evaluated
nominal size. With `size`, each reading is an absolute size. Give one length unit for the column
and plain numbers with a decimal point where needed. The optional source label has no folder.
The command reads only the supplied text.

The reply's `measurement_preview` repeats the column settings and source. Here `accepted` lists
lines 2 and 4 with `size_mm` of 29.59 and 29.61. The `rejected` list names line 3 and explains
why. Each accepted row counts once, including repeats and sizes outside the drawing limits.

- `count` is 2 and `mean_mm` is 29.6.
- `population_variance_mm2` divides the sum of squared differences from the mean by the count,
  giving 0.0001 mm² for these two parts.
- `sample_variance_mm2` divides by one less than the count, giving 0.0002 mm². For a single
  reading this estimate is absent and the population variance is zero.

Use a header with a unique heading for the selected column and one record per line. Commas
or semicolons separate fields. Quote a field containing a separator and double an internal quote.
The limits are 256 KiB of text, 128 columns and 4096 data rows. A wrong field count or an unreadable
number excludes that row. Broken quotes, a multiline field or no usable readings stop the preview.

The preview fits no distribution and saves no data. Drawing limits, process choices, predictions
and simulation inputs stay the same. Omit the request field to omit the preview from the reply.

## Select production and run a measured study

Use one process per physical variable. A variable can refer to a named part via `"part": "shaft"`.
Set `definition.parts` to an array such as
`[{"id":"shaft","process":{"normal":{"cp":1.33,"mean_offset":"-0.01 mm"}}}]`.
A variable's own choice wins, followed by its part, the study and the original default.
Exact rows inherit no process. Look at `processes[].source` to see which choice took effect.

For a turned diameter with bilateral limits of 9.7 and 10.3 mm, Cp 1 gives
σ = (10.3 − 9.7) / 6 = 0.1 mm. The assumed centre is the midpoint of the two limits,
including for asymmetric deviations. A +0.1 mm offset reduces the implied Cpk to 2/3.
It is the smaller distance from the mean to either limit divided by 3σ, at zero drift.
It is omitted for zero spread. Supply both limits for Cp. An open requirement on a
closing dimension supplies no process width.

Treat these as suggestions when picking a process. For a turned size consider a normal
with measured spread, for a bought shim a bounded uniform, and for a coating a measured
series or a triangle with a known mode. A statistical tolerance mark calls for a review
of production evidence. It chooses no distribution.

1. Paste the column or read the CSV file as text in the client. Check the preview above.
2. Copy the complete preview input into the variable's `process.production.empirical`.
   Use `fit_normal` instead only to request a normal fit. Both require the variable's own id.
3. Send this example to `tolerance.study.simulate`. For `tolerance.study.evaluate`, send
   only the `definition` field. Save the whole simulation request as JSON for replay.

```json
{
  "definition": {
    "variables": [{
      "id": "d", "nominal": {"expression": "10 mm"},
      "limits": {"sizes": {"lower": "9.7 mm", "upper": "10.3 mm"}},
      "process": {"production": {"empirical": {
        "variable": "d", "csv": "size\n9\n10\n11", "column": "size",
        "unit": "mm", "kind": "size", "source": "Run 7.csv"
      }}}
    }],
    "measures": [{"id": "size", "equation": {"linear": [{"variable": "d", "factor": 1}]},
                  "requirement": {"lower": "9.7 mm", "upper": "10.3 mm"}}]
  },
  "trials": 4096,
  "seed": 586
}
```

The empirical mean is 10 mm and the variance is 2/3 mm². Every draw selects one accepted row
with equal probability, with replacement. A fit uses the sample variance (1 mm²), requires
at least two readings and reports the standard error of its mean, here 1/√3 mm assuming
independent readings. It can generate sizes beyond the observed range. `production.observations`
retains accepted values, rejected rows and provenance. The request embeds the original
source text. A saved request needs no path or external data file. For deviations depending on
a design parameter, preserve the design revision as well.

Each process with a distribution reports `production.support` (an omitted side is open),
the 5th, 50th and 95th percentiles and a small `plot`. Its bars and masses use the same
16 equal-width bins, closed on the right, with both tails included in the outer bins.
An unbounded side uses the 0.1 or 99.9 percentile for the display range, extended to
include all observations. A point has a single bin. For a fit, compare `actual_bars` with
`bars` on their common scale. The standard error describes sampling variation in the mean.
It excludes instrument uncertainty and any bias from the selection of parts.

### Other choices under process.production

Use one key with the following fields. Sizes are length expressions. For instance,
`{"triangle":{"lower":"9 mm","mode":"9.5 mm","upper":"11 mm"}}` has its peak left of centre.

| Key | Parameters and meaning |
| --- | --- |
| `triangle` | `lower`, `mode`, `upper` in order, including either endpoint |
| `trapezoid` | `lower`, `upper`, `plateau` as a fraction of width from 0 (triangle) to 1 (uniform) |
| `beta` | `lower`, `upper`, `alpha` and `beta` each from 0.5 to 100 |
| `half_cosine` | `lower`, `upper`. Density π cos(πx/2)/4 on normalized [−1, 1] |
| `semi_ellipse` | `lower`, `upper`. Density 2√(1 − x²)/π on normalized [−1, 1] |
| `histogram` | Increasing `breaks` and one fewer nonnegative `weights`, up to 4096 intervals |
| `folded_normal` | Absolute normal with `component_mean` and `component_std_dev` |
| `rayleigh` | Magnitude of two independent centred normal components with equal `component_std_dev` |
| `inspected_normal` | `mean`, `std_dev`, `lower`, `upper`. Only parts passing this separate interval enter production |

For a histogram the weight of an interval divided by the positive total weight gives its
probability. Within it the density is constant, equal to that probability divided by its
width. A zero weight leaves a hole. Enter historical assumptions explicitly. DIN 7186
has been withdrawn. For inspection, the accepted normal is renormalized over the interval.
An empty selection or an interval too small to resolve is refused.

Set the variable's `quantity` to `magnitude` for folded normal or Rayleigh. It requires
nonnegative drawing limits and production support. The default `signed` describes a scalar
along an axis. A joint position zone needs both coordinates and cannot be supplied here.

### Preserve realized assembly membership

Use a **single signed clearance variable** with its original design limits and one term with
factor 1. Set the closing requirement's lower limit to zero. This represents bore minus pin
measured on each realized assembly. Avoid including the same two dimensions a second time.
Pass this input as `mating_preview` alongside the definition to audit the links first.
Then place the same object under the clearance variable's `process.production.mating`.

```json
{
  "policy":"paired", "operation":"finish", "revision":"R", "unit":"mm",
  "links":[{"assembly":"A","bore":"b1","pin":"p1"},{"assembly":"B","bore":"b2","pin":"p2"}],
  "bores":{"column":"size","csv":"report,acquisition,assembly,component,operation,revision,size\nr1,1,A,b1,finish,R,20.010\nr1,2,B,b2,finish,R,20.050"},
  "pins":{"column":"size","csv":"report,acquisition,assembly,component,operation,revision,size\nr2,2,B,p2,finish,R,20.040\nr2,1,A,p1,finish,R,20.000"}
}
```

The links record actual membership independently of any subgroup or row ordering. Use
absolute values in the stated unit. Each side can also be an array of records with the same
identity fields and a numeric `value`. Supply 1 to 64 distinct assemblies and up to 4096
readings per side. The report and acquisition ids identify a reading on that side. A replay
has no additional weight, a conflicting replay is refused. For repeats the lexicographically
first report and acquisition id at the requested revision and operation wins. Keep all
records in the portable request. Pairs and exclusions identify readings as `report/acquisition`.
Within each id, `%` is written as `%25` and `/` as `%2F`. Exclusions name the other readings,
including unlinked components and readings without a partner, and incomplete assemblies.

For `paired`, each eligible assembly has one vote. One draw selects one complete clearance.
Here both keys give +0.010 mm. With `independent` the same complete population yields four
equally weighted matings. One gives −0.030 mm and the mean remains +0.010 mm. The reported
`population.interference` is exactly 0.25. Swapping the pin references in the links shows
−0.030 and +0.050 mm in the preview with broken membership and zero weight. No eligible
pair means no interference estimate and no simulation. A missing pin never triggers
independent sampling. Reopen the saved request with the same seed and compare
`production.population.pairs` by assembly, component and acquisition. These finite counts
say nothing about future production.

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

## Refusals

A refusal names the row, counted from 1, or the measure:
``measure `Assembly gap`, row 2: variable `insrt` is not defined in this study``. An unknown field is
refused, so that a misspelt limit cannot pass for a met one.

[`inspect.tolerance_stack`](tolerance-stacks.md) remains for chains with statistics and links to drawing
dimensions. It calls parts that can just touch binding, where a study calls them at the limit.
