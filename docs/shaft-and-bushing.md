# Shafts, bushings and bearings

`inspect.shaft_and_bushing` works out what loads do to a round shaft on two supports, to a plain
bushing and to ball and roller bearings. It needs no geometry, so it can size a shaft before there
is one, and it can measure the sizes once there is. It changes nothing in the design.

```json
{
  "shaft": {
    "diameter": 20,
    "supports": [0, 200],
    "load": [{"at": 100, "force": "1 kN"}, {"at": 220, "axial": "-500 N"}],
    "axial_support": "first",
    "torque": "50 N m",
    "elastic_modulus": "210 GPa",
    "allowable_stress": "120 MPa",
    "allowable_deflection": 0.2
  },
  "bushing": {
    "force": 500,
    "diameter": {"body": "Shaft", "face": 1},
    "length": 25,
    "speed": "1500 rpm",
    "allowable_pressure": "10 MPa"
  },
  "bearings": [
    {"support": "first", "kind": "ball", "x": 0.5, "y": 2, "rating": "10 kN", "speed": "1500 rpm"}
  ]
}
```

The factors and the rating in it are examples; take yours from the supplier's catalogue.

## Where values come from

- `diameter`, `bore` and `length` are a length, or `{body, face}` of a cylindrical face. The
  face is its index or name in `model.faces`; the name stays the same when other faces come and
  go. The diameter and the length along the axis are read exactly, not off the display mesh.
- `supports` and `at` are places along the shaft, from any zero on its axis.
- `load` is one load or a list of up to 100. Each has a `force` across the shaft, a `moment` that
  bends it, an `axial` force along it, or several of them. All act in one plane through the axis.
  A positive moment turns the shaft the way a positive force a little farther along and as large a
  negative one a little before it do. A positive axial force points towards greater places.
- `sections` describe a shaft with shoulders, in place of `diameter` and `bore`: each with a
  `length`, a `diameter` and perhaps a `bore`, end to end from `sections_from` (default 0).
- A length is a number in the design's unit or an expression such as `"shaft_d / 2"`. A force is
  a number of N, a torque or moment of N·m, a stress, pressure or modulus of MPa, a speed of rpm,
  or text with another unit (`"5 kN"`, `"500 N mm"`, `"10 ksi"`, `"25 rev/s"`). A small angle is a
  number of mrad (or `"0.1 deg"`), a coefficient of thermal expansion of 1/K (or `"12 ppm/K"`), a
  rise in temperature of K, a viscosity of mPa·s (or `"0.05 Pa·s"`).

`inputs` in the reply lists every value used, with its unit and whether it was `typed`,
`measured`, and on which face, or `calculated`, and from which result.

## Results

The formulas take lengths in mm, forces in N, moments and torques in N·m and speeds in rpm, as
`inputs` lists them. The factors of 1000 turn N·m into N·mm and back (1 N·m = 1000 N·mm), and
1 MPa is 1 N/mm².

### Shaft

| Result | Unit | Formula |
|---|---|---|
| `reactions` of supports *A* and *B* | N | `ΣF·(B − at)/(B − A) − 1000·ΣM/(B − A)` and `ΣF·(at − A)/(B − A) + 1000·ΣM/(B − A)` |
| `reactions[].axial_n` | N | `−Σaxial` on `axial_support`, 0 on the other |
| `max_bending_moment_nm` | N·m | the greatest moment along the shaft. One load between the supports: `F·a·b/(a + b)/1000` at the load, *a* and *b* its distances to them. One beyond a support: `−F·c/1000` at that support, *c* its distance to it |
| `second_moment_mm4` | mm⁴ | `I = π(D⁴ − d⁴)/64` |
| `bending_stress_mpa` | MPa | the greatest `σ = 1000·\|M\|·(D/2)/I` |
| `axial_stress_mpa` | MPa | the greatest `σ = \|N\|/A`, `A = π(D² − d²)/4` |
| `torsion_stress_mpa` | MPa | the greatest `τ = 1000·\|T\|·(D/2)/(2I)` |
| `equivalent_stress_mpa` | MPa | the greatest `√(σ² + 3τ²)`, von Mises, or `√(σ² + 4τ²)`, Tresca, as `hypothesis` says; σ is the bending and the axial stress of one place together, `critical_at_mm` that place |
| `max_deflection_mm`, `deflections` | mm | `v″ = −1000·M/(E·I)`, integrated piece by piece with `v = 0` in both supports |
| `reactions[].tilt_mrad`, `max_tilt_mrad` | mrad | `1000·v′` in the supports |

By hand: 1000 N in the middle of 200 mm is `1000·100·100/200/1000` = 50 N·m, and on a 20 mm shaft
`1000·50·10/7854` = 63.7 MPa. With 210 GPa it bends out `F·l³/(48·E·I)` = 0.101 mm in the middle
and leans `1000·F·l²/(16·E·I)` = 1.52 mrad in its supports.

A reaction is positive when it pushes against a positive load, the deflection when it goes the way
a positive load pushes. Turn all loads round and every reaction, the moment and the deflection
change their sign.

When the axial forces don't add up to 0, one support has to hold the shaft along its axis, and
`axial_support` has to say which. Without it there is no axial and no equivalent stress. The
deflection needs `elastic_modulus`. A shaft with shoulders bends by the stiffness of each section;
it has to reach over both supports and every load.

### Bushing

| Result | Unit | Formula |
|---|---|---|
| `projected_area_mm2` | mm² | `diameter·length` |
| `pressure_mpa` | MPa | `\|F\|/(diameter·length)` |
| `sliding_speed_m_s` | m/s | `π·diameter·\|speed\|/60000`: 1000 mm in a metre, 60 s in a minute |
| `running_hours` | h | `revolutions/(60·\|speed\|)` |
| `clearance_mm` | mm | `bore − shaft`, on the diameter |
| `running_clearance_mm` | mm | `bore·(1 + α·ΔT) − shaft·(1 + α·ΔT)`, each with its own α and ΔT |
| `off_centre`, `least_film_mm` | 1, mm | the solution for a short bushing, below |

By hand: at 3000 rpm a 20 mm shaft slides at `π·20·3000/60000` = 3.14 m/s in its bushing. 50 K
more make 20 mm of steel with 12 ppm/K 0.012 mm larger.

`clearance` takes the diameters of the bore and the shaft, and for each how much warmer it is in use
than where its diameter holds. Give a rise of 0 for a part that stays as it is. Both grow freely in
this formula: a housing that holds a pressed-in bushing makes the bore grow less.

`film` works out the oil film for one case only: a bushing no longer than half its diameter, full
of oil of the given viscosity, with a steady load and a shaft that turns and doesn't tilt. The oil
then leaves at the ends and hardly flows round, and the Reynolds equation has a closed solution.
With `μ` the viscosity, `U` the sliding speed, `l` the length, `c` half the running clearance and
`e` = `off_centre` (0 in the middle, 1 at the wall), the film carries

```text
F = μ·U·l³/(4·c²) · e/(1 − e²)² · √(16·e² + π²·(1 − e²))
```

and is `c·(1 − e)` thick where it is thinnest. Checked against a solution of the whole equation,
this is up to a fifth too thick within `l/diameter` 0.5 and `e` 0.7, so `least_film_mm` is what is
left after dividing by 1.2. Beyond those two limits no film is named, and `not_calculated` says why.
How thick the film has to be for the roughness of both surfaces is yours to give as `film.required`.

### Bearings

| Result | Unit | Formula |
|---|---|---|
| `equivalent_load_n` | N | `P = x·\|radial\| + y·\|axial\|`, never less than `\|radial\|` |
| `basic_life_mrev` | 10⁶ revolutions | `(rating/P)³` for balls, `(rating/P)^(10/3)` for rollers |
| `adjusted_life_mrev` | 10⁶ revolutions | the basic life times `reliability_factor` and `condition_factor` |
| `basic_life_h`, `adjusted_life_h` | h | `10⁶·life/(60·\|speed\|)` |

By hand: a rating of 10 kN over 1 kN is 10, so a ball bearing lasts 1000 million revolutions, at
1000 rpm 16 667 h.

With `support` a bearing takes its loads from the shaft's reaction there, unless the call gives
them. `x`, `y`, the rating and both life factors are the supplier's for your bearing and load, and
none has a default. Only a bearing with an axial load of 0 needs no `x` and `y`. Without a rating
there is no life, and the reply says so. The basic life is what nine in ten such bearings reach; the
adjusted life is a second result, not a replacement.

### What is missing

What a value is missing for is left out and named in `not_calculated`. A torque or a load that
is not given is not taken as 0: give 0 when there is none. Without `revolutions` there are no
running hours, and none at a speed of 0 either, since no time gives any revolutions.

## Allowable and required values

`checks` compares the equivalent stress, the deflection, the lean in the supports, the pressure and
the sliding speed with the allowable values you give, and the running clearance, the film and a
bearing's hours with the required ones. They are yours, with your safety factor in them; SolidCraft
doesn't suggest any. Without one the check is `not_checked` and says so. `status` is the worst of
them: `over_allowable`, `under_required`, `not_checked` or `within_allowable`. A bearing with a life
factor is held to its adjusted life.

`within_allowable` answers that one question only. `not_checked` lists what the calculation
doesn't look at, among it notches, fatigue, buckling, wear, a bearing's static rating and the push
that angular contact and tapered roller bearings put on each other. A turning shaft usually breaks
from fatigue at a shoulder or groove, well below its static limit.

## After the model changes

Send the `basis` of an earlier reply as `previous`. `outdated` is true when a value it was worked
out from has changed since, in the call or on the measured faces, or a choice such as `hypothesis`
or `kind`. Typed values count to their last digit, measured ones to ten digits. Nothing is saved in
the design.

Send a STEP file with `pmi: true` and it carries the design's own diameter and length dimensions. A
check on the part read back gives the same `basis`. The dimensions themselves are listed in
`pmi.not_read` when the file is brought in; they are not made into annotations yet.
