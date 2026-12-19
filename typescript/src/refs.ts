// Host-approved catalog. These are data in the trusted compiler, never TSX imports
// from user-selected paths. All frames are defined in the component's local space.
import { where, type Node } from "./element.ts";
import type { Lin } from "./params.ts";

type XYZ = readonly [number, number, number];
type Frame = { kind: "frame"; point: XYZ; x: XYZ; z: XYZ };
type Descriptor = {
  name: string;
  box: { corner: XYZ; length: number; width: number; height: number };
  ports: Record<string, Frame | { kind: "body" } | { kind: "face" }>;
};

const sourceKey = Symbol("component source");
type Registered = { readonly [sourceKey]: true };
type CatalogSource = Descriptor & Registered;
const catalog = new WeakSet<object>();
function approved(value: unknown): value is CatalogSource {
  return !!value && typeof value === "object" && catalog.has(value);
}

/** A closed literal descriptor grammar. A STEP body alone supplies no frames. */
export function defineComponent<const T extends Descriptor>(source: T): T & Registered {
  const plain = (v: unknown): v is object => !!v && typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype;
  const fields = (v: unknown, keys: string) => plain(v) && Object.keys(v).sort().join(" ") === keys;
  const number = (v: number) => Number.isFinite(v) && Math.abs(v) <= 1e6;
  const xyz = (v: XYZ) => Array.isArray(v) && v.length === 3 && v.every(number);
  const dot = (a: XYZ,b: XYZ) => a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
  const key = (k: string) => typeof k === "string" && /^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(k) && !["prototype","constructor","then"].includes(k);
  if (!fields(source,"box name ports") || !key(source.name) || !fields(source.box,"corner height length width") ||
      !xyz(source.box.corner) || ![source.box.length,source.box.width,source.box.height].every(v=>number(v) && v>0) ||
      !plain(source.ports) || Object.keys(source.ports).length>32)
    throw new TypeError("invalid component descriptor, expected a named box and up to 32 ports");
  for (const [member, port] of Object.entries(source.ports)) {
    if (!key(member) || !plain(port)) throw new TypeError("invalid component port "+member);
    if (port.kind === "frame") {
      if (!fields(port,"kind point x z") || !xyz(port.point) || !xyz(port.x) || !xyz(port.z) ||
          Math.abs(dot(port.x,port.x)-1)>1e-9 || Math.abs(dot(port.z,port.z)-1)>1e-9 || Math.abs(dot(port.x,port.z))>1e-9)
        throw new TypeError("expected point and orthonormal x and z for frame "+member);
    } else if (!fields(port,"kind") || !["body","face"].includes(port.kind)) throw new TypeError("invalid port kind "+member);
  }
  function lock(data: unknown) {
    if (data && typeof data === "object") {
      Object.values(data).forEach(lock);
      Object.freeze(data);
    }
  }
  lock(source);
  catalog.add(source);
  return source as T & Registered;
}

export const Pelvis = defineComponent({
  name: "Pelvis",
  box: { corner: [-20,-8,0], length: 40, width: 16, height: 6 },
  ports: {
    leftMount: { kind: "frame", point: [-14,0,6], x: [1,0,0], z: [0,0,1] },
    rightMount: { kind: "frame", point: [14,0,6], x: [1,0,0], z: [0,0,1] },
    body: { kind: "body" }, top: { kind: "face" },
  },
} as const);

export const Leg = defineComponent({
  name: "Leg",
  box: { corner: [-5,-37,0], length: 10, width: 42, height: 4 },
  ports: {
    hip: { kind: "frame", point: [0,0,0], x: [1,0,0], z: [0,0,1] },
    body: { kind: "body" },
  },
} as const);

const endpointBrand = Symbol("SolidCraft endpoint");
type Endpoint<K> = { readonly kind: K; readonly member: string; readonly [endpointBrand]: true };
const tokenBrand = Symbol("component ref");
type Token = { readonly [tokenBrand]: true };
export type ComponentRef<S extends CatalogSource> = Token & {
  readonly [K in keyof S["ports"]]: Endpoint<S["ports"][K] extends { kind: infer P } ? P : never>;
};
export type ComponentProps = { id: string; grounded?: boolean; source: CatalogSource; ref?: Token };
export type RevoluteProps = { id: string; parent: string | Endpoint<"frame">; child: string | Endpoint<"frame">; angle?: number | Lin };

const sources = new WeakMap<object, CatalogSource>();
const owners = new WeakMap<object, { token: object; member: string }>();

/** Pure symbolic identity. No hooks, lifecycle, global counters or model mutations. */
export function ref<S extends CatalogSource>(source: S): ComponentRef<S> {
  if (!approved(source)) throw new TypeError("ref needs a trusted component source");
  const token = Object.create(null);
  for (const [member, port] of Object.entries(source.ports)) {
    const value = Object.freeze({ kind: port.kind, member, [endpointBrand]: true });
    owners.set(value, { token, member });
    token[member] = value;
  }
  sources.set(token, source);
  return Object.freeze(token);
}
export const useRef = ref;

function location(node: Node, field: string) {
  const src = node.source;
  const span = src?.attributes?.[field];
  return span ? `model.tsx:${span} ${node.tag}.${field}` :
    `<${node.tag}>${where(src)}${src?.columnNumber ? ":"+src.columnNumber : ""} ${field}`;
}

type AssemblyStep = { command: "component.create" | "solid.box" | "component.activate" | "joint.create"; params: Record<string, unknown>; node: Node };

/** Resolve the whole graph before dispatch. Ports and aliases never become native names. */
export function assemblySteps(root: Node, angle: (v: unknown, field: string) => number | string): AssemblyStep[] {
  if (root.tag !== "assembly" || Object.keys(root.props).some(k => k !== "id") || root.children.length > 64)
    throw new TypeError("expected an assembly id and up to 64 component or revolute elements");
  const definitions = new Map<string, { source: Descriptor; grounded: boolean }>();
  const bindings = new Map<object, string>();
  const steps: AssemblyStep[] = [];
  const children = new Set<string>();
  const ids = new Set<string>();
  for (const node of root.children) {
    const { id, source, ref: token, grounded = false } = node.props;
    if (typeof id !== "string" || !/^[A-Za-z][A-Za-z0-9_-]*$/.test(id) || id.toLowerCase() === "root" || ids.has(id.toLowerCase()))
      throw new TypeError(`${location(node,"id")}: invalid or duplicate occurrence or joint id "${String(id)}"`);
    ids.add(id.toLowerCase());
    if (node.children.length) throw new TypeError(`${location(node,"id")}: expected a leaf`);
    if (node.tag === "revolute") continue;
    if (node.tag !== "component" || Object.keys(node.props).some(k => !["id","ref","source","grounded"].includes(k)) ||
        typeof grounded !== "boolean" || !approved(source))
      throw new TypeError(`${location(node,"source")}: expected an approved component source and optional ref and grounded`);
    if (token !== undefined) {
      if (!token || typeof token !== "object" || sources.get(token) !== source)
        throw new TypeError(`${location(node,"ref")}: ref and source differ`);
      if (bindings.has(token)) throw new TypeError(`${location(node,"ref")}: duplicate ref binding, already bound to ${bindings.get(token)}`);
      bindings.set(token, id);
    }
    definitions.set(id, { source, grounded });
    steps.push({ command:"component.create", params:{ name:id, parent:"root", activate:true, grounded }, node });
    steps.push({ command:"solid.box", params:{ ...source.box, body_name:id+"Body" }, node });
  }
  steps.push({ command:"component.activate", params:{ component:"root" }, node:root });
  for (const node of root.children) {
    if (node.tag !== "revolute") continue;
    if (Object.keys(node.props).some(k => !["id","parent","child","angle"].includes(k)))
      throw new TypeError(`${location(node,"id")}: unsupported revolute property`);
    function side(field: "parent" | "child") {
      const raw = node.props[field];
      const at = location(node, field);
      const entry = raw && typeof raw === "object" ? owners.get(raw) : undefined;
      const path = typeof raw === "string" ? raw : entry && bindings.has(entry.token) ? bindings.get(entry.token)+"."+entry.member : "";
      if (!path) throw new TypeError(`${at}: unbound symbolic reference or unknown member`);
      const [id, member, extra] = path.split(".");
      const d = id && definitions.get(id);
      if (!d || !member || extra !== undefined || !Object.hasOwn(d.source.ports,member))
        throw new TypeError(`${at}: unresolved joint frame "${path}"`);
      const frame = d.source.ports[member]!;
      if (frame.kind !== "frame") throw new TypeError(`${at}: "${path}" is a ${frame.kind}, expected a joint frame`);
      if (d.grounded !== (field === "parent")) throw new TypeError(`${at}: use a grounded parent and a free child`);
      if (field === "child") {
        if (children.has(id)) throw new TypeError(`${at}: child "${id}" already has a joint`);
        children.add(id);
      }
      // Every new component starts in the root frame. The grounded side never moves.
      return { occurrence:id+":1", point:frame.point, x:frame.x, z:frame.z };
    }
    const value = node.props.angle === undefined ? 0 : angle(node.props.angle, location(node,"angle"));
    steps.push({ command:"joint.create", params:{ name:node.props.id, type:"revolute", a:side("parent"), b:side("child"), flip:true, value }, node });
  }
  if (steps.length > 64) throw new TypeError("assembly exceeds 64 native steps");
  return steps;
}
