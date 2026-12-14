// SPIKE (RFC #32260, not for merge): the helper vocabulary every `run_script` TypeScript script
// sees, and `asCode`, which reads the timeline back in the same verbs. It runs inside SolidCraft
// on QuickJS-NG after oxc blanks its types, over the command binding generated from the registry
// (`solid.box({...})`, `sketch.point({...})`, `cmd(id, params)`). Every verb emits native
// commands: handles are names and expressions, never cached numbers.
// Everything is assigned to globalThis inside this function, so a script's own `const face = ...`
// shadows a verb instead of failing to compile.
(function () {
  type V3 = [number, number, number];
  type Len = number | string | Param;
  const g: any = globalThis;
  const dot = (a: number[], b: number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const fmt = (v: any) => (typeof v === "number" ? +v.toFixed(6) : v);
  const DIRS: Record<string, V3> = { "+x": [1, 0, 0], "-x": [-1, 0, 0], "+y": [0, 1, 0], "-y": [0, -1, 0], "+z": [0, 0, 1], "-z": [0, 0, -1] };

  /** A named parameter. In a command's params it is its name, so the model keeps the expression. */
  class Param {
    name: string;
    expression: string;
    value: number | undefined;
    constructor(name: string, expression: string, value: number | undefined) {
      this.name = name;
      this.expression = expression;
      this.value = value;
    }
    toJSON() { return this.name; }
    toString() { return this.name; }
  }
  /** A length in mm when it is a plain number or "N mm", else undefined. */
  function mmOf(v: Len): number | undefined {
    if (v instanceof Param) return v.value;
    if (typeof v === "number") return v;
    const m = /^\s*(-?[0-9.]+)\s*(mm)?\s*$/.exec(v);
    return m ? parseFloat(m[1]) : undefined;
  }

  function check(ok: boolean, what: string): void {
    if (!ok) throw new Error(`check failed: ${what}`);
  }

  function param(name: string, value: number | string, unit?: string): Param {
    const expression = typeof value === "number" && !unit ? `${value} mm` : String(value);
    const r = g.parameters.add(unit ? { name, expression, unit } : { name, expression });
    const v = typeof r?.value === "number" ? r.value : mmOf(expression);
    return new Param(name, expression, v);
  }

  class Holes {
    feature: string;
    constructor(feature: string) { this.feature = feature; }
    list(): { center: V3; diameter: number; through: boolean }[] {
      return g.inspect.holes({}).holes.filter((h: any) => h.source_feature && h.source_feature.name === this.feature);
    }
    count(): number { return this.list().length; }
    allThrough(): boolean { return this.list().every((h) => h.through); }
    centers(): V3[] { return this.list().map((h) => h.center.map(fmt) as V3); }
  }

  class Corners {
    face: Face;
    inset: Len;
    constructor(face: Face, inset: Len) { this.face = face; this.inset = inset; }
    /** One through hole at each corner of the face, `inset` from both edges: a sketch on the face
     *  whose points are dimensioned to the face's own projected edges, driving one `solid.hole`. */
    drillThrough(o: { diameter: Len; name?: string; sketch?: string }): Holes {
      const name = o.name ?? "Holes";
      const sk = g.sketch.create(o.sketch ? { name: o.sketch, plane: { face: this.face.point } } : { plane: { face: this.face.point } });
      const edges = g.sketch.inspect({ sketch: sk.sketch }).curves.filter((c: any) => c.link === sk.projected && c.type === "line");
      if (edges.length !== 4) throw new Error(`corners(): face ${this.face.name} of ${this.face.body} has ${edges.length} straight edges, not 4`);
      const len = (c: any) => Math.hypot(c.end_at[0] - c.start_at[0], c.end_at[1] - c.start_at[1]);
      // Where to put the points before the dimensions hold them: the inset when it is known.
      const at = mmOf(this.inset) ?? Math.min(...edges.map(len)) / 10;
      for (const a of edges) {
        const b = edges.find((c: any) => c.end === a.start);
        const p0 = a.start_at, u = [a.end_at[0] - p0[0], a.end_at[1] - p0[1]], v = [b.start_at[0] - p0[0], b.start_at[1] - p0[1]];
        const lu = Math.hypot(u[0], u[1]), lv = Math.hypot(v[0], v[1]);
        const p = g.sketch.point({ point: [p0[0] + at * (u[0] / lu + v[0] / lv), p0[1] + at * (u[1] / lu + v[1] / lv)] }).point;
        g.sketch.dimension({ entities: [p, a.id], value: this.inset });
        g.sketch.dimension({ entities: [p, b.id], value: this.inset });
      }
      g.sketch.finish({});
      g.solid.hole({ name, sketch: sk.sketch, diameter: o.diameter });
      return new Holes(name);
    }
  }

  class Inset {
    face: Face;
    d: Len;
    constructor(face: Face, d: Len) { this.face = face; this.d = d; }
    corners(): Corners { return new Corners(this.face, this.d); }
  }

  class Face {
    body: string;
    name: string;
    point: V3;
    constructor(body: string, name: string, point: V3) { this.body = body; this.name = name; this.point = point; }
    inset(d: Len): Inset { return new Inset(this, d); }
  }

  class Body {
    name: string;
    constructor(name: string) { this.name = name; }
    /** The one flat face facing `dir` that lies furthest along it. None, or a tie, throws and names them. */
    face(dir: string | V3): Face {
      const n = typeof dir === "string" ? DIRS[dir] : dir;
      if (!n) throw new Error(`face("${dir}"): give "+x", "-x", "+y", "-y", "+z", "-z" or a direction [x, y, z]`);
      let best: any = null, ties: string[] = [];
      for (const f of g.model.faces({ body: this.name }).faces) {
        if (f.surface_type !== "plane" || dot(f.plane_normal, n) < 0.9999) continue;
        const h = dot(f.centroid, n);
        if (!best || h > best.h + 1e-6) { best = { f, h }; ties = [f.name]; } else if (Math.abs(h - best.h) <= 1e-6) ties.push(f.name);
      }
      if (!best) throw new Error(`no flat face of ${this.name} faces ${JSON.stringify(dir)}`);
      if (ties.length > 1) throw new Error(`${ties.length} flat faces of ${this.name} lie furthest along ${JSON.stringify(dir)}: ${ties.join(", ")}`);
      return new Face(this.name, best.f.name, best.f.point);
    }
    /** A face by its persistent name (`F1:+z`), as asCode writes it when a direction is not unique. */
    faceNamed(name: string): Face {
      const f = g.model.faces({ body: this.name }).faces.find((x: any) => x.name === name);
      if (!f) throw new Error(`${this.name} has no face ${name}`);
      return new Face(this.name, f.name, f.point);
    }
    measure(): any { return g.inspect.measure({ bodies: [this.name] }).bodies[0]; }
    /** This body's edges by a query: `.edges({ furthest: [0, 0, 1] })`. */
    edges(q?: any): Select { return new Select("edge", { ...(q instanceof Select ? q.q : q ?? {}), body: this.name }); }
    faces(q?: any): Select { return new Select("face", { ...(q instanceof Select ? q.q : q ?? {}), body: this.name }); }
  }

  // ------------------------------------------------------------------ selectors
  /** Faces or edges by what they are and where they lie (model.select), not by a point: resolved
   *  each time a command takes it, so the code picks the same faces and edges again after a
   *  parameter moves them. `edges: select({ furthest: [0, 0, 1] })`, `edgesOf("Pocket", { type:
   *  "line", axis: [0, 0, 1] })`, `plane: face("+z")`. Filters: type, normal, axis, furthest,
   *  feature, area, length, adjacent_to, body (all must hold). None matching throws. */
  class Select {
    kind: string | undefined;
    q: any;
    constructor(kind: string | undefined, q: any) { this.kind = kind; this.q = q; }
    toString() { return `select(${JSON.stringify(this.q)})`; }
    toJSON() { throw new Error(`${this.toString()} is a selector: give it to a command's edges, faces or plane`); }
  }
  function select(q: any): Select { const { kind, ...rest } = q ?? {}; return new Select(kind, rest); }
  function edgesOf(feature: string, q?: any): Select { return new Select("edge", { ...(q ?? {}), feature }); }
  function facesOf(feature: string, q?: any): Select { return new Select("face", { ...(q ?? {}), feature }); }
  /** The one flat face facing `dir` that lies furthest along it ("+z", or [x, y, z]). */
  function face(dir: string | V3, q?: any): Select {
    const n = typeof dir === "string" ? DIRS[dir] : dir;
    if (!n) throw new Error(`face("${dir}"): give "+x", "-x", "+y", "-y", "+z", "-z" or a direction [x, y, z]`);
    return new Select("face", { type: "plane", normal: n, furthest: n, ...(q ?? {}), mode: "one" });
  }
  function resolveSelect(s: Select, key: string): any {
    const kind = s.kind ?? (/edge/i.test(key) ? "edge" : "face");
    const r = g.model.select({ ...s.q, kind });
    const pts = r.matches.map((m: any) => m.point.map(fmt));
    if (!pts.length) throw new Error(`${s.toString()} matched no ${kind}s`);
    if (key === "plane") {
      if (pts.length !== 1) throw new Error(`${s.toString()}: a plane needs one face, ${pts.length} match`);
      return { face: pts[0] };
    }
    if (key === "edges" || key === "faces") return pts;
    return pts.length === 1 ? pts[0] : pts;
  }
  /** Every selector in a command's parameters, resolved (the binding calls this before each command). */
  function resolveParams(id: string, p: any, key = ""): any {
    if (p instanceof Select) return resolveSelect(p, key);
    if (Array.isArray(p)) {
      // `edges: [select(...), [x, y, z]]`: a selector's matches join the list.
      if (p.some((x) => x instanceof Select)) {
        const many = key === "edges" || key === "faces";
        const out: any[] = [];
        for (const x of p) {
          if (!(x instanceof Select)) { out.push(x); continue; }
          const r = resolveSelect(x, many ? key : "");
          if (many) out.push(...r); else out.push(r);
        }
        return out;
      }
      return p;
    }
    if (p && typeof p === "object" && !(p instanceof Param)) {
      let out: any = null;
      for (const k of Object.keys(p)) {
        const v = p[k];
        if (v instanceof Select || (v && typeof v === "object")) {
          const r = resolveParams(id, v, k);
          if (r !== v) { out = out ?? { ...p }; out[k] = r; }
        }
      }
      return out ?? p;
    }
    return p;
  }

  function box(body: string, o: { length: Len; width: Len; height: Len; corner?: V3; center?: V3; feature?: string }): Body {
    const p: any = { name: o.feature ?? body, body_name: body, length: o.length, width: o.width, height: o.height };
    if (o.center) p.center = o.center; else p.corner = o.corner ?? [0, 0, 0];
    g.solid.box(p);
    return new Body(body);
  }
  function body(name: string): Body { return new Body(name); }
  /** A feature exactly as the timeline stores it (with its sketch's model parameters), for what the
   *  verbs don't cover yet. It throws when the feature comes back failing, never silently. */
  function feature(f: any, params?: any[]): void {
    const r = g.timeline.add(params ? { feature: f, params } : { feature: f });
    const id = r?.feature ?? r?.id;
    const tl = g.document.inspect({ timeline: "summary" }).timeline;
    const mine = tl.find((x: any) => x.id === id) ?? tl[tl.length - 1];
    if (mine?.error) throw new Error(`feature ${f.name ?? f.type} (${f.type}) failed: ${mine.error}`);
  }
  // A sketch as data: the record the timeline keeps, written compactly. `points` {id: [x, y]};
  // `lines` "p1-p2" ("~" construction, "@j1" a projection link) or a raw curve; `constraints`
  // "type key:ref ... = expression" (refs are point or curve ids) or a raw constraint; `fixed`
  // the point ids held fixed; `links`, `pointLinks` as stored. Dimensions get fresh model
  // parameters holding their expressions, so they keep following the user's parameters.
  const SKETCH_KEYS = ["points", "fixed", "pointLinks", "lines", "constraints", "links", "ids"];
  const ORIGIN_PLANES: Record<string, boolean> = { XY: true, XZ: true, YZ: true };
  function sketch(name: string, plane: any, d: any): string {
    const pl = typeof plane === "string" && ORIGIN_PLANES[plane] ? { name: plane, type: "origin" } : plane;
    const ids = Object.keys(d.points ?? {});
    const fixed = new Set<string>(d.fixed ?? []);
    // An offset's output points are held by the offset (stored fixed), not written as fixed.
    for (const o of d.offsets ?? []) for (const out of o.outputs ?? []) {
      const m = /^(~?)([A-Za-z0-9]+)-([A-Za-z0-9]+)/.exec((d.lines ?? [])[+String(out).slice(1) - 1] ?? "");
      if (m) { fixed.add(m[2]); fixed.add(m[3]); }
    }
    const plinks = d.pointLinks ?? {};
    const points: any[] = [{ fixed: true, id: "origin", pos: [0, 0] }];
    for (const id of ids) { const p: any = { fixed: fixed.has(id), id, pos: d.points[id] }; if (plinks[id]) p.link = plinks[id]; points.push(p); }
    const pIndex = (id: string) => { const i = points.findIndex((p) => p.id === id); if (i < 0) throw new Error(`sketch ${name}: no point ${id}`); return i; };
    const curves: any[] = (d.lines ?? []).map((c: any, i: number) => {
      if (typeof c !== "string") return c;
      const m = /^(~?)([A-Za-z0-9]+)-([A-Za-z0-9]+)(?:@(\w+))?$/.exec(c);
      if (!m) throw new Error(`sketch ${name}: bad line "${c}"`);
      const o: any = { a: pIndex(m[2]), b: pIndex(m[3]), construction: m[1] === "~", id: `l${i + 1}`, type: "line" };
      if (m[4]) o.link = m[4];
      return o;
    });
    const cIndex = (id: string) => { const i = curves.findIndex((c) => c.id === id); if (i < 0) throw new Error(`sketch ${name}: no curve ${id}`); return i; };
    const taken = new Set<string>(g.document.inspect({ timeline: "summary" }).params.map((p: any) => p.name));
    let n = 1;
    const given: string[] = [...(d.ids?.dims ?? [])];
    const fresh = () => { const k = given.shift(); if (k) return k; while (taken.has(`d${n}`)) n++; taken.add(`d${n}`); return `d${n}`; };
    const params: any[] = [];
    const constraints = (d.constraints ?? []).map((c: any, i: number) => {
      if (typeof c !== "string") return c;
      const [head, expr] = c.split(/ = (.*)/s);
      const [type, ...args] = head.trim().split(/\s+/);
      const o: any = { id: `k${i + 1}`, type };
      for (const a of args) {
        const at = a.indexOf(":"), k = a.slice(0, at), v = a.slice(at + 1);
        const pi = points.findIndex((pt) => pt.id === v), ci = curves.findIndex((c) => c.id === v);
        o[k] = pi >= 0 ? pi : ci >= 0 ? ci : JSON.parse(v);
      }
      if (expr != null) {
        const [e, unit] = expr.split(/ @(\w+)$/);
        o.param = fresh();
        params.push({ name: o.param, expression: e, unit: unit ?? "mm" });
        const ev = g.expr.evaluate({ expression: e, unit: unit ?? "mm" });
        o.value = typeof ev === "number" ? ev : ev?.value;
      }
      return o;
    });
    const counter = (list: any[], pre: string) => list.reduce((m, x) => { const k = typeof x.id === "string" && x.id.startsWith(pre) ? +x.id.slice(pre.length) : 0; return Math.max(m, k || 0); }, 0);
    const rec: any = { name, plane: pl, type: "sketch", sketch: { points, curves, constraints, counters: { p: counter(points, "p"), l: counter(curves, "l"), k: counter(constraints, "k"), j: counter(d.links ?? [], "j") } } };
    if (d.links) rec.sketch.links = d.links;
    // Anything else the sketch record keeps (`offsets`, ...) goes through as written.
    for (const k of Object.keys(d)) if (!SKETCH_KEYS.includes(k)) rec.sketch[k] = d[k];
    // An offset's distance written as "=expr" is evaluated now; the offset constraint keeps driving it.
    for (const o of rec.sketch.offsets ?? []) {
      if (typeof o.distance === "string" && o.distance.startsWith("=")) {
        const ev = g.expr.evaluate({ expression: o.distance.slice(1), unit: "mm" });
        o.distance = typeof ev === "number" ? ev : ev?.value;
      }
    }
    if (d.ids?.plane) rec.param_names = d.ids.plane;
    feature(rec, params.length ? params : undefined);
    return name;
  }
  /** An extrude of the last sketch, as the timeline keeps it. */
  function extrude(name: string, o: { sketch?: string; distance: Len; operation?: string; body?: string; profiles?: any; direction?: string; convention?: string; targets?: string[]; ids?: string[] }): string {
    const rec: any = { name, type: "extrude", operation: o.operation ?? "new_body", profiles: o.profiles ?? { type: "all" },
      extent: { convention: o.convention ?? "total_distance", direction: o.direction ?? "positive", distance: typeof o.distance === "number" ? String(o.distance) : String(o.distance) } };
    if (o.body) { rec.body_names = [o.body]; rec.requested_body_names = [o.body]; }
    if (o.ids) rec.param_names = o.ids;
    if (o.targets) rec.targets = o.targets;
    if (o.sketch) {
      const sk = g.document.inspect({ timeline: "summary" }).timeline.find((f: any) => f.name === o.sketch);
      if (!sk) throw new Error(`extrude ${name}: no sketch ${o.sketch}`);
      rec.sketch = sk.id;
    }
    feature(rec);
    return name;
  }

  /** What the design measured when model_as_code read it: a replay that differs throws. */
  function expect(o: { bodies?: number; volume_mm3?: number }): void {
    const m = g.inspect.measure({});
    if (o.bodies != null && m.bodies.length !== o.bodies) throw new Error(`expect: ${m.bodies.length} bodies, the model read had ${o.bodies}`);
    const v = m.total?.volume_mm3;
    if (o.volume_mm3 != null && !(Math.abs(v - o.volume_mm3) <= 1e-6 * Math.max(1, Math.abs(o.volume_mm3))))
      throw new Error(`expect: volume ${v} mm3, the model read had ${o.volume_mm3} mm3`);
  }

  // ------------------------------------------------------------------ model as code (READ)

  const ident = (s: string, used: Set<string>) => {
    let id = s.replace(/[^A-Za-z0-9_$]/g, "_").replace(/^[0-9]/, "_$&");
    id = id.charAt(0).toLowerCase() + id.slice(1);
    if (RESERVED.has(id)) id += "_";
    let k = id, i = 2;
    while (used.has(k)) k = `${id}${i++}`;
    used.add(k);
    return k;
  };
  const RESERVED = new Set(["box", "body", "param", "check", "feature", "expect", "face", "cmd", "asCode", "solid", "sketch", "model", "inspect", "select", "edgesOf", "facesOf",
    "extrude", "featureCode", "parameters", "timeline", "document", "edit", "file", "view", "new", "delete", "default", "function", "class", "const", "let", "var"]);
  const lit = (v: any): string => JSON.stringify(v);
  const dirName = (n: number[]) => Object.keys(DIRS).find((k) => dot(DIRS[k], n) > 0.999999);

  /** The current timeline as TypeScript in these verbs. Feeding it to run_script on an empty design
   *  rebuilds the same features; what the verbs don't cover is written as `feature({...})`. */
  function asCode(): string {
    const ex = g.timeline.export_script({}).script.commands;
    const doc = g.document.inspect({ timeline: "summary" });
    const exprOf: Record<string, string> = {};
    for (const p of doc.params) exprOf[p.name] = p.expression;
    const used = new Set<string>(), out: string[] = [], vars: Record<string, string> = {};
    const val = (e: any) => {
      if (typeof e === "string" && vars["$" + e]) return vars["$" + e];
      if (typeof e === "string" && /^-?[0-9.]+$/.test(e.trim())) return String(+e);
      return lit(fmt(e));
    };
    const feats: any[] = [];
    for (const c of ex) {
      if (c.command === "parameters.add") {
        const v = ident(c.params.name, used);
        vars["$" + c.params.name] = v;
        const u = c.params.unit && c.params.unit !== "mm" ? `, ${lit(c.params.unit)}` : "";
        out.push(`const ${v} = param(${lit(c.params.name)}, ${lit(c.params.expression)}${u});`);
      } else if (c.command === "timeline.add") feats.push(Object.assign({}, c.params.feature, { __params: c.params.params }));
      else out.push(`cmd(${lit(c.command)}, ${lit(c.params)});`);
    }
    const bodies: Record<string, string> = {};
    const bodyVar = (name: string) => {
      if (!bodies[name]) { bodies[name] = ident(name, used); out.push(`const ${bodies[name]} = body(${lit(name)});`); }
      return bodies[name];
    };
    const names: Record<number, string> = {};
    for (const f of feats) names[f.id] = f.name;
    for (let i = 0; i < feats.length; i++) {
      const f = feats[i];
      if (f.suppressed) { out.push(raw(f)); continue; }
      if (f.type === "box" && f.operation === "new_body" && f.body_names?.length === 1) {
        const b = f.body_names[0], v = ident(b, used);
        bodies[b] = v;
        // A centred box keeps its centre in `corner` with `centred: true`.
        const where = f.centred ? `center: ${lit((f.corner ?? [0, 0, 0]).map(fmt))}` : f.center ? `center: ${lit(f.center.map(fmt))}` : `corner: ${lit((f.corner ?? [0, 0, 0]).map(fmt))}`;
        const fe = f.name !== b ? `, feature: ${lit(f.name)}` : "";
        out.push(`const ${v} = box(${lit(b)}, { length: ${val(f.length)}, width: ${val(f.width)}, height: ${val(f.height)}, ${where}${fe} });`);
        continue;
      }
      const h = feats[i + 1];
      const corners = f.type === "sketch" && h ? cornerHoles(f, h, exprOf) : null;
      if (corners) {
        const bv = bodyVar(corners.body);
        const v = ident(h.name, used);
        const sel = corners.dir ? `face(${lit(corners.dir)})` : `faceNamed(${lit(corners.face)})`;
        const sk = f.name ? `, sketch: ${lit(f.name)}` : "";
        out.push(`const ${v} = ${bv}.${sel}.inset(${val(corners.inset)}).corners().drillThrough({ diameter: ${val(h.diameter)}, name: ${lit(h.name)}${sk} });`);
        i++;
        continue;
      }
      const code = f.type === "sketch" ? sketchCode(f, val) : f.type === "extrude" ? extrudeCode(f, val, names)
        : f.type === "hole" ? holeCode(f, val, names) : f.type === "mirror" ? mirrorCode(f, names) : f.type === "fillet" ? filletCode(f, val, i) : f.type === "chamfer" ? chamferCode(f, val, i) : f.type === "pattern" ? patternCode(f, val, names) : null;
      out.push(code ?? raw(f));
    }
    const m = g.inspect.measure({});
    out.push(`expect({ bodies: ${m.bodies.length}, volume_mm3: ${fmt(m.total?.volume_mm3 ?? 0)} }); // as read: a rebuild that differs throws`);
    return `// ${doc.name}: ${feats.length} features, ${Object.keys(vars).length} parameters (SolidCraft model as code; run_script rebuilds it)\n${out.join("\n")}\n`;
  }

  /** One feature of the timeline as a line of code in these verbs (code-backed designs: a
   *  feature added in the window is appended to the design's source this way). */
  function featureCode(name: string): string {
    const ex = g.timeline.export_script({}).script.commands;
    const feats: any[] = ex.filter((c: any) => c.command === "timeline.add").map((c: any) => Object.assign({}, c.params.feature, { __params: c.params.params }));
    const names: Record<number, string> = {};
    for (const f of feats) names[f.id] = f.name;
    const at = feats.findIndex((x: any) => x.name === name);
    const f = feats[at];
    if (!f) throw new Error(`featureCode: no feature ${name}`);
    const val = (e: any) => (typeof e === "string" && /^-?[0-9.]+$/.test(e.trim()) ? String(+e) : lit(fmt(e)));
    if (f.type === "box" && f.operation === "new_body" && f.body_names?.length === 1 && !f.suppressed) {
      const where = f.centred ? `center: ${lit((f.corner ?? [0, 0, 0]).map(fmt))}` : `corner: ${lit((f.corner ?? [0, 0, 0]).map(fmt))}`;
      return `box(${lit(f.body_names[0])}, { length: ${val(f.length)}, width: ${val(f.width)}, height: ${val(f.height)}, ${where}, feature: ${lit(f.name)} });`;
    }
    const code = f.suppressed ? null : f.type === "sketch" ? sketchCode(f, val) : f.type === "extrude" ? extrudeCode(f, val, names)
      : f.type === "hole" ? holeCode(f, val, names) : f.type === "mirror" ? mirrorCode(f, names) : f.type === "fillet" ? filletCode(f, val, at) : f.type === "chamfer" ? chamferCode(f, val, at) : f.type === "pattern" ? patternCode(f, val, names) : null;
    return code ?? raw(f);
  }

  const only = (o: any, keys: string[]) => Object.keys(o).every((k) => keys.includes(k) || k === "__params");
  const COMMON = ["id", "name", "type", "suppressed", "param_names"];

  function sketchCode(f: any, val: (e: any) => string): string | null {
    const sk = f.sketch;
    if (!sk || !only(f, [...COMMON, "plane", "sketch"]) || sk.points[0]?.id !== "origin") return null;
    const exprOf: Record<string, string> = {};
    const unitOf: Record<string, string> = {};
    for (const p of f.__params ?? []) { exprOf[p.name] = p.expression; unitOf[p.name] = p.unit; }
    const pid = (i: number) => sk.points[i]?.id, cid = (i: number) => sk.curves[i]?.id;
    const pts: string[] = [], fixed: string[] = [], plinks: Record<string, string> = {};
    const byOffset = new Set<string>();
    for (const o of sk.offsets ?? []) for (const out of o.outputs ?? []) {
      const c = sk.curves.find((x: any) => x.id === out);
      if (c) { byOffset.add(pid(c.a)); byOffset.add(pid(c.b)); }
    }
    for (const p of sk.points.slice(1)) {
      if (!only(p, ["fixed", "id", "pos", "link"])) return null;
      pts.push(`${/^[A-Za-z_$][\w$]*$/.test(p.id) ? p.id : lit(p.id)}: ${lit(p.pos.map(fmt))}`);
      if (p.fixed && !byOffset.has(p.id)) fixed.push(p.id);
      if (p.link) plinks[p.id] = p.link;
    }
    const lines = sk.curves.map((c: any, i: number) =>
      c.type === "line" && c.id === `l${i + 1}` && only(c, ["a", "b", "construction", "id", "type", "link"])
        ? lit(`${c.construction ? "~" : ""}${pid(c.a)}-${pid(c.b)}${c.link ? "@" + c.link : ""}`) : lit(c));
    const LINE_PAIRS = ["parallel", "perpendicular", "equal", "collinear", "tangent", "angle"];
    const cons = sk.constraints.map((k: any, i: number) => {
      if (k.id !== `k${i + 1}` || (k.param && exprOf[k.param] == null)) return lit(k);
      const args: string[] = [];
      for (const key of Object.keys(k)) {
        if (["id", "type", "param", "value"].includes(key)) continue;
        const v = k[key];
        if (typeof v === "number" && (key === "p" || key === "q")) args.push(`${key}:${pid(v)}`);
        else if (typeof v === "number" && (key === "l" || (key === "c" && ["radius", "diameter"].includes(k.type)) || ((key === "a" || key === "b") && LINE_PAIRS.includes(k.type)))) args.push(`${key}:${cid(v)}`);
        else args.push(`${key}:${JSON.stringify(v)}`);
      }
      const e = k.param ? ` = ${exprOf[k.param]}${unitOf[k.param] && unitOf[k.param] !== "mm" ? " @" + unitOf[k.param] : ""}` : "";
      return lit(`${k.type}${args.length ? " " + args.join(" ") : ""}${e}`);
    });
    const plane = f.plane?.type === "origin" && ORIGIN_PLANES[f.plane.name] && only(f.plane, ["name", "type"]) ? lit(f.plane.name) : lit(f.plane);
    const parts = [`points: { ${pts.join(", ")} }`];
    if (fixed.length) parts.push(`fixed: ${lit(fixed)}`);
    if (Object.keys(plinks).length) parts.push(`pointLinks: ${lit(plinks)}`);
    if (lines.length) parts.push(`lines: [${lines.join(", ")}]`);
    if (cons.length) parts.push(`constraints: [\n    ${cons.join(",\n    ")},\n  ]`);
    if (sk.links) parts.push(`links: ${lit(sk.links)}`);
    const driven: string[] = [];
    for (const k of Object.keys(sk)) {
      if (["points", "curves", "constraints", "counters", "links"].includes(k)) continue;
      if (k === "offsets" && Array.isArray(sk.offsets)) {
        // The offset's distance as the expression that drives it, not its last value.
        const offs = sk.offsets.map((o: any) => {
          const kd = sk.constraints.find((c: any) => c.type === "offset_distance" && o.outputs?.includes(c.output) && c.param && exprOf[c.param] != null);
          for (const out of o.outputs ?? []) { const c = sk.curves.find((x: any) => x.id === out); if (c) driven.push(pid(c.a)); }
          return kd ? `{ ${Object.keys(o).map((key) => `${key}: ${key === "distance" ? lit("=" + exprOf[kd.param]) : lit(o[key])}`).join(", ")} }` : lit(o);
        });
        parts.push(`offsets: [${offs.join(", ")}]`);
        continue;
      }
      parts.push(`${k}: ${lit(sk[k])}`);
    }
    const note = driven.length ? `  // ${[...new Set(driven)].join(", ")}: placed by the offset (shown at their last solve)\n` : "";
    // The model parameters' own names, so a replay names them as the design did.
    const dims = sk.constraints.filter((k: any) => k.param).map((k: any) => k.param);
    const ids: string[] = [];
    if (dims.length) ids.push(`dims: ${lit(dims)}`);
    if (f.param_names?.length) ids.push(`plane: ${lit(f.param_names)}`);
    if (ids.length) parts.push(`ids: { ${ids.join(", ")} }`);
    return `sketch(${lit(f.name)}, ${plane}, {\n${note}  ${parts.join(",\n  ")},\n});`;
  }

  function extrudeCode(f: any, val: (e: any) => string, names: Record<number, string>): string | null {
    const x = f.extent;
    if (!x || !only(f, [...COMMON, "body_names", "requested_body_names", "extent", "operation", "profiles", "sketch", "targets"]) || !only(x, ["convention", "direction", "distance"])) return null;
    if (f.sketch != null && !names[f.sketch]) return null;
    const o = f.sketch != null ? [`sketch: ${lit(names[f.sketch])}`, `distance: ${val(x.distance)}`] : [`distance: ${val(x.distance)}`];
    if (f.operation !== "new_body") o.push(`operation: ${lit(f.operation)}`);
    if (f.requested_body_names?.length === 1) o.push(`body: ${lit(f.requested_body_names[0])}`);
    else if (f.requested_body_names?.length) return null;
    if (x.direction && x.direction !== "positive") o.push(`direction: ${lit(x.direction)}`);
    if (x.convention && x.convention !== "total_distance") o.push(`convention: ${lit(x.convention)}`);
    if (f.profiles && f.profiles.type !== "all") o.push(`profiles: ${lit(f.profiles)}`);
    if (f.targets?.length) o.push(`targets: ${lit(f.targets)}`);
    if (f.param_names?.length) o.push(`ids: ${lit(f.param_names)}`);
    return `extrude(${lit(f.name)}, { ${o.join(", ")} });`;
  }

  function holeCode(f: any, val: (e: any) => string, names: Record<number, string>): string | null {
    if (!only(f, [...COMMON, "clearance", "diameter", "direction", "hole", "points", "position", "participants", "depth", "at", "face_names"])) return null;
    let p: string[];
    if (f.points?.sketch) p = [`name: ${lit(f.name)}`, `sketch: ${lit(names[f.points.sketch])}`, `points: ${lit(f.points.ids)}`];
    // A hole placed at a point (expressions kept in `at`), drilled into the face there.
    else if (Array.isArray(f.at)) p = [`name: ${lit(f.name)}`, `position: ${lit(f.at.map(fmt))}`];
    else return null;
    const h = f.hole ?? { type: "simple" };
    if (f.clearance) {
      if (!only(f.clearance, ["fit", "head", "size"])) return null;
      p.push(`clearance: ${lit(f.clearance.size)}`);
      if (f.clearance.head) p.push(`head: ${lit(f.clearance.head)}`);
      if (f.clearance.fit && f.clearance.fit !== "normal") return null;
      if (!only(h, f.clearance.head ? ["type", "cb_depth", "cb_diameter", "cs_diameter", "cs_angle"] : ["type"])) return null;
    } else {
      p.push(`diameter: ${val(f.diameter)}`);
      if (!only(h, ["type", "cb_depth", "cb_diameter"])) return null;
      if (h.cb_diameter) p.push(`cb_diameter: ${val(h.cb_diameter)}`, `cb_depth: ${val(h.cb_depth)}`);
    }
    if (h.type !== "simple") p.push(`type: ${lit(h.type)}`);
    if (f.depth != null) p.push(`depth: ${val(f.depth)}`);
    return `solid.hole({ ${p.join(", ")} });`;
  }

  function mirrorCode(f: any, names: Record<number, string>): string | null {
    if (!only(f, [...COMMON, "features", "plane"]) || f.plane?.type !== "origin" || !ORIGIN_PLANES[f.plane.name]) return null;
    if (!f.features.every((id: number) => names[id])) return null;
    return `solid.mirror({ name: ${lit(f.name)}, features: ${lit(f.features.map((id: number) => names[id]))}, plane: ${lit(f.plane.name)} });`;
  }

  /** A fillet's or chamfer's picks as a selector that picks exactly those edges again, read on
   *  the model as it was just before the feature (the marker is rolled back to it and forward
   *  again; model_as_code puts the design back from a checkpoint). Null when none does. */
  function pickQuery(f: any, at: number): string | null {
    const want: string[] = f.edge_names ?? [];
    if (!want.length || at < 0) return null;
    try { g.timeline.roll_to({ position: at }); } catch (_e) { return null; }
    try {
      const base: any = { kind: "edge" };
      if (f.body) base.body = f.body;
      const wanted = new Set(want);
      const rows = g.model.select(base).matches.filter((m: any) => wanted.has(m.name));
      if (rows.length !== wanted.size) return null;
      const canon = (a: number[]) => {
        const k = a.findIndex((x) => Math.abs(x) > 1e-9);
        const v = a.map((x) => +(x * (a[k] < 0 ? -1 : 1)).toFixed(6) + 0);
        return v;
      };
      const sameDir = (a: number[], b: number[]) => Math.abs(Math.abs(dot(a, b)) - 1) < 1e-6;
      let feats: string[] | null = null;
      for (const m of rows) {
        const mine = (m.made_by ?? []).map((x: any) => x.name).filter((x: any) => x);
        feats = feats === null ? mine : feats.filter((x) => mine.includes(x));
      }
      const types = rows.every((m: any) => m.type === rows[0].type) ? [rows[0].type] : [];
      const axes = rows.every((m: any) => m.axis && rows[0].axis && sameDir(m.axis, rows[0].axis)) ? [canon(rows[0].axis)] : [];
      const FUR: V3[] = [[0, 0, 1], [0, 0, -1], [1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0]];
      const combos: any[] = [];
      for (const feature of [...(feats ?? []), undefined]) for (const type of [...types, undefined]) for (const axis of [...axes, undefined]) for (const furthest of [undefined, ...FUR]) {
        const q: any = {};
        if (feature) q.feature = feature;
        if (type) q.type = type;
        if (axis) q.axis = axis;
        if (furthest) q.furthest = furthest;
        const n = Object.keys(q).length;
        if (n) combos.push({ q, n, rank: n * 2 + (feature ? 0 : 1) });
      }
      combos.sort((a, b) => a.rank - b.rank);
      for (const c of combos) {
        let got: any[];
        try { got = g.model.select({ ...base, ...c.q }).matches; } catch (_e) { continue; }
        if (got.length !== wanted.size || !got.every((m: any) => wanted.has(m.name))) continue;
        const { feature, ...rest } = c.q;
        if (f.body) rest.body = f.body;
        const obj = Object.keys(rest).length ? `{ ${Object.keys(rest).map((k) => `${k}: ${lit(rest[k])}`).join(", ")} }` : "";
        return feature ? `edgesOf(${lit(feature)}${obj ? ", " + obj : ""})` : `select(${obj})`;
      }
      return null;
    } finally {
      try { g.timeline.roll_to_end({}); } catch (_e) { /* the caller puts the design back */ }
    }
  }

  function filletCode(f: any, val: (e: any) => string, at = -1): string | null {
    if (!only(f, [...COMMON, "body", "edge_names", "edge_refs", "edges", "overflow", "radius", "turn"]) || !Array.isArray(f.edges) || !f.edges.every((e: any) => Array.isArray(e))) return null;
    const b = f.body ? `, body: ${lit(f.body)}` : "";
    const sel = pickQuery(f, at);
    if (sel) return `solid.fillet({ name: ${lit(f.name)}, edges: ${sel}, radius: ${val(f.radius)}${b} });`;
    const by = f.edge_names?.length ? ` // picks as points: no selector picks exactly these ${f.edge_names.length} edges; the fillet follows them by name` : "";
    return `solid.fillet({ name: ${lit(f.name)}, edges: ${lit(f.edges.map((e: number[]) => e.map(fmt)))}, radius: ${val(f.radius)}${b} });${by}`;
  }

  function patternCode(f: any, val: (e: any) => string, names: Record<number, string>): string | null {
    const pt = f.pattern;
    if (!pt || pt.type !== "circular" || !only(f, [...COMMON, "blend_copies_together", "features", "pattern"]) || !only(pt, ["angle", "axis", "count", "origin", "type"])) return null;
    if (!f.features?.every((id: number) => names[id])) return null;
    const axes: Record<string, number[]> = { X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1] };
    const at0 = (pt.origin ?? [0, 0, 0]).every((v: any) => v === 0);
    const named = at0 ? Object.keys(axes).find((k) => axes[k].every((v, i) => v === pt.axis?.[i])) : undefined;
    const axis = named ? lit(named) : lit({ origin: pt.origin, dir: pt.axis });
    const ang = pt.angle && pt.angle !== "360 deg" ? `, angle: ${val(pt.angle)}` : "";
    return `solid.pattern.circular({ name: ${lit(f.name)}, features: ${lit(f.features.map((id: number) => names[id]))}, axis: ${axis}, count: ${val(pt.count)}${ang} });`;
  }

  function chamferCode(f: any, val: (e: any) => string, at = -1): string | null {
    if (!only(f, [...COMMON, "body", "distance", "edge_names", "edge_refs", "edges"]) || !Array.isArray(f.edges) || !f.edges.every((e: any) => Array.isArray(e))) return null;
    const b = f.body ? `, body: ${lit(f.body)}` : "";
    const sel = pickQuery(f, at);
    if (sel) return `solid.chamfer({ name: ${lit(f.name)}, edges: ${sel}, distance: ${val(f.distance)}${b} });`;
    return `solid.chamfer({ name: ${lit(f.name)}, edges: ${lit(f.edges.map((e: number[]) => e.map(fmt)))}, distance: ${val(f.distance)}${b} }); // picks as first made`;
  }

  function raw(f: any): string {
    const { __params, ...rest } = f;
    return __params && __params.length ? `feature(${lit(rest)}, ${lit(__params)});` : `feature(${lit(rest)});`;
  }

  /** A face sketch whose free points are each dimensioned to two of the face's own projected edges by
   *  one expression, consumed whole by the next feature, a plain through hole: `inset(d).corners()`. */
  function cornerHoles(s: any, h: any, exprOf: Record<string, string>): any {
    if (s.plane?.type !== "face" || h.type !== "hole" || h.points?.sketch !== s.id || h.depth != null || h.hole?.type !== "simple") return null;
    const sk = s.sketch, auto = (sk.links ?? []).find((l: any) => l.auto_face);
    if (!auto) return null;
    // A constraint's `l` and `p` are indices into `curves` and `points`.
    const edges = new Set<number>();
    sk.curves.forEach((c: any, i: number) => { if (c.link === auto.id && c.type === "line") edges.add(i); });
    if (edges.size !== 4) return null;
    const free = sk.points.filter((p: any) => !p.fixed && !p.link).map((p: any) => p.id);
    if (free.length !== 4 || JSON.stringify([...free].sort()) !== JSON.stringify([...h.points.ids].sort())) return null;
    let inset: string | null = null;
    for (const id of free) {
      const n = sk.points.findIndex((p: any) => p.id === id);
      const ks = sk.constraints.filter((k: any) => k.p === n);
      if (ks.length !== 2 || !ks.every((k: any) => k.type === "point_line_distance" && edges.has(k.l))) return null;
      if (ks[0].l === ks[1].l) return null;
      for (const k of ks) {
        const e = exprOf[k.param];
        if (e == null || (inset != null && e !== inset)) return null;
        inset = e;
      }
    }
    if (sk.constraints.length !== 8) return null;
    const body = s.plane.anchor?.target?.body ?? auto.source?.body;
    const pl = s.plane.plane, x = pl.x_dir, y = pl.y_dir;
    const n = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
    let dir = dirName(n) ?? null;
    // Write the direction only when it picks this face again today; else its persistent name.
    if (dir) { try { if (new Body(body).face(dir).name !== s.plane.name) dir = null; } catch (_e) { dir = null; } }
    return { body, face: s.plane.name, dir, inset };
  }

  // A verb whose name is also a command namespace (`body.*`, say) keeps that namespace's commands.
  const verbs: Record<string, any> = { check, param, box, body, feature, expect, sketch, extrude, asCode, featureCode, select, edgesOf, facesOf, face, Select, Param, Body, Face, Holes };
  g.__resolve = resolveParams;
  for (const k of Object.keys(verbs)) {
    const prev = g[k];
    if (prev != null && (typeof prev === "object" || typeof prev === "function")) for (const m of Object.keys(prev)) if (!(m in verbs[k])) verbs[k][m] = prev[m];
    g[k] = verbs[k];
  }
})();
