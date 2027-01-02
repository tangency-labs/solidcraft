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

| Result | Formula |
|---|---|
| `reactions` of supports *A* and *B* | `F·(B − at)/(B − A)` and `F·(at − A)/(B − A)` |
| `max_bending_moment_nm`, load between the supports | `F·a·b/(a + b)` at the load, *a* and *b* its distances to them |
| `max_bending_moment_nm`, load beyond a support | `−F·c` at that support, *c* its distance to it |
| `bending_stress_mpa` | `\|M\|·(D/2)/I`, with `I = π(D⁴ − d⁴)/64` |
| `torsion_stress_mpa` | `\|T\|·(D/2)/(2I)` |
| `equivalent_stress_mpa` | `√(σ² + 3τ²)`, von Mises, or `√(σ² + 4τ²)`, Tresca, as `hypothesis` says |
| `pressure_mpa` | `\|F\|/(diameter·length)` |
| `sliding_speed_m_s` | `π·diameter·speed` |
| `running_hours` | `revolutions/(60·speed)` |

A reaction is positive when it pushes against a positive load. Turn the load round and every
reaction and the moment change their sign.

What a value is missing for is left out and named in `not_calculated`. A torque or a load that
is not given is not taken as 0: give 0 when there is none. At a speed of 0 there are no running
hours, since no time gives any revolutions.

## Allowable values

`checks` compares the equivalent stress, the pressure and the sliding speed with the allowable
values you give. They are yours, with your safety factor in them; SolidCraft doesn't suggest any.
Without one the check is `not_checked` and says so. `status` is the worst of them.

`within_allowable` answers that one question only. `not_checked` lists what the calculation
doesn't look at, among it notches, fatigue, deflection, lubrication and life. A turning shaft
usually breaks from fatigue at a shoulder or groove, well below its static limit.

## After the model changes

Send the `basis` of an earlier reply as `previous`. `outdated` is true when a value it was worked
out from has changed since, in the call or on the measured faces. Nothing is saved in the design.
