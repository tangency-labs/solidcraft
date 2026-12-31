# Command-line reference

`solidcraft-cli` runs the same commands as the app, without a window. [Getting started](getting-started.md#cli)
shows the basics; this page covers the options of `snapshot`, `thumbnail`, `run` and `eval`.

## Pictures with `snapshot`

If a timeline feature fails to rebuild, `snapshot` and `render` still draw the model that
remains. For example, a plate may appear with sharp corners when its fillet fails.
Both commands exit with **status 0** when they write the image and print the JSON reply.
If stdout cannot accept the reply, they exit with status 1 even if the image was written.
They warn on stderr with each failed feature's name and error, escaping control characters
in those diagnostics. The JSON reply includes a
`failed_features` array with each feature's `id`, `name` and `error` in timeline order.
Scripts can check for this field to flag incomplete pictures. Both commands omit it
when no feature failed.

`snapshot` looks at the model from the iso view. `--view NAME` takes another standard view (`front`, `back`, `top`, `bottom`, `left`, `right`) or the name of a view saved in the design with `view.save`. A standard view's name comes first, in any letter case, so a view saved as `Top` is not reached by `--view Top` (`view.save` warns about such a name). `--camera JSON` takes any camera, as the MCP `screenshot` tool does (its conventions are in [the MCP page](mcp.md#camera-and-close-up-recipe)). A script that applies a view itself with `view.apply` sets the camera too. The ground grid lies on Z 0, so it cuts through a part that straddles it: `--no-grid` leaves it out of the picture, and `--no-axes` the origin's axes. `--threads` draws the marks of cosmetic threads, which the app shows and a snapshot otherwise leaves out. `--transparent` saves the picture on a transparent background instead of the gradient. Where nothing is drawn the picture is fully transparent; the model is fully opaque, and its anti-aliased edges and see-through bodies are partly transparent. The picture is drawn twice to recover the alpha, so it takes about twice as long. The grid and the axes stay unless `--no-grid` and `--no-axes` leave them out. The picture is drawn on the GPU with the viewport's own pipelines, so it shows what the window would (a surface analysis such as `inspect.zebra` included); a machine without a GPU uses a software one (Mesa's lavapipe on Linux, WARP on Windows), and with neither (a Mac without usable Metal, a Linux box without Mesa's Vulkan) the CPU rasterizer draws it, without surface analysis colours, and the reply's `renderer` says `cpu` with a warning. `SOLIDCRAFT_GPU=auto|hardware|software|cpu` chooses (`hardware` and `software` fail rather than fall to the CPU), and `solidcraft-cli gpu` lists the adapters and the tier a snapshot would use.

```sh
solidcraft-cli snapshot part.sc --out photo.png --view Photo
solidcraft-cli snapshot part.sc --out close-up.png --no-grid --no-axes --camera '{"target": [30, -20, 0], "yaw": 0.6, "pitch": 0.25, "distance": 60}'
solidcraft-cli snapshot part.sc --out cut-out.png --transparent --no-grid --no-axes
solidcraft-cli snapshot assembly.sc --out parts.png --labels bodies --no-grid --no-axes
```

`--labels bodies` names visible bodies in the picture, or numbers them when their names do not fit. In an assembly it uses the placed part's name. The JSON reply gives `labelled` bodies with their labels and the `[x, y]` pixel each leader points to, `unlabelled` bodies that have visible pixels but no room for a label, and `hidden` bodies that are shown in the design but have no visible pixels in this view. Pixel coordinates start at the top left. Bodies turned off in the design are left out.

### Seeing what a cut or a join is about to do

A picture answers in a glance what a volume cannot: does the tool body reach through the
material, and is it where you meant it to be? `--body NAME:opacity=0.3` draws that body
see-through, so whatever is inside it shows; `--body NAME:color=#cc3333` gives it a colour.
Either key on its own keeps what the design says about the other, and the option is a shortcut
for `appearance.assign`, the command the Appearance dialog runs — the picture is the one the
window would show with the same appearance assigned.

`--tool NAME` is the common case in one option: that body solid in the tool colour, every
other body see-through around it. NAME may also be a part inserted with `parts.insert` or
`file.insert_step`, or one of its placements, named by the name that insert was given: the
bodies inside it are the ones drawn, so a build-step picture can point at "motor screw 1"
without knowing the body name inside it. `--section z=27` cuts the model at a plane so the inside
shows, as `inspect.section` does: an axis and the world coordinate to cut at, `,flip` to keep
the other side, `XY`, `XZ` or `YZ` for a plane through the origin, or the command's own JSON.

![A pin inside a translucent plate, cut by a section plane](../generated/tool-preview.png)

```sh
# The pin the cut would remove, inside the plate it stops 6 mm short of.
solidcraft-cli snapshot plate.sc --out preview.png --tool Pin
solidcraft-cli snapshot plate.sc --out cut.png --tool Pin --section z=12
solidcraft-cli snapshot plate.sc --out glass.png --body "Plate:opacity=0.25" --body "Pin:color=#1a7f4b"
```

A body drawn see-through is drawn see-through everywhere a picture is drawn, not only here:
an appearance with an opacity below 1 (`Glass - Clear` in the library, or any `opacity` you
assign) now reads as glass in `snapshot`, in MCP screenshots and in a design's thumbnail, as it
always has in the window. A face painted with a see-through look of its own still draws at its
body's opacity.

Windows PowerShell 5.1 drops the double quotes inside an argument it passes to a program: write them as `\"` there.

## The picture saved in a design with `thumbnail`

Saving a `.sc` design keeps a small preview picture in the file. `thumbnail` writes that picture to a
PNG file. It does not open or rebuild the design, so it is quick for a large one, and a script or a
file browser can use it for a whole folder.

```sh
solidcraft-cli thumbnail part.sc --out part.png
```

The reply gives the picture's `path`, `width`, `height` and `bytes` as JSON. The picture shows the
design as it was last saved, from the iso view, on a transparent background. A design saved by an
older version can hold a smaller picture, which is written as it is. Some designs have no saved
picture, such as a `.json` design or a very large one. The command then says so, exits with
status 1 and writes nothing; `snapshot` draws a new picture. A saved picture that can't be read
whole counts as none. `--out` must be a `.png` file, and a link there is refused, so a link to a
design never has its design replaced.

## Errors and exit status

A command that fails stops the script. A feature can also fail later, when a parameter change
rebuilds it; `run` then exits with status 1, lists the failing features and writes none of
its `--out` and `--save` files, because the bodies lack what those features should have made.
`--allow-errors` writes them anyway. A file the script's own steps wrote before the run stopped, as
`file.save` and `file.export` do, is on disk by then: `file.save` without a `path` writes over the
design given as `--in`. The error lists the files those steps reported; one a step changed beside
its own, such as a linked drawing file that `file.save` updates, may be missing from the list. `eval` prints its report in full, with each failing
feature's `error` in `timeline`, and then exits with status 1 for the same reason and lists the
failing features on stderr; `eval --allow-errors` exits with status 0, for a design you are
inspecting because it fails.

A body the kernel cannot measure is left out of every total, so the totals are not the whole part:
with no other body they read as an empty part, and with a body that does measure they hold that
body's share alone. `run` and `eval` name those bodies on stderr and exit with status 1, as they do
for a failing feature; `eval` names a failing feature and an unmeasurable body together when a
design has both. The JSON is unchanged: `run`'s measurement report still lists them in
`unmeasured_bodies`, each with a `reason`, and each one still carries its own `error` in `bodies`;
`eval`'s report gives the bodies, so there you read that `error` on the body itself.
`--allow-errors` exits with status 0 for a design you are checking despite that. A body that is
simply open, enclosing no volume, is not one of these: it is counted in
`total.open_bodies_skipped` and the run succeeds.

A mesh `--out` that cannot mesh one body still writes the others. Each body left out is named
on its own line on stderr, with the reason, even with `--quiet`.

## Mesh output

`--quality standard|fine|finest` sets how closely an STL, OBJ or 3MF written by `--out`
follows curved faces, as `file.export`'s `quality` does: a chord tolerance of 2e-4, 5e-5 or
1e-5 of each body's size, though never under 1 µm, so on a small body `fine` and `finest`
can come out the same. The default is `standard`.

```sh
solidcraft-cli run --in part.sc --out part.stl --quality fine
```

`--flat-faces compact` and `--curved-faces chord` make a mesh `--out` smaller, as `file.export`'s
`flat_faces` and `curved_faces` do. With `--flat-faces compact`, each flat face is meshed from its
boundary alone, so a box is 12 triangles. With `--curved-faces chord`, each curved face is refined to
the chord tolerance alone, without being shaped to a smallest angle. Both keep the mesh closed and
default to `shaped`. A `--out` in another format, such as STEP, is written as before.

```sh
solidcraft-cli run --in part.sc --out part.3mf --flat-faces compact --curved-faces chord
```

`--purpose distribution` writes an OpenUSD `--out` for a viewer rather than a CAD program, as
`file.export`'s `purpose` does: meshes only, with Y up. Use it for a `.usdz` to open in AR Quick Look
on an iPhone or iPad. A `--out` in another format is written as before.

```sh
solidcraft-cli run --in part.sc --out part.usdz --purpose distribution
```

`--step-pcurves needed` makes a STEP `--out` smaller, as `file.export_step`'s `pcurves` does: the curves in
face parameters (`PCURVE`) that a reader works out from the edge in one way are left out. `none` leaves all
of them out; `all` is the default. The model is the same. A `--out` in another format is written as before.

```sh
solidcraft-cli run --in part.sc --out part.step --step-pcurves needed
```

## Setting parameters for a run

`--param NAME=EXPR` sets a parameter of the design as `parameters.change` would, for this run
only: the file on disk is not touched. Repeat it to set several; they apply in the order given,
before the script's own commands run, so a later one can use an earlier one's value. `--params-file
FILE.json` does the same from an object such as `{"width": "30 mm", "depth": 20}` and applies before
any `--param`. The name must already be a parameter of the design (or of one of its features), or
one the script sets itself, so a typo fails the run and names the parameter, rather than adding a new
one. A parameter the script sets with `parameters.add` (or `parameters.change`) takes the value given
instead of the script's at the first step that sets it, so a plain JSON command script can be a template
whose sizes come from the command line; a later `parameters.change` in the script still changes it: `solidcraft-cli run cabinet.json --param "W=900 mm"`. A script
given as `--in` runs as it loads, before any override, so overrides are refused there. A missing `=`, an
empty name or expression, or an expression that does not evaluate fails the run with the command's own
message, and no `--out` or `--save` file is written. `eval` takes the same two options.

```sh
solidcraft-cli run part.sc --param width=30mm --param depth=width/2 --out part.step
```

`--param-check warn|strict` checks each step against its command's parameter contract, for the
commands that have one (`describe_command` in the MCP server shows them); the default, `off`,
checks nothing. A misspelt optional key, such as `operaton` for `solid.box`'s `operation`, is
otherwise ignored, and the step builds without it. `warn` runs the step and prints
``script.json: step 1: unknown key `operaton`; did you mean `operation`?`` on stderr; `strict`
stops the run at that step. No `--out` or `--save` file is written.

## Results, timings and profiles

`run` prints each command's result with `--results` (otherwise the measurement), and `eval`
prints the measurement, as JSON on stdout. What a step warns of, such as a point that lies on two
parts, is printed on stderr either way, with the step's number. `--json-out FILE` writes that JSON to a file
instead. The file is plain UTF-8, which is not what a redirect gives you everywhere: Windows
PowerShell's `>` re-encodes a program's output, as UTF-16 or as UTF-8 with a byte-order mark
depending on its settings, and strict JSON readers such as Python's `json.load` then refuse it.

```sh
cargo run --release -p solidcraft-cli -- run examples/bracket.json --results --json-out results.json
cargo run --release -p solidcraft-cli -- eval examples/bracket.json --json-out measures.json
```

To find the slow steps of a script, `--timings` prints how long each command took instead of
the measurement: `{"timings": [{"index", "command", "ms"}], "total_ms"}`, with `index` counted
from 0. `--profile` adds each command's `profile: {"boolean_ms", "tessellate_ms", "other_ms"}`,
its wall time in the kernel's booleans, in tessellation and in everything else, and prints the
profiler's table on stderr: where the time went, the kernel's calls to the commands
(`docs/perf.md`, "Where the time goes"); `--profile-out trace.json` also writes the spans as a
Chrome trace. `--profile` works on a design or STEP file too. With
`--results` as well, the results go in the same object as `results`. On a successful run,
`--results` alone prints a plain array.

```sh
cargo run --release -p solidcraft-cli -- run examples/bracket.json --profile
```

If a step in `run script.json --results` fails, the CLI writes an object to stdout or
the file given by `--json-out`. Its `results` array holds only the steps that finished
before the failure. Read `error.step` for the step number (starting at 1) and
`error.error` for the message. When the command is known, `error.command` gives its
name. Even with `--allow-errors`, the script stops there, exits with status 1 and
writes no `--out` or `--save` file. A script passed with `--in` runs while loading,
so a failure there can exit before the CLI writes any results.

A successful cut can split a body into several pieces. If you expect one piece, check
`created_bodies` on the `solid.combine` cut result before exporting just the named
target. The cut can list new bodies there even when `warning` is null.

### Read a wall at one point

Use `run --results` with this script in a new millimetre design. With MCP, pass each object
to `execute` in order. The last two calls read the same point on the underside of a 2 mm plate.

```json
[
  {"command":"solid.box","params":{"length":10,"width":10,"height":2,"body_name":"Plate"}},
  {"command":"inspect.value_at","params":{"body":"Plate","at":[5,5,0],"values":["thickness","overhang"]}},
  {"command":"inspect.value_at","params":{"body":"Plate","at":[5,5,0],"values":["overhang"],"direction":[0,0,-1]}}
]
```

The first reading gives `thickness_mm` of 2 and `overhang_deg` of 90. The underside rests
on the build plate, so `on_build_plate` is true and `overhang` is false. The plate level
comes from the lowest visible geometry along the build direction. Reversing that direction
makes the same face point up (−90°). Vertical walls read 0°. Only points off the plate
and strictly beyond the angle limit plus its allowance count as overhanging.

The command reads the nearest exact face at the supplied world point in mm. It also accepts
`draft` and `curvature` in the same `values` list. The draft `pull` is independent of the build
direction. A missing measurement is omitted and explained in `note`. A measured zero stays
zero, as for a ball touching a sharp convex edge.

Each option overrides the matching active analysis for this call alone. With no matching
analysis, thickness uses `method: "ray"` along the inward normal and `edge_margin: 0`.
Use `"ball"` for the inscribed diameter or a margin such as `"0.2 mm"` to exclude points
near sharp convex edges. Overhang defaults to `direction: "Z"`, `angle: 45` and
`angle_tolerance_deg: 0`. Both angles are in degrees from 0 to 90.

## A design as a script

A design's history turns into a script that rebuilds it, which makes a bug that only shows
on one design a one-file reproduction:

```sh
cargo run --release -p solidcraft-cli -- script part.sc --out repro.json
cargo run --release -p solidcraft-cli -- eval repro.json               # the same part
```

The script starts with the user parameters (`parameters.add`) and the design's units, sheet
metal and plastic rules and materials, then adds each timeline feature with `timeline.add`,
exactly as the design file holds it: same ids, names and parameter names, so later steps
still find the sketches and bodies they use, and a feature that failed in the design fails
the same way. Edit a step's values to try a change, or delete the steps after a feature to
see the design as it was there. Appearances, folders, named views and configurations are
left out (the CLI notes which), and designs with components or joints are not supported
yet. In the app and over MCP the same script comes from `timeline.export_script`.
