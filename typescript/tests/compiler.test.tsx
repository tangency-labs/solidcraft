// The parts of the compiler that need no SolidCraft: following parameters through the tree,
// and reading edges for selectors.
import { expect, test } from "bun:test";
import {
  box, Compiler, defineParams, documentToTsx, edges, hole, linearPattern, link, model, op, parameterEntries, part,
  resolveEdges, type ModelEdge, type Module, type Operation,
} from "../src/index.ts";
import * as plate from "../examples/plate.tsx";
import * as grip from "../examples/parity-grip.tsx";
import * as flange from "../examples/parity-flange.tsx";
import { native, nativeFields } from "../src/index.ts";
import { shape } from "../src/select.ts";
import type { Session } from "../src/session.ts";
import * as robot from "../examples/refs-contract.tsx";
import * as strings from "../examples/refs-strings.tsx";
import * as tray from "../examples/refs-lid.tsx";
import { assembly, component, revolute, Leg, Pelvis, ref, useRef } from "../src/index.ts";

async function commands(mod: Module, overrides = {}) {
  const sent: { command: string; params: Record<string, unknown> }[] = [];
  const session = {
    run: async (command: string, params: Record<string, unknown>) => sent.push({ command, params }),
  } as unknown as Session;
  const linked = link(mod, overrides);
  const compiler = new Compiler(session, mod.params ?? {});
  compiler.paramValues = linked.values;
  await compiler.document(linked.nodes);
  return sent;
}

test("symbolic, direct string and functional frames name the same native occurrences", async () => {
  const fixed = ref(Pelvis);
  const moving = useRef(Leg);
  const mod = { params: robot.params, default:model(robot.params, ({bend}) =>
    assembly({id:"walker"},
      component({id:"pelvis",source:Pelvis,ref:fixed,grounded:true}),
      component({id:"leftLeg",source:Leg,ref:moving}),
      revolute({id:"leftHip",parent:fixed.leftMount,child:moving.hip,angle:bend}))) };
  const expected = await commands(strings);
  expect(await commands(robot, {bend:70})).toEqual(expected);
  expect(await commands(mod)).toEqual(expected);
  expect(expected.at(-1)).toMatchObject({command:"joint.create",params:{
    a:{occurrence:"pelvis:1"},b:{occurrence:"leftLeg:1"},value:"bend"
  }});
  expect((await commands(tray)).at(-1)).toMatchObject({params:{a:{occurrence:"tray:1",z:[1,0,0]},value:"opening"}});
});

test("component references reject dangling, mismatched and multiply bound tokens", async () => {
  const fixed=ref(Pelvis);
  const loose=ref(Leg);
  const params=defineParams({});
  const invalid = (child: string | typeof loose.hip, duplicate=false, mismatch=false) => commands({
    params, default:model(params, () => assembly({id:"fixture"},
      component({id:"base",source:Pelvis,ref:fixed,grounded:true}),
      component({id:"arm",source:duplicate ? Pelvis : Leg,ref:duplicate || mismatch ? fixed : undefined}),
      revolute({id:"hinge",parent:fixed.leftMount,child})))
  });
  await expect(invalid(loose.hip)).rejects.toThrow("unbound");
  await expect(invalid("arm.hip",true)).rejects.toThrow("duplicate ref binding");
  await expect(invalid("arm.hip",false,true)).rejects.toThrow("ref and source differ");
  await expect(invalid("arm.body")).rejects.toThrow("expected a joint frame");
  await expect(invalid("removed.hip")).rejects.toThrow("unresolved");
  expect(Object.hasOwn(nativeFields,"joint.create")).toBe(true);
});

test("profile IDs resolve to names and section heights stay symbolic", async () => {
  const sent = await commands(grip);
  expect(sent).toEqual(await commands(grip, { rise: 45 }));
  expect(sent[1]!.params.periodic).toBe(true);
  expect(sent[3]!.params.plane).toMatchObject({ origin: [0,0,"rise"] });
  expect(sent[6]).toMatchObject({ command: "solid.loft", params: {
    sections: [{ sketch: "Foot" }, { sketch: "Rim" }], body_name: "Grip",
  } });
});

test("native commands use pinned fields and preserve symbolic values inside vectors", async () => {
  const sent = await commands(flange);
  expect(sent[1]!.params.position).toEqual([0,0,"thickness"]);
  expect(sent[3]!.params.count).toBe("qty");
  expect(sent).toEqual(await commands(flange, { thickness:10, qty:5 }));
  for (const id of ["frame.member","sheet.manage_rules","joint.motion_link","motion.study","solid.fillet","sketch.constraint.fix"])
    expect(Object.hasOwn(nativeFields,id)).toBe(true);
  expect(Object.hasOwn(nativeFields,"component.insert_design")).toBe(false);
  expect(Object.hasOwn(nativeFields,"component.activate")).toBe(true);
  const params = defineParams({});
  // @ts-expect-error The profile cannot write files.
  const write = native({ id:"oops", command:"file.save", params:{path:"bad.sc"} });
  await expect(commands({params, default:model(params, () => part({id:"p"}, write))})).rejects.toThrow("allowlist");
});

test("native command fields agree with the generated CLI contracts", async () => {
  // The allowlist stays explicit. A new CLI command should never become available by accident.
  const ts = await import("typescript");
  const source = await Bun.file(new URL("../src/generated/commands.ts", import.meta.url)).text();
  const file = ts.createSourceFile("commands.ts", source, ts.ScriptTarget.Latest);
  const commands = file.statements.filter(ts.isInterfaceDeclaration).find(i => i.name.text === "CommandParams")!;
  const keys = new Map(commands.members.filter(ts.isPropertySignature)
    .filter(p => ts.isStringLiteral(p.name)).map(p => [(p.name as import("typescript").StringLiteral).text, p.type!]));
  for (const [id, fields] of Object.entries(nativeFields)) {
    const type = keys.get(id)!;
    // The generated type for an empty schema is Record<string, unknown>.
    const names = ts.isTypeLiteralNode(type) ? type.members.filter(ts.isPropertySignature)
      .map(p => (p.questionToken ? "" : "!") + p.name.getText(file)) : [];
    expect({ id, fields: fields.split(" ").filter(Boolean).sort() }).toEqual({ id, fields: names.sort() });
  }
});

// Regenerate from typescript/ with
// bun -e 'import {nativeFields} from "./src/native.ts"; await Bun.write("../crates/ui-egui/src/solid_code/suggestions/native.txt", Object.keys(nativeFields).sort().join("\n")+"\n")'
test("desktop completion command IDs match the entire embedded allowlist", async () => {
  const file = new URL("../../crates/ui-egui/src/solid_code/suggestions/native.txt", import.meta.url);
  const stored = (await Bun.file(file).text()).replaceAll("\r\n", "\n");
  expect(stored).toBe(Object.keys(nativeFields).sort().join("\n") + "\n");
});

test("a large native program validates every command before dispatch", async () => {
  const params = defineParams({});
  const steps = Array.from({length: 4096}, (_, i) =>
    native({id:"p"+i,command:"solid.box",params:{length:10,width:10,height:1,body_name:"b"+i}}));
  const mod = {params, default:model(params, () => part({id:"p"}, ...steps))};
  const sent = await commands(mod);
  expect(sent).toHaveLength(steps.length);
  expect(sent.at(-1)!.params.body_name).toBe("b4095");
  // @ts-expect-error Source cannot choose a design to open.
  steps.push(native({id:"late", command:"doc.open",params:{path:"bad.sc"}}));
  const session = {run: async () => { throw new Error("unexpected dispatch"); }} as unknown as Session;
  await expect(new Compiler(session,params).document(link(mod).nodes)).rejects.toThrow("allowlist");
});

test("functional profile operations require finished sketches and literal points", async () => {
  const params = defineParams({ height: { type: "number", default: 20 } });
  const build = (ref: string) => commands({ params, default: model(params, ({height}) =>
    part({id: "part"}, op({id: "base", command: "sketch.create"}),
      op({id: "curve", command:"sketch.line", points:[[0,0],[20,0],[20,10]]}),
      op({id: "done", command:"sketch.finish"}),
      op({id: "solid", command:"solid.extrude", sketch:ref, distance:height}))) });
  expect((await build("base"))[3]!.params).toMatchObject({ sketch:"base", distance:"height" });
  await expect(build("curve")).rejects.toThrow("unknown or forward sketch id");
  // @ts-expect-error The public type excludes file commands even before runtime validation.
  const unsafe = op({ id: "save", command:"file.save" });
  await expect(commands({params, default:model(params, () => part({id:"part"}, unsafe))})).rejects.toThrow("unsupported profile command");
});

test("functional, nested and referenced seeds compile to the same timeline without probing", async () => {
  const { params } = plate;
  let renders = 0;
  const functional = model(params, ({ pitch, diameter, count }) => {
    renders++;
    return part({ id: "plate", name: "Plate" },
      box({ id: "blank", name: "Blank", size: [pitch.mul(2).add(20), 20, 5] }),
      linearPattern({ id: "row", name: "Row", count, dx: pitch },
        hole({ id: "drill", name: "Drill", at: [10, 10, 5], d: diameter }),
      ),
    );
  });
  const sent = await commands({ params, default: functional });
  expect(renders).toBe(1);
  expect(sent).toEqual(await commands(plate));
  expect(sent).toEqual(await commands(plate, { pitch: 28, count: 2 }));
  expect(sent.map((s) => s.command)).toEqual(["solid.box", "solid.hole", "solid.pattern.rectangular", "body.rename"]);
  expect(sent[0]!.params.length).toBe("(pitch * 2) + 20 mm");
  expect(sent[1]!.params.diameter).toBe("diameter");
  expect(sent[2]!.params).toMatchObject({ features: ["Drill"], spacing1: "pitch", count1: "count" });
});

test("parameter and operation IDs survive a label change and a managed rename", async () => {
  const params = defineParams({
    other: { type: "number", default: 20 },
    spacing: { id: "pitch", type: "number", default: 20, label: "Centre distance" },
  });
  const mod = { params, default: model(params, ({ spacing }) => <box id="blank" size={spacing.mul(2)} />) };
  expect(parameterEntries(params).map(({ name, id }) => [name, id])).toEqual([["other", "other"], ["spacing", "pitch"]]);
  const nodes: Operation[] = link(mod, { spacing: 28 }).nodes;
  expect(nodes[0]!.props).toMatchObject({
    id: "blank", size: { v: 56, expr: { op: "mul", value: { op: "param", id: "pitch" }, factor: 2 } },
  });
  expect((await commands(mod))[0]!.params.length).toBe("spacing * 2");
});

test("symbolic steps cannot quietly lose a parameter in the direction vector", async () => {
  const { params } = plate;
  const mod = model(params, ({ pitch }) => (
    <part id="plate">
      <box id="base" size={50} />
      <linearPattern id="row" dx={pitch} dy={5} count={2}><hole id="drill" d={3} /></linearPattern>
    </part>
  ));
  await expect(commands({ params, default: mod })).rejects.toThrow("symbolic step must lie along one axis");
});

test("duplicate IDs, missing IDs and removed inputs fail clearly", () => {
  const params = defineParams({ pitch: { type: "number", default: 20 } });
  const repeated = defineParams({ ...params, gap: { ...params.pitch, id: "pitch" } });
  expect(() => link({ params: repeated, default: model(repeated, () => null) })).toThrow('duplicate id "pitch"');
  expect(() => link({ params, default: model(params, () => <box id="pitch" size={2} />) })).toThrow('duplicate id "pitch"');
  expect(() => link({ params, default: model(params, () => <box size={2} />) })).toThrow("needs a nonempty id");
  expect(() => link({ params, default: model(params, () => <><box id="a" /><hole id="a" /></>) })).toThrow('duplicate id "a"');
  // Bun also executes source without type checking, e.g. after a declaration was deleted.
  // @ts-expect-error Missing declaration.
  const removed = model(params, ({ diameter }) => <box id="blank" size={diameter} />);
  expect(() => link({ params, default: removed })).toThrow('unknown model parameter "diameter"');
});

test("a seed resolves by ID, never by name or proximity", async () => {
  const params = defineParams({});
  const blank = box({ id: "blank", size: 30 });
  const drill = hole({ id: "drill", name: "Drill", d: 3 });
  const other = hole({ id: "other", name: "Drill", d: 4 });
  const row = linearPattern({ id: "row", seed: "drill", count: 2, dx: 6 });
  const compile = (...items: typeof blank[]) => commands({ params, default: model(params, () => items) });
  const sent = await compile(blank, other, drill, row);
  expect(sent[3]!.params.features).toEqual(["Drill (2)"]);
  await expect(compile(blank, other, row)).rejects.toThrow('seed "drill" must identify an earlier hole');
  await expect(compile(blank, row, drill)).rejects.toThrow('seed "drill" must identify an earlier hole');
  await expect(compile(part({ id: "a" }, blank, drill), part({ id: "b" }, box({ id: "base", size: 30 }), row)))
    .rejects.toThrow("on this body");
  await expect(compile(blank, drill, <linearPattern id="row" seed="drill" dx={6} count={2}>{other}</linearPattern>))
    .rejects.toThrow("either seed or nested features");
});

test("numbers that move with a parameter become its expression; others are reported", () => {
  const params = defineParams({
    w: { type: "number", default: 40, unit: "mm" },
    n: { type: "int", default: 4 },
    rounded: { type: "boolean", default: true },
  });
  const mod = {
    params,
    default: ({ w, n, rounded }: { w: number; n: number; rounded: boolean }) => (
      <part name="p">
        <box size={[w, w / 2 + 3, 60 / w]} />
        <linearPattern count={n} dx={w - 2 * 5}>
          <hole at={[0, 0, 0]} d={rounded ? 3 : 4} />
        </linearPattern>
      </part>
    ),
  };
  const l = link(mod);
  const box = l.nodes[0]!.children[0]!;
  const size = box.props.size as { v: number; k: Record<string, number> }[];
  expect(size[0]!.k).toEqual({ w: 1 });
  expect(size[1]!.k).toEqual({ w: 0.5 });
  expect(size[1]!.v).toBe(23);
  expect(l.nonlinear.some((s) => s.includes("size[2]"))).toBe(true);
  expect(l.structural).toEqual(["rounded"]);
  const pat = l.nodes[0]!.children[1]!;
  expect((pat.props.count as { k: Record<string, number> }).k).toEqual({ n: 1 });
  expect((pat.props.dx as { k: Record<string, number> }).k).toEqual({ w: 1 });
});

test("a parameter that adds elements keeps its value and is listed", () => {
  const params = defineParams({ n: { type: "int", default: 2 } });
  const mod = {
    params,
    default: ({ n }: { n: number }) => (
      <part>
        {Array.from({ length: n }, (_, i) => (
          <box size={[1, 1, 1]} x={i * 2} />
        ))}
      </part>
    ),
  };
  expect(link(mod).structural).toEqual(["n"]);
});

const e = (index: number, start: number[] | null, end: number[] | null, mid: number[], length: number): ModelEdge => ({
  index,
  name: null,
  start: start as never,
  end: end as never,
  mid: mid as never,
  length,
});

test("a hole's direction that follows a parameter is an expression", async () => {
  const params = defineParams({ flip: { type: "number", default: 1, unit: "" } });
  const mod = {
    params,
    default: ({ flip }: { flip: number }) => (
      <part name="p">
        <difference>
          <box size={[10, 10, 10]} />
          <hole at={[5, 5, 10]} d={3} depth={12} direction={[0, 0, -flip]} />
        </difference>
      </part>
    ),
  };
  const linked = link(mod);
  const sent: { command: string; params: Record<string, unknown> }[] = [];
  const session = {
    run: async (command: string, p: Record<string, unknown>) => {
      sent.push({ command, params: p });
      return {};
    },
  } as unknown as Session;
  const compiler = new Compiler(session, params);
  compiler.paramValues = linked.values;
  await compiler.document(linked.nodes);
  expect(sent.find((s) => s.command === "solid.hole")?.params.direction).toEqual([0, 0, "-flip"]);
});

test("a direction keeps its number when it follows a parameter with a unit", async () => {
  const params = defineParams({ flip: { type: "number", default: 1, unit: "cm" } });
  const mod = {
    params,
    default: ({ flip }: { flip: number }) => (
      <part name="p">
        <difference>
          <box size={[10, 10, 10]} />
          <hole at={[5, 5, 10]} d={3} depth={12} direction={[flip, 0, -1]} />
        </difference>
      </part>
    ),
  };
  const linked = link(mod);
  const sent: { command: string; params: Record<string, unknown> }[] = [];
  const session = {
    run: async (command: string, p: Record<string, unknown>) => {
      sent.push({ command, params: p });
      return {};
    },
  } as unknown as Session;
  const compiler = new Compiler(session, params);
  compiler.paramValues = linked.values;
  await compiler.document(linked.nodes);
  expect(sent.find((s) => s.command === "solid.hole")?.params.direction).toEqual([1, 0, -1]);
  expect(compiler.report.fixed).toContain("hole.direction[0]: 1 (follows flip, a length, in a count field)");
});

test("a polar pattern's placement moves its axis with its first copy", async () => {
  const params = defineParams({});
  const mod = {
    params,
    default: () => (
      <part name="p">
        <difference>
          <box size={[40, 40, 5]} />
          <polarPattern at={[10, 20, 0]} radius={5} count={4}>
            <hole at={[0, 0, 0]} d={2} />
          </polarPattern>
        </difference>
      </part>
    ),
  };
  const linked = link(mod);
  const sent: { command: string; params: Record<string, unknown> }[] = [];
  const session = {
    run: async (command: string, p: Record<string, unknown>) => {
      sent.push({ command, params: p });
      return {};
    },
  } as unknown as Session;
  const compiler = new Compiler(session, params);
  compiler.paramValues = linked.values;
  await compiler.document(linked.nodes);
  expect(sent.find((s) => s.command === "solid.hole")?.params.position).toEqual([15, 20, 0]);
  expect(sent.find((s) => s.command === "solid.pattern.circular")?.params.axis).toEqual({ origin: [10, 20, 0], dir: [0, 0, 1] });
});

test("edges are told apart by their ends, midpoint and length", () => {
  expect(shape(e(0, [0, 0, 0], [0, 0, 5], [0, 0, 2.5], 5), 1e-6)).toEqual({ kind: "line", dir: [0, 0, 1] });
  const full = shape(e(1, [10, 0, 0], [10, 0, 0], [-10, 0, 0], 2 * Math.PI * 10), 1e-6);
  expect(full.kind).toBe("arc");
  expect((full as { radius: number }).radius).toBeCloseTo(10, 9);
  const s = Math.SQRT1_2 * 5;
  const quarter = shape(e(2, [5, 0, 0], [0, 5, 0], [s, s, 0], (Math.PI / 2) * 5), 1e-6);
  expect((quarter as { radius: number }).radius).toBeCloseTo(5, 9);
  const threeQuarter = shape(e(3, [5, 0, 0], [0, -5, 0], [-s, s, 0], 1.5 * Math.PI * 5), 1e-6);
  expect((threeQuarter as { radius: number }).radius).toBeCloseTo(5, 9);
});

test("selectors pick a box's edges as the names say", () => {
  // a 10 x 10 x 4 box from the origin: four edges on top, four on the bottom, four upright
  const box: ModelEdge[] = [];
  const c = [
    [0, 0],
    [10, 0],
    [10, 10],
    [0, 10],
  ];
  let i = 0;
  for (const z of [0, 4])
    for (let k = 0; k < 4; k++) {
      const a = c[k]!;
      const b = c[(k + 1) % 4]!;
      box.push(e(i++, [a[0]!, a[1]!, z], [b[0]!, b[1]!, z], [(a[0]! + b[0]!) / 2, (a[1]! + b[1]!) / 2, z], 10));
    }
  for (const a of c) box.push(e(i++, [a[0]!, a[1]!, 0], [a[0]!, a[1]!, 4], [a[0]!, a[1]!, 2], 4));
  expect(resolveEdges(edges.vertical(), box).length).toBe(4);
  expect(resolveEdges(edges.top(), box).map((x) => x.index)).toEqual([4, 5, 6, 7]);
  expect(resolveEdges(edges.bottom().and(edges.parallel("x")), box).length).toBe(2);
  expect(resolveEdges(edges.vertical().not(), box).length).toBe(8);
  expect(resolveEdges(edges.within([9, -1, -1], [11, 11, 5]), box).length).toBe(4); // the x = 10 side: two flat, two upright
  expect(resolveEdges(edges.circles(), box).length).toBe(0);
  expect(resolveEdges(undefined, box).length).toBe(12);
});

test("native TSX export checks seed identity, quotes labels and refuses lossy choices", () => {
  const box = { type: "box", id: 7, name: "Plate", body_names: ["body"], corner: [0, 0, 0], centred: true, length: "80", width: "50", height: "6" };
  const hole = { type: "hole", id: 42, name: 'Bore "} /> {bad()}\nlabel', position: [10, 0, 3], direction: [0, 0, -1], diameter: "4 mm", depth: "2" };
  const pattern = { type: "rectangular", dir1: [-1, 0, 0], count1: "2", spacing1: "20" };
  const row = { type: "pattern", id: 80, name: "Row", features: [42], pattern };
  const doc = { format: "solidcraft/95", name: "plate", units: "mm", params: [], features: [box, hole, row] };
  const source = documentToTsx(doc);
  expect(documentToTsx({ ...doc, format: "solidcraft/97" })).toBe(source);
  expect(() => documentToTsx({ ...doc, format: "solidcraft/999" })).toThrow("current SolidCraft document");
  expect(source).toContain('center at={[0, 0, 0]}');
  expect(source).toContain(`name={${JSON.stringify(hole.name)}}`);
  expect(source).toContain("depth={2}");
  expect(source).toContain("dx={-20}");
  const emit = (b = {}, h = {}, r = {}) => documentToTsx({ ...doc, features: [{ ...box, ...b }, { ...hole, ...h }, { ...row, ...r }] });
  for (const features of [[7], [2], [42, 7], [], ["42"]]) {
    expect(() => emit({}, {}, { features })).toThrow("only seed");
  }
  expect(() => emit({}, { id: 7 })).toThrow("duplicate");
  expect(() => emit({}, { suppressed: true })).toThrow("suppressed");
  expect(() => emit({}, { thread: "M5" })).toThrow("hole.thread");
  expect(() => emit({}, { participants: ["other"] })).toThrow("target");
  expect(() => emit({}, { at: [0, 0, "t * 2"] })).toThrow("expression");
  expect(() => emit({ height: "0.0000000001" })).toThrow("imprecise");
  expect(() => emit({ turn: [] })).toThrow("box.turn");
  expect(() => emit({}, {}, { pattern: { ...pattern, skip: [1] } })).toThrow("pattern.skip");
  expect(() => emit({}, {}, { pattern: { ...pattern, dir1: [1, 1, 0] } })).toThrow("axis");
  expect(() => emit({}, {}, { pattern: { ...pattern, count2: "2" } })).toThrow("dir2");
  expect(() => documentToTsx({ ...doc, marker: 1 })).toThrow("marker");
  expect(() => documentToTsx({ ...doc, params: [{ name: "__proto__", expr: "1", unit: "mm" }] })).toThrow("parameter");
});
