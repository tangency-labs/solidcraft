// Building a TSX module into a SolidCraft design: parameters first, then the compiled features,
// then a save; and checking the saved file the way a user opens it.
import { spawnSync } from "node:child_process";
import { mkdirSync, realpathSync, statSync } from "node:fs";
import { basename, dirname, isAbsolute, resolve } from "node:path";
import { locateCli, SolidCraftError } from "./cli.ts";
import { Compiler, type CompileReport } from "./compile.ts";
import { link, paramExpression, type Module } from "./params.ts";
import { Session } from "./session.ts";
import type { Element } from "./element.ts";
import { historyToDocument, historyToTsx } from "./history.ts";

export interface BuildOptions {
  /** Where to save the design (.sc, or .json for SolidCraft's plain JSON form). */
  out: string;
  /** Parameter values instead of the defaults. */
  params?: Record<string, unknown>;
  /** Named local .sc, .scprt or .scasm designs selected by the host for linkedDesign elements. */
  assets?: Record<string, string>;
  cli?: string;
  /** Reopen the saved file and check it rebuilds to the same bodies (default true). */
  verify?: boolean;
}

export interface HistoryBuildOptions {
  /** Native container to save. Plain JSON cannot carry attached code. */
  out: string;
  /** Explicit grants keyed by the basename of each absolute local .sc or .scprt path. */
  assets?: Record<string, string>;
  cli?: string;
  verify?: boolean;
}

export interface BodyMeasure {
  name: string;
  volume: number;
  area: number;
  faces: number;
}

export interface BuildResult {
  out: string;
  /** The commands sent, as a replay script (`solidcraft-cli run`). */
  script: { commands: { command: string; params: unknown }[] };
  bodies: BodyMeasure[];
  /** The saved file reopened and rebuilt: its bodies and its timeline's errors. */
  reopened?: { bodies: BodyMeasure[]; errors: string[] };
  report: CompileReport & { structural: string[]; nonlinear: string[] };
}

export async function build(mod: Module, opts: BuildOptions): Promise<BuildResult> {
  const cli = opts.cli ?? (await locateCli()).path;
  const linked = link(mod, opts.params);
  const out = resolve(opts.out);
  mkdirSync(dirname(out), { recursive: true });
  const assets = new Map(Object.entries(opts.assets ?? {}).map(([key, file]) => {
    const path = realpathSync(file);
    if (!/^[A-Za-z][A-Za-z0-9_-]{0,127}$/.test(key) || !/\.(sc|scprt|scasm)$/i.test(path) || !statSync(path).isFile() ||
        path.toLowerCase() === out.toLowerCase()) throw new Error(`invalid design asset ${key}`);
    return [key, path] as const;
  }));
  const s = await Session.open({ cli, allowPaths: [resolve(out, ".."), ...assets.values()] });
  try {
    const c = new Compiler(s, mod.params ?? {});
    c.assets = assets;
    c.paramValues = linked.values;
    for (const [name, spec] of Object.entries(mod.params ?? {})) {
      if (spec.type !== "number" && spec.type !== "int") continue;
      const { expression, unit } = paramExpression(spec, linked.values[name] as number);
      const comment = spec.comment ?? spec.label;
      await s.run("parameters.add" as never, { name, expression, unit, ...(comment ? { comment } : {}) } as never);
    }
    await c.document(linked.nodes);
    return await save(s, cli, out, { ...c.report, structural: linked.structural, nonlinear: linked.nonlinear }, opts.verify);
  } finally {
    await s.close();
  }
}

/** Parse literal history in the native engine. Source text is never imported as a module.
 * For a trusted JSX tree use buildHistory(<history ...>...</history>, options). */
export async function buildHistory(source: string | Element, opts: HistoryBuildOptions): Promise<BuildResult> {
  const text = typeof source === "string" ? source : historyToTsx(historyToDocument(source));
  const out = resolve(opts.out);
  if (!/\.(sc|scprt|scasm)$/i.test(out)) throw new SolidCraftError("History requires a .sc, .scprt or .scasm output");
  const assets: Record<string, string> = Object.create(null);
  for (const [name, path] of Object.entries(opts.assets ?? {})) {
    if (!isAbsolute(path) || /^[\\/]{2}/.test(path) || basename(path) !== name || !/\.(sc|scprt)$/i.test(name) || /[:/\\\0]/.test(name))
      throw new SolidCraftError(`bind ${name} to an absolute local .sc or .scprt path with the same name`);
    const file = realpathSync(path);
    if (basename(file) !== name || !statSync(file).isFile() || file.toLowerCase() === out.toLowerCase())
      throw new SolidCraftError(`invalid history asset ${name}`);
    assets[name] = file;
  }
  const cli = opts.cli ?? (await locateCli()).path;
  mkdirSync(dirname(out), { recursive: true });
  const s = await Session.open({ cli, allowPaths: [dirname(out), ...Object.values(assets)] });
  try {
    await s.run("code.apply", { source: text, assets });
    return await save(s, cli, out, { expanded: [], fixed: [], parts: [], structural: [], nonlinear: [] }, opts.verify);
  } finally {
    await s.close();
  }
}

async function save(s: Session, cli: string, out: string, report: BuildResult["report"], verify = true): Promise<BuildResult> {
  const m = await s.run("inspect.measure", {});
  await s.run("file.save", { path: out });
  const result: BuildResult = { out, script: { commands: [...s.log] }, bodies: measures(m), report };
  if (verify) result.reopened = reopen(cli, out);
  return result;
}

/** Opens a saved design with `solidcraft-cli eval`, which rebuilds its timeline, with parameter values. */
export function reopen(cli: string, file: string, params: Record<string, string> = {}): { bodies: BodyMeasure[]; errors: string[] } {
  const args = ["eval", file];
  for (const [k, v] of Object.entries(params)) args.push("--param", `${k}=${v}`);
  const r = spawnSync(cli, args, { encoding: "utf8", maxBuffer: 1 << 28 });
  if (r.status !== 0 && !r.stdout.trim().startsWith("{")) throw new SolidCraftError(`solidcraft-cli eval ${file}: ${r.stderr.trim() || `exit ${r.status}`}`);
  const d = JSON.parse(r.stdout) as { bodies: unknown[]; timeline?: { name: string; error: string | null }[] };
  const errors = (d.timeline ?? []).filter((t) => t.error).map((t) => `${t.name}: ${t.error}`);
  return { bodies: measures(d), errors };
}

function measures(m: any): BodyMeasure[] {
  return ((m?.bodies ?? []) as any[]).map((b) => ({ name: b.name, volume: b.volume_mm3, area: b.area_mm2, faces: b.faces }));
}
