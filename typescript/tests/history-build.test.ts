import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildHistory, locateCli, Session } from "../src/index.ts";

const dir = mkdtempSync(join(tmpdir(), "solidcraft-history-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

function run(cli: string, args: string[]) {
  return Bun.spawnSync([process.execPath, join(import.meta.dir, "../src/bin.ts"), "build", ...args], {
    cwd: dir, env: { ...process.env, SOLIDCRAFT_CLI: cli },
  });
}

test("build static History, retain comments and edit the reopened native feature", async () => {
  const cli = (await locateCli()).path;
  const native = await Session.open({ cli });
  let source: string;
  try {
    await native.run("solid.box", { name: "Stock", body_name: "Stock", length: 40, width: 30, height: 8 });
    await native.run("code.enable", {});
    source = (await native.run("code.source", {})).source.replace("export default", "// keep this\nexport default");
  } finally {
    await native.close();
  }
  const input = join(dir, "stock.tsx");
  const output = join(dir, "stock.sc");
  await Bun.write(input, source);
  const built = run(cli, [input, "-o", output]);
  expect(built.exitCode).toBe(0);
  const opened = await Session.open({ cli, design: output, allowPaths: [dir] });
  try {
    expect((await opened.run("code.source", {})).source).toBe(source);
    await opened.run("timeline.edit", { feature: 1, set: { width: "35" } });
    const changed = (await opened.run("code.source", {})).source;
    expect(changed).toContain("// keep this");
    expect(changed).not.toBe(source);
    const result = await buildHistory(changed, { cli, out: join(dir, "edited.sc") });
    expect(result.script.commands[0].command).toBe("code.apply");
    expect(result.reopened?.errors).toEqual([]);
    expect(result.reopened?.bodies[0].volume).toBeCloseTo(40 * 35 * 8);
  } finally {
    await opened.close();
  }
});

test("invalid history and explicit static input never fall through to import", async () => {
  const cli = (await locateCli()).path;
  const input = join(dir, "invalid.tsx");
  const out = join(dir, "invalid.sc");
  for (const explicit of [true, false]) {
    const program = 'throw new Error("unexpected module execution");';
    await Bun.write(input, explicit ? program : program + "\nexport default <history />;");
    const result = run(cli, [input, "-o", out, ...(explicit ? ["--history"] : [])]);
    expect(result.exitCode).toBe(1);
    expect(result.stderr.toString()).toContain("code.apply");
    expect(result.stderr.toString()).not.toContain("unexpected module execution");
    expect(existsSync(out)).toBe(false);
  }
});

test("require native outputs and explicit matching local part paths", async () => {
  const out = join(dir, "assembly.scasm");
  await expect(buildHistory("", { out: "lost.json" })).rejects.toThrow("output");
  for (const [name, file] of [["sub.sc", "sub.sc"], ["sub.sc", join(dir, "other.sc")], ["sub.scasm", join(dir, "sub.scasm")]]) {
    await expect(buildHistory("", { out, assets: { [name]: file } })).rejects.toThrow("bind");
  }
});

test("assembly history needs an explicit component grant even beside the input", async () => {
  const cli = (await locateCli()).path;
  const path = join(dir, "plate.scprt");
  const part = await Session.open({ cli, allowPaths: [dir] });
  try {
    await part.run("solid.box", { length: 20, width: 10, height: 2, name: "Base", body_name: "Base" });
    await part.run("file.save", { path });
  } finally {
    await part.close();
  }
  const assembly = await Session.open({ cli, allowPaths: [dir] });
  const input = join(dir, "linked.tsx");
  try {
    await assembly.run("component.insert_design", { path, name: "Plate", structure: false, reuse: true });
    await assembly.run("code.enable", {});
    await Bun.write(input, (await assembly.run("code.source", {})).source);
  } finally {
    await assembly.close();
  }
  const out = join(dir, "linked.scasm");
  const args = ["--history", input, "-o", out];
  expect(run(cli, args).exitCode).toBe(1);
  expect(existsSync(out)).toBe(false);
  const ok = run(cli, [...args, "--asset", "plate.scprt=" + path]);
  expect(ok.exitCode).toBe(0);
  expect(ok.stdout.toString()).toContain("400.000");
});
