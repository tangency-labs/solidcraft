# Scripts


A script is a JSON list of commands, the same ones the UI runs:

```json
{"commands": [
  {"command": "sketch.create", "params": {"plane": "XY"}},
  {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [40, 30]}},
  {"command": "solid.extrude", "params": {"distance": 20}},
  {"command": "solid.fillet", "params": {"edges": [[0, 0, 10]], "radius": 3}}
]}
```

Run one with `solidcraft-cli run script.json --out part.step`; see [building](building.md) and the [command list](features.md).

## File paths

By default, relative file paths in commands resolve against the folder where you run the CLI.
Use `--script-relative` to resolve them against the script's folder instead:

```sh
solidcraft-cli run --script-relative parts/import.json --out exported.step
```

For example, put `cap.step` beside `parts/import.json`, containing:

```json
{"commands": [
  {"command": "file.insert_step", "params": {"path": "cap.step"}},
  {"command": "file.export", "params": {"path": "cap.stl"}}
]}
```

This reads `parts/cap.step` and writes `parts/cap.stl`. The command-line `--out` writes
`exported.step` in the folder where you ran the CLI. The same rule keeps command-line
`--in`, `--save`, `--json-out` and `--profile-out` paths relative to that folder.
Absolute paths are unchanged.

`--script-relative` requires a positional JSON command script or recipe. A saved design alone,
or `--in` without a positional script, cannot use the option. Other CLI commands keep their
existing path behavior.

## Stop when a sketch font is missing

If a sketch font is unavailable, changing the text can change the shape of
the letters. By default, `run` and `eval` print the sketch warning on stderr
and continue. To reject an export that uses a substitute font, use

```sh
solidcraft-cli run --in label.sc --param rev=R1 --fail-on-missing-fonts --out label.stl
solidcraft-cli eval label.sc --fail-on-missing-fonts
```

With this flag, a missing font causes exit status 1 even with `--allow-errors`.
`run` checks the final design after the script finishes and before writing
`--out` or `--save`. The check cannot undo files written by commands inside
the script. `eval` (also called `inspect`) still writes its report. The
sketch's timeline entry includes the warning. `--quiet` silences stdout
and leaves the warning on stderr.

## A sketch that does not follow the model

A parameter change can move the model so far that a later sketch, which projects its edges, can't follow:
its constraints conflict. The sketch then stays as it was, or follows only in part, and what is built on it,
such as a hole, may be in the wrong place although no feature fails. `run` and `eval` name each such sketch
on stderr, with or without `--quiet`. The exit status stays the same, and the files are written.

```text
Arms: warning: the sketch constraints conflict (k1, k2, k3, k4); the sketch did not follow as its constraints ask, so what is built on it may be in the wrong place
```

## Stop on an import warning

A STEP file can load even when the reader has to leave out a solid. By default,
`run` and `eval` print the warning on stderr and continue with the bodies that
loaded. To stop a batch conversion on any input warning, use

```sh
solidcraft-cli run part.step --fail-on-import-warnings --save part.sc
solidcraft-cli eval --in part.step --fail-on-import-warnings --quiet
```

With this option, `run`, `eval` and its alias `inspect` exit with status 1 if
the STEP, mesh or point cloud reader reports any warning, even a minor repair.
A STEP part that the check of the imported parts repaired, or finds needs repair,
is a warning too. That check ends after the read, and the command waits for it
with or without this option. Without it, a part that needs repair is still
named on stderr.
A check value the file states (such as a part's volume) that differs from what
came in or was not checked is a warning too; `checks` in the reply of
`file.insert_step` lists them, values that could not be read together with their `count`
([STEP import](step-import.md)).
The warning still appears on stderr. The command stops before it runs a script
or writes `--save`, `--out` or `--json-out`, even with `--allow-errors`.
This applies to a positional input file or `--in`.

The option also covers a file that a script step imports, with
`file.insert_step`, `file.insert_mesh`, `file.import` or `doc.open`. That step
fails when the import has such a warning, so the steps after it don't run and
nothing is written by `--save`, `--out` or `--json-out`. With `--results`, the
report names the step that stopped. Only a STEP, mesh or point cloud file is
checked: a file that a plugin imports through `file.import` is not covered.

## Stop on a warning in the timeline

A feature can compute and still carry a warning, for example an extrude whose joined piece doesn't
touch the body it joins. The app shows a yellow sign on it. `eval` has it in its report, as the
feature's `warning` in `timeline`, and exits with status 0. To keep a design free of warnings in CI, use

```sh
solidcraft-cli eval design.sc --fail-on-warnings --quiet
```

With this option, `eval` and its alias `inspect` list every feature that has a warning on stderr, one
per line, and exit with status 1 after the report, even with `--allow-errors`. A linked design's own
warnings are not listed: check each file by itself.

## A design another build saved

A design file usually keeps the model it was saved with. When another build of SolidCraft computed that
model (another version that builds designs in another way, or the same version on another operating
system), `run`, `eval` and the other commands that read a design rebuild it, and go on with the rebuilt bodies.
(The app, and a `doc.open` step in a script, keep a body as it was saved when its rebuild differs,
except one from a linked design.) When a body came out differently, stderr has a line for it: what
differs, both volumes, and that the rebuilt body is used. Nothing is compared when the file keeps no
model, is signed, or keeps a model that this build takes as its own.

```text
part.sc: warning: L came out differently when this version of SolidCraft rebuilt the design (…; volume 337166.154 mm³ saved, 337190.318 mm³ rebuilt): the rebuilt body is used
```

Press-in hardware in a sheet metal body that came out the same has a line of its own when its length
changed, such as a stud's or a standoff's. That line gives both lengths instead of volumes, and ends with
"it is shown as rebuilt".

A body the saved model does not have, which this build makes from the same steps, has a line too: its
volume, and that it is used. (Opened in the app, or by a `doc.open` step, it is left out where its step
built when the design was saved, and the app says how to bring it in.)

A sketch the rebuild has somewhere else, or no longer solves, has a line too, with how far its points or
radii moved at most. It ends the same way. A design with no body keeps no model: there only sketches with
a line or circle tangent to a spline, conic or ellipse are compared, with the design an older version
stored, and the line is on stderr alone.

The JSON report of `run` and `eval` has the same lines in `rebuilt_differently`, a list that is there
only when something differs. When `run --results` prints a plain list of results (without `--timings` or
`--profile`, and with no failed step), the list has no room for it: read stderr there. The exit status
stays the same.

## A step that fails

A script stops at its first step that fails, and `solidcraft-cli run` exits with 1 without
writing `--out` or `--save`, with `--allow-errors` too (that option is for a design whose
timeline features fail or whose bodies cannot be measured, not for steps). With `--results`, it
still prints, or writes to `--json-out`, what the steps before the failure gave, and the failing
step's number, command and error:

```json
{"results": [{"...": "the first step's result"}, {"...": "the second step's"}],
 "error": {"step": 3, "command": "solid.extrude", "error": "..."}}
```

With `--timings`, the `error` is added beside `timings` and `total_ms`, and the failing step's
time is in `timings`. A script whose steps all work prints the same JSON as before.

## A body that cannot be measured

Every step can work and still leave a body the kernel cannot measure. That body is left out of
every total, so the totals are not the whole part: with no other body they read as an empty part
(`total.volume_mm3` is `0.0` and `total.faces` is 0), and with a body that does measure they hold
that body's share alone. `run` names the bodies on stderr and exits with 1, as it does for a
failing feature; its measurement report is unchanged: the whole list is still in
`unmeasured_bodies`, each entry with a `reason`, and each body that was left out still carries its
own `error` in `bodies`. `eval` fails the same
way, after printing its report, and names a failing feature and an unmeasurable body together when
a design has both; its report copies `bodies` and `total`, so there each body appears as its own
`error`, not in an `unmeasured_bodies` list. `--allow-errors` exits with 0, for a design you are
checking despite that. A body that is simply open, enclosing no volume, is not one of these: it is
counted in `total.open_bodies_skipped` and the run succeeds.

## Moving bodies

`solid.move` rotates about `origin` and then applies `translate`.
The inputs are in world coordinates, including for bodies in placed components. Without
`origin` a body turns about its component's origin, and without `axis` about its
component's Z, as moves always have. For bodies at the root, that is `[0, 0, 0]` and world Z.
On a placed component, pass `origin: [0, 0, 0]` to turn about the world origin; with
`origin` given, a missing `axis` is world Z. Several
placements of one part moved together each turn about the world origin, as before. `angle` accepts an angle expression (numeric values are degrees). Origin coordinates accept numbers in millimetres or length expressions. Translation keeps
its existing design-unit convention; explicit units such as `"10 mm"` are unambiguous. For example,
this turns a box about its centre without moving it away from that centre:

```json
{"commands": [
  {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "B"}},
  {"command": "solid.move", "params": {"bodies": ["B"], "origin": [105, 5, 0], "axis": [0, 0, 1], "angle": "90 deg"}}
]}
```

Alternatively, pass `matrix`: a row-major 3×4 or 4×4 rigid transform, either flat or
as rows. Its last column is translation in millimetres. For example,
`[0,-1,0,30, 1,0,0,0, 0,0,1,0]` turns 90° about world Z through the world origin and then
moves 30 mm along X, wherever the body's component is placed.
Do not combine `matrix` with `translate`, `origin`, `axis` or `angle`. Scale, shear,
mirror and projective matrices are refused. Rounding is accepted within `tolerance`
(default `1e-9`, positive and at most `1e-3`) and corrected to a rigid rotation.

Either form accepts `copy: true` to retain the originals and transform new bodies.
A matrix is saved as a Move feature's translation, axis/angle and the world origin; an explicit origin
is saved separately so its length expressions remain editable and parametric.
