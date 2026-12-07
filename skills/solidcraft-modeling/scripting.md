# Scripts: many commands in one call (`run_script`)

`run_script {code}` runs one Rhai script. The script calls commands, does its own maths, loops and
checks, and can read results (measure, inspect) and decide what to do next, all in one tool call.
Use it when the next step depends on a number you would otherwise compute between calls: patterns
from a formula, a measured adjustment loop, a table of sizes. A fixed list of steps is just as
good as a `batch`.

The command list, generated from SolidCraft's registry, is `script-commands.md` next to this file
(`skill_reference {"skill":"solidcraft-modeling","file":"script-commands.md"}`). Command parameters
and traps are the same as in `reference.md`.

## Commands

- A command id's dots become `::`: `solid.box` is `solid::box`, `sketch.rectangle.two_point` is
  `sketch::rectangle::two_point`.
- A segment that is a Rhai keyword gets a trailing `_`: `file.export` is `file::export_`,
  `file.new` is `file::new_`, `sketch.break` is `sketch::break_`, `solid.thread` is `solid::thread_`.
- `cmd("solid.box", #{...})` calls any command by its exact id.
- Each command takes one map, the same keys and values as its JSON parameters, or nothing:
  `edit::undo()`.
- It returns its JSON result as a map. Read fields with `.`: `m.total.volume_mm3`.
- A failing command throws `#{ command, error }`. Catch it with `try { ... } catch (e) { ... }`;
  uncaught, the script stops and the design goes back to where it started.

## Rhai for Python writers

| Python | Rhai |
|---|---|
| `x = 1` | `let x = 1;` (statements end with `;`) |
| `{"a": 1}` | `#{ a: 1 }` |
| `[1, 2]` | `[1, 2]` |
| `for i in range(6):` | `for i in 0..6 { }` (`0..=6` includes 6) |
| `for p in points:` | `for p in points { }` |
| `f"r={r}"` | `` `r=${r}` `` |
| `def f(a): return a*2` | `fn f(a) { a * 2 }` (functions can't see outer `let` variables: pass them in) |
| `math.pi`, `math.sin` | `PI`, `sin(x)` (radians), `cos`, `atan2`, `sqrt`, `abs`, `min`, `max`, `round`, `floor` |
| `7 / 2 == 3.5` | `7 / 2 == 3` (integer division); write `7.0 / 2` |
| `None` | `()` |
| `lst.append(x)` | `lst.push(x)` |
| `len(lst)` | `lst.len()` |

- Mixing integers and floats is fine in `+ - * /`; `2 * PI * i / n` gives a float.
- Keys that are Rhai reserved words are quoted: `#{ "thread": true }`, read back as
  `m["thread"]`. The parse error says so.
- Map keys come back sorted, not in the order a command wrote them.
- `print(x)` lines come back in `output`. The script's last expression comes back as `value`.

## Reply and failures

- Success: `{"ok": true, "value": ..., "output": "...", "commands": ["solid.box", ...]}`, plus
  `failing` when a feature fails after the script, as `batch` reports it.
- Failure: `{"ok": false, "message", "error": {"type", "line", "column", ...}, "source_line",
  "rolled_back": true, "commands"}`. Fix the line it names and send the whole script again.
  `error.type` is `compile` (did not parse), `runtime` (a type error, an unknown name: the message
  suggests the closest command), `command` (a command failed: `error.error` is its own message),
  `limit` or `cancelled`.
- `rollback: false` keeps what ran before the error.
- Commands run as a batch step runs them, each its own undo step. With `rollback` on, commands
  that switch design tabs or change the window layout are refused.
- Limits: 10 million operations, 60 s (commands included), 5,000 command calls, 64 KiB of
  script. No files, network, clock or randomness; `sleep` and `import` are not available.

## Examples

A plate with a bolt circle, checked against the volume computed by hand:

```rhai
let l = 80.0; let w = 80.0; let t = 10.0;
let pcd = 50.0; let n = 8; let d = 6.6;
solid::box(#{ length: l, width: w, height: t, corner: [-l / 2, -w / 2, 0] });
for i in 0..n {
    let a = 2.0 * PI * i / n;
    solid::hole(#{ position: [pcd / 2 * cos(a), pcd / 2 * sin(a), t], diameter: d, depth: t });
}
let v = inspect::measure(#{}).total.volume_mm3;
let expected = l * w * t - n * PI * (d / 2) ** 2 * t;
if abs(v - expected) > 0.01 * expected { throw `volume ${v}, expected ${expected}`; }
v
```

Holes from a table:

```rhai
let holes = [[10, 10, 3.4], [70, 10, 3.4], [40, 30, 8.0]];
solid::box(#{ length: 80, width: 40, height: 6, corner: [0, 0, 0] });
for h in holes {
    solid::hole(#{ position: [h[0], h[1], 6], diameter: h[2], depth: 6 });
}
```

A measured loop: thin a wall until the part is under a mass budget.

```rhai
parameters::add(#{ name: "wall", expression: "4 mm" });
solid::box(#{ length: 60, width: 40, height: "wall", corner: [0, 0, 0] });
let wall = 4.0;
while inspect::measure(#{}).total.volume_mm3 > 7000.0 && wall > 1.0 {
    wall -= 0.5;
    parameters::change(#{ name: "wall", expression: `${wall} mm` });
}
wall
```

Try a step and fall back:

```rhai
solid::box(#{ length: 20, width: 20, height: 20, corner: [0, 0, 0] });
let r = 3.0;
loop {
    try {
        solid::fillet(#{ edges: [[10, 0, 20]], radius: r });
        break;
    } catch (e) {
        print(`radius ${r} failed: ${e.error}`);
        r /= 2;
        if r < 0.2 { break; }
    }
}
r
```

Your own helper functions (they see only their arguments):

```rhai
fn polar(r, deg) { let a = deg * PI / 180.0; [r * cos(a), r * sin(a)] }
solid::cylinder(#{ radius: 30, height: 5 });
for deg in [0, 120, 240] {
    let p = polar(20.0, deg);
    solid::hole(#{ position: [p[0], p[1], 5], diameter: 4, depth: 5 });
}
```
