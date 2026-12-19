// History mirrors the editable native records, including sketches, persistent picks and
// assembly references. This is a data format. Only the native loader validates geometry.
import type { Element } from "./element.ts";

type Data = null | boolean | number | string | readonly Data[] | Fields;
type Fields = { readonly [key: string]: Data };
export type HistoryParameter = Fields & {
  readonly name: string;
  readonly expr: string;
  readonly unit: string;
  readonly model?: boolean;
  readonly comment?: string;
};

/** A native timeline ID, independent of the displayed name and position in the timeline. */
export type FeatureId = number;
// Top-level Expr fields of FeatureKind, stored as text even for constant lengths.
// Positions and directions remain numeric vectors.
const dimensionFields = ["length", "width", "height", "radius", "diameter", "distance", "angle",
  "thickness", "depth", "major", "minor", "wall"] as const;
type Dimensions = { readonly [K in typeof dimensionFields[number]]?: string | null };

export type HistoryFeature = Fields & Dimensions & {
  readonly id: FeatureId;
  readonly type: string;
  readonly name: string;
  readonly suppressed?: boolean;
  readonly component?: number;
  readonly body_names?: readonly string[];
  readonly edge_names?: readonly string[];
  readonly face_names?: readonly string[];
  readonly param_names?: readonly string[];
  readonly sketch?: FeatureId | Fields | null;
  readonly path_sketch?: FeatureId | null;
  readonly features?: readonly FeatureId[];
};

export type HistoryDocument = Fields & {
  readonly format: `solidcraft/${number}`;
  readonly units: string;
  readonly params: readonly HistoryParameter[];
  readonly features: readonly HistoryFeature[];
};
export type HistoryProperty = { name: string; value: Data };

const reserved = new Set(["__proto__", "constructor", "prototype"]);
const rootFields = new Set(["name", "format", "units", "params", "features"]);
const featureId = (id: unknown): id is number => typeof id === "number" && Number.isSafeInteger(id) && id > 0;

function check(ok: unknown, error: string): asserts ok {
  if (!ok) throw new TypeError("Invalid history: " + error);
}

function record(value: unknown): asserts value is Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value) &&
    [null, Object.prototype].includes(Object.getPrototypeOf(value)), "expected a plain object");
}

// Do not coerce values with toJSON(), invoke getters, round u64 identifiers or
// silently omit fields. Bound recursion independently of timeline length.
function validate(value: unknown, depth = 0): asserts value is Data {
  check(depth < 128, "nested data is too deep");
  if (value === null || typeof value === "boolean") return;
  if (typeof value === "number") {
    check(Number.isFinite(value) && (!Number.isInteger(value) || Number.isSafeInteger(value)),
      "expected a finite number and an exact JavaScript integer for integer values");
    return;
  }
  if (typeof value === "string") {
    check(!/[\uD800-\uDFFF]/u.test(value), "unpaired surrogate in string");
    return;
  }
  const array = Array.isArray(value);
  if (!array) record(value);
  const keys = Reflect.ownKeys(value);
  if (array) check(keys.length === value.length + 1, "sparse or extended array");
  for (const key of keys) {
    if (array && key === "length") continue;
    check(typeof key === "string" && !reserved.has(key) && !/[\uD800-\uDFFF]/u.test(key), "unsafe object key");
    if (array) check(/^(0|[1-9]\d*)$/.test(key) && Number(key) < value.length, "invalid array property");
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    check(descriptor?.enumerable && "value" in descriptor, "expected a literal field");
    validate(descriptor.value, depth + 1);
  }
}

function attributes(row: unknown): asserts row is Record<string, unknown> {
  record(row);
  for (const key of Object.keys(row)) {
    check(/^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) && !["key", "children", "__source", "__self"].includes(key),
      "invalid JSX attribute " + key);
  }
}

function document(input: unknown): HistoryDocument {
  validate(input);
  record(input);
  check(typeof input.format === "string" && /^solidcraft\/\d+$/.test(input.format), "expected solidcraft/N");
  check(typeof input.units === "string" && input.units.trim(), "missing units");
  check(Object.keys(input).every(k => k.trim()), "missing property name");
  check(Array.isArray(input.params) && Array.isArray(input.features), "expected params and features");
  const names = new Set<string>();
  for (const p of input.params) {
    attributes(p);
    check(typeof p.name === "string" && p.name.trim() && !names.has(p.name), "missing or duplicate parameter name");
    check(typeof p.expr === "string" && typeof p.unit === "string", "expected a parameter expression and unit");
    check((p.model === undefined || typeof p.model === "boolean") && (p.comment === undefined || typeof p.comment === "string"),
      "invalid parameter metadata");
    names.add(p.name);
  }
  const ids = new Set<number>();
  for (const f of input.features) {
    attributes(f);
    check(featureId(f.id) && !ids.has(f.id), "invalid or duplicate feature ID");
    check(typeof f.type === "string" && f.type.trim() && typeof f.name === "string", "expected a feature type and name");
    check(f.suppressed === undefined || typeof f.suppressed === "boolean", "invalid suppression flag");
    check(f.component === undefined || f.component === 0 || featureId(f.component), "invalid component ID");
    if (f.sketch != null && !featureId(f.sketch)) record(f.sketch);
    check(f.path_sketch == null || featureId(f.path_sketch), "invalid path sketch ID");
    check(f.features === undefined || (Array.isArray(f.features) && f.features.every(featureId)), "invalid feature references");
    for (const key of ["body_names", "edge_names", "face_names", "param_names"]) {
      const names = f[key];
      check(names === undefined || (Array.isArray(names) && names.every(v => typeof v === "string")), "invalid " + key);
    }
    for (const key of dimensionFields) {
      check(f[key] == null || typeof f[key] === "string", `feature ${f.id}: expected an expression string for ${key}`);
    }
    ids.add(f.id);
  }
  return input as HistoryDocument;
}

const quote = (s: string) => JSON.stringify(s).replace(/\u2028/g, "\\u2028").replace(/\u2029/g, "\\u2029");

function literal(v: Data, pad: string): string {
  if (typeof v === "string") return quote(v);
  if (Object.is(v, -0)) return "-0.0";
  if (!v || typeof v !== "object") return String(v);
  const indent = pad + "  ";
  const parts = Array.isArray(v) ? v.map(x => literal(x, indent))
    : Object.entries(v).map(([k, x]) => quote(k) + ": " + literal(x, indent));
  const [open, close] = Array.isArray(v) ? ["[", "]"] : ["{", "}"];
  const text = parts.join(", ");
  if (text.length < 100 && !text.includes("\n")) return open + text + close;
  return open + "\n" + indent + parts.join(",\n" + indent) + "\n" + pad + close;
}

function attr(k: string, v: Data): string {
  const value = typeof v === "string" && !/["'&<>\\{}\x00-\x1f\x7f-\x9f\u2028\u2029]/.test(v)
    ? quote(v) : "{" + literal(v, "      ") + "}";
  return k + "=" + value;
}

function tag(kind: string, row: Fields, first: string[]): string {
  const keys = [...first, ...Object.keys(row).filter(k => !first.includes(k)).sort()];
  const attrs = keys.map(k => attr(k, row[k]));
  const line = "    <" + kind + " " + attrs.join(" ") + " />";
  if (line.length <= 116) return line;
  return "    <" + kind + " " + attrs.slice(0, first.length).join(" ") +
    attrs.slice(first.length).map(a => "\n      " + a).join("") + " />";
}

/** Export all native records except the file-derived title. No modeling commands are run. */
export function historyToTsx(input: unknown): string {
  const doc = document(input);
  const lines = ["/** @jsxImportSource solidcraft */", "export default (",
    "  <history " + attr("format", doc.format) + " " + attr("units", doc.units) + ">"];
  for (const p of doc.params) lines.push(tag("parameter", p, ["name", "expr", "unit"]));
  for (const f of doc.features) lines.push(tag("feature", f, ["id", "type", "name"]));
  for (const name of Object.keys(doc).sort()) {
    if (!rootFields.has(name)) lines.push(tag("property", { name, value: doc[name] }, ["name"]));
  }
  return [...lines, "  </history>", ");", ""].join("\n");
}

/**
 * Read an already constructed intrinsic JSX tree. Never import an untrusted TSX
 * file to construct one. Use SolidCraft's static history reader for source text.
 */
export function historyToDocument(root: Element): HistoryDocument {
  check(root.$$element === true && root.type === "history", "expected <history>");
  const { format, units, children, ...extra } = root.props;
  check(!Object.keys(extra).length, "unknown history attribute");
  const params: unknown[] = [], features: unknown[] = [];
  const result: Record<string, unknown> = { format, units, params, features };
  const rows = children === undefined ? [] : Array.isArray(children) ? children : [children];
  for (const child of rows) {
    record(child);
    check(child.$$element === true, "expected a history element");
    const props = child.props;
    validate(props);
    record(props);
    if (child.type === "parameter") params.push(props);
    else if (child.type === "feature") features.push(props);
    else {
      check(child.type === "property", "expected <parameter>, <feature> or <property>");
      const { name, value } = props;
      check(typeof name === "string" && name.trim() && !rootFields.has(name) && !reserved.has(name) && !Object.hasOwn(result, name),
        "invalid or duplicate property name");
      check(Object.hasOwn(props, "value") && Object.keys(props).length === 2, "expected a property name and value");
      result[name] = value;
    }
  }
  return document(result);
}
