# Code mode: one TypeScript script instead of many calls

`run_script {source}` runs a TypeScript program inside SolidCraft. The program calls the same commands as `batch`, plus its own maths, loops and checks, in one tool call. Use it when a part needs more than a few steps, computed positions, or a check between steps. For one or two quick changes, `call_command` is enough.

The script is TypeScript with the types stripped, not checked. It runs in a sandbox: no files, network, clock or `Math.random`, and `Math.sin` and the rest give the same bits on every machine. Write powers as `Math.pow(a, b)`: `**` is refused, because it would use the platform's maths.

## The shape of a script

- **Commands are functions.** Each takes its parameters by name in one object and returns the command's result: `solid.box({length: 80, width: 50, height: 6})`, `sketch.create({plane: "XY", name: "Base"})`, `inspect.measure({})`. The parameters are those `find_commands` and `describe_command` show. `cmd("solid.box", {...})` reaches any command by its id.
- **A failed command throws** a `CommandError` with `e.command` and `e.error.message`. Catch it to try something else. Uncaught, it ends the run with the script's line and column.
- **The last expression is the reply's `value`.** `console.log(...)` goes to `output`.
- **No top-level `await`.** Commands return at once, so none is needed. `async` functions and `then` callbacks do run, after the last statement; `main()` as the last expression gives what it resolves to, and a rejection nobody handles fails the run.
- **Types:** `call_command engine.script_types {"commands": ["solid", "sketch.rectangle"]}` returns the `.d.ts` of those families: every parameter with its type and documentation, and each command's result type. Ask for the families you use; all of them is over a megabyte.

## Checked steps

Write down what the design must measure, and let SolidCraft check it as it builds:

- **A step's expectation:** the second argument of any command. `solid.extrude({distance: "T", name: "Plate"}, {expect: {bodies: 1, volume_mm3: 80 * 50 * 6}})` checks the design right after that step. Keys: `volume_mm3` with `tol` (relative, default 0.002), `bodies`, `bbox: {min: [x, y, z], max: [x, y, z]}` (each coordinate within 0.05 mm).
- **`expect({...})`** checks the design as it is, anywhere in the script, with the same keys. It returns what it measured.
- **`check(ok, "what")`** fails the script with `check failed: what` when `ok` is false. Use it for your own numbers: hole positions, counts, walls.

Each step that can change geometry is listed in the reply's `steps`, with its script `line`, its `command` and its `delta`: the bodies `added`, `removed` and `changed`, the design's `total` (bodies, volume and its change) and `valid`. For a long script pass `steps: false`: every step is still checked (unless you also pass `deltas: false`), but only the ones with a problem or a warning are listed. A join that went through but made a separate body is not a problem to that check, so give such steps an `expect`, or keep the full list to compare with your plan.

**The run stops at the first wrong step:**
- a command error that the script does not catch;
- an expectation that does not hold;
- a step that leaves the design invalid: a feature that fails now and did not before, or a body that no longer encloses a volume. Pass `allow_invalid: true` to carry on past one.

Expectations and invalid steps can't be caught by `try`/`catch`. The reply then has `error` (its `type`, `message`, `line`, `column` and `source_line`) and `failed_step` (the step number, line, command and why: the expectation's measured and expected numbers, or the delta's `problems`). The design goes back to where it was before the script, so fix the line and run the whole script again. If someone else changed the design meanwhile, it does not go back: the reply says `rolled_back: false` and why in `rollback_refused`. Pass `rollback: false` to keep the steps that ran.

## Trying a change first

`dry_run: true` runs every step, measures it and returns the steps and deltas, then puts the design back as it was (not when someone else changed it meanwhile: `rollback_refused`). A dry run never writes a file: it refuses any command that reaches files, documents or settings (`file.save`, `file.export`). Use it to try a parameter change or a risky feature before keeping it.

## Example: parametric plate with 4 counterbored holes

The worked example from `reference.md` as one script. Its numbers come from the parameters, and each stage is checked.

```ts
const L = 80, W = 50, T = 6, inset = 8, r = 5;
for (const [name, value] of [["L", L], ["W", W], ["T", T], ["inset", inset]] as const) {
  parameters.add({ name, expression: `${value} mm` });
}
sketch.create({ plane: "XY", name: "PlateSketch" });
sketch.draw.dimensioned({
  command: "sketch.rectangle.center",
  params: { center: [0, 0], corner: [L / 2, W / 2] },
  dimensions: { width: "L", height: "W" },
});
sketch.finish({});
solid.extrude({ distance: "T", name: "Plate" }, { expect: { bodies: 1, volume_mm3: L * W * T } });
const corners = [[1, 1], [-1, 1], [1, -1], [-1, -1]].map(([sx, sy]) => [sx * L / 2, sy * W / 2, T / 2]);
solid.fillet({ edges: corners, radius: r, name: "Corners" });
const plate = L * W * T - 4 * r * r * (1 - Math.PI / 4) * T;
expect({ volume_mm3: plate });

sketch.create({ plane: "XY", name: "HolePts", offset: "T" });
sketch.point({ point: [L / 2 - inset, W / 2 - inset] });
sketch.dimension({ entities: ["origin", "p1"], type: "horizontal", value: "L/2 - inset" });
sketch.dimension({ entities: ["origin", "p1"], type: "vertical", value: "W/2 - inset" });
sketch.finish({});
solid.hole({ sketch: "HolePts", diameter: 3.4, type: "counterbore", cb_diameter: 6.5, cb_depth: 3.3, name: "Hole" });
solid.pattern.rectangular({
  features: ["Hole"], dir1: [-1, 0, 0], count1: 2, spacing1: "L - 2*inset",
  dir2: [0, -1, 0], count2: 2, spacing2: "W - 2*inset", name: "Holes",
});
const hole = Math.PI * 1.7 * 1.7 * (T - 3.3) + Math.PI * 3.25 * 3.25 * 3.3;
expect({ bodies: 1, volume_mm3: plate - 4 * hole, tol: 1e-5 });

const holes = inspect.holes({}).holes;
check(holes.length === 4, `4 holes, found ${holes.length}`);
check(holes.every((h: any) => Math.abs(Math.abs(h.center[0]) - (L / 2 - inset)) < 1e-6), "holes inset from the ends");
({ volume: inspect.measure({}).total.volume_mm3, holes: holes.length })
```

The value is about `{volume: 23335.2, holes: 4}`. Then, to try a longer plate without keeping it:

```ts
parameters.change({ name: "L", expression: "120 mm" }, { expect: { bodies: 1, volume_mm3: 35335.2, tol: 1e-5 } });
inspect.holes({}).holes.map((h: any) => h.center[0])
```

sent with `dry_run: true`, which returns the hole positions at L = 120 and leaves L at 80.

## Example: loops and computed positions

A flange with a bolt circle worked out in the script, each hole checked as it goes in:

```ts
const R = 40, t = 10, bolt = 6.6, pcd = 60, n = 6;
solid.cylinder({ diameter: 2 * R, height: t, base: [0, 0, 0], name: "Flange" }, { expect: { bodies: 1, volume_mm3: Math.PI * R * R * t } });
let volume = Math.PI * R * R * t;
for (let i = 0; i < n; i++) {
  const a = (2 * Math.PI * i) / n;
  volume -= Math.PI * Math.pow(bolt / 2, 2) * t;
  solid.hole({ position: [(pcd / 2) * Math.cos(a), (pcd / 2) * Math.sin(a), t], diameter: bolt, name: `Bolt${i + 1}` },
    { expect: { volume_mm3: volume } });
}
inspect.holes({}).holes.length
```

For holes that must follow a parameter after the script ends, build them from a sketch or a pattern driven by parameters, as in the plate above: a loop's numbers are fixed once the script has run.

## When a run fails

- Read `error.message` and `failed_step`. The line is your script's own line, even when the failing call is inside your own function.
- Fix that line and send the whole script again: with `rolled_back: true` the failed run left nothing behind. With `rolled_back: false`, inspect the design first and undo or delete what the script made.
- A `CommandError` message names the parameter and what it expected (`diameter: expression: expected a length, got a mass`). For a parameter you are not sure of, `find_commands {"query": "solid.hole", "detail": true}`.
- A script that runs too long or too deep stops with `type: "limit"` or `"cancelled"`; nothing is kept. A script may run for two minutes. For a build with slow features, pass `timeout_ms`, up to 600000 (ten minutes).
