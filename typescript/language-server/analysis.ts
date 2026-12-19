// Parse one buffer as TSX. No project configuration, module resolution or user code.
import ts from "typescript";
import { modelTags } from "../src/element.ts";
import { nativeFields } from "../src/native.ts";
import { Pelvis, Leg } from "../src/refs.ts";

export type Position = { line: number; character: number };
export type Range = { start: Position; end: Position };
export type Diagnostic = {
  range: Range;
  code: string;
  message: string;
  severity: 1 | 2 | 3;
  relatedInformation?: { location: { uri: string; range: Range }; message: string }[];
};

type Tag = {
  name: string;
  range: Range;
  attrs: Map<string, ts.JsxAttribute>;
  id?: string;
  label?: string;
  command?: string;
};
export type Analysis = ReturnType<typeof analyze>;

function value(attr?: ts.JsxAttribute) {
  const node = attr?.initializer;
  return node && ts.isJsxExpression(node) ? node.expression : node;
}
function literal(node?: ts.Node) {
  return node && (ts.isStringLiteral(node) || ts.isNumericLiteral(node)) ? node.text : undefined;
}
function properties(node?: ts.Node) {
  const props = new Map<string, ts.Expression>();
  if (node && ts.isObjectLiteralExpression(node)) {
    for (const p of node.properties) {
      if (ts.isPropertyAssignment(p)) props.set(literal(p.name) ?? p.name.getText(), p.initializer);
      if (ts.isShorthandPropertyAssignment(p)) props.set(p.name.text, p.name);
    }
  }
  return props;
}
function catalog(ports: Record<string, { kind: string }>) {
  return Object.keys(ports).filter(name => ports[name].kind === "frame");
}
export const commands: Readonly<Record<string, string>> = nativeFields;
export const historyTags = ["history", "parameter", "feature", "property"];

export function analyze(text: string) {
  const source = ts.createSourceFile("model.tsx", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const point = (i: number) => source.getLineAndCharacterOfPosition(Math.max(0, Math.min(text.length, i)));
  const range = (node: ts.Node): Range => ({ start: point(node.getStart(source)), end: point(node.end) });
  const tags: Tag[] = [];
  const diagnostics: Diagnostic[] = [];
  const ids = new Map<string, Tag>();
  const params = new Map<string, Range>();
  const targets: { from: Range; to: Range }[] = [];
  const imports = new Map<string, string>();
  const frames = new Map<string, string[]>();
  const symbols = new Map<string, Tag>();

  function error(code: string, message: string, where: Range) {
    diagnostics.push({ code, message, severity: 1, range: where });
  }

  // TypeScript's parser attaches syntax diagnostics directly, without loading a Program.
  const parsed = source as ts.SourceFile & { parseDiagnostics: ts.Diagnostic[] };
  for (const d of parsed.parseDiagnostics) {
    const i = d.start ?? 0;
    error("TS" + d.code, ts.flattenDiagnosticMessageText(d.messageText, "\n"), {
      start: point(i), end: point(i + (d.length ?? 1)),
    });
  }

  function visit(node: ts.Node) {
    if (ts.isImportSpecifier(node)) {
      const name = (node.propertyName ?? node.name).text;
      imports.set(node.name.text, name);
      if (name === "Pelvis" || name === "Leg") frames.set(node.name.text, catalog((name === "Pelvis" ? Pelvis : Leg).ports));
    }
    if (ts.isVariableDeclaration(node) && node.initializer && ts.isCallExpression(node.initializer)) {
      const call = node.initializer;
      const fn = call.expression.getText();
      const fields = properties(call.arguments[0]);
      if ((imports.get(fn) ?? fn) === "defineComponent") {
        const ports = properties(fields.get("ports"));
        frames.set(node.name.getText(), [...ports].filter(([, port]) => literal(properties(port).get("kind")) === "frame").map(([k]) => k));
      }
      if ((imports.get(fn) ?? fn) === "defineParams") {
        for (const [key, v] of fields) params.set(key, range(v.parent));
      }
    }
    if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
      const attrs = new Map<string, ts.JsxAttribute>();
      for (const attr of node.attributes.properties) {
        if (!ts.isJsxAttribute(attr)) continue;
        const name = attr.name.getText();
        if (attrs.has(name)) error("duplicate-field", "Duplicate attribute " + name, range(attr));
        attrs.set(name, attr);
      }
      const get = (key: string) => literal(value(attrs.get(key)));
      const tag: Tag = { name: node.tagName.getText(), range: range(node), attrs, id: get("id"), label: get("name"), command: get("command") };
      tags.push(tag);
      if (tag.id && tag.name !== "parameter") {
        if (ids.has(tag.id)) error("duplicate-id", "Duplicate ID " + tag.id, range(attrs.get("id")!));
        else ids.set(tag.id, tag);
      }
      if (tag.name === "parameter" && tag.label) {
        if (params.has(tag.label)) error("duplicate-parameter", "Duplicate parameter " + tag.label, tag.range);
        params.set(tag.label, tag.range);
      }
      const symbol = value(attrs.get("ref"));
      if (symbol && tag.name === "component") symbols.set(symbol.getText(), tag);
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  const history = tags[0]?.name === "history";
  const root = tags[0]?.range ?? { start: point(0), end: point(0) };
  const propertiesSeen = new Set<string>();
  const framesFor = (component?: Tag) => frames.get(value(component?.attrs.get("source"))?.getText() ?? "");
  for (const tag of tags) {
    const { name, attrs, command } = tag;
    if (history) {
      if (!historyTags.includes(name)) error("history", "Unknown history element " + name, tag.range);
      const required = name === "feature" ? ["id", "type"] : name === "parameter" ? ["name"] :
        name === "property" ? ["name", "value"] : ["format", "units"];
      for (const key of required) {
        if (!attrs.has(key)) error("required", name + " requires " + key, tag.range);
      }
      if (name === "property" && tag.label) {
        if (propertiesSeen.has(tag.label)) error("property", "Duplicate property " + tag.label, tag.range);
        propertiesSeen.add(tag.label);
      }
    }
    if (name === "native" && command) {
      if (!Object.hasOwn(commands, command)) {
        error("unsupported-command", "Command unavailable to embedded TSX: " + command, range(attrs.get("command")!));
      } else {
        const node = value(attrs.get("params"));
        if (node && ts.isObjectLiteralExpression(node) && !node.properties.some(ts.isSpreadAssignment)) {
          const fields = properties(node);
          const names = commands[command].split(" ");
          for (const key of names) {
            if (key.startsWith("!") && !fields.has(key.slice(1))) error("required", command + " requires " + key.slice(1), range(node));
          }
          for (const [key, prop] of fields) {
            if (!names.includes(key) && !names.includes("!" + key)) error("field", "Unknown " + command + " field " + key, range(prop.parent));
          }
        }
      }
    }
    function reference(key: string, node?: ts.Node) {
      const id = literal(node);
      if (!id || !node) return;
      const target = ids.get(id);
      if (!target) error("reference", "Unknown " + key + " ID " + id, range(node));
      else targets.push({ from: range(node), to: target.range });
    }
    if (name === "linearPattern") reference("seed", value(attrs.get("seed")));
    if (name === "feature") {
      for (const key of ["sketch", "path_sketch", "profile_sketch"]) reference(key, value(attrs.get(key)));
      // Native edge names consist of generating face names separated by "|".
      // Offer navigation for unescaped, simple face pairs only (doc/src/naming.rs).
      // The kernel alone decides whether a saved pick still resolves.
      for (const key of ["face_names", "edge_names"]) {
        const picks = value(attrs.get(key));
        if (!picks || !ts.isArrayLiteralExpression(picks)) continue;
        for (const pick of picks.elements) {
          if (!ts.isStringLiteral(pick) || pick.getText().includes("\\") ||
              !/^F\d+:[+-][xyz](?:\|F\d+:[+-][xyz])?$/.test(pick.text)) continue;
          for (const match of pick.text.matchAll(/F(\d+):/g)) {
            const target = ids.get(match[1]);
            if (!target) continue;
            const start = pick.getStart() + 1 + match.index;
            targets.push({ from: { start: point(start), end: point(start + match[1].length + 1) }, to: target.range });
          }
        }
      }
      for (const key of ["radius", "diameter", "length", "height", "width", "angle", "distance"]) {
        const field = value(attrs.get(key));
        const to = params.get(literal(field) ?? "");
        if (field && to) targets.push({ from: range(field), to });
      }
      const seeds = value(attrs.get("features"));
      if (literal(value(attrs.get("type"))) === "pattern" && seeds && ts.isArrayLiteralExpression(seeds)) {
        for (const node of seeds.elements) reference("seed", node);
      }
      const sections = value(attrs.get("sections"));
      if (sections && ts.isArrayLiteralExpression(sections)) {
        for (const node of sections.elements) reference("sketch", properties(node).get("sketch"));
      }
    }
    if (name === "revolute") {
      for (const key of ["parent", "child"]) {
        const node = value(attrs.get(key));
        if (!node) continue;
        const plain = literal(node);
        const [occurrence, port] = (plain ?? node.getText()).split(".");
        const target = (plain ? ids : symbols).get(occurrence);
        const available = framesFor(target);
        if (target?.name !== "component") error("component", "Unknown component " + occurrence, range(node));
        else {
          targets.push({ from: range(node), to: target.range });
          if (available && !available.includes(port)) error("frame", "Expected a joint frame on " + occurrence + ": " + available.join(", "), range(node));
        }
      }
    }
  }
  return { source, tags, ids, root, diagnostics, params, history, framesFor, targets, symbols };
}

function contains(range: Range, p: Position) {
  const before = (a: Position, b: Position) => a.line < b.line || (a.line === b.line && a.character <= b.character);
  return before(range.start, p) && before(p, range.end);
}

export function definition(a: Analysis, p: Position) {
  return a.targets.find(ref => contains(ref.from, p))?.to;
}

export function documentSymbols(a: Analysis) {
  const symbols = [...a.params].map(([name, range]) => ({ name, kind: 13, range, selectionRange: range, detail: "parameter" }));
  for (const tag of a.tags) {
    if (!tag.id || tag.name === "parameter") continue;
    const id = tag.attrs.get("id")!;
    const start = a.source.getLineAndCharacterOfPosition(id.getStart());
    const end = a.source.getLineAndCharacterOfPosition(id.end);
    const type = literal(value(tag.attrs.get("type"))) ?? tag.command ?? tag.name;
    symbols.push({
      name: tag.label ?? type,
      kind: 8,
      detail: type + " #" + tag.id,
      range: tag.range, selectionRange: { start, end },
    });
  }
  return symbols;
}

export function complete(a: Analysis, p: Position) {
  const i = a.source.getPositionOfLineAndCharacter(p.line, p.character);
  const prefix = a.source.text.slice(0, i);
  const tag = a.tags.find(t => contains(t.range, p));
  const symbol = /\b(parent|child)\s*=\s*(["'{])(\w+)\.\w*$/.exec(prefix);
  const command = /\bcommand\s*=\s*["']([^"']*)$/.exec(prefix);
  let names: string[];
  if (symbol) {
    names = a.framesFor((symbol[2] === "{" ? a.symbols : a.ids).get(symbol[3])) ?? [];
  } else if (command) {
    const rest = /^[\w.]+/.exec(a.source.text.slice(i))?.[0] ?? "";
    const start = a.source.getLineAndCharacterOfPosition(i - command[1].length);
    const end = a.source.getLineAndCharacterOfPosition(i + rest.length);
    return Object.keys(commands).map(label => ({ label, textEdit: { range: { start, end }, newText: label } }));
  } else if (/\bseed\s*=\s*["'][^"']*$/.test(prefix)) {
    names = [...a.ids].filter(([, v]) => v.name === "hole").map(([k]) => k);
  } else if (tag?.command && Object.hasOwn(commands, tag.command) && /\bparams\s*=\s*\{\{[^}]*$/.test(prefix)) {
    names = commands[tag.command].split(" ").map(k => k.replace(/^!/, "")).filter(Boolean);
  } else if (tag?.name === "feature" && /\b(?:path_|profile_)?sketch\s*=\s*\{\d*$/.test(prefix)) {
    names = [...a.ids].filter(([, t]) => literal(value(t.attrs.get("type"))) === "sketch").map(([id]) => id);
  } else if (tag?.name === "feature" && /\btype\s*=\s*["'][^"']*$/.test(prefix)) {
    names = [...new Set(a.tags.map(t => literal(value(t.attrs.get("type")))).filter((n): n is string => !!n))];
  } else if (/<\w*$/.test(prefix)) {
    names = a.history ? historyTags : [...modelTags, "history"];
  } else {
    names = [...a.params.keys(), ...a.symbols.keys()];
  }
  return names.map(label => ({ label }));
}

export function literalBodyNames(node: ts.Node) {
  if (ts.isJsxExpression(node) && node.expression) node = node.expression;
  return (ts.isArrayLiteralExpression(node) ? [...node.elements] : [node])
    .filter(ts.isStringLiteral).map(part => part.text);
}

// A complete history can contain joints, solver results, body operations, units,
// dependencies and references invisible at the creation step. Only optimize the
// dependency-free case. The fresh source still goes through code.apply each time.
export function historyBoxes(a: Analysis) {
  const boxes = new Map<string, string>();
  const attr = (tag: Tag, name: string) => value(tag.attrs.get(name));
  for (const tag of a.tags) {
    if (tag.name === "history" && literal(attr(tag, "units")) === "mm") continue;
    if (tag.name === "property" && ["next_id", "next_component_color_index", "format_pending"].includes(tag.label ?? "")) continue;
    if (tag.name !== "feature" || literal(attr(tag, "type")) !== "box" ||
        literal(attr(tag, "operation")) !== "new_body" || attr(tag, "suppressed")?.kind !== ts.SyntaxKind.FalseKeyword) return;
    const body = attr(tag, "body_names");
    const names = body && literalBodyNames(body);
    if (!names || names.length !== 1 || boxes.has(names[0])) return;
    if (!["length", "width", "height"].every(key => /^\d+(?:\.\d+)?(?: mm)?$/.test(literal(attr(tag, key)) ?? ""))) return;
    // Native corners are fixed positions. Reject any extra attribute that could
    // place the body in another coordinate system.
    const fields = ["id", "type", "name", "body_names", "centred", "corner", "length", "width", "height",
      "operation", "requested_body_names", "param_names", "suppressed"];
    if ([...tag.attrs.keys()].some(key => !fields.includes(key))) return;
    boxes.set(names[0], [...tag.attrs.values()].map(node => node.getText()).join(" "));
  }
  return boxes;
}
