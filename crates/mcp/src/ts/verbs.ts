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

  function param(name: string, value: number | string): Param {
    const expression = typeof value === "number" ? `${value} mm` : value;
    const r = g.parameters.add({ name, expression });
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
  }

  function box(body: string, o: { length: Len; width: Len; height: Len; corner?: V3; center?: V3; feature?: string }): Body {
    const p: any = { name: o.feature ?? body, body_name: body, length: o.length, width: o.width, height: o.height };
    if (o.center) p.center = o.center; else p.corner = o.corner ?? [0, 0, 0];
    g.solid.box(p);
    return new Body(body);
  }
  function body(name: string): Body { return new Body(name); }
  /** A feature exactly as the timeline stores it, for what the verbs don't cover yet. */
  function feature(f: any): void { g.timeline.add({ feature: f }); }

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
  const RESERVED = new Set(["box", "body", "param", "check", "feature", "face", "cmd", "asCode", "solid", "sketch", "model", "inspect",
    "parameters", "timeline", "document", "edit", "file", "view", "new", "delete", "default", "function", "class", "const", "let", "var"]);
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
        out.push(`const ${v} = param(${lit(c.params.name)}, ${lit(c.params.expression)});`);
      } else if (c.command === "timeline.add") feats.push(c.params.feature);
      else out.push(`cmd(${lit(c.command)}, ${lit(c.params)});`);
    }
    const bodies: Record<string, string> = {};
    const bodyVar = (name: string) => {
      if (!bodies[name]) { bodies[name] = ident(name, used); out.push(`const ${bodies[name]} = body(${lit(name)});`); }
      return bodies[name];
    };
    for (let i = 0; i < feats.length; i++) {
      const f = feats[i];
      if (f.suppressed) { out.push(`feature(${lit(f)});`); continue; }
      if (f.type === "box" && f.operation === "new_body" && f.body_names?.length === 1) {
        const b = f.body_names[0], v = ident(b, used);
        bodies[b] = v;
        const where = f.center ? `center: ${lit(f.center.map(fmt))}` : `corner: ${lit((f.corner ?? [0, 0, 0]).map(fmt))}`;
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
      out.push(`feature(${lit(f)});`);
    }
    return `// ${doc.name}: ${feats.length} features, ${Object.keys(vars).length} parameters (SolidCraft model as code; run_script rebuilds it)\n${out.join("\n")}\n`;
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
  const verbs: Record<string, any> = { check, param, box, body, feature, asCode, Param, Body, Face, Holes };
  for (const k of Object.keys(verbs)) {
    const prev = g[k];
    if (prev != null && (typeof prev === "object" || typeof prev === "function")) for (const m of Object.keys(prev)) if (!(m in verbs[k])) verbs[k][m] = prev[m];
    g[k] = verbs[k];
  }
})();
