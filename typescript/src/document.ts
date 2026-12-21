// Opt-in export of a small native history (crates/doc/src/document.rs). Keep a
// positive list of fields: an unfamiliar modelling choice must stop the export.
import { CompileError, tidy } from "./compile.ts";
import { defineParams, isBindingKey, type ParamSpec } from "./params.ts";

type Fields = Record<string, unknown>;
export type Dimension = number | { param: string };

function check(ok: unknown, what: string): asserts ok {
  if (!ok) throw new CompileError(`Cannot export TSX: ${what}`);
}

function fields(value: unknown, where: string, allowed: string): Fields {
  check(value && typeof value === "object" && !Array.isArray(value), `expected an object at ${where}`);
  const keys = allowed.split(" ");
  for (const key of Object.keys(value)) check(keys.includes(key), `unsupported field ${where}.${key}`);
  return value as Fields;
}

function name(value: unknown, where: string): string {
  check(typeof value === "string" && value.trim() && value === value.trim(), `invalid ${where}`);
  return value;
}

// Expr is text. Accept only decimal literals (optionally in mm) and direct
// references below. Never interpolate arbitrary expression text into source.
function literal(x: unknown, unit: string, where: string): number {
  if (typeof x === "string") {
    const match = /^([+-]?(?:\d+(?:\.\d*)?|\.\d+))\s*(mm)?$/.exec(x.trim());
    check(match && (!match[2] || unit === "mm"), `unsupported expression at ${where}: ${JSON.stringify(x)}`);
    x = Number(match[1]);
  }
  check(typeof x === "number" && Number.isFinite(x) && tidy(x) === x, `invalid or imprecise number at ${where}`);
  return x;
}

function parameters(params: unknown) {
  check(Array.isArray(params), "expected params");
  const schema: Record<string, Extract<ParamSpec, { type: "number" }>> = {};
  for (const entry of params) {
    const p = fields(entry, "param", "name expr unit model comment");
    const key = name(p.name, "parameter name");
    check(!(key in schema) && isBindingKey(key), `duplicate or unsupported parameter ${key}`);
    check(p.model === undefined || p.model === false, `model parameter ${key}`);
    check(p.unit === "mm" || p.unit === "", `unsupported unit for ${key}`);
    check(p.comment === undefined || typeof p.comment === "string", `invalid comment for ${key}`);
    const value = literal(p.expr, p.unit, key);
    schema[key] = { type: "number", default: value, unit: p.unit, comment: p.comment };
  }
  return defineParams(schema);
}

function triple(value: unknown, where: string): unknown[] {
  check(Array.isArray(value) && value.length === 3, `expected three coordinates at ${where}`);
  return value;
}

function single(value: unknown, expected: unknown): boolean {
  return Array.isArray(value) && value.length === 1 && value[0] === expected;
}

/** Read a plate history without evaluating expressions or producing code. */
export function readPlate(input: unknown) {
  const doc = fields(input, "document", "format format_pending name units params features next_id next_component_color_index reserved_body_names");
  check(doc.format === "solidcraft/95" || doc.format === "solidcraft/96" || doc.format === "solidcraft/97", "expected a current SolidCraft document");
  check(doc.units === "mm", "only millimetre documents are supported");
  const schema = parameters(doc.params);
  check(Array.isArray(doc.features) && doc.features.length === 3, "expected a box, a hole and a rectangular pattern");
  const [first, second, third] = doc.features;
  const ids = new Set<number>();
  const names = new Set<string>();
  let dimension = 0;
  function feature(value: unknown, type: string, extra: string, inputs: number): Fields & { id: number; name: string } {
    const f = fields(value, type, "id name type suppressed component param_names " + extra);
    check(f.type === type, `expected ${type}, got ${JSON.stringify(f.type)}`);
    check(typeof f.id === "number" && Number.isSafeInteger(f.id) && f.id > 0 && !ids.has(f.id), `invalid or duplicate ${type} id`);
    ids.add(f.id);
    const label = name(f.name, type + " name");
    check(!names.has(label), `duplicate feature name ${label}`);
    names.add(label);
    check(f.suppressed === undefined || f.suppressed === false, `suppressed ${label}`);
    check(f.component === undefined || f.component === 0, `non-root component on ${label}`);
    if (f.param_names !== undefined) {
      check(Array.isArray(f.param_names) && f.param_names.length === inputs &&
        f.param_names.every((v, i) => v === "d" + (dimension + i + 1)), `custom dimension names on ${label}`);
    }
    dimension += inputs;
    return { ...f, id: f.id, name: label };
  }

  const box = feature(first, "box", "corner centred length width height operation body_names requested_body_names", 3);
  check(box.operation === undefined || box.operation === "new_body", "box must make a new body");
  check(box.centred === undefined || typeof box.centred === "boolean", "invalid box.centred");
  check(Array.isArray(box.body_names) && box.body_names.length === 1, "expected one plate body");
  const body = name(box.body_names[0], "body name");
  check(box.requested_body_names === undefined || single(box.requested_body_names, body), "conflicting body names");

  const hole = feature(second, "hole", "hole position at direction diameter depth face_names participants name_kept_by",
    second?.depth !== undefined ? 2 : 1);
  check(hole.hole === undefined || fields(hole.hole, "hole.hole", "type").type === "simple", "expected a simple hole");
  check(hole.participants === undefined || single(hole.participants, body), "hole must target the plate");
  check(hole.face_names === undefined || single(hole.face_names, `F${box.id}:+z`), "expected the plate's top face");
  check(hole.name_kept_by === undefined || (Array.isArray(hole.name_kept_by) && !hole.name_kept_by.length), "split plate");
  const [x, y, z] = triple(hole.direction, "hole.direction");
  check(x === 0 && y === 0 && z === -1, "expected drilling along -Z");
  triple(hole.position, "hole.position").forEach((v) => check(typeof v === "number" && Number.isFinite(v), "invalid hole.position"));

  const layout = fields(third?.pattern, "pattern", "type dir1 count1 spacing1 dir2 count2 spacing2");
  const grid = ["dir2", "count2", "spacing2"].some((k) => Object.hasOwn(layout, k));
  const pattern = feature(third, "pattern", "features pattern blend_copies_together", grid ? 4 : 2);
  check(layout.type === "rectangular", "expected a rectangular pattern");
  check(single(pattern.features, hole.id), `pattern must use hole ${hole.id} as its only seed`);

  function expr(x: unknown, where: string, kind: "length" | "count" | "spacing" = "length"): Dimension {
    const unit = kind === "count" ? "" : "mm";
    const param = typeof x === "string" && Object.hasOwn(schema, x) ? schema[x] : undefined;
    check(!param || param.unit === unit, `wrong unit at ${where}`);
    const v = param ? param.default : literal(x, unit, where);
    if (kind === "count") check(Number.isSafeInteger(v) && v > 0, `invalid count at ${where}`);
    if (kind === "spacing") check(v > 0, `expected positive spacing at ${where}`);
    return param && typeof x === "string" ? { param: x } : v;
  }

  const point = (v: unknown, where: string) => triple(v, where).map((x, i) => expr(x, `${where}[${i}]`));
  const directions = (grid ? [1, 2] : [1]).map((i) => {
    const dir = triple(layout["dir" + i], "dir" + i);
    const axis = dir.findIndex((n) => n === 1 || n === -1);
    check((axis === 0 || axis === 1) && dir.every((n, j) => j === axis || n === 0), `expected an X or Y axis at dir${i}`);
    return {
      axis, negative: dir[axis] === -1,
      spacing: expr(layout["spacing" + i], "spacing" + i, "spacing"),
      count: expr(layout["count" + i], "count" + i, "count"),
    };
  });
  check(!grid || directions[0]!.axis !== directions[1]!.axis, "expected distinct grid directions");

  return {
    schema, body,
    box: {
      id: box.id, name: box.name, centred: box.centred === true,
      corner: point(box.corner, "box.corner"),
      size: ["length", "width", "height"].map((k) => expr(box[k], "box." + k)),
    },
    hole: {
      id: hole.id, name: hole.name,
      // position is the original pick. Only at follows parameter edits.
      at: point(hole.at === undefined ? hole.position : hole.at, "hole.at"),
      diameter: expr(hole.diameter, "hole.diameter"),
      depth: hole.depth === undefined ? undefined : expr(hole.depth, "hole.depth"),
    },
    pattern: { id: pattern.id, name: pattern.name, seed: hole.id, directions },
  };
}
