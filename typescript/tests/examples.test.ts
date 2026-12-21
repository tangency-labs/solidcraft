// Each example builds into a SolidCraft design, saves, reopens and rebuilds to the same body,
// with the volume worked out by hand; and the saved design's parameters still drive it
// (`solidcraft-cli eval --param`), which only works when the history is real.
import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build, documentToTsx, locateCli, reopen, Session, type Module } from "../src/index.ts";
import { editSource, indexSource } from "../src/edit-source.ts";
import * as plate from "../examples/plate.tsx";

const dir = mkdtempSync(join(tmpdir(), "solidcraft-ts-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const PI = Math.PI;

test("the native design keeps the expressions and the pattern points at the seed feature", async () => {
  const out = join(dir, "plate.json");
  await build(plate, { out, params: { pitch: 28 } });
  const { params, features } = await Bun.file(out).json();
  expect(params[0]).toMatchObject({ name: "pitch", expr: "28 mm" });
  expect(features).toHaveLength(3);
  expect(features[0]).toMatchObject({ type: "box", length: "(pitch * 2) + 20 mm" });
  expect(features[1]).toMatchObject({ type: "hole", name: "Drill", diameter: "diameter" });
  expect(features[2]).toMatchObject({
    type: "pattern", features: [features[1].id], pattern: { type: "rectangular", count1: "count", spacing1: "pitch" },
  });
});

/** The material a fillet of radius r takes off a 90° edge (or adds in a 90° corner), per mm. */
const round = (r: number) => r * r * (1 - PI / 4);
/** A counterbored hole: the bore below the counterbore, and the counterbore. */
const cbore = (d: number, t: number, cd: number, depth: number) => PI * (d / 2) ** 2 * (t - depth) + PI * (cd / 2) ** 2 * depth;

interface Case {
  file: string;
  body: string;
  faces?: number;
  /** The volume at the given parameter values (the defaults when empty). */
  volume: (p: Record<string, number>) => number;
  changes: Record<string, number>[];
}

const cases: Case[] = [
  {
    file: "plate.tsx",
    body: "Plate",
    faces: 9,
    volume: ({ pitch = 20, diameter = 4, count = 3 }) => ((2 * pitch + 20) * 20 - count * PI * (diameter / 2) ** 2) * 5,
    changes: [{ pitch: 28 }, { diameter: 6 }, { count: 2 }],
  },
  {
    file: "nema17-mount.tsx",
    body: "mount",
    faces: 23,
    volume: ({ size = 60, thickness: t = 6, corner = 6 }) => size * size * t - 4 * round(corner) * t - PI * 11.25 ** 2 * t - 4 * cbore(3.4, t, 6.5, 3),
    changes: [{ size: 80 }, { thickness: 8 }, { corner: 10 }],
  },
  {
    file: "bracket.tsx",
    body: "bracket",
    faces: 21,
    volume: ({ width = 50, leg = 40, t = 5, bend = 4 }) => width * (2 * leg * t - t * t) + round(bend) * width - 4 * cbore(4.5, t, 8, 2.5),
    changes: [{ width: 80 }, { leg: 60 }, { bend: 6 }],
  },
  {
    // Pappus: the revolved profile, less the top fillet's ring (its section's centroid sits
    // (10 - 3π)/(3(4 - π)) r inside the corner) and the blind bore.
    file: "knob.tsx",
    body: "knob",
    faces: 8,
    volume: ({ diameter = 30, height = 14, skirt = 4, shaft = 6 }) => {
      const r = diameter / 2;
      const hub = r - 3;
      const f = 2;
      const ring = round(f) * 2 * PI * (hub - (f * (10 - 3 * PI)) / (3 * (4 - PI)));
      return PI * r * r * skirt + PI * hub * hub * (height - skirt) - ring - PI * (shaft / 2) ** 2 * (height - 3);
    },
    changes: [{ diameter: 40 }, { height: 20 }, { shaft: 8 }],
  },
  {
    file: "flange.tsx",
    body: "flange",
    faces: 13,
    volume: ({ od = 80, bolts = 6, bore = 20 }) => {
      const hubR = bore / 2 + 8;
      const c = 1.5;
      return PI * (od / 2) ** 2 * 8 + PI * hubR * hubR * 12 - (c * c / 2) * 2 * PI * (hubR - c / 3) - PI * (bore / 2) ** 2 * 20 - bolts * PI * 3.3 ** 2 * 8;
    },
    changes: [{ bolts: 8 }, { od: 100 }, { bore: 16 }],
  },
  {
    // A loft between rectangles whose sides change linearly: h/6 (A0 + 4 Amid + A1).
    file: "tray.tsx",
    body: "tray",
    faces: 11,
    volume: ({ length = 80, width = 50, depth = 20, wall = 2 }) => {
      const prism = (h: number, a: [number, number], b: [number, number]) => (h / 6) * (a[0] * a[1] + (a[0] + b[0]) * (a[1] + b[1]) + b[0] * b[1]);
      const outer = prism(depth, [length - 10, width - 10], [length, width]);
      const inner = prism(depth - wall, [length - 10 - 2 * wall, width - 10 - 2 * wall], [length - 2 * wall, width - 2 * wall]);
      return outer - inner;
    },
    changes: [{ wall: 3 }, { depth: 30 }, { length: 120 }],
  },
];

const rel = (a: number, b: number) => Math.abs(a - b) / Math.max(1, Math.abs(b));

for (const c of cases) {
  test(`${c.file} builds a design that reopens, rebuilds and follows its parameters`, async () => {
    const cli = (await locateCli()).path;
    const mod = (await import(`../examples/${c.file}`)) as Module;
    const out = join(dir, c.file.replace(/\.tsx$/, ".sc"));
    const r = await build(mod, { out, cli });
    const body = r.bodies.find((b) => b.name === c.body);
    expect(body).toBeDefined();
    expect(r.bodies.length).toBe(1);
    expect(rel(body!.volume, c.volume({}))).toBeLessThan(1e-4);
    if (c.faces !== undefined) expect(body!.faces).toBe(c.faces);
    // every numeric parameter followed into an expression: nothing kept as a value
    expect(r.report.structural).toEqual([]);
    expect(r.report.fixed).toEqual([]);
    expect(r.report.nonlinear).toEqual([]);
    expect(r.reopened!.errors).toEqual([]);
    expect(r.reopened!.bodies.map((b) => b.name)).toEqual([c.body]);
    expect(rel(r.reopened!.bodies[0]!.volume, body!.volume)).toBeLessThan(1e-9);
    for (const change of c.changes) {
      const again = reopen(cli, out, Object.fromEntries(Object.entries(change).map(([k, v]) => [k, String(v)])));
      expect(again.errors).toEqual([]);
      expect({ change, rel: rel(again.bodies[0]!.volume, c.volume(change)) < 1e-4 }).toEqual({ change, rel: true });
    }
  });
}

test("a native hole grid stays editable by ID through TSX, build and reopen", async () => {
  const cli = (await locateCli()).path;
  const original = join(dir, "plate.json");
  const session = await Session.open({ cli, allowPaths: [dir] });
  try {
    await session.run("parameters.add", { name: "thickness", expression: "6 mm", unit: "mm" });
    await session.run("parameters.add", { name: "pitch", expression: "20 mm", unit: "mm" });
    await session.run("parameters.add", { name: "cols", expression: "3", unit: "" });
    await session.run("solid.box", { name: "Plate", body_name: "plate", length: 80, width: 50, height: "thickness", corner: [0, 0, 0] });
    await session.run("solid.hole", { name: "Bore", targets: ["plate"], diameter: 4, position: [10, 10, "thickness"], direction: [0, 0, -1] });
    await session.run("solid.pattern.rectangular", {
      name: "Grid", features: ["Bore"], dir1: [1, 0, 0], count1: "cols", spacing1: "pitch",
      dir2: [0, 1, 0], count2: 2, spacing2: "pitch",
    });
    await session.run("file.save", { path: original });
  } finally {
    await session.close();
  }

  // Load the emitted file under the package so Bun resolves its JSX runtime.
  const folder = join(import.meta.dir, "../out");
  mkdirSync(folder, { recursive: true });
  const temp = mkdtempSync(join(folder, "tsx-"));
  try {
    const input = await Bun.file(original).json();
    // Simulate gaps left by deleted features. A fresh build allocates new IDs.
    input.features[1].id = 42;
    input.features[2].id = 80;
    input.features[2].features = [42];
    input.next_id = 81;
    const tsx = join(temp, "plate.tsx");
    const source = documentToTsx(input);
    const items = indexSource(source);
    expect(items.map(i => i.id)).toEqual(["thickness", "pitch", "cols", "blank", "drill", "grid"]);
    expect(items.at(-1)?.seed).toBe("drill");
    expect(() => editSource(source, { op: "remove", id: "drill" })).toThrow("referenced seed");
    expect(() => editSource(source, { op: "remove", id: "pitch" })).toThrow("referenced parameter");
    const thicker = editSource(source, { op: "setNumber", id: "thickness", field: "default", value: 8 });
    const wider = editSource(thicker, { op: "setNumber", id: "pitch", field: "default", value: 24 });
    const drilled = editSource(wider, { op: "setNumber", id: "drill", field: "d", value: 5.5 });
    await Bun.write(tsx, drilled);
    const mod = await import(tsx);
    expect(mod.sourceIds).toEqual({ box: 1, hole: 42, pattern: 80, seed: 42 });
    const out = join(dir, "edited.sc");
    const result = await build(mod, { cli, out });
    expect(result.report.fixed).toEqual([]);
    expect(result.report.nonlinear).toEqual([]);
    expect(result.report.structural).toEqual([]);
    expect(result.reopened!.errors).toEqual([]);
    const volume = (t: number, cols: number) => (80 * 50 - 2 * cols * PI * (5.5 / 2) ** 2) * t;
    expect(result.reopened!.bodies[0]!.volume).toBeCloseTo(volume(8, 3), 5);
    const copy = join(dir, "reopened.json");
    const reopened = await Session.open({ cli, design: out, allowPaths: [dir] });
    try {
      const { holes } = await reopened.run("inspect.holes", { body: "plate" });
      expect(holes).toHaveLength(6);
      for (const x of [10, 34, 58]) for (const y of [10, 34]) {
        expect(holes).toContainEqual(expect.objectContaining({
          center: [x, y, 8], diameter: 5.5, depth: 8, through: true,
        }));
      }
      await reopened.run("file.save", { path: copy });
    } finally {
      await reopened.close();
    }
    const edited = await Bun.file(copy).json();
    expect(edited.params.map((p: { expr: string }) => p.expr)).toEqual(["8 mm", "24 mm", "3"]);
    expect(edited.features).toHaveLength(3);
    const [box, hole, grid] = edited.features;
    expect(box).toEqual(input.features[0]);
    expect(hole).toEqual({ ...input.features[1], id: hole.id, position: [10, 10, 8], diameter: "5.5" });
    expect(hole.id).not.toBe(42);
    expect(grid.features).toEqual([hole.id]);
    expect(grid.pattern).toEqual(input.features[2].pattern);
    expect(indexSource(documentToTsx(edited)).map(i => i.id)).toEqual(items.map(i => i.id));
    const again = reopen(cli, out, { thickness: "7", cols: "2" });
    expect(again.errors).toEqual([]);
    expect(again.bodies[0]!.volume).toBeCloseTo(volume(7, 2), 5);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});
