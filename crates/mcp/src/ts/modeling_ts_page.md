# solidcraft-modeling: building with run_script (TypeScript)

run_script's description lists the verbs, the twenty common commands with their parameters and the reply shapes. Write the
program straight away; read more only for a command it does not list.

## Habits that work
- One run_script call per stage: build, then check, in the same program. A failure rolls the whole call back and names the
  script's line, so fix that line and send the program again.
- Make sizes parameters (`param`) and pass them by name or as expressions ("width/2 - inset"): they then follow edits.
- Position holes and points by dimensions or expressions, never computed numbers. A plain number never follows a parameter.
- Pick faces with `body.face("+z")` (one face, or an error naming the candidates), edges with a world point on them.
- A sketch region inside a ring needs `profiles: [{point: [x, y]}]` with a point inside the ring.
- Check with numbers you worked out first (`inspect.measure`, `inspect.holes`), then change a parameter and check again.
- `model_as_code` shows the design as this code, with every dimension's expression; edit a parameter rather than rebuilding.

## Worked example (runs as written): a plate with a boss, a bore and a chamfer, following its parameters
```ts
const d = param("d", 40), h = param("h", 12), t = param("t", 6);
const base = box("Base", { length: 60, width: 60, height: t, center: [0, 0, "t/2"], feature: "Plate" });
sketch.create({ plane: { face: base.face("+z").point }, name: "BossSketch" });
sketch.circle.center({ center: [0, 0], radius: "d/2" });
sketch.finish({});
solid.extrude({ distance: h, operation: "join", name: "Boss" });
solid.hole({ position: [0, 0, "t + h"], diameter: 10, name: "Bore" });
solid.chamfer({ edges: [[20, 0, 18]], distance: 1, name: "TopChamfer" });
const holes = inspect.holes({}).holes;
check(holes.length === 1 && holes[0].through, "one through bore");
parameters.change({ name: "h", expression: "20 mm" });
const top = inspect.measure({}).bodies[0].bbox.max[2];
check(Math.abs(top - 26) < 1e-6, `boss follows h: top at ${top}`);
parameters.change({ name: "h", expression: "12 mm" });
({ volume: inspect.measure({}).total.volume_mm3, bore: inspect.holes({}).holes[0].center })
```

## More
- reference.md (28 KB, `skill_reference {skill: "solidcraft-modeling", file: "reference.md"}`): every command shape, ids,
  plane axes and the known traps of this version.
- `find_commands {query}`: one command's parameters.
