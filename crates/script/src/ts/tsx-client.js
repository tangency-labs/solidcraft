// Runs only in QuickJS. No host commands are bound here.
const declarations = new WeakMap();
function bindRef(source, name, span) {
  const token = ref(source);
  declarations.set(token, {name,span});
  return token;
}
// The editor gets the spelling and declaration span as well as the resolved
// occurrence.port. Only the canonical commands are dispatched to the engine.
function referenceTable(root) {
  const components = root.children.filter(n=>n.tag==="component");
  if (!components.length) return {};
  const labels = new Map();
  const occurrences = components.map(({props:{id,source,ref}}) => {
    if (ref) labels.set(ref,id);
    const ports = Object.fromEntries(Object.entries(source.ports).map(([name,p]) => [name,p.kind]));
    return { id, source:source.name, ports, ...(ref ? {ref:declarations.get(ref)} : {}) };
  });
  function path(value) {
    if (typeof value === "string") return value;
    const {token,member} = owners.get(value);
    return labels.get(token)+"."+member;
  }
  const joints = root.children.filter(n=>n.tag==="revolute").map(({props:{id,parent,child}}) =>
    ({id, parent:path(parent), child:path(child)}));
  return {references:{occurrences,joints}};
}
function checkedMember(token, member, at) {
  if (!Object.hasOwn(token,member)) throw new TypeError(at + ": unknown component member " + member);
  return token[member];
}
function product(a, b) {
  if (typeof a === "number" && b instanceof Lin) return b.mul(a);
  if (typeof b === "number" && a instanceof Lin) return a.mul(b);
  if (typeof a === "number" && typeof b === "number") return a * b;
  throw new TypeError("multiplication needs a numeric factor");
}
function arithmetic(a, op, b) {
  if (!(a instanceof Lin) || !(typeof b === "number" || b instanceof Lin))
    throw new TypeError("expected symbolic arithmetic");
  return op === "mul" ? product(a,b) : a[op](b);
}
function checkFields(obj, allowed, at) {
  for (const key of Object.keys(obj))
    if (!allowed.split(" ").includes(key)) throw new TypeError(at + ": unsupported property " + key);
}
function checkPlate(node) {
  const { tag, props: p, children } = node;
  const at = tag + where(node.source);
  const fail = (why) => { throw new TypeError(at + ": " + why); };
  const number = x => x instanceof Lin ? x.v : x;
  const scalar = x => Number.isFinite(number(x));
  const vector = x => Array.isArray(x) && x.length === 3 && x.every(scalar);
  const count = x => Number.isInteger(number(x)) && number(x) >= 2 && number(x) <= 512;
  const step = x => vector(x) && x.filter(v => number(v) !== 0).length === 1;
  if (p.name !== undefined && (typeof p.name !== "string" || !p.name.trim())) fail("invalid name");
  if (p.at !== undefined && !vector(p.at)) fail("expected a three-component position");
  if (tag === "assembly") {
    checkFields(p, "id", at);
    if (!children.length || !children.every(c => ["native","linkedDesign","component","revolute"].includes(c.tag)))
      fail("expected native operations, linked designs, or components and joints");
    return;
  }
  if (tag === "part") {
    checkFields(p, "id name", at);
    // The shared compiler checks each field, reference and sequence transition.
    if (children.length && (children.every(c => c.tag === "op") || children.every(c => c.tag === "native"))) return;
    if (children[0]?.tag !== "box" || children.slice(1).some(c => !["hole","linearPattern"].includes(c.tag)))
      fail("expected a box followed by holes and linear patterns");
    let instances = 0;
    for (const child of children) {
      checkPlate(child);
      if (child.tag === "linearPattern") instances += number(child.props.count) * number(child.props.count2 ?? 1);
    }
    if (instances > 512) fail("more than 512 pattern instances in this part");
  } else if (tag === "box") {
    checkFields(p, "id name size at center keepCorner", at);
    if (children.length || !vector(p.size) || ["center","keepCorner"].some(k => k in p && typeof p[k] !== "boolean"))
      fail("expected a box size vector and optional placement flags");
  } else if (tag === "hole") {
    checkFields(p, "id name at d diameter depth direction", at);
    if (children.length || ("d" in p) === ("diameter" in p) || !scalar(p.d ?? p.diameter)
      || ("depth" in p && !scalar(p.depth)) || ("direction" in p && !vector(p.direction))) fail("invalid hole dimensions");
  } else if (tag === "linearPattern") {
    checkFields(p, "id name seed count dx dy dz step count2 step2", at);
    const axes = ["dx","dy","dz","step"].filter(k => k in p);
    if (axes.length !== 1 || !step(p.step ?? [p.dx ?? 0,p.dy ?? 0,p.dz ?? 0]) || !count(p.count))
      fail("expected one axis step and a count between 2 and 512");
    if (("count2" in p || "step2" in p) && (!count(p.count2) || !step(p.step2) || number(p.count)*number(p.count2)>512))
      fail("invalid second direction or more than 512 instances");
    if (p.seed === undefined && (children.length !== 1 || children[0].tag !== "hole")) fail("expected a seed or one nested hole");
    children.forEach(checkPlate);
  } else fail("unsupported element");
}
async function compilePlate(params, bindings, draw, sourceIds, overrides, assets) {
  if (!params || typeof params !== "object") throw new TypeError("expected a parameter schema");
  if (sourceIds !== null && (typeof sourceIds !== "object" || Object.values(sourceIds).some(x => !Number.isSafeInteger(x) || x < 1)))
    throw new TypeError("sourceIds must contain positive native IDs");
  const commands = [];
  const parameters = parameterEntries(defineParams(params));
  for (const { name, spec } of parameters) {
    checkFields(spec, "type unit id default label comment min max step", name);
    if (!isBindingKey(name) || !["number","int"].includes(spec.type) ||
      (spec.type === "int" && (!Number.isInteger(spec.default) || spec.unit)) ||
      (spec.unit !== undefined && !["", "mm","cm","m","in","deg"].includes(spec.unit)) ||
      ["label","comment"].some(k => k in spec && typeof spec[k] !== "string") ||
      ["min","max","step"].some(k => k in spec && !Number.isFinite(spec[k])))
      throw new TypeError("invalid parameter " + name);
  }
  for (const name of bindings) if (!Object.hasOwn(params,name)) throw new TypeError("missing parameter " + name);
  const linked = link({ params, default: model(params,draw) },overrides);
  if (linked.nodes.length !== 1 || !["part","assembly"].includes(linked.nodes[0].tag)) throw new TypeError("expected one part or assembly");
  checkPlate(linked.nodes[0]);
  for (const { name, spec } of parameters) {
    const comment = spec.comment ?? spec.label;
    commands.push({ command:"parameters.add", params:{name,...paramExpression(spec,linked.values[name]), ...(comment ? {comment} : {})} });
  }
  const compiler = new Compiler({ run(command,params) {
    if (!Object.hasOwn(nativeFields, command) && !(command === "component.insert_design" && Object.values(assets).includes(params.path)) &&
        !(command === "joint.create" && params.type === "revolute" && linked.nodes[0].children.some(n => n.tag === "revolute")))
      throw new TypeError("unsupported command " + command);
    commands.push({command,params});
  } },params);
  compiler.paramValues=linked.values;
  compiler.assets=new Map(Object.entries(assets));
  await compiler.document(linked.nodes);
  if (compiler.report.fixed.length) throw new TypeError(compiler.report.fixed.join(", "));
  return { parameters, values: linked.values, nodes:linked.nodes, sourceIds, commands, ...referenceTable(linked.nodes[0]) };
}
