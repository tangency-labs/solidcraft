import { expect, test } from "bun:test";
import { editSource, indexSource } from "../src/edit-source.ts";
import { documentToTsx } from "../src/index.ts";

const plate = `import { defineParams, model } from "solidcraft";
// pitch and d={4} here are just text.
throw new Error("never execute");
export const params = defineParams({
  pitch: { type: "number", default: /* mm */ 20, unit: "mm", label: "Pitch" },
  copies: { id: "holeCount", type: "int", default: 4 },
});
export default model(params, ({ pitch, copies }) => (
  <part id="plate">
    <box id="base" size={[100, 40, 6]} />
    {/* Keep the seed separate. */}
    <hole id="seed" name="Drill" at={[10,10,6]} d={4} />
    <linearPattern id="row" seed="seed" count={copies} dx={pitch} />
  </part>
));`.replaceAll("\n", "\r\n");
const ids = (s: string) => indexSource(s).map(i => i.id);

test("named value aliases preserve imports, comments and references through parameter edits", () => {
  const imports = [
    "// Keep these names, including pitch in this comment.",
    "import { defineParams as dimensions, type ParamSpec } from 'solidcraft';",
    'import { /* renderer */ model as design } from "solidcraft";',
  ].join("\r\n");
  const source = plate.replace(/^import .*/, imports)
    .replace("= defineParams(", "= dimensions(")
    .replace("default model(", "default design(");
  const renamed = editSource(source, { op: "renameKey", id: "pitch", key: "spacing" });
  const edited = editSource(renamed, { op: "setNumber", id: "pitch", field: "default", value: 26 });
  expect(edited).toBe(source
    .replace("pitch: {", 'spacing: { id: "pitch",')
    .replace("*/ 20", "*/ 26")
    .replace("({ pitch, copies })", "({ spacing, copies })")
    .replace("dx={pitch}", "dx={spacing}"));
  expect(ids(edited)).toEqual(ids(plate));
});

test("missing, type-only, unrelated and ambiguous helper bindings prevent edits", () => {
  for (const imports of [
    "",
    'import { model } from "solidcraft";',
    'import { defineParams } from "solidcraft";',
    'import type { defineParams, model } from "solidcraft";',
    'import { type defineParams, model } from "solidcraft";',
    'import { defineParams, type model } from "solidcraft";',
    'import { defineParams, model } from "./solidcraft";',
    'import { defineParams } from "solidcraft"; import { model } from "other";',
    'import model, { defineParams } from "solidcraft";',
    'import { defineParams, box as model } from "solidcraft";',
    'import { defineParams as model, model as defineParams } from "solidcraft";',
    'import { defineParams, model } from "solidcraft"; import { other as model } from "other";',
    'import { defineParams, model, model as second } from "solidcraft";',
    'import { defineParams, model } from "solidcraft"; const model = other;',
    'import { defineParams as make, model } from "solidcraft"; const defineParams = make;',
  ]) {
    const source = plate.replace(/^import .*/, imports);
    expect(() => editSource(source, { op: "setNumber", id: "pitch", field: "default", value: 24 }))
      .toThrow(/model.tsx:\d+:\d+: (expected a named value import|ambiguous import)/);
  }
});

test("edit two literals by ID and preserve every other byte", () => {
  expect(ids(plate)).toEqual(["pitch", "holeCount", "base", "seed", "row"]);
  const row = indexSource(plate).at(-1)!;
  expect(row.seed).toBe("seed");
  expect(plate.slice(row.start, row.end)).toBe('<linearPattern id="row" seed="seed" count={copies} dx={pitch} />');
  const pitched = editSource(plate, { op: "setNumber", id: "pitch", field: "default", value: 24 });
  const drilled = editSource(pitched, { op: "setNumber", id: "seed", field: "d", value: 5.5 });
  expect(drilled).toBe(plate.replace("*/ 20", "*/ 24").replace("]} d={4}", "]} d={5.5}"));
  expect(editSource(drilled, { op: "setNumber", id: "holeCount", field: "default", value: 3 }))
    .toBe(drilled.replace("default: 4", "default: 3"));
});

test("rename a key through expressions and keep the old identity for subsequent edits", () => {
  const source = plate.replace("dx={pitch}", "dx={pitch.mul(2).add(pitch)}");
  const renamed = editSource(source, { op: "renameKey", id: "pitch", key: "spacing" });
  expect(renamed).toContain('spacing: { id: "pitch",');
  expect(renamed).toContain("({ spacing, copies })");
  expect(renamed).toContain("dx={spacing.mul(2).add(spacing)}");
  expect(renamed).toContain("// pitch and d={4}");
  const label = editSource(renamed, { op: "rename", id: "pitch", name: "Spacing" });
  expect(label).toBe(renamed.replace('"Pitch"', '"Spacing"'));
  const count = editSource(label, { op: "rename", id: "holeCount", name: "Copies" });
  expect(count).toContain('label: "Copies", id: "holeCount"');
  expect(ids(count)).toEqual(ids(plate));
});

test("insert, reorder and remove one parameter without touching the model", () => {
  const added = editSource(plate, { op: "insertParam", key: "width", value: 40, unit: "mm", before: "holeCount" });
  expect(added).toContain('width: { type: "number", default: 40, unit: "mm" },\r\n  copies:');
  expect(ids(added).slice(0, 3)).toEqual(["pitch", "width", "holeCount"]);
  const moved = editSource(added, { op: "move", id: "width", before: "pitch" });
  expect(ids(moved).slice(0, 3)).toEqual(["width", "pitch", "holeCount"]);
  const removed = editSource(moved, { op: "remove", id: "width" });
  expect(ids(removed)).toEqual(ids(plate));
  expect(removed.split("export default")[1]).toBe(plate.split("export default")[1]);
  expect(removed).toContain("/* mm */ 20");
});

test("remove unused bindings, including the last declaration, with real comma tokens", () => {
  const unused = plate.replace("dx={pitch}", "dx={20}").replace("count={copies}", "count={3}")
    .replace("pitch, copies", "pitch /* , */, copies").replace("4 },", "4 }");
  const one = editSource(unused, { op: "remove", id: "holeCount" });
  expect(one).toContain("({ pitch /* , */ })");
  const empty = editSource(one, { op: "remove", id: "pitch" });
  expect(ids(empty)).toEqual(["base", "seed", "row"]);
  expect(empty).toContain("({  /* , */ })");
  const added = editSource(empty, { op: "insertParam", id: "length", key: "width", value: 10 });
  expect(ids(added)[0]).toBe("length");
});

test("feature changes keep seed references stable and reject invalid timeline order", () => {
  const added = editSource(plate, { op: "insertFeature", id: "pilot", feature: { kind: "hole", at: [10, 20, 6], d: 2 } });
  const moved = editSource(added, { op: "move", id: "pilot", before: "row" });
  expect(ids(moved).slice(-3)).toEqual(["seed", "pilot", "row"]);
  const renamed = editSource(moved, { op: "rename", id: "seed", name: 'A "quoted" name' });
  expect(indexSource(renamed).find(i => i.id === "seed")?.name).toBe('A "quoted" name');
  expect(renamed).toContain('seed="seed"');
  expect(() => editSource(renamed, { op: "move", id: "row", before: "seed" })).toThrow(/earlier seed/);
  const removed = editSource(renamed, { op: "remove", id: "pilot" });
  expect(ids(removed)).toEqual(ids(plate));
});

test("add a pattern, change count and pitch, then remove the pattern before its seed", () => {
  const plain = editSource(plate, { op: "remove", id: "row" });
  const row = editSource(plain, {
    op: "insertFeature", id: "across",
    feature: { kind: "linearPattern", seed: "seed", count: 3, dx: 20 },
  });
  const resized = editSource(row, { op: "setNumber", id: "across", field: "count", value: 4 });
  const flipped = editSource(resized, { op: "setNumber", id: "across", field: "dx", value: -15 });
  expect(flipped).toContain('\r\n    <linearPattern id="across" seed="seed" count={4} dx={-15} />');
  expect(editSource(flipped, { op: "setNumber", id: "across", field: "dx", value: 20 })).toBe(resized);
  const noRow = editSource(flipped, { op: "remove", id: "across" });
  expect(ids(editSource(noRow, { op: "remove", id: "seed" }))).toEqual(["pitch", "holeCount", "base"]);
});

test("reject invalid edits before they can change the source", () => {
  expect(() => editSource(plate, { op: "setNumber", id: "seed", field: "d", value: NaN })).toThrow(/finite/);
  expect(() => editSource(plate, { op: "setNumber", id: "holeCount", field: "default", value: 2.5 })).toThrow(/invalid/);
  expect(() => editSource(plate, { op: "insertParam", key: "x; run()", value: 0 })).toThrow(/unsupported parameter key/);
  expect(() => editSource(plate, { op: "move", id: "pitch", before: "row" })).toThrow(/wrong list/);
  expect(() => editSource(plate, { op: "remove", id: "base" })).toThrow(/plate box/);
});

test("refuse broken dependencies or overwriting a linked dimension", () => {
  expect(() => editSource(plate, { op: "remove", id: "pitch" })).toThrow(/model.tsx:13:\d+: referenced parameter pitch/);
  expect(() => editSource(plate, { op: "remove", id: "seed" })).toThrow(/referenced seed seed/);
  expect(() => editSource(plate, { op: "setNumber", id: "row", field: "dx", value: 3 })).toThrow(/numeric literal/);
  expect(() => editSource(plate, { op: "renameKey", id: "pitch", key: "copies" })).toThrow(/duplicate property/);
  expect(() => editSource(plate, { op: "renameKey", id: "pitch", key: "holeCount" })).toThrow(/ambiguous id/);
  expect(() => editSource(plate, { op: "remove", id: "copies" })).toThrow(/unknown id copies/);
});

test("decline ambiguous, malformed and dynamic sources with a location", () => {
  for (const bad of [
    plate.replace('id="row"', 'id="seed"'),
    plate.replace('id="row"', 'id="plate"'),
    plate.replace('id="row"', 'id="s&#101;ed"'),
    plate.replace("*/ 20", "*/ compute()"),
    plate.replace("d={4} />", "d={4} d={5} />"),
    plate.replace("d={4} />", "{...props} />"),
    plate.replace("dx={pitch}", "dx={compute(pitch)}"),
    plate.replace("dx={pitch}", "dx={pitch.mul(copies)}"),
    plate.replace("dx={pitch}", "dx={pitch} count2={3}"),
    plate.replace("dx={pitch}", "dx={pitch} dy={15}"),
    plate.replace("d={4} />", 'd={4} thread="M4" />'),
    plate.replace("pitch, copies", "pitch: step, copies"),
    plate + "const x = params.pitch;",
    plate.slice(0, -3),
  ]) expect(() => indexSource(bad)).toThrow(/model.tsx:\d+:\d+:/);
});

test("an exported parameter can share the seed's role name without colliding with its ID", () => {
  const source = documentToTsx({
    format: "solidcraft/95", units: "mm", name: "plate",
    params: [{ name: "drill", unit: "mm", expr: "4" }, { name: "pitch", unit: "mm", expr: "15" }],
    features: [
      { type: "box", id: 1, name: "Blank", centred: true, body_names: ["plate"], corner: [0, 0, 0], length: "60", width: "30", height: "6" },
      { type: "hole", id: 2, name: "Drill", position: [10, 0, 3], direction: [0, 0, -1], diameter: "drill" },
      { type: "pattern", id: 3, name: "Row", features: [2], pattern: { type: "rectangular", dir1: [-1, 0, 0], count1: "2", spacing1: "pitch" } },
    ],
  });
  expect(source).toStartWith('/** @jsxImportSource solidcraft */\nimport { defineParams, model } from "solidcraft";');
  expect(source.match(/export const params = defineParams\(/g)).toHaveLength(1);
  expect(indexSource(source).at(-1)?.seed).toBe("drill-feature");
  expect(() => editSource(source, { op: "setNumber", id: "drill-feature", field: "d", value: 6 })).toThrow(/numeric literal/);
  expect(editSource(source, { op: "renameKey", id: "pitch", key: "gap" })).toContain("dx={gap.mul(-1)}");
});
