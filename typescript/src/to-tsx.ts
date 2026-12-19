import { readPlate, type Dimension } from "./document.ts";
import { historyToTsx } from "./history.ts";

type Plate = ReturnType<typeof readPlate>;
const quote = JSON.stringify;
const expr = (v: Dimension) => typeof v === "number" ? String(v) : v.param;
const vector = (values: Dimension[]) => `[${values.map(expr).join(", ")}]`;

function step(dir: Plate["pattern"]["directions"][number]) {
  const value = expr(dir.spacing);
  if (!dir.negative) return value;
  return typeof dir.spacing === "number" ? "-" + value : value + ".mul(-1)";
}

/** Use { mode: "history" } for full native history. The compact plate syntax remains the default. */
export function documentToTsx(input: unknown, options?: { mode: "history" }): string {
  if (options?.mode === "history") return historyToTsx(input);
  return renderPlate(readPlate(input));
}

function renderPlate({ schema, body, box, hole, pattern }: Plate): string {
  // A parameter may already have the role's name. A hyphen can't occur in a parameter key.
  const id = (role: string) => Object.hasOwn(schema, role) ? role + "-feature" : role;
  const sourceIds = { box: box.id, hole: hole.id, pattern: pattern.id, seed: pattern.seed };
  const counts = new Set(pattern.directions.flatMap(({ count }) => typeof count === "number" ? [] : [count.param]));
  const entries = Object.entries(schema).map(([key, spec]) => {
    const comment = spec.comment ? `, comment: ${quote(spec.comment)}` : "";
    const type = counts.has(key) ? `type: "int", default: ${spec.default}` : `type: "number", default: ${spec.default}, unit: ${quote(spec.unit)}`;
    return `  ${key}: { ${type}${comment} },`;
  });
  const depth = hole.depth === undefined ? "" : ` depth={${expr(hole.depth)}}`;
  const first = pattern.directions[0]!;
  const second = pattern.directions[1];
  const pitch = `d${"xy"[first.axis]}={${step(first)}}`;
  const grid = second ? ` count2={${expr(second.count)}} step2={[${second.axis === 0 ? step(second) + ", 0" : "0, " + step(second)}, 0]}` : "";
  return `/** @jsxImportSource solidcraft */
import { defineParams, model } from "solidcraft";

export const sourceIds = ${quote(sourceIds)} as const;

export const params = defineParams({
${entries.join("\n")}
});

export default model(params, ({ ${Object.keys(schema).join(", ")} }) => (
  <part id="${id("plate")}" name={${quote(body)}}>
    <box id="${id("blank")}" name={${quote(box.name)}} ${box.centred ? "center" : "keepCorner"} at={${vector(box.corner)}} size={${vector(box.size)}} />
    <hole id="${id("drill")}" name={${quote(hole.name)}} at={${vector(hole.at)}} direction={[0, 0, -1]} d={${expr(hole.diameter)}}${depth} />
    <linearPattern id="${id(second ? "grid" : "row")}" name={${quote(pattern.name)}} seed="${id("drill")}" count={${expr(first.count)}} ${pitch}${grid} />
  </part>
));
`;
}
