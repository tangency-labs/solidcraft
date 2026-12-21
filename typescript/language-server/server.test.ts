import { describe, expect, test } from "bun:test";
import { type Diagnostic, analyze, complete, definition, documentSymbols } from "./analysis.ts";
import { check, type Report } from "./engine.ts";
import { frame, messages, Server } from "./server.ts";

const uri = "untitled:design.tsx";
const example = (name: string) => Bun.file(new URL("../examples/" + name + ".tsx", import.meta.url)).text();

function boxes(b = 10, h = 0.5, d = 24) {
  return [
    'import { model, defineParams } from "solidcraft";',
    'export const params = defineParams({});',
    'export default model(params, ({}) => (<part id="block">',
    ...[0, b, 20, d].map((x, i) =>
      '<native id="box' + i + '" command="solid.box" params={{body_name:"B' + i +
      '", corner:[' + x + ',0,0], length:10, width:10, height:' + (i === 1 ? h : 10) + '}} />'),
    '</part>));',
  ].join("\n");
}

test("syntax, schema, duplicate IDs, missing seeds and embedded command completions", async () => {
  expect(analyze("<part").diagnostics[0].code).toMatch(/^TS/);
  const bad = analyze(boxes().replace("width:", "wide:").replace("box1", "box0"));
  expect(bad.diagnostics.map(d => d.code).sort()).toEqual(["duplicate-id", "field", "required"]);
  const forbidden = analyze(boxes().replace("solid.box", "file.save"));
  expect(forbidden.diagnostics[0].code).toBe("unsupported-command");
  const command = complete(forbidden, { line: 3, character: 28 }).map(p => p.label);
  expect(command).toContain("solid.fillet");
  expect(command).not.toContain("file.save");
  const plate = await example("plate");
  const detached = analyze(plate.replace('seed="drill"', 'seed="missing"'));
  expect(detached.diagnostics[0].code).toBe("reference");
  expect(analyze(plate).diagnostics).toBeEmpty();
});

test("component aliases and string endpoints resolve only joint frames", async () => {
  const lid = await example("refs-lid");
  const a = analyze(lid);
  const at = a.source.getLineAndCharacterOfPosition(lid.indexOf("cover.hinge") + 6);
  expect(complete(a, at)).toEqual([{ label: "hinge" }]);
  expect(definition(a, at)).toEqual(a.ids.get("lid")?.range);
  expect(analyze(lid.replace("cover.hinge", "cover.shell")).diagnostics[0].code).toBe("frame");
  const other = lid.replace("child={cover.hinge}", 'child="lid.hinge"');
  expect(analyze(other).diagnostics).toBeEmpty();
  expect(analyze(other.replace("lid.hinge", "lid.shell")).diagnostics[0].code).toBe("frame");
});

test("history feature references navigate by ID with UTF-16 locations", () => {
  const text = '<history format="solidcraft/96" units="mm">\r\n' +
    '<feature id={1} type="sketch" name="🛠" /><feature id={2} type="extrude" sketch={1} />\r\n</history>';
  const a = analyze(text);
  const ref = a.source.getLineAndCharacterOfPosition(text.indexOf("sketch={1}") + 8);
  expect(definition(a, ref)).toEqual(a.ids.get("1")!.range);
  expect(documentSymbols(a).map(s => s.detail)).toEqual(["sketch #1", "extrude #2"]);
  expect(a.ids.get("2")!.range.start.character).toBe(text.split("\r\n")[1].indexOf("<feature id={2}"));
  expect(analyze(text.replace("sketch={1}", "sketch={9}")).diagnostics[0].code).toBe("reference");
});

test("persistent box faces and exact dimensional references navigate to declarations", () => {
  const text = '<history format="solidcraft/96" units="mm">\n' +
    '<parameter name="round" expr="2 mm" unit="mm" model={false} />\n' +
    '<feature id={3} type="box" /><feature id={5} type="box" />\n' +
    '<feature id={8} type="fillet" radius="round" edge_names={["F3:+y|F5:-z"]} />\n</history>';
  const a = analyze(text);
  const at = (token: string) => a.source.getLineAndCharacterOfPosition(text.lastIndexOf(token));
  expect(definition(a, at("F3"))).toEqual(a.ids.get("3")!.range);
  expect(definition(a, at("F5"))).toEqual(a.ids.get("5")!.range);
  expect(definition(a, at("round"))).toEqual(a.params.get("round"));
});

test("framing uses UTF-8 byte lengths across fragmented and coalesced messages", async () => {
  const one = { jsonrpc: "2.0" as const, id: 1, method: "🛠" };
  const bytes = Buffer.from(frame(one) + frame(one));
  const result = [];
  for await (const m of messages((async function* () {
    yield bytes.subarray(0, 8);
    yield bytes.subarray(8, bytes.indexOf("🛠") + 1);
    yield bytes.subarray(bytes.indexOf("🛠") + 1);
  })())) result.push(m);
  expect(result).toEqual([one, one]);
});

test("new revisions abort checks, clear diagnostics immediately and discard late responses", async () => {
  const versions: number[] = [];
  const first = Promise.withResolvers<Report>();
  const ready = Promise.withResolvers<AbortSignal>();
  const next = Promise.withResolvers<void>();
  const server = new Server(message => {
    if (message.method === "solidcraft/status" && message.params.scope !== "pending") {
      versions.push(message.params.version);
      next.resolve();
    }
  }, {}, async (_, a, __, signal) => {
    if (a.source.text === "first") {
      ready.resolve(signal);
      return first.promise;
    }
    return { diagnostics: [], scope: "full" };
  }, 0);
  server.receive({ jsonrpc: "2.0", method: "textDocument/didOpen", params: { textDocument: { uri, text: "first", version: 1 } } });
  const signal = await ready.promise;
  for (const version of [2, 1]) {
    server.receive({ jsonrpc: "2.0", method: "textDocument/didChange",
      params: { textDocument: { uri, version }, contentChanges: [{ text: "next" }] } });
  }
  expect(signal.aborted).toBeTrue();
  await next.promise;
  first.resolve({ scope: "full", diagnostics: [] });
  await first.promise;
  expect(versions).toEqual([2]);
  server.dispose();
});

test("missing tools do not imply successful geometry validation", async () => {
  const r = await check(uri, analyze(boxes()), {}, new AbortController().signal);
  expect(r.scope).toBe("untested");
  expect(r.diagnostics[0].code).toBe("untested");
});

const tools = { cli: process.env.SOLIDCRAFT_CLI, reader: process.env.SOLIDCRAFT_TSX_RUNTIME };
const run = (text: string, previous?: Report) => check(uri, analyze(text), tools, new AbortController().signal, previous?.snapshot);

describe.skipIf(!tools.reader || !tools.cli)("static reader and native checks", () => {
  test("contact, shared volume, thin walls and changed-body checks on four native solids", async () => {
    const first = await run(boxes());
    expect(first.scope).toBe("full");
    const find = (code: string) => first.diagnostics.find(d => d.code === code);
    expect(find("contact")?.severity).toBe(3);
    expect(find("milling.thin_wall")?.range.start.line).toBe(4);
    expect(find("overlap")?.range.start.line).toBe(5);
    expect(find("overlap")?.relatedInformation?.[0].location.range.start.line).toBe(6);
    expect(find("overlap")?.message).toContain("600 mm³");
    const second = await run(boxes(40, 10), first);
    expect(second.scope).toBe("changed");
    expect(second.diagnostics.map(d => d.code)).toEqual(["overlap"]);
    const reflow = await run("\n\n" + boxes(40, 10), second);
    expect(reflow.scope).toBe("reused");
    expect(reflow.diagnostics[0].range.start.line).toBe(7);
    const last = await run(boxes(40, 10, 60), second);
    expect(last.scope).toBe("changed");
    expect(last.diagnostics).toBeEmpty();
    expect(last.diagnostics).toEqual((await run(boxes(40, 10, 60))).diagnostics);
  });

  test("native failure names the box step and does not reuse prior results", async () => {
    const report = await run(boxes(10, 0));
    expect(report.scope).toBe("untested");
    expect(report.diagnostics[0].code).toBe("build");
    expect(report.diagnostics[0].range.start.line).toBe(4);
  });

  test("the static reader refuses executable expressions", async () => {
    const report = await run(boxes().replace("height:10", "height:Math.random()"));
    expect(report.scope).toBe("untested");
    expect(report.diagnostics[0].code).toBe("reader");
  });

  test("stdio opens a real TSX buffer, publishes geometry diagnostics, and shuts down", async () => {
    const child = Bun.spawn([process.execPath, import.meta.dir + "/server.ts"], {
      stdin: "pipe", stdout: "pipe", stderr: "inherit",
    });
    const send = async (method: string, params: unknown, id?: number) => {
      child.stdin.write(frame({ jsonrpc: "2.0", method, params, id }));
      await child.stdin.flush();
    };
    try {
      await send("initialize", { capabilities: {} }, 1);
      await send("initialized", {});
      await send("textDocument/didOpen", { textDocument: { uri, languageId: "typescriptreact", version: 3, text: boxes() } });
      let received = false;
      for await (const msg of messages(child.stdout)) {
        if (msg.method === "textDocument/publishDiagnostics" && msg.params.diagnostics.length) {
          expect(msg.params.version).toBe(3);
          expect(msg.params.diagnostics.map((d: Diagnostic) => d.code)).toContain("overlap");
          received = true;
          await send("shutdown", null, 2);
        }
        if (msg.id === 2) {
          await send("exit", null);
          child.stdin.end();
        }
      }
      expect(await child.exited).toBe(0);
      expect(received).toBeTrue();
    } finally {
      child.kill();
    }
  });

  test("ordinary plate and frame aliases still build", async () => {
    for (const name of ["plate", "refs-lid"]) expect((await run(await example(name))).scope).toBe("full");
  });
});

// Opt in explicitly so older standalone client CLIs can still run the reader tests.
const historyCli = process.env.SOLIDCRAFT_HISTORY_CLI;
test.skipIf(!historyCli)("code.source through code.apply maps a history radius failure and checks only changed boxes", async () => {
  const commands = [
    ...[0, 5, 40].map((x, i) => ({ command: "solid.box", params: { body_name: "P" + i, corner: [x, 0, 0], length: 10, width: 10, height: 10 } })),
    { command: "code.enable", params: {} },
    { command: "code.source", params: {} },
  ];
  async function exportHistory() {
    const run = Bun.spawnSync([historyCli!, "run", "-", "--results", "--param-check", "strict"], {
      stdin: Buffer.from(JSON.stringify({ commands })), stdout: "pipe", stderr: "pipe",
    });
    expect(run.exitCode, run.stderr.toString()).toBe(0);
    return JSON.parse(run.stdout.toString()).at(-1).source as string;
  }
  const validate = (text: string, previous?: Report) =>
    check(uri, analyze(text), { cli: historyCli }, new AbortController().signal, previous?.snapshot);
  const source = await exportHistory();
  const first = await validate(source);
  expect(first.scope, JSON.stringify(first.diagnostics)).toBe("full");
  expect(first.diagnostics[0].code).toBe("overlap");
  const moved = source.replace('length="10"', 'length="2"');
  const next = await validate(moved, first);
  expect(next.scope, JSON.stringify(next.diagnostics)).toBe("changed");
  expect(next.diagnostics).toBeEmpty();
  commands.splice(1, 2, { command: "solid.fillet", params: {
    body: "P0", radius: 1, edges: [[0, 0, 5]], name: "Vertical",
  } });
  const round = await exportHistory();
  const broken = round.replace('radius="1"', 'radius="-1"');
  expect(broken).not.toBe(round);
  const error = await validate(broken);
  expect(error.scope).toBe("untested");
  expect(error.diagnostics[0].code).toBe("build");
  expect(error.diagnostics[0].range).toEqual(analyze(broken).ids.get("2")!.range);
});
