# Equation curves

An equation curve is a curve you **describe with a rule** instead of drawing it with clicks.
You type the rule, and SolidCraft draws the curve that follows it, exactly, every time.

It is the way to get shapes that are hard to draw by hand: a smooth wave, a parabola, a spiral,
or the curved side of a gear tooth.

## Your first curve: a straight ramp

1. Start a sketch: **SOLID › CREATE › Create Sketch**, then click a plane.
2. Click **SKETCH › CREATE › Equation Curve**. A window opens with a wave already filled in.
3. Set **Form** to **Explicit**. Now there is one rule to fill in, **y(x)**: *how high is the curve
   at each x?*
4. Type `x / 2` in **y(x)**, `0` in **Start** and `40` in **End**.
5. Click **OK**.

![The curve y = x / 2 from x = 0 to x = 40: a straight ramp](../generated/equation-line.png)

The rule says: *the height is half of how far along you are*. At x = 10 the curve is 5 high, at
x = 40 it is 20 high. **Start** and **End** say where along x the curve begins and stops.

## Explicit: one rule for the height

With **Explicit**, you write the height `y` using `x`. Try these (same steps, other rules):

| Rule in **y(x)** | Start | End | What you get |
|---|---|---|---|
| `x / 2` | `0` | `40` | a straight ramp (above) |
| `x * x / 20` | `-30` | `30` | a parabola, the shape of a thrown ball's path |
| `8 * sin((x / 5) rad)` | `0` | `20 * pi` | a smooth wave |

![The parabola y = x * x / 20 from x = -30 to x = 30](../generated/equation-parabola.png)

![The wave y = 8 * sin((x / 5) rad): two smooth waves along x](../generated/equation-wave.png)

In the wave, `8` is how tall each bump is and `5` stretches it sideways: try `x / 10` and the
waves get twice as long.

## Parametric: a rule for x and a rule for y

Some curves go back on themselves, like a circle: for one x there are two heights. For those,
set **Form** to **Parametric** and give **two** rules, **x(t)** and **y(t)**.

Think of `t` as **a clock**. It starts at **Start** and ticks up to **End**. At every moment the
two rules say where the pen is: across (`x`) and up (`y`). The curve is the path the pen draws
while the clock runs.

| Rule in **x(t)** | Rule in **y(t)** | Start | End | What you get |
|---|---|---|---|---|
| `20 * cos(t)` | `20 * sin(t)` | `0` | `360` | a circle of radius 20 |
| `2 * t * cos(t rad)` | `2 * t * sin(t rad)` | `0` | `4 * pi` | a spiral, two turns |

![A circle of radius 20 drawn from x = 20 cos(t), y = 20 sin(t)](../generated/equation-circle.png)

For the circle, `cos` and `sin` walk the pen around, and `20` is how far from the middle it
stays. `360` is one full turn, so the circle closes. The spiral instead counts `t` in radians
by writing `t rad` inside each trig function. Its distance from the middle (`2 * t`) grows
while the clock runs, so the pen moves outwards as it goes round.

![A spiral of two turns drawn from x = 2 t cos(t rad), y = 2 t sin(t rad)](../generated/equation-spiral.png)

## Angles are in degrees by default

In a new curve, `sin`, `cos` and `tan` read a number without a unit in **degrees**:
`sin(90)` is 1, whether you type `90` or the formula calculates it. Write `rad` for
**radians**, as in `sin((pi / 2) rad)`. For a new circle using `sin(t)` and `cos(t)`,
use the plain number `360` for **End**.

**Start** and **End** give the numbers that `t` runs through. If a bound evaluates to an
angle, it gives its number of radians, as before: `360 deg` gives `2 * pi`, not `360`.
Use either of those bounds for a full turn with `sin(t rad)` and `cos(t rad)`.

A curve saved before this change still reads plain angles in radians, even when edited.
The edit window shows which convention that curve uses. Explicit `deg` and `rad` in trig
arguments work with either convention. Open and edit designs with new Equation Curves
in a build that supports them. An older build can leave a sketch unread. Saving an edit
elsewhere in that build can still remove a parameter that the unread sketch needs.

A formula result without a unit is in your design's length unit (millimetres unless you changed it).

## Other functions

Besides `sin`, `cos` and `tan`, a rule can use `sqrt`, `exp`, `ln`, `pow`, `abs`, `min`, `max`
and the hyperbolic functions `sinh`, `cosh` and `tanh` (and their inverses `asinh`, `acosh`,
`atanh`), which take a plain number. A hanging chain is `20 * cosh(x / 20)` in **y(x)**, and the
flare of a horn is often written with `cosh` and `sinh`.

## Using parameters: a gear tooth

Rules can use the design's [parameters](parameters.md). Here a parameter `r` (20 mm) is the size
of a base circle, and the curve is the *involute* of that circle: the path the end of a string
makes as you unwind it from the circle. The sides of most gear teeth have this shape.

| Rule in **x(t)** | Rule in **y(t)** | Start | End |
|---|---|---|---|
| `r * (cos(t rad) + t * sin(t rad))` | `r * (sin(t rad) - t * cos(t rad))` | `0` | `1.5` |

![The involute of a 20 mm base circle, starting on the circle and curving away from it](../generated/equation-involute.png)

Change `r` in the Parameters dialog and the curve redraws itself to match: the rule is kept, not
just the shape.

## A variable with its range's unit

Normally the variable is a plain number, even when **Start** and **End** are lengths. That stops a
rule from mixing it with a length parameter: with `a` a length, `a ^ 2 / (4 * t)` comes out as a
length squared.

Tick **Variable has the range's unit** and the variable is a length, so the rule reads as the
maths does:

| Rule in **x(t)** | Rule in **y(t)** | Start | End |
|---|---|---|---|
| `t` | `a ^ 2 / (4 * t)` | `a` | `3 * a` |

**Start** and **End** must then both be lengths, or one a length and the other a plain number,
which is in your design's unit (`0` to `a` starts at 0). A length and an angle are refused: they
have no unit in common. A rule that needs a plain number divides the variable by a length, such
as `sin(t / a)`.

## From curve to part

An equation curve is an ordinary sketch curve, so you can build with it:

- A curve that **ends where it starts** closes by itself, smoothly. Extrude it and you get a
  solid. This flower uses a radius that goes in and out six times as the clock goes round once:

  | Rule in **x(t)** | Rule in **y(t)** | Start | End |
  |---|---|---|---|
  | `(20 + 4 * cos(6 * t)) * cos(t)` | `(20 + 4 * cos(6 * t)) * sin(t)` | `0` | `360` |

  ![The flower curve extruded 6 mm into a solid](../generated/equation-flower.png)

- An **open** curve can be closed with lines: draw lines from its two ends, then extrude the
  shape. For example, close a wave with three lines down to the x axis to get a wavy strip.
- It can be the **path** of a sweep.

## Curves in 3D: a third rule, z(t)

Turn on **3D Sketch** in the Sketch Palette (see [Sketching](sketching.md)), set **Form** to
**Parametric**, and the window shows a third rule, **z(t)**: *how high is the curve at each
moment of the clock?* Leave it empty and the curve stays on the sketch plane, as always; fill it
in and the curve becomes a **3D curve** that can leave the plane. The **Explicit** form, y = f(x),
never takes z(t).

A helix is a circle whose height grows with the clock:

| Rule in **x(t)** | Rule in **y(t)** | Rule in **z(t)** | Start | End |
|---|---|---|---|---|
| `20 * cos(t)` | `20 * sin(t)` | `2 * t` | `0` | `6 * pi` |

![A helix of three turns drawn from x = 20 cos(t), y = 20 sin(t), z = 2 t](../generated/equation-helix.png)

The rules give the curve's x, y and z, the same coordinates a 3D Spline's points are picked in
(the model's X, Y and Z in the root component). As with the other rules, parameters work in z(t),
and the curve follows them when they change.

The clock can turn the curve in space as well as round the plane. This one spirals from one pole
of a sphere of radius 1 to the other in twenty-five turns: its distance from the z axis is
`cos(t)`, which comes to 0 at either end:

| Rule in **x(t)** | Rule in **y(t)** | Rule in **z(t)** | Start | End |
|---|---|---|---|---|
| `cos(50 * t) * cos(t)` | `sin(50 * t) * cos(t)` | `sin(t)` | `-pi / 2` | `pi / 2` |

A 3D equation curve is a **3D sketch curve**, like a 3D Spline: Extrude and Revolve do not take
it as a profile, but you can pick it as the **path** of a sweep or a pipe. The two forms have their
limits: **Explicit** is a plane curve and has no z(t). Editing a curve between the plane and 3D
kinds (giving it a z(t), or setting **Form** back to **Explicit**) makes it a new curve, so a
sketch tool that names it must be pointed at the new one.

## Polar, cylindrical and spherical coordinates

Some curves are easier to describe by *how far out* and *which way round* than by x and y. With
**Form** on **Parametric**, **Coordinates** says what the rules give. It starts on **Cartesian**,
which is x, y and z as above.

On a plane sketch the other choice is **Polar**, with two rules: **rho(t)**, the distance from the
origin, and **phi(t)**, the angle from the x axis:

| Rule in **rho(t)** | Rule in **phi(t)** | Start | End | What you get |
|---|---|---|---|---|
| `20` | `t` | `0` | `360` | a circle of radius 20 |
| `t / 36` | `t` | `0` | `720` | a spiral, two turns |
| `20 + 4 * cos(6 * t)` | `t` | `0` | `360` | the flower above |

With **3D Sketch** on there are two more kinds:

| **Coordinates** | First rule | Second rule | Third rule |
|---|---|---|---|
| **Cylindrical** | **rho(t)**, the distance from the z axis | **phi(t)**, the angle about it from the x axis | **z(t)**, the height |
| **Spherical** | **r(t)**, the distance from the origin | **theta(t)**, the angle from the z axis | **phi(t)**, the angle about it from the x axis |

A helix is `20`, `t` and `t / 60` in cylindrical coordinates, from `0` to `1080`. A line that winds
down a ball from its top to its bottom is `20`, `t / 20` and `t` in spherical ones, from `0` to
`3600`: theta goes from 0 at the top to 180 at the bottom. Leave **z(t)** empty and a cylindrical
curve stays on the sketch plane; spherical coordinates need all three rules.

An angle rule without a unit is read as in `sin()`: in degrees for a new curve. Write `t rad` when
the clock counts radians. A curve in these coordinates needs a build that knows them: an older one
leaves its sketch unread.

## Changing a curve

Right-click the curve and choose **Edit Equation Curve**. The same window opens with the rules
in it; change them and click **OK**. What is joined to the curve's start or end, or built on it (a
construction point, an extrude up to it), stays there when the curve gets longer or shorter.

## When something goes wrong

- **The curve is tiny or huge.** Check the numbers in the rule and the Start/End range: `sin`
  never goes past 1, so `sin(x)` alone is at most 1 mm high. Multiply it (`8 * sin(x)`).
- **The wave has too few bumps, or far too many.** Check the angle convention: `sin(x)` repeats every
  `360` along x in a new curve, and every `2 * pi` in an older radians curve.
- **The circle has a gap.** Starting at `0`, use `360` for `sin(t)` and `cos(t)` in a new curve.
  Use `2 * pi` or `360 deg` for a curve that reads `t` in radians.
- **An older script makes several profiles instead of one.** New equation curves read bare
  trig arguments in degrees. For a radian involute parameter, use `cos(t rad)` and
  `sin(t rad)`, keeping factors of `t` outside these functions unchanged. Replaying
  commands creates new curves; opening an older saved design preserves its angle convention.
- **A rule is rejected.** Use `*` for multiply (`2 * t`, not `2t`), and close every bracket.

## For scripts and agents

The commands are `sketch.equation_curve` and `sketch.equation_curve.edit` (see the
[command reference](../reference/commands.md)). The curve is a fit point spline through points
worked out from the rules, as many as keep it within the **Tolerance** (0.01 mm unless you set
another), up to 500. Its points are fixed, so other curves can start at its ends. When a parameter
a rule uses changes, the points follow. With a `z` formula the curve is a 3D sketch curve (a
`wires` entry of the sketch) drawn through the same number of fit points, and the 3D sketch
option must be on. Giving `z` turns a plane curve into a 3D one and `explicit: true` turns it
back: each is a new curve, whose id the reply names. `coordinates` is
`"cartesian"`, `"cylindrical"` or `"spherical"`; the three formulas stay in `x`, `y` and `z`, in the
order of the table above, and polar coordinates are cylindrical ones without `z`. The pictures on this page come from the
scripts in `docs/book/scripts/equation-*.json`.
