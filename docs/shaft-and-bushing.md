# Shafts and bushings

`inspect.shaft_and_bushing` works out what a load does to a round shaft on two supports and to
a plain bushing. It needs no geometry, so it can size a shaft before there is one, and it can
measure the sizes once there is. It changes nothing in the design.

```json
{
  "shaft": {
    "diameter": 20,
    "supports": [0, 200],
    "load": {"at": 100, "force": "1 kN"},
    "torque": "50 N m",
    "allowable_stress": "120 MPa"
  },
  "bushing": {
    "force": 500,
    "diameter": {"body": "Shaft", "face": 1},
    "length": 25,
    "speed": "1500 rpm",
    "allowable_pressure": "10 MPa"
  }
}
```

## Where values come from

- `diameter`, `bore` and `length` are a length, or `{body, face}` of a cylindrical face. The
  face is its index or name in `model.faces`; the name stays the same when other faces come and
  go. The diameter and the length along the axis are read exactly, not off the display mesh.
- `supports` and `at` are places along the shaft, from any zero on its axis.
- A length is a number in the design's unit or an expression such as `"shaft_d / 2"`. A force is
  a number of N, a torque of N·m, a stress or pressure of MPa, a speed of rpm, or text with
  another unit (`"5 kN"`, `"500 N mm"`, `"10 ksi"`, `"25 rev/s"`).

`inputs` in the reply lists every value used, with its unit and whether it was `typed` or
`measured`, and on which face.

## Results

The formulas take lengths in mm, forces in N, moments and torques in N·m and speeds in rpm, as
`inputs` lists them. The factors of 1000 turn N·m into N·mm and back (1 N·m = 1000 N·mm), and
1 MPa is 1 N/mm².

| Result | Unit | Formula |
|---|---|---|
| `reactions` of supports *A* and *B* | N | `F·(B − at)/(B − A)` and `F·(at − A)/(B − A)` |
| `max_bending_moment_nm`, load between the supports | N·m | `F·a·b/(a + b)/1000` at the load, *a* and *b* its distances to them |
| `max_bending_moment_nm`, load beyond a support | N·m | `−F·c/1000` at that support, *c* its distance to it |
| `second_moment_mm4` | mm⁴ | `I = π(D⁴ − d⁴)/64` |
| `bending_stress_mpa` | MPa | `σ = 1000·\|M\|·(D/2)/I` |
| `torsion_stress_mpa` | MPa | `τ = 1000·\|T\|·(D/2)/(2I)` |
| `equivalent_stress_mpa` | MPa | `√(σ² + 3τ²)`, von Mises, or `√(σ² + 4τ²)`, Tresca, as `hypothesis` says |
| `projected_area_mm2` | mm² | `diameter·length` |
| `pressure_mpa` | MPa | `\|F\|/(diameter·length)` |
| `sliding_speed_m_s` | m/s | `π·diameter·\|speed\|/60000`: 1000 mm in a metre, 60 s in a minute |
| `running_hours` | h | `revolutions/(60·\|speed\|)` |

By hand: 1000 N in the middle of 200 mm is `1000·100·100/200/1000` = 50 N·m, and
on a 20 mm shaft `1000·50·10/7854` = 63.7 MPa. At 3000 rpm it slides at `π·20·3000/60000` =
3.14 m/s in its bushing.

A reaction is positive when it pushes against a positive load. Turn the load round and every
reaction and the moment change their sign. The sliding speed and the running hours are the same
either way round.

What a value is missing for is left out and named in `not_calculated`. A torque or a load that
is not given is not taken as 0: give 0 when there is none. Without `revolutions` there are no
running hours, and none at a speed of 0 either, since no time gives any revolutions.

## Allowable values

`checks` compares the equivalent stress, the pressure and the sliding speed with the allowable
values you give. They are yours, with your safety factor in them; SolidCraft doesn't suggest any.
Without one the check is `not_checked` and says so. `status` is the worst of them.

`within_allowable` answers that one question only. `not_checked` lists what the calculation
doesn't look at, among it notches, fatigue, deflection, lubrication and life. A turning shaft
usually breaks from fatigue at a shoulder or groove, well below its static limit.

## After the model changes

Send the `basis` of an earlier reply as `previous`. `outdated` is true when a value it was worked
out from has changed since, in the call or on the measured faces. Typed values count to their last
digit, measured ones to ten digits. Nothing is saved in the design.
