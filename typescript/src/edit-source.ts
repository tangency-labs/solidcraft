// Development tool only. Keep the TypeScript parser out of the client entry point.
import ts from "typescript";
import { isBindingKey } from "./params.ts";

type Feature = "box" | "hole" | "linearPattern";
type Item = {
  id: string;
  kind: "param" | Feature;
  key?: string;
  name?: string;
  seed?: string;
  start: number;
  end: number;
};
type Entry = {
  item: Item;
  node: ts.PropertyAssignment | ts.JsxSelfClosingElement;
  fields: Map<string, ts.Node>;
  refs: ts.Identifier[];
};

export type SourceEdit =
  | { op: "setNumber"; id: string; field: "default" | "d" | "count" | "dx" | "dy"; value: number }
  | { op: "rename"; id: string; name: string } // display label or feature name
  | { op: "renameKey"; id: string; key: string }
  | { op: "insertParam"; key: string; id?: string; value: number; unit?: string; before?: string }
  | { op: "insertFeature"; id: string; before?: string; feature:
      | { kind: "hole"; at: [number, number, number]; d: number }
      | { kind: "linearPattern"; seed: string; count: number; dx: number } }
  | { op: "move"; id: string; before?: string }
  | { op: "remove"; id: string };

function fail(node: ts.Node, reason: string): never {
  const { line, character } = node.getSourceFile().getLineAndCharacterOfPosition(node.getStart());
  throw new Error(`model.tsx:${line + 1}:${character + 1}: ${reason}`);
}

function literal(node: ts.Node | undefined, owner: ts.Node, field: string): string {
  if (!node || !ts.isStringLiteral(node)) fail(node ?? owner, `expected a literal ${field}`);
  // JSX entities can give two different spellings the same runtime identity.
  if (ts.isJsxAttribute(node.parent) && node.text.includes("&")) fail(node, `use a braced string for ${field}`);
  return node.text;
}

function properties(obj: ts.ObjectLiteralExpression) {
  const result = new Map<string, ts.PropertyAssignment>();
  for (const p of obj.properties) {
    if (!ts.isPropertyAssignment(p) || !(ts.isIdentifier(p.name) || ts.isStringLiteral(p.name)))
      fail(p, "expected a simple property");
    if (result.has(p.name.text)) fail(p, `duplicate property ${p.name.text}`);
    result.set(p.name.text, p);
  }
  return result;
}

const supported = {
  part: ["id", "name"],
  box: ["id", "name", "at", "size", "center", "keepCorner"],
  hole: ["id", "name", "at", "direction", "d", "depth"],
  linearPattern: ["id", "name", "seed", "count", "dx", "dy", "count2", "step2"],
};
function attributes(tag: ts.JsxOpeningLikeElement, kind: keyof typeof supported) {
  const result = new Map<string, ts.Node>();
  for (const a of tag.attributes.properties) {
    if (!ts.isJsxAttribute(a) || !ts.isIdentifier(a.name)) fail(a, "expected a simple attribute");
    if (!supported[kind].includes(a.name.text)) fail(a, `unsupported ${kind} attribute ${a.name.text}`);
    if (result.has(a.name.text)) fail(a, `duplicate attribute ${a.name.text}`);
    const value = a.initializer;
    if (a.name.text === "center" || a.name.text === "keepCorner") {
      if (value || result.has("center") || result.has("keepCorner")) fail(a, "expected one box placement flag");
      result.set(a.name.text, a);
      continue;
    }
    const expr = value && ts.isJsxExpression(value) ? value.expression : value;
    if (!expr || ts.isJsxElement(expr) || ts.isJsxSelfClosingElement(expr)) fail(a, "unsupported attribute");
    result.set(a.name.text, expr);
  }
  return result;
}

function checkKey(key: string, node: ts.Node) {
  if (!isBindingKey(key)) fail(node, `unsupported parameter key ${key}`);
}

// Replacing a signed literal must not swallow a comment between the sign and magnitude.
function numeric(node: ts.Node): boolean {
  return ts.isNumericLiteral(node) || (ts.isPrefixUnaryExpression(node) && ts.isNumericLiteral(node.operand) &&
    node.operator === ts.SyntaxKind.MinusToken && /^-\s*[\d.]/.test(node.getText()));
}

// Bind calls in this file only. Never load or evaluate the imported module.
function helperBindings(file: ts.SourceFile, checker: ts.TypeChecker) {
  const helpers = new Map<string, ts.ImportSpecifier>();
  // For duplicate imports the checker can return just the first declaration.
  const locals = new Set<string>();
  function register(name: ts.Identifier) {
    if (locals.has(name.text)) fail(name, `ambiguous import ${name.text}`);
    locals.add(name.text);
  }
  for (const stmt of file.statements) {
    if (ts.isImportEqualsDeclaration(stmt)) register(stmt.name);
    if (!ts.isImportDeclaration(stmt) || !stmt.importClause) continue;
    const clause = stmt.importClause;
    if (clause.name) register(clause.name);
    const bindings = clause.namedBindings;
    if (!bindings) continue;
    if (ts.isNamespaceImport(bindings)) {
      register(bindings.name);
      continue;
    }
    for (const spec of bindings.elements) {
      register(spec.name);
      if (clause.isTypeOnly || spec.isTypeOnly || !ts.isStringLiteral(stmt.moduleSpecifier) ||
          stmt.moduleSpecifier.text !== "solidcraft") continue;
      const key = (spec.propertyName ?? spec.name).text;
      if (key !== "defineParams" && key !== "model") continue;
      if (helpers.has(key)) fail(spec, `ambiguous import of ${key}`);
      helpers.set(key, spec);
    }
  }
  return (callee: ts.Expression, key: "defineParams" | "model") => {
    const spec = helpers.get(key);
    const declarations = ts.isIdentifier(callee) && checker.getSymbolAtLocation(callee)?.declarations;
    if (!spec || !declarations || declarations.length !== 1 || declarations[0] !== spec)
      fail(callee, `expected a named value import of ${key} from "solidcraft"`);
  };
}

function parse(source: string) {
  const file = ts.createSourceFile("model.tsx", source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const options = { noLib: true, noResolve: true, types: [] };
  const host = ts.createCompilerHost(options);
  host.getSourceFile = path => path === file.fileName ? file : undefined;
  const program = ts.createProgram([file.fileName], options, host);
  const [error] = program.getSyntacticDiagnostics(file);
  if (error) {
    const pos = file.getLineAndCharacterOfPosition(error.start ?? 0);
    throw new Error(`model.tsx:${pos.line + 1}:${pos.character + 1}: ${ts.flattenDiagnosticMessageText(error.messageText, "\n")}`);
  }

  const checkHelper = helperBindings(file, program.getTypeChecker());
  let schema: ts.ObjectLiteralExpression | undefined;
  let render: ts.ArrowFunction | undefined;
  function rejectOtherUses(node: ts.Node) {
    if (ts.isIdentifier(node) && node.text === "params") fail(node, "ambiguous use of params");
    ts.forEachChild(node, rejectOtherUses);
  }
  for (const stmt of file.statements) {
    if (ts.isVariableStatement(stmt) && stmt.modifiers?.some(m => m.kind === ts.SyntaxKind.ExportKeyword) &&
        stmt.declarationList.flags & ts.NodeFlags.Const && stmt.declarationList.declarations.length === 1) {
      const decl = stmt.declarationList.declarations[0];
      if (decl.name.getText() === "params") {
        const call = decl.initializer;
        if (schema || !call || !ts.isCallExpression(call) || call.questionDotToken ||
            call.arguments.length !== 1 || !ts.isObjectLiteralExpression(call.arguments[0]))
          fail(decl, "expected one defineParams object");
        checkHelper(call.expression, "defineParams");
        schema = call.arguments[0];
        continue;
      }
    }
    if (ts.isExportAssignment(stmt)) {
      const call = stmt.expression;
      if (render || stmt.isExportEquals || !ts.isCallExpression(call) || call.questionDotToken ||
          call.arguments.length !== 2 || call.arguments[0].getText() !== "params" || !ts.isArrowFunction(call.arguments[1]))
        fail(stmt, "expected one default model(params, arrow)");
      checkHelper(call.expression, "model");
      render = call.arguments[1];
    } else rejectOtherUses(stmt);
  }
  if (!schema || !render) fail(file, "missing params or default model");
  const [arg] = render.parameters;
  if (render.modifiers || render.parameters.length !== 1 || arg.type || arg.initializer || arg.dotDotDotToken || !ts.isObjectBindingPattern(arg.name))
    fail(render, "expected destructured model parameters");
  const binding = arg.name;
  let part = render.body;
  while (ts.isParenthesizedExpression(part)) part = part.expression;
  if (!ts.isJsxElement(part) || part.openingElement.tagName.getText() !== "part") fail(part, "expected a single part");

  const entries = new Map<string, Entry>();
  const keys = new Map<string, Entry>();
  const bound = new Map<string, ts.BindingElement>();
  function add(node: Entry["node"], fields: Entry["fields"], info: Omit<Item, "start" | "end">) {
    const { id } = info;
    if (!id.trim() || entries.has(id) || keys.has(id)) fail(node, `empty or ambiguous id ${id}`);
    const entry = { node, fields, item: { ...info, start: node.getStart(), end: node.end }, refs: [] };
    entries.set(id, entry);
    return entry;
  }
  for (const [key, node] of properties(schema)) {
    checkKey(key, node);
    if (entries.has(key)) fail(node, `ambiguous key ${key}`);
    if (!ts.isObjectLiteralExpression(node.initializer)) fail(node, "expected a parameter object");
    const fields = new Map(Array.from(properties(node.initializer), ([k, p]) => [k, p.initializer]));
    const read = (k: string) => literal(fields.get(k), node, k);
    const value = fields.get("default");
    if (!["number", "int"].includes(read("type")) || !value || !numeric(value)) fail(node, "expected a numeric parameter");
    for (const v of fields.values())
      if (!ts.isStringLiteral(v) && !numeric(v)) fail(v, "expected literal parameter metadata");
    const id = fields.has("id") ? read("id") : key;
    const name = fields.has("label") ? read("label") : key;
    keys.set(key, add(node, fields, { id, kind: "param", key, name }));
  }
  for (const b of binding.elements) {
    if (!ts.isIdentifier(b.name) || b.propertyName || b.initializer || b.dotDotDotToken ||
        !keys.has(b.name.text) || bound.has(b.name.text)) fail(b, "ambiguous parameter binding");
    bound.set(b.name.text, b);
  }
  function collect(node: ts.Node) {
    if (ts.isJsxAttribute(node)) return; // validated bare box placement flag
    if (ts.isIdentifier(node) && bound.has(node.text)) keys.get(node.text)!.refs.push(node);
    else if (ts.isArrayLiteralExpression(node)) node.elements.forEach(collect);
    else if (ts.isParenthesizedExpression(node)) collect(node.expression);
    else if (ts.isCallExpression(node) && !node.questionDotToken && !node.typeArguments &&
             ts.isPropertyAccessExpression(node.expression) && !node.expression.questionDotToken &&
             ["add", "sub", "mul"].includes(node.expression.name.text) && node.arguments.length === 1) {
      const receiver = node.expression.expression;
      if (!ts.isIdentifier(receiver) && !ts.isCallExpression(receiver)) fail(receiver, "expected a symbolic expression");
      if (node.expression.name.text === "mul" && !numeric(node.arguments[0])) fail(node, "expected a numeric factor");
      collect(receiver);
      collect(node.arguments[0]);
    } else if (!numeric(node) && !ts.isStringLiteral(node)) fail(node, "unsupported or unbound expression");
  }
  const root = attributes(part.openingElement, "part");
  root.forEach(collect);
  const partId = root.has("id") ? literal(root.get("id"), part, "id") : undefined;
  if (partId !== undefined && (!partId.trim() || entries.has(partId) || keys.has(partId))) fail(part, "ambiguous part id");
  const features: Entry[] = [];
  for (const child of part.children) {
    if ((ts.isJsxText(child) && !child.text.trim()) || (ts.isJsxExpression(child) && !child.expression)) continue;
    if (!ts.isJsxSelfClosingElement(child)) fail(child, "expected a flat feature with an explicit seed for patterns");
    const kind = child.tagName.getText();
    if (kind !== "box" && kind !== "hole" && kind !== "linearPattern") fail(child, "unsupported feature");
    if ((kind === "box") !== (features.length === 0)) fail(child, "expected one box first");
    const fields = attributes(child, kind);
    const read = (k: string) => literal(fields.get(k), child, k);
    const id = read("id");
    if (id === partId) fail(child, "ambiguous part id");
    if (kind === "box" && !fields.has("size")) fail(child, "expected a box size");
    if (kind === "hole" && !fields.has("d")) fail(child, "use d for the hole diameter");
    if (kind === "linearPattern" && (!fields.has("count") || fields.has("dx") === fields.has("dy") ||
        fields.has("count2") !== fields.has("step2")))
      fail(child, "expected a count and dx or dy, optionally with count2 and step2");
    const name = fields.has("name") ? read("name") : undefined;
    const seed = kind === "linearPattern" ? read("seed") : undefined;
    if (seed !== undefined && entries.get(seed)?.item.kind !== "hole") fail(child, `expected earlier seed hole ${seed}`);
    fields.forEach(collect);
    features.push(add(child, fields, { id, kind, name, seed }));
  }
  if (!features.length) fail(part, "missing plate box");
  return { file, schema, binding, bound, part, entries, features };
}

/** Ordered declarations and timeline features. Offsets are UTF-16, end exclusive. */
export function indexSource(source: string): Item[] {
  return Array.from(parse(source).entries.values(), e => e.item);
}

/**
 * One atomic edit of a flat box, holes and explicitly seeded patterns.
 * Omit "before" to append. Moves retain comments between items in their original slots.
 * Reparse before returning so a move cannot break a dependency.
 */
export function editSource(source: string, edit: SourceEdit): string {
  const { file, schema, binding, bound, part, entries, features } = parse(source);
  const changes: { start: number; end: number; text: string }[] = [];
  function replace(n: ts.Node, text: string) {
    changes.push({ start: n.getStart(), end: n.end, text });
  }
  function insert(start: number, text: string) {
    changes.push({ start, end: start, text });
  }
  function lookup(id: string) {
    return entries.get(id) ?? fail(file, `unknown id ${id}`);
  }
  function number(value: number) {
    if (!Number.isFinite(value)) fail(file, "expected a finite number");
    return String(value);
  }
  function spacing(node: ts.Node) {
    return source.slice(0, node.getStart()).match(/\r?\n[ \t]*$/)?.[0] ?? " ";
  }
  function quoted(value: string) {
    const text = JSON.stringify(value);
    return /["\\&\r\n]/.test(value) ? `{${text}}` : text;
  }
  // Remove only the item and a real comma token. Comments between them stay intact.
  function remove(n: ts.Node, parent: ts.Node) {
    const list = parent.getChildren().find(c => c.kind === ts.SyntaxKind.SyntaxList)!;
    const tokens = list.getChildren();
    const i = tokens.indexOf(n);
    const comma = tokens[i + 1] ?? tokens[i - 1];
    if (comma?.kind === ts.SyntaxKind.CommaToken) {
      const spaces = source.slice(comma.end).match(/^[ \t]*/)![0];
      changes.push({ start: comma.getStart(), end: comma.end + spaces.length, text: "" });
    }
    replace(n, "");
  }
  const params = Array.from(entries.values()).filter(e => e.item.kind === "param");
  function position(list: Entry[], before?: string) {
    if (before === undefined) return list.length;
    const anchor = lookup(before);
    if (!list.includes(anchor)) fail(anchor.node, "wrong list for insertion");
    return list.indexOf(anchor);
  }
  if (edit.op === "insertParam") {
    checkKey(edit.key, schema);
    const id = edit.id === undefined ? "" : `id: ${JSON.stringify(edit.id)}, `;
    const unit = edit.unit === undefined ? "" : `, unit: ${JSON.stringify(edit.unit)}`;
    const text = `${edit.key}: { ${id}type: "number", default: ${number(edit.value)}${unit} }`;
    const next = params[position(params, edit.before)];
    const last = params.at(-1);
    if (next) insert(next.node.getStart(), text + "," + spacing(next.node));
    else if (last) insert(last.node.end, "," + spacing(last.node) + text);
    else insert(schema.getStart() + 1, text);
  } else if (edit.op === "insertFeature") {
    const f = edit.feature;
    if (f.kind === "hole" ? f.d <= 0 || f.at.length !== 3 : !Number.isInteger(f.count) || f.count < 1)
      fail(part, "invalid hole or pattern dimensions");
    const attrs = f.kind === "hole"
      ? `at={[${f.at.map(number).join(", ")}]} d={${number(f.d)}}`
      : `seed=${quoted(f.seed)} count={${number(f.count)}} dx={${number(f.dx)}}`;
    const text = `<${f.kind} id=${quoted(edit.id)} ${attrs} />`;
    const next = features[position(features, edit.before)];
    const last = features.at(-1)!.node;
    if (next) insert(next.node.getStart(), text + spacing(next.node));
    else insert(last.end, spacing(last) + text);
  } else {
    const { item, node, fields, refs } = lookup(edit.id);
    const spec = ts.isPropertyAssignment(node) ? node.initializer : undefined;
    const b = item.key && bound.get(item.key);
    switch (edit.op) {
      case "setNumber": {
        const value = fields.get(edit.field);
        const allowed = spec ? ["default"] : item.kind === "hole" ? ["d"] : item.kind === "linearPattern" ? ["count", "dx", "dy"] : [];
        if (!allowed.includes(edit.field) || !value || !numeric(value))
          fail(value ?? node, `expected a numeric literal for ${edit.field}`);
        if ((edit.field === "d" && edit.value <= 0) ||
            (edit.field === "count" && (!Number.isInteger(edit.value) || edit.value < 1)) ||
            (spec && literal(fields.get("type"), node, "type") === "int" && !Number.isInteger(edit.value)))
          fail(value, `invalid ${edit.field}`);
        replace(value, number(edit.value));
        break;
      }
      case "rename": {
        const name = fields.get(spec ? "label" : "name");
        const text = JSON.stringify(edit.name);
        if (name) replace(name, ts.isJsxAttribute(name.parent) ? quoted(edit.name) : text);
        else if (spec) insert(spec.getStart() + 1, ` label: ${text},`);
        else if (ts.isJsxSelfClosingElement(node)) insert(node.tagName.end, ` name=${quoted(edit.name)}`);
        break;
      }
      case "renameKey":
        if (!ts.isPropertyAssignment(node)) fail(node, "expected a parameter");
        checkKey(edit.key, node);
        if (!fields.has("id") && edit.key !== item.key)
          insert(node.initializer.getStart() + 1, ` id: ${JSON.stringify(item.id)},`);
        replace(node.name, edit.key);
        if (b) replace(b.name, edit.key);
        for (const ref of refs) replace(ref, edit.key);
        break;
      case "remove":
        if (refs.length) fail(refs[0], `referenced parameter ${item.key}`);
        if (spec) {
          if (b) remove(b, binding);
          remove(node, schema);
        } else {
          const use = features.find(e => e.item.seed === item.id);
          if (use) fail(use.node, `referenced seed ${item.id}`);
          if (item.kind === "box") fail(node, "cannot remove the plate box");
          replace(node, "");
        }
        break;
      case "move": {
        const list = spec ? params : features;
        const order = list.slice();
        const target = position(list, edit.before);
        const from = list.findIndex(e => e.node === node);
        const [entry] = order.splice(from, 1);
        order.splice(target > from ? target - 1 : target, 0, entry);
        list.forEach((e, i) => {
          if (e !== order[i]) replace(e.node, order[i].node.getText());
        });
        break;
      }
      default: fail(node, "unknown edit");
    }
  }
  for (const { start, end, text } of changes.sort((a, b) => b.start - a.start))
    source = source.slice(0, start) + text + source.slice(end);
  parse(source);
  return source;
}
