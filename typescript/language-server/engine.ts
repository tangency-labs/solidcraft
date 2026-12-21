import { spawn } from "node:child_process";
import { isAbsolute } from "node:path";
import { historyBoxes, literalBodyNames, commands, type Analysis, type Diagnostic, type Range } from "./analysis.ts";

export interface Tools {
  reader?: string;
  cli?: string;
}

type Step = { command: string; params: Record<string, unknown> };
type Pair = { a: string; b: string; distance_mm?: number; volume_mm3?: number };
type Issue = { body: string; message: string; kind: string };
type Finding = { code: string; message: string; bodies: string[]; severity: Diagnostic["severity"] };
type Mapping = { body: string; index: number };
type Snapshot = {
  steps: Step[];
  mappings: Mapping[];
  findings: Finding[];
  boxes?: Map<string, string>;
};
export type Report = {
  scope: "untested" | "full" | "changed" | "reused";
  diagnostics: Diagnostic[];
  snapshot?: Snapshot;
};

// Only the host selects executable paths. Source is never a path, executable,
// shell argument, import, or script. Both children are direct, cancellable jobs.
async function invoke(exe: string, args: string[], input: string, signal: AbortSignal) {
  signal.throwIfAborted();
  if (!isAbsolute(exe)) throw new Error("Configured tools require absolute paths");
  const env: NodeJS.ProcessEnv = { ...process.env, SOLIDCRAFT_NO_DOWNLOAD: "1" };
  delete env.SOLIDCRAFT_TSX_ASSET;
  return new Promise<{ ok: boolean; out: string; err: string }>((resolve, reject) => {
    const child = spawn(exe, args, { windowsHide: true, env, stdio: "pipe" });
    const cancel = () => child.kill("SIGKILL");
    signal.addEventListener("abort", cancel, { once: true });
    const timer = setTimeout(() => {
      reject(new Error("Analysis timed out"));
      cancel();
    }, 60_000);
    const out: Buffer[] = [], err: Buffer[] = [];
    let size = 0;
    function append(chunk: Buffer, dest: Buffer[]) {
      size += chunk.length;
      if (size > 64 * 1024 * 1024) {
        reject(new Error("Analysis exceeded the response memory budget"));
        cancel();
      } else dest.push(chunk);
    }
    child.stdout.on("data", chunk => append(chunk, out));
    child.stderr.on("data", chunk => append(chunk, err));
    child.stdin.on("error", () => {}); // Child may exit on a parser error.
    child.once("error", () => reject(new Error("Could not start the configured SolidCraft tool")));
    child.once("close", code => {
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      if (signal.aborted) reject(signal.reason);
      else resolve({ ok: code === 0, out: Buffer.concat(out).toString(), err: Buffer.concat(err).toString().trim().slice(-2000) });
    });
    child.stdin.end(input);
  });
}

// Reuse untouched pair results only for independent primitives. A new setup,
// parameter, occurrence, topology operation or body set forces a full check.
function independent(steps: Step[]) {
  const boxes = new Map<string, string>();
  for (const { command, params } of steps) {
    const name = params.body_name;
    if (command !== "solid.box" || typeof name !== "string" || boxes.has(name) ||
        Object.keys(params).some(key => !["name", "body_name", "corner", "center", "length", "width", "height"].includes(key)) ||
        Object.entries(params).some(([key, v]) =>
          !["name", "body_name"].includes(key) && !(Array.isArray(v) ? v.every(Number.isFinite) : Number.isFinite(v)))) return;
    boxes.set(name, JSON.stringify(params));
  }
  return boxes;
}

function changedBodies(boxes?: Map<string, string>, old?: Map<string, string>) {
  if (!boxes || !old || old.size !== boxes.size || [...boxes.keys()].some(key => !old.has(key))) return;
  const changed = [...boxes.keys()].filter(key => old.get(key) !== boxes.get(key));
  if (changed.length && changed.length < boxes.size) return changed;
}

function locations(a: Analysis, steps: Step[]) {
  const native = a.tags.filter(t => t.name === "native" || t.name === "op");
  const features = a.tags.filter(t => ["box", "hole", "linearPattern"].includes(t.name));
  const components = a.tags.filter(t => t.name === "component");
  const joints = a.tags.filter(t => t.name === "revolute");
  let i = 0, f = 0, c = 0, j = 0;
  return steps.map(({ command, params }) => {
    if (command === "parameters.add") return a.params.get(String(params.name)) ?? a.root;
    if (native.length) return native[i++]?.range ?? a.root;
    if (components.length) {
      if (command === "component.create") return components[c++]?.range ?? a.root;
      if (command === "solid.box") return components[c - 1]?.range ?? a.root;
      if (command === "joint.create") return joints[j++]?.range ?? a.root;
    }
    if (command.startsWith("solid.")) return features[f++]?.range ?? a.root;
    return a.root;
  });
}

function atError(a: Analysis, message: string, fallback: Range) {
  const id = /History feature (\d+) \(/.exec(message)?.[1];
  if (id && a.ids.has(id)) return a.ids.get(id)!.range;
  const field = /\bhistory\.(features|params)\[(\d+)\](?:\.(\w+))?/.exec(message);
  if (field) {
    const name = field[1] === "features" ? "feature" : "parameter";
    const tag = a.tags.filter(t => t.name === name)[Number(field[2])];
    const attr = tag?.attrs.get(field[3]);
    if (attr) return { start: a.source.getLineAndCharacterOfPosition(attr.getStart()), end: a.source.getLineAndCharacterOfPosition(attr.end) };
    if (tag) return tag.range;
  }
  // Oxc reports one-based UTF-8 bytes. LSP clients expect zero-based UTF-16.
  const match = /(?:^|[\s(])(\d+):(\d+)(?:-(\d+):(\d+)|:)/.exec(message);
  if (match) {
    const starts = a.source.getLineStarts();
    const decode = (row: string, col: string) => {
      if (!row || !col) return;
      const line = Number(row) - 1;
      if (line < 0 || line >= starts.length || Number(col) < 1) return;
      const raw = a.source.text.slice(starts[line], starts[line + 1]).replace(/[\r\n]+$/, "");
      const bytes = Buffer.from(raw);
      if (Number(col) > bytes.length + 1) return;
      return { line, character: bytes.toString("utf8", 0, Number(col) - 1).length };
    };
    const start = decode(match[1], match[2]);
    const end = decode(match[3], match[4]);
    if (start) return { start, end: end ?? start };
  }
  return fallback;
}

function ranges(uri: string, a: Analysis, snapshot: Snapshot): Diagnostic[] {
  const steps = locations(a, snapshot.steps);
  const bodies = new Map(snapshot.mappings.map(({ body, index }) => [body, steps[index]]));
  if (a.history) {
    for (const tag of a.tags) {
      if (tag.name !== "feature") continue;
      for (const name of ["body_names", "body_name"]) {
        const attr = tag.attrs.get(name)?.initializer;
        if (!attr) continue;
        // Captured via the AST, never evaluate an expression to recover a name.
        for (const body of literalBodyNames(attr)) bodies.set(body, tag.range);
      }
    }
  }
  return snapshot.findings.map(({ bodies: names, ...item }) => {
    const relatedInformation = names.slice(1).flatMap(name => {
      const range = bodies.get(name);
      return range ? [{ location: { uri, range }, message: name }] : [];
    });
    return { ...item, range: bodies.get(names[0]) ?? a.root, relatedInformation };
  });
}

export async function check(uri: string, a: Analysis, tools: Tools, signal: AbortSignal, previous?: Snapshot): Promise<Report> {
  const unavailable = (message: string, code = "untested", severity: 1 | 2 | 3 = 2, fallback = a.root): Report => ({
    scope: "untested", diagnostics: [{ code, message, severity, range: atError(a, message, fallback) }],
  });
  if (a.diagnostics.length) return { scope: "untested", diagnostics: a.diagnostics };
  try {
    let steps: Step[];
    if (a.history) {
      steps = [{ command: "code.apply", params: { source: a.source.text } }];
    } else {
      if (!tools.reader) return unavailable("Geometry untested. Configure SOLIDCRAFT_TSX_RUNTIME.", "untested", 3);
      const reader = await invoke(tools.reader, ["-"], a.source.text, signal);
      if (!reader.ok) return unavailable(reader.err || "TSX reader failed", "reader", 1);
      steps = JSON.parse(reader.out).commands;
      for (const { command } of steps) {
        if (!Object.hasOwn(commands, command) && !["parameters.add", "joint.create"].includes(command))
          return unavailable("Unavailable for automatic checks: " + command);
      }
    }
    if (!tools.cli) return unavailable("Geometry untested. Configure SOLIDCRAFT_CLI.", "untested", 3);
    if (previous && JSON.stringify(previous.steps) === JSON.stringify(steps)) {
      return { scope: "reused", diagnostics: ranges(uri, a, previous), snapshot: previous };
    }
    const boxes = a.history ? historyBoxes(a) : independent(steps);
    const changed = changedBodies(boxes, previous?.boxes);
    const scan = { clearance: 1e-6, min_volume: 0, ...changed && { bodies: changed, against: [...boxes!.keys()] } };
    const checks = [
      { command: "inspect.clearance", params: scan },
      { command: "inspect.machinability", params: changed ? { bodies: changed } : {} },
    ];
    const result = await invoke(tools.cli, ["run", "-", "--results", "--param-check", "strict"],
      JSON.stringify({ commands: [...steps, ...checks] }), signal);
    const data = result.out.trim() ? JSON.parse(result.out) : undefined;
    if (!result.ok || !Array.isArray(data)) {
      const step = data?.error?.step;
      const build = Number.isInteger(step) && step > 0 && step <= steps.length;
      return unavailable(data?.error?.error || result.err || "No build report", build ? "build" : "untested",
        build ? 1 : 2, build ? locations(a, steps)[step - 1] : a.root);
    }
    const [clearance, dfm] = data.slice(-2);
    if (data.length !== steps.length + checks.length || !Array.isArray(clearance?.near) ||
        !Array.isArray(clearance?.overlaps) || !Array.isArray(dfm?.issues) || !Array.isArray(dfm.bodies_checked))
      return unavailable("Missing geometry results");
    const map = new Map<string, number>();
    for (let index = 0; index < steps.length; index++) {
      const row = data[index];
      for (const body of row?.removed_bodies ?? []) map.delete(body);
      for (const body of row?.created_bodies ?? []) map.set(body, index);
      if (steps[index].command === "body.rename" && map.has(row.body)) {
        map.set(row.name, map.get(row.body)!);
        map.delete(row.body);
      }
    }
    const findings = changed && previous ? previous.findings.filter(item => !item.bodies.some(b => changed.includes(b))) : [];
    for (const pair of clearance.overlaps as Pair[]) {
      findings.push({ severity: 2, bodies: [pair.a, pair.b], code: "overlap",
        message: pair.a + " and " + pair.b + " share " + pair.volume_mm3 + " mm³. Check whether this is intended." });
    }
    for (const pair of clearance.near as Pair[]) {
      findings.push({ severity: 3, bodies: [pair.a, pair.b], code: pair.distance_mm === 0 ? "contact" : "near",
        message: pair.a + " and " + pair.b + " have " + pair.distance_mm + " mm clearance." });
    }
    for (const issue of dfm.issues as Issue[]) {
      findings.push({ severity: 2, bodies: [issue.body], code: "milling." + issue.kind,
        message: issue.body + " (3-axis milling): " + issue.message });
    }
    const snapshot = { steps, findings, boxes, mappings: [...map].map(([body, index]) => ({ body, index })) };
    const diagnostics = ranges(uri, a, snapshot);
    const expected = changed?.length ?? boxes?.size;
    if (clearance.truncated !== false || clearance.unchecked_count !== 0 || !dfm.bodies_checked.length ||
        clearance.bodies !== dfm.bodies_checked.length ||
        (expected !== undefined && (dfm.bodies_checked.length !== expected || clearance.bodies !== expected))) {
      const report = unavailable("Incomplete coverage. Some bodies or pairs were untested.");
      report.diagnostics.push(...diagnostics);
      return report;
    }
    return { scope: changed ? "changed" : "full", snapshot, diagnostics };
  } catch (error) {
    signal.throwIfAborted();
    return unavailable(error instanceof Error ? error.message : "Analysis failed");
  }
}
