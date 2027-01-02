//! `file.export` to `.scad` (#14193): the code written is read back by a small reader of the
//! language, which knows nothing of the writer, and has to hold the points the bodies hold.

use std::collections::BTreeMap;
use std::rc::Rc;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

/// Whether a point lies in a shape; a flat shape reads x and y alone.
type Holds = Rc<dyn Fn([f64; 3]) -> bool>;

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Num(f64),
    List(Vec<Val>),
}

impl Val {
    fn num(&self) -> f64 {
        match self {
            Val::Num(v) => *v,
            Val::List(l) => panic!("a list where a number belongs: {l:?}"),
        }
    }
    fn list(&self) -> Vec<Val> {
        match self {
            Val::List(l) => l.clone(),
            Val::Num(v) => panic!("{v} where a list belongs"),
        }
    }
    fn nums(&self) -> Vec<f64> {
        self.list().iter().map(Val::num).collect()
    }
}

type Scope = BTreeMap<String, Val>;

/// The words of the file, comments left out.
fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let text = text.lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join("\n");
    let text = text.replace("/* [Hidden] */", "");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut word = c.to_string();
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            loop {
                // `1e-9` is one word.
                let power = c.is_ascii_digit() && word.ends_with('e');
                let Some(d) = chars.next_if(|d| d.is_ascii_alphanumeric() || "_.".contains(*d) || power && *d == '-') else { break };
                word.push(d);
            }
        } else if "<>=!".contains(c) && chars.peek() == Some(&'=') {
            word.push(chars.next().unwrap());
        }
        out.push(word);
    }
    out
}

struct Reader {
    words: Vec<String>,
    /// Where each module's body starts.
    modules: BTreeMap<String, usize>,
    /// Each function's parameters, with their defaults, and where its expression starts.
    functions: BTreeMap<String, (Vec<(String, Option<Val>)>, usize)>,
}

impl Reader {
    /// Reads the file: the shapes it draws, one a statement at the top.
    fn read(text: &str) -> (Vec<Holds>, Scope) {
        let mut r = Reader { words: words(text), modules: BTreeMap::new(), functions: BTreeMap::new() };
        for i in 0..r.words.len() {
            if r.words[i] == "module" {
                assert_eq!(r.words[i + 2..i + 5].join(""), "(){");
                assert!(r.modules.insert(r.words[i + 1].clone(), i + 4).is_none(), "{} twice", r.words[i + 1]);
            }
        }
        // Assignments first, wherever they stand, as OpenSCAD reads them.
        let mut scope = Scope::from([("PI".into(), Val::Num(std::f64::consts::PI)), ("true".into(), Val::Num(1.0)), ("false".into(), Val::Num(0.0))]);
        let mut statements = Vec::new();
        let mut i = 0;
        while i < r.words.len() {
            if r.words[i] == "module" {
                i = r.end(i + 4);
            } else if r.words[i] == "function" {
                let (name, mut at, mut takes) = (r.words[i + 1].clone(), i + 3, Vec::new());
                while r.words[at] != ")" {
                    let parameter = r.words[at].clone();
                    at += 1;
                    let default = (r.words[at] == "=").then(|| {
                        at += 1;
                        r.expr(&mut at, &scope)
                    });
                    takes.push((parameter, default));
                    at += usize::from(r.words[at] == ",");
                }
                assert_eq!(r.words[at + 1], "=");
                r.functions.insert(name, (takes, at + 2));
                i = at + r.words[at..].iter().position(|w| w == ";").unwrap() + 1;
            } else if r.words[i + 1] == "=" {
                let mut at = i + 2;
                let v = r.expr(&mut at, &scope);
                scope.insert(r.words[i].clone(), v);
                assert_eq!(r.words[at], ";");
                i = at + 1;
            } else {
                statements.push(i);
                i = r.skip(i);
            }
        }
        let shapes = statements
            .into_iter()
            .map(|mut i| {
                let all = r.statement(&mut i, &scope);
                any(all)
            })
            .collect();
        (shapes, scope)
    }

    /// Past the bracket that closes the one at `i`.
    fn end(&self, i: usize) -> usize {
        let mut deep = 0;
        for (k, w) in self.words.iter().enumerate().skip(i) {
            match w.as_str() {
                "(" | "[" | "{" => deep += 1,
                ")" | "]" | "}" => deep -= 1,
                _ => {}
            }
            if deep == 0 {
                return k + 1;
            }
        }
        panic!("a bracket is never closed");
    }
    fn skip(&self, i: usize) -> usize {
        let mut i = if self.words[i] == "{" { return self.end(i) } else { self.end(i + 1) };
        if self.words[i] == ";" {
            return i + 1;
        }
        i = self.skip(i);
        i
    }

    fn block(&self, i: &mut usize, scope: &Scope) -> Vec<Holds> {
        if self.words[*i] == ";" {
            *i += 1;
            return Vec::new();
        }
        if self.words[*i] != "{" {
            return self.statement(i, scope);
        }
        *i += 1;
        let mut out = Vec::new();
        while self.words[*i] != "}" {
            // Each statement is one child, whatever it draws.
            let child = self.statement(i, scope);
            out.push(any(child));
        }
        *i += 1;
        out
    }

    fn arguments(&self, i: &mut usize, scope: &Scope) -> BTreeMap<String, Val> {
        assert_eq!(self.words[*i], "(");
        *i += 1;
        let mut out = BTreeMap::new();
        while self.words[*i] != ")" {
            let named = self.words[*i + 1] == "=";
            let name = if named { self.words[*i].clone() } else { out.len().to_string() };
            *i += if named { 2 } else { 0 };
            let v = self.expr(i, scope);
            assert!(out.insert(name.clone(), v).is_none(), "{name} twice");
            if self.words[*i] == "," {
                *i += 1;
            }
        }
        *i += 1;
        out
    }

    fn statement(&self, i: &mut usize, scope: &Scope) -> Vec<Holds> {
        let name = self.words[*i].clone();
        *i += 1;
        if name == "for" {
            return self.each(i, scope);
        }
        if name == "if" {
            *i += 1;
            let yes = self.expr(i, scope).num() != 0.0;
            assert_eq!(self.words[*i], ")");
            *i += 1;
            let mut out = self.block(i, scope);
            if !yes {
                out.clear();
            }
            if self.words.get(*i).is_some_and(|w| w == "else") {
                *i += 1;
                let other = self.block(i, scope);
                if !yes {
                    out = other;
                }
            }
            return out;
        }
        let a = self.arguments(i, scope);
        if let Some(&body) = self.modules.get(&name) {
            assert_eq!(self.words[*i], ";");
            *i += 1;
            let mut at = body;
            return self.block(&mut at, scope);
        }
        let children = self.block(i, scope);
        vec![shape(&name, &a, children)]
    }

    fn each(&self, i: &mut usize, scope: &Scope) -> Vec<Holds> {
        *i += 1;
        let mut scopes = vec![scope.clone()];
        while self.words[*i] != ")" {
            let name = self.words[*i].clone();
            *i += 2;
            // A range `[a : step : b]` (counted up, so none when `b` is less than `a`), or a list.
            let start = *i;
            let close = self.end(start);
            let mut deep = 0;
            let range = self.words[start..close].iter().any(|w| {
                deep += i32::from("([".contains(w.as_str())) - i32::from(")]".contains(w.as_str()));
                deep == 1 && w == ":"
            });
            let values = if range {
                let mut at = start + 1;
                let from = self.expr(&mut at, scope).num();
                at += 1;
                // Without a step OpenSCAD 2021.01 swaps the ends of a range that runs down.
                let step = self.expr(&mut at, scope).num();
                assert_eq!(self.words[at], ":", "every range names its step");
                at += 1;
                let to = self.expr(&mut at, scope).num();
                (0..).map(|k| from + step * f64::from(k)).take_while(|v| *v <= to).map(Val::Num).collect()
            } else {
                let mut at = start;
                self.expr(&mut at, scope).list()
            };
            *i = close;
            if self.words[*i] == "," {
                *i += 1;
            }
            scopes = scopes
                .into_iter()
                .flat_map(|s| {
                    values
                        .iter()
                        .map(|v| {
                            let mut s = s.clone();
                            s.insert(name.clone(), v.clone());
                            s
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        *i += 1;
        let start = *i;
        let mut out = Vec::new();
        for s in &scopes {
            *i = start;
            out.extend(self.block(i, s));
        }
        if scopes.is_empty() {
            *i = self.skip(start);
        }
        vec![any(out)]
    }

    /// `a ? b : c`, then comparisons, sums, products and signs.
    fn expr(&self, i: &mut usize, scope: &Scope) -> Val {
        let a = self.sum(i, scope);
        let op = self.words[*i].clone();
        let a = if ["<", ">", "<=", ">=", "==", "!="].contains(&op.as_str()) {
            *i += 1;
            let (x, y) = (a.num(), self.sum(i, scope).num());
            Val::Num(f64::from(u8::from(match op.as_str() {
                "<" => x < y,
                ">" => x > y,
                "<=" => x <= y,
                ">=" => x >= y,
                "==" => x == y,
                _ => x != y,
            })))
        } else {
            a
        };
        if self.words[*i] != "?" {
            return a;
        }
        *i += 1;
        let then = self.expr(i, scope);
        assert_eq!(self.words[*i], ":");
        *i += 1;
        let otherwise = self.expr(i, scope);
        if a.num() != 0.0 { then } else { otherwise }
    }
    fn sum(&self, i: &mut usize, scope: &Scope) -> Val {
        let mut a = self.product(i, scope);
        while ["+", "-"].contains(&self.words[*i].as_str()) {
            let less = self.words[*i] == "-";
            *i += 1;
            let b = self.product(i, scope).num();
            a = Val::Num(if less { a.num() - b } else { a.num() + b });
        }
        a
    }
    fn product(&self, i: &mut usize, scope: &Scope) -> Val {
        let mut a = self.atom(i, scope);
        while ["*", "/", "%"].contains(&self.words[*i].as_str()) {
            let op = self.words[*i].clone();
            *i += 1;
            let (x, y) = (a.num(), self.atom(i, scope).num());
            a = Val::Num(match op.as_str() {
                "*" => x * y,
                "/" => x / y,
                _ => x % y,
            });
        }
        a
    }
    fn atom(&self, i: &mut usize, scope: &Scope) -> Val {
        let w = self.words[*i].clone();
        *i += 1;
        match w.as_str() {
            "-" => Val::Num(-self.atom(i, scope).num()),
            "(" => {
                let v = self.expr(i, scope);
                assert_eq!(self.words[*i], ")");
                *i += 1;
                v
            }
            "[" => {
                let mut out = Vec::new();
                while self.words[*i] != "]" {
                    out.push(self.expr(i, scope));
                    if self.words[*i] == "," {
                        *i += 1;
                    }
                }
                *i += 1;
                Val::List(out)
            }
            w if w.starts_with(|c: char| c.is_ascii_digit()) => Val::Num(w.parse().unwrap_or_else(|e| panic!("{w}: {e}"))),
            w if self.words[*i] == "(" => {
                let a: Vec<f64> = self.arguments(i, scope).values().map(Val::num).collect();
                if let Some((takes, body)) = self.functions.get(w) {
                    assert!(a.len() <= takes.len(), "{w} takes {}", takes.len());
                    let mut own = scope.clone();
                    for (k, (name, default)) in takes.iter().enumerate() {
                        let given = a.get(k).map(|v| Val::Num(*v)).or_else(|| default.clone());
                        own.insert(name.clone(), given.unwrap_or_else(|| panic!("{w} without {name}")));
                    }
                    return self.expr(&mut body.clone(), &own);
                }
                Val::Num(match (w, a.as_slice()) {
                    ("tan", [a]) => a.to_radians().det_tan(),
                    ("sqrt", [a]) => a.sqrt(),
                    ("floor", [a]) => a.floor(),
                    ("round", [a]) => a.round(),
                    ("abs", [a]) => a.abs(),
                    ("min", all) => all.iter().copied().fold(f64::INFINITY, f64::min),
                    ("max", all) => all.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    _ => panic!("no function {w}"),
                })
            }
            w => scope.get(w).unwrap_or_else(|| panic!("{w} is not assigned")).clone(),
        }
    }
}

fn any(all: Vec<Holds>) -> Holds {
    Rc::new(move |p| all.iter().any(|h| h(p)))
}

/// `p` turned about X, Y or Z (0, 1, 2) by `degrees`.
fn turned(p: [f64; 3], about: usize, degrees: f64) -> [f64; 3] {
    let (s, c) = degrees.to_radians().det_sin_cos();
    let (a, b) = ((about + 1) % 3, (about + 2) % 3);
    let mut q = p;
    q[a] = c * p[a] - s * p[b];
    q[b] = s * p[a] + c * p[b];
    q
}

/// Even-odd in a ring of corners.
fn in_ring(ring: &[Vec<f64>], p: [f64; 3]) -> bool {
    let mut inside = false;
    for (k, a) in ring.iter().enumerate() {
        let b = &ring[(k + 1) % ring.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
    }
    inside
}

/// What one of the language's own modules draws.
fn shape(name: &str, a: &BTreeMap<String, Val>, children: Vec<Holds>) -> Holds {
    let get = |keys: &[&str]| keys.iter().find_map(|k| a.get(*k)).cloned();
    let need = |keys: &[&str]| get(keys).unwrap_or_else(|| panic!("{name} without {keys:?}: {a:?}"));
    let child = any(children.clone());
    match name {
        "cube" => {
            let size = need(&["0", "size"]).nums();
            let off = if get(&["center"]).is_some_and(|c| c.num() != 0.0) { 0.5 } else { 0.0 };
            Rc::new(move |p| (0..3).all(|k| (0.0..=size[k]).contains(&(p[k] + off * size[k]))))
        }
        "cylinder" => {
            let (h, r1, r2) = (need(&["h"]).num(), need(&["r", "r1"]).num(), need(&["r", "r2"]).num());
            if r1 < 0.0 || r2 < 0.0 {
                return Rc::new(|_| false);
            }
            Rc::new(move |p| (0.0..=h).contains(&p[2]) && p[0].det_powi(2) + p[1].det_powi(2) <= (r1 + (r2 - r1) * p[2] / h).det_powi(2))
        }
        "sphere" => {
            let r = need(&["r"]).num();
            Rc::new(move |p| p.iter().map(|v| v * v).sum::<f64>() <= r * r)
        }
        "circle" => {
            let r = need(&["r"]).num();
            Rc::new(move |p| p[0].det_powi(2) + p[1].det_powi(2) <= r * r)
        }
        "square" => {
            let size = need(&["0"]).nums();
            Rc::new(move |p| (0..2).all(|k| (0.0..=size[k]).contains(&p[k])))
        }
        "polygon" => {
            let points: Vec<Vec<f64>> = need(&["0", "points"]).list().iter().map(Val::nums).collect();
            let rings = match get(&["paths"]) {
                Some(paths) => paths.list().iter().map(|r| r.nums().iter().map(|i| points[*i as usize].clone()).collect()).collect(),
                None => vec![points],
            };
            Rc::new(move |p| rings.iter().filter(|r| in_ring(r, p)).count() % 2 == 1)
        }
        "polyhedron" => {
            let points: Vec<Vec<f64>> = need(&["points"]).list().iter().map(Val::nums).collect();
            let faces: Vec<Vec<f64>> = need(&["faces"]).list().iter().map(Val::nums).collect();
            let corner = move |i: f64| Vec3::new(points[i as usize][0], points[i as usize][1], points[i as usize][2]);
            // Clockwise from outside: the solid angle the faces take is minus a whole turn within.
            Rc::new(move |p| {
                use solidcraft_geom::Vec3Geom as _;
                let p = Vec3::from(p);
                let turn: f64 = faces
                    .iter()
                    .map(|f| {
                        let [a, b, c] = [f[0], f[1], f[2]].map(|i| corner(i) - p);
                        let (la, lb, lc) = (a.length(), b.length(), c.length());
                        2.0 * a.dot(b.cross(c)).det_atan2(la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb)
                    })
                    .sum();
                turn < -std::f64::consts::TAU
            })
        }
        "translate" => {
            let by = need(&["0"]).nums();
            Rc::new(move |p| child([p[0] - by[0], p[1] - by[1], p[2] - by.get(2).copied().unwrap_or(0.0)]))
        }
        "rotate" => match get(&["a"]) {
            Some(angle) => {
                use solidcraft_geom::Vec3Geom as _;
                let v = need(&["v"]).nums();
                let axis = Vec3::new(v[0], v[1], v[2]).normalized().unwrap();
                let (s, c) = (-angle.num()).to_radians().det_sin_cos();
                Rc::new(move |p| {
                    let p = Vec3::from(p);
                    child((p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c))).into())
                })
            }
            None => {
                let by = need(&["0"]).nums();
                Rc::new(move |p| child(turned(turned(turned(p, 2, -by[2]), 1, -by[1]), 0, -by[0])))
            }
        },
        "multmatrix" => {
            let m: Vec<Vec<f64>> = need(&["0"]).list().iter().map(Val::nums).collect();
            // The writer's matrices turn and mirror only, so the inverse is the transpose.
            Rc::new(move |p| {
                let q: Vec<f64> = (0..3).map(|r| p[r] - m[r].get(3).copied().unwrap_or(0.0)).collect();
                child([0, 1, 2].map(|c| (0..3).map(|r| m[r][c] * q[r]).sum()))
            })
        }
        "linear_extrude" => {
            let h = need(&["height"]).num();
            Rc::new(move |p| (0.0..=h).contains(&p[2]) && child(p))
        }
        "rotate_extrude" => {
            let whole = get(&["angle"]).map_or(360.0, |v| v.num());
            Rc::new(move |p| p[1].det_atan2(p[0]).to_degrees().rem_euclid(360.0) <= whole && child([(p[0] * p[0] + p[1] * p[1]).sqrt(), p[2], 0.0]))
        }
        "union" => child,
        "difference" => Rc::new(move |p| children[0](p) && !children[1..].iter().any(|h| h(p))),
        "intersection" => Rc::new(move |p| children.iter().all(|h| h(p))),
        _ => panic!("no module {name}"),
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The file `file.export` writes with these parameters beside the path, and the reply.
fn exported(s: &mut Session, name: &str, mut p: Value) -> (String, Value) {
    let folder = std::env::temp_dir().join(format!("solidcraft-openscad-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.scad"));
    p["path"] = json!(path.to_string_lossy());
    let reply = run(s, "file.export", p);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    (text, reply)
}

/// The design written out: the text and the reply. Each solid the world shows is one statement, in
/// order. It holds the points of a grid through its box that the body holds, and of grids through
/// every other body and through all the space round them only what the body holds there, so that
/// nothing drawn beside it, near or far, passes.
fn written(s: &mut Session, name: &str) -> (String, Value) {
    let (text, reply) = exported(s, name, json!({}));
    let (shapes, _) = Reader::read(&text);
    draws(s, &shapes, &text);
    (text, reply)
}

/// These shapes, read from `text`, are the solids the design shows now.
fn draws(s: &mut Session, shapes: &[Holds], text: &str) {
    let world = s.world_state().unwrap();
    let bodies: Vec<_> = world.bodies.iter().filter(|b| b.is_closed()).collect();
    assert_eq!(shapes.len(), bodies.len(), "{text}");
    let boxes: Vec<_> = bodies.iter().map(|b| b.body.exact_bounds().unwrap()).collect();
    let (low, high) = boxes.iter().fold((boxes[0].min, boxes[0].max), |(l, h), b| {
        (Vec3::new(l.x.min(b.min.x), l.y.min(b.min.y), l.z.min(b.min.z)), Vec3::new(h.x.max(b.max.x), h.y.max(b.max.y), h.z.max(b.max.z)))
    });
    let round = cad_geom::csg::spread(low - (high - low), high + (high - low), 21);
    for (k, (body, holds)) in bodies.iter().zip(shapes).enumerate() {
        let mut points = cad_geom::csg::spread(boxes[k].min, boxes[k].max, 17);
        points.extend(&round);
        points.extend(boxes.iter().enumerate().filter(|(i, _)| *i != k).flat_map(|(_, b)| cad_geom::csg::spread(b.min, b.max, 7)));
        let sides = body.body.classify_points(&points).unwrap();
        let wrong: Vec<_> = points
            .iter()
            .zip(&sides)
            .filter(|(p, side)| {
                **side != solidcraft_kernel::PointClass::OnBoundary && holds([p.x, p.y, p.z]) != (**side == solidcraft_kernel::PointClass::Inside)
            })
            .collect();
        assert!(wrong.is_empty(), "{}: {} of {} points, first {:?}\n{text}", body.name, wrong.len(), points.len(), wrong.first());
    }
}

/// With each of these variables changed in the text, from one value to another, the file draws what
/// the design gives once its own parameters are changed the same way.
fn follows(s: &mut Session, text: &str, changes: &[(&str, &str, &str)]) {
    let mut changed = text.to_string();
    for (name, from, to) in changes {
        let line = format!("\n{name} = {from};");
        assert_eq!(changed.matches(&line).count(), 1, "`{name} = {from};` in\n{text}");
        changed = changed.replace(&line, &format!("\n{name} = {to};"));
        run(s, "parameters.change", json!({"name": name, "expression": format!("{to} mm")}));
    }
    draws(s, &Reader::read(&changed).0, &changed);
}

fn warnings(reply: &Value) -> String {
    reply.get("warnings").map(Value::to_string).unwrap_or_default()
}

/// A plate with a counterbored hole repeated in a grid is written with its parameters, its box,
/// one hole and a loop, and no facets. Changing the variable in the text changes the solid.
#[test]
fn a_plate_with_a_grid_of_holes_is_written_with_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "80 mm", "comment": "along the wall"}));
    run(&mut s, "parameters.add", json!({"name": "pitch", "expression": "width / 4"}));
    run(&mut s, "solid.box", json!({"length": "width", "width": 60, "height": 12}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 10, 12], "direction": [0, 0, -1], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 4}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 4, "spacing1": "pitch", "dir2": [0, 1, 0], "count2": 3, "spacing2": 20}),
    );
    let (text, reply) = written(&mut s, "grid");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    for says in [
        "width = 80;  // along the wall",
        "pitch = width / 4;",
        "cube([width, 60, 12]);",
        "translate([j * pitch, i * 20, 0])",
        "cylinder(h = 4 + 0.01, r = 9 / 2);",
    ] {
        assert!(text.contains(says), "no `{says}` in\n{text}");
    }
    let (wide, _) = Reader::read(&text.replace("width = 80;", "width = 100;"));
    let (was, _) = Reader::read(&text);
    assert!(wide[0]([90.0, 5.0, 5.0]) && !was[0]([90.0, 5.0, 5.0]), "the plate follows its width");
    assert!(!wide[0]([85.0, 10.0, 5.0]) && wide[0]([70.0, 10.0, 5.0]), "and so do its holes");
}

/// Sketches on three planes, a ring of cut slots, a half-turned revolve and a mirrored body: turns
/// about every axis and the ways a profile is drawn, all as code.
#[test]
fn profiles_turned_and_mirrored_are_written_as_code() {
    let mut s = crate::session();
    let sketch = |s: &mut Session, plane: &str| run(s, "sketch.create", json!({"plane": plane}));
    sketch(&mut s, "XY");
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 8}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "profiles": [{"point": [20, 0]}], "distance": 10}));
    sketch(&mut s, "XY");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [16, -2], "p1": [24, 2]}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 10, "operation": "cut"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Extrude2"], "axis": "Z", "count": 5}));
    sketch(&mut s, "XZ");
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [55, 0], [48, -12]], "closed": true}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch3", "axis": "Z", "angle": "120 deg", "operation": "new_body"}));
    sketch(&mut s, "YZ");
    run(&mut s, "sketch.circle.center", json!({"center": [70, 20], "radius": 6}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch4", "distance": 25, "direction": "symmetric", "operation": "new_body"}));
    let body = s.model.state().bodies.last().unwrap().name.clone();
    run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "XZ"}));
    let (text, reply) = written(&mut s, "turned");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    for says in ["for (i = [1 : 1 : 5 - 1]) rotate(a = i * (360 / 5), v = [0, 0, 1])", "rotate_extrude(angle = 120)", "square([8, 4]);"] {
        assert!(text.contains(says), "no `{says}` in\n{text}");
    }
}

/// A fillet has no OpenSCAD code: the body is written as its facets from there on, the reply names
/// the step, a hole drilled later is still a cylinder, and without the facets the plate and the
/// hole are left.
#[test]
fn a_fillet_is_written_as_facets_and_named() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 6}));
    run(&mut s, "solid.hole", json!({"position": [25, 15, 10], "direction": [0, 0, -1], "diameter": 8}));
    let (text, reply) = written(&mut s, "fillet");
    assert_eq!(text.matches("polyhedron(").count(), 1, "one step as facets\n{text}");
    assert!(text.contains("cylinder(h = ") && warnings(&reply).contains("Fillet1"), "{reply}\n{text}");
    let (plain, _) = Reader::read(&text.replace("facets = true;", "facets = false;"));
    let (whole, _) = Reader::read(&text);
    assert!(plain[0]([0.2, 0.2, 5.0]) && !whole[0]([0.2, 0.2, 5.0]), "the corner the fillet rounds");
    assert!(!plain[0]([25.0, 15.0, 5.0]) && plain[0]([35.0, 25.0, 5.0]), "the hole stays");
}

/// Bodies in placed components are written where the design shows them, a design in inches keeps
/// its bare numbers in inches, and `bodies` picks what is written.
#[test]
fn placed_components_and_inches_are_written_where_they_are() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "side", "expression": "2"}));
    run(&mut s, "solid.box", json!({"length": "side + 1", "width": "side", "height": 0.5}));
    run(&mut s, "solid.cylinder", json!({"base": [1, 1, 0.5], "radius": "side / 4", "height": 1, "operation": "join"}));
    let first = s.model.state().bodies[0].name.clone();
    run(&mut s, "component.from_bodies", json!({"bodies": [first]}));
    run(&mut s, "solid.pattern.circular", json!({"components": ["Body1"], "axis": "Z", "count": 3}));
    let (text, _) = written(&mut s, "placed");
    assert!(text.contains("side = 50.8;") && text.contains("side + 25.4") && text.contains("r = side / 4"), "{text}");
    assert_eq!(text.matches("module ").count(), 2, "three placements share their modules\n{text}");
}

/// Outlines apart from each other give a body each, extruded or turned: each is written alone, and
/// taken by itself draws nothing of the other.
#[test]
fn profiles_apart_are_written_as_a_body_each() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [500, 0], "p1": [512, 10]}));
    run(&mut s, "sketch.circle.center", json!({"center": [250, 40], "radius": 6}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 50], "p1": [30, 60]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 90], "p1": [30, 95]}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch2", "axis": "Z", "angle": "90 deg", "operation": "new_body"}));
    assert_eq!(s.model.state().bodies.len(), 5);
    let (text, reply) = written(&mut s, "apart");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    let one = s.model.state().bodies[0].name.clone();
    let (text, _) = exported(&mut s, "one-apart", json!({"bodies": [one]}));
    assert!(!text.contains("500") && !text.contains("circle("), "nothing of the others\n{text}");
}

/// A thin strip far beside a body, drawn in the same sketch, is not written with that body: no point
/// spread through the strip's box meets it.
#[test]
fn a_thin_profile_beside_a_body_is_not_written_with_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.line", json!({"points": [[100, 3], [200, 90], [200, 90.1], [100, 3.1]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    assert_eq!(s.model.state().bodies.len(), 2);
    let (text, _) = written(&mut s, "strip");
    assert_eq!(text.matches("polygon(").count(), 1, "{text}");
}

/// A cut that leaves a clearance round its tool is not written as a cut by the tool itself, however
/// small the clearance: 0.005 mm lies between the points the code is checked at. Without a
/// clearance it is.
#[test]
fn a_cut_with_a_clearance_is_written_as_facets() {
    for (offset, facets) in [("0.005 mm", 1), ("0 mm", 0)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
        let tool = json!({"length": 10, "width": 10, "height": 40, "corner": [10, 10, -10], "operation": "new_body", "body_name": "Tool"});
        run(&mut s, "solid.box", tool);
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Tool"], "operation": "cut", "offset": offset}));
        let (text, reply) = written(&mut s, "clearance");
        assert_eq!(text.matches("polyhedron(").count(), facets, "{offset}: {text}");
        assert_eq!(warnings(&reply).contains("Combine1"), facets == 1, "{offset}: {reply}");
    }
}

/// A loop over one copy draws none beside the first: in OpenSCAD a range without a step that runs
/// down is taken from its smaller end, so a count of 1 would bring a copy back.
#[test]
fn a_count_of_one_draws_no_copy() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "4", "unit": "none"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5}));
    run(&mut s, "solid.hole", json!({"position": [10, 30, 5], "direction": [0, 0, -1], "diameter": 4, "name": "Row"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 12}));
    let (text, _) = written(&mut s, "one-copy");
    let (one, _) = Reader::read(&text.replace("n = 4;", "n = 1;"));
    for (x, hole) in [(10.0, true), (22.0, false), (34.0, false), (46.0, false), (-2.0, true)] {
        assert_eq!(!one[0]([x, 30.0, 2.0]), hole, "at {x}\n{text}");
    }
}

/// A pattern of one copy keeps its count and its step: with more of them in the text more copies are
/// drawn, along a row and round an axis, where two make a half turn.
#[test]
fn a_pattern_of_two_keeps_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    run(&mut s, "parameters.add", json!({"name": "step", "expression": "12 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [-30, -30, 0]}));
    run(&mut s, "solid.hole", json!({"position": [-20, -20, 5], "direction": [0, 0, -1], "diameter": 4, "name": "Row"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": "n", "spacing1": "step"}));
    run(&mut s, "solid.hole", json!({"position": [15, 0, 5], "direction": [0, 0, -1], "diameter": 4, "name": "Round"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Round"], "axis": "Z", "count": "n"}));
    let (text, _) = written(&mut s, "two");
    let (more, _) = Reader::read(&text.replace("n = 2;", "n = 4;").replace("step = 12;", "step = 15;"));
    for (x, y, hole) in [(-5.0, -20.0, true), (10.0, -20.0, true), (25.0, -20.0, true), (-8.0, -20.0, false), (0.0, 15.0, true), (0.0, -15.0, true)] {
        assert_eq!(!more[0]([x, y, 2.0]), hole, "at {x}, {y}\n{text}");
    }
}

/// What turns follows the parameters it is made of: a whole revolve that becomes a half or is symmetric,
/// a Move about its own line, and a pattern over part of a turn, whose gaps are shared by one copy
/// fewer than a whole turn's, about an axis whose place is nought for now.
#[test]
fn turns_follow_their_parameters() {
    let mut s = crate::session();
    for (name, value, unit) in
        [("sweep", "360 deg", "deg"), ("tilt", "30 deg", "deg"), ("part", "180 deg", "deg"), ("n", "3", "none"), ("shift", "0 mm", "mm")]
    {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value, "unit": unit}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0], [20, 5], [10, 5]], "closed": true}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "Z", "angle": "sweep", "operation": "new_body"}));
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 30, "width": 4, "height": 5, "body_name": "Bar", "operation": "new_body"}));
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "axis": [0, 0, 1], "origin": [100, 0, 0], "angle": "tilt"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 200, 0], "radius": 40, "height": 5, "body_name": "Disc", "operation": "new_body"}));
    run(&mut s, "solid.hole", json!({"position": [30, 200, 5], "direction": [0, 0, -1], "diameter": 4, "name": "Drill"}));
    run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["Drill"], "axis": {"origin": ["shift", 200, 0], "dir": [0, 0, 1]}, "count": "n", "angle": "part"}),
    );
    let (text, _) = written(&mut s, "turning");
    assert!(!text.contains("polyhedron"), "{text}");
    let of = |from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "`{from}` in\n{text}");
        Reader::read(&text.replace(from, to)).0
    };
    let any = |bodies: &[Holds], p: [f64; 3]| bodies.iter().any(|b| b(p));
    let half = of("sweep = 360;", "sweep = 180;");
    s.execute("parameters.change", &json!({"changes": {"sweep": "180 deg"}})).unwrap();
    let ring = s.model.state().bodies[0].body.clone();
    for y in [15.0, -15.0] {
        let inside = ring.classify_points(&[Vec3::new(0.0, y, -2.0)]).unwrap()[0] == solidcraft_kernel::PointClass::Inside;
        assert_eq!(any(&half, [0.0, y, -2.0]), inside, "the half the design keeps, at y = {y}\n{text}");
    }
    let upright = of("tilt = 30;", "tilt = 90;");
    assert!(any(&upright, [98.0, 20.0, 2.0]) && !any(&upright, [120.0, 14.0, 2.0]), "the bar turns\n{text}");
    let four = of("n = 3;", "n = 4;");
    let at = |degrees: f64| {
        let (s, c) = degrees.to_radians().det_sin_cos();
        [30.0 * c, 200.0 + 30.0 * s, 2.0]
    };
    for (degrees, hole) in [(0.0, true), (60.0, true), (120.0, true), (180.0, true), (90.0, false), (270.0, false)] {
        assert_eq!(!any(&four, at(degrees)), hole, "at {degrees}\n{text}");
    }
    let whole = of("part = 180;", "part = 360;");
    for (degrees, hole) in [(0.0, true), (120.0, true), (240.0, true), (180.0, false)] {
        assert_eq!(!any(&whole, at(degrees)), hole, "a whole turn, at {degrees}\n{text}");
    }
    let beside = of("shift = 0;", "shift = 5;");
    assert!(!any(&beside, [-20.0, 200.0, 2.0]) && any(&beside, [-30.0, 200.0, 2.0]), "the axis moves\n{text}");
}

/// Two copies over more than half a turn: the placement of the second reads as a turn the other way
/// round, and the step written is still the pattern's own, so more copies go where the design puts them.
#[test]
fn a_ring_of_two_over_more_than_half_a_turn_follows_its_count() {
    for (angle, three) in [("270 deg", 135.0), ("-270 deg", -135.0), ("200 deg", 100.0), ("180 deg", 90.0)] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 5, "body_name": "Disc", "operation": "new_body"}));
        run(&mut s, "solid.hole", json!({"position": [30, 0, 5], "direction": [0, 0, -1], "diameter": 4, "name": "Drill"}));
        run(
            &mut s,
            "solid.pattern.circular",
            json!({"features": ["Drill"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": "n", "angle": angle}),
        );
        let (text, _) = written(&mut s, "ring of two");
        assert_eq!(text.matches("n = 2;").count(), 1, "{text}");
        let hole = |bodies: &[Holds], degrees: f64| {
            let (s, c) = degrees.to_radians().det_sin_cos();
            !bodies.iter().any(|b| b([30.0 * c, 30.0 * s, 2.0]))
        };
        let (two, _) = Reader::read(&text);
        let (more, _) = Reader::read(&text.replace("n = 2;", "n = 3;"));
        assert!(hole(&two, 0.0) && hole(&two, 2.0 * three) && !hole(&two, three), "two over {angle}\n{text}");
        for (at, there) in [(0.0, true), (three, true), (2.0 * three, true), (-three, false)] {
            assert_eq!(hole(&more, at), there, "three over {angle}, at {at}\n{text}");
        }
    }
}

/// A pattern that makes bodies writes each as its own, and their places follow the spacing.
#[test]
fn bodies_of_a_pattern_follow_its_spacing() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "pitch", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Post"], "dir1": [-1, 0, 0], "count1": 3, "spacing1": "pitch"}));
    let (text, _) = written(&mut s, "posts");
    let (wide, _) = Reader::read(&text.replace("pitch = 20;", "pitch = 50;"));
    assert_eq!(wide.len(), 3);
    for (x, there) in [(5.0, true), (-45.0, true), (-95.0, true), (-15.0, false), (-35.0, false)] {
        assert_eq!(wide.iter().any(|b| b([x, 5.0, 2.0])), there, "at {x}\n{text}");
    }
}

/// Posts and holes by turns nest the solid the code is compared with: past 64 its facets stand for
/// it, and every step is still written as code.
#[test]
fn steps_by_turns_stay_code_and_shallow() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 6, "body_name": "Plate"}));
    for i in 0..36 {
        let (x, y) = (5 + 8 * (i % 9), 5 + 12 * (i / 9));
        run(&mut s, "solid.box", json!({"corner": [x, y, 5], "length": 4, "width": 4, "height": 5, "operation": "join", "targets": ["Plate"]}));
        run(&mut s, "solid.hole", json!({"position": [x + 2, y + 2, 10], "direction": [0, 0, -1], "diameter": 2}));
    }
    let (text, reply) = written(&mut s, "turns");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}");
    let file = solidcraft_doc::write_openscad(&s.placed_document(), &s.model, &[]).unwrap();
    assert!((60..=68).contains(&file.deepest), "{} in each other", file.deepest);
}

/// A step that changes a body is compared where it changes it: the points asked about a plate
/// drilled hole by hole are a tenth of what looking at the whole plate after each hole takes. The
/// fillet, a hole through its facets and a boss on them are compared the same way.
#[test]
fn each_step_is_compared_where_it_changes_the_body() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 90, "width": 50, "height": 6, "body_name": "Plate"}));
    for i in 0..24 {
        let (x, y) = (10 + 10 * (i % 8), 10 + 15 * (i / 8));
        run(&mut s, "solid.hole", json!({"position": [x, y, 6], "direction": [0, 0, -1], "diameter": 3 + i % 3}));
    }
    let (text, reply) = written(&mut s, "drilled");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}");
    let file = solidcraft_doc::write_openscad(&s.placed_document(), &s.model, &[]).unwrap();
    // The box once (729 points and its faces), then for each hole at most 27 points through the
    // plate and 125 round the drill.
    assert!(file.asked <= 800 + 24 * 152, "{} points", file.asked);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 3]], "radius": 4}));
    run(&mut s, "solid.hole", json!({"position": [85, 45, 6], "direction": [0, 0, -1], "diameter": 4}));
    run(&mut s, "solid.box", json!({"corner": [80, 20, 5], "length": 8, "width": 8, "height": 5, "operation": "join", "targets": ["Plate"]}));
    let (text, reply) = written(&mut s, "drilled-on");
    assert!(warnings(&reply).contains("Fillet1"), "{reply}");
    assert_eq!(text.matches("polyhedron").count(), 1, "the steps after the fillet are code again");
}

/// The two ways of a grid keep their own parameters when both have the same count and spacing now:
/// changing the second pair moves the second way alone.
#[test]
fn a_square_grid_keeps_the_parameters_of_each_way() {
    let mut s = crate::session();
    for (name, value, unit) in [("across", "3", "none"), ("up", "3", "none"), ("step_x", "10", "mm"), ("step_y", "10", "mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value, "unit": unit}));
    }
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 5], "direction": [0, 0, -1], "diameter": 4}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": "across", "spacing1": "step_x", "dir2": [0, 1, 0], "count2": "up", "spacing2": "step_y"}),
    );
    let (text, _) = written(&mut s, "square-grid");
    let (wide, _) = Reader::read(&text.replace("step_y = 10;", "step_y = 20;").replace("up = 3;", "up = 2;"));
    for (x, y, hole) in
        [(5.0, 5.0, true), (25.0, 5.0, true), (5.0, 25.0, true), (25.0, 25.0, true), (5.0, 15.0, false), (5.0, 45.0, false), (45.0, 5.0, false)]
    {
        assert_eq!(!wide[0]([x, y, 2.0]), hole, "at {x}, {y}\n{text}");
    }
}

/// A chosen body comes with what it reads and nothing else: the facets of the other body of its
/// step are not named, nor is a parameter only the rest of the design has. The whole design keeps
/// every parameter, and each has all it reads, a dimension's own one included.
#[test]
fn a_chosen_body_brings_only_what_it_reads() {
    let mut s = crate::session();
    // Listed before what they read.
    for name in ["side", "half", "third", "price", "secret"] {
        let comment = if name == "price" { "not for the customer" } else { "" };
        run(&mut s, "parameters.add", json!({"name": name, "expression": "10 mm", "comment": comment}));
    }
    run(&mut s, "parameters.change", json!({"changes": {"side": "half * 2", "half": "third * 1.5", "price": "secret + 1 mm"}}));
    for (name, x, length) in [("Left", 0, "side"), ("Right", 100, "20")] {
        let corner = json!([x, 0, 0]);
        run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 10, "corner": corner, "operation": "new_body", "body_name": name}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 5]], "radius": 3}));
    let (whole, reply) = written(&mut s, "both");
    let line = |text: &str, says: &str| text.find(says).unwrap_or_else(|| panic!("no `{says}` in\n{text}"));
    assert!(line(&whole, "third = 10;") < line(&whole, "half = third * 1.5;") && line(&whole, "half = ") < line(&whole, "side = half * 2;"));
    assert!(line(&whole, "secret = 10;") < line(&whole, "price = secret + 1;") && warnings(&reply).contains("Fillet1"), "{reply}");
    let (left, reply) = exported(&mut s, "left", json!({"bodies": ["Left"]}));
    assert!(left.contains("third = 10;") && !left.contains("secret") && !left.contains("customer"), "{left}");
    assert!(warnings(&reply).is_empty(), "{reply}");
    let (right, reply) = exported(&mut s, "right", json!({"bodies": ["Right"]}));
    assert!(!right.contains("third") && warnings(&reply).contains("Fillet1"), "{reply}\n{right}");
}

/// A parameter called as OpenSCAD's `cube` or as an argument is no reason to give away what it reads:
/// a chosen body brings it only when it reads it. One in a named group is written before those that
/// read it, wherever it stands in the list.
#[test]
fn a_parameter_is_read_by_its_own_name() {
    let mut s = crate::session();
    for name in ["cube", "h", "confidential", "half"] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": "5 mm"}));
    }
    run(&mut s, "parameters.group.create", json!({"name": "motor", "namespace": true}));
    run(&mut s, "parameters.add", json!({"name": "motor.width", "expression": "30 mm"}));
    run(&mut s, "parameters.change", json!({"changes": {"cube": "confidential + 1 mm", "h": "confidential * 2", "half": "motor.width / 2"}}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plain"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 4, "height": 9, "operation": "new_body", "body_name": "Pin"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "cube", "width": "half", "height": 10, "corner": [90, 0, 0], "operation": "new_body", "body_name": "Reads"}),
    );
    let (whole, _) = written(&mut s, "names");
    let at = |says: &str| whole.find(says).unwrap_or_else(|| panic!("no `{says}` in\n{whole}"));
    assert!(at("motor_width = 30;") < at("half = motor_width / 2;"), "{whole}");
    let (plain, _) = exported(&mut s, "names-plain", json!({"bodies": ["Plain", "Pin"]}));
    assert!(!plain.contains("confidential") && !plain.contains("// Parameters"), "{plain}");
    let (reads, _) = exported(&mut s, "names-reads", json!({"bodies": ["Reads"]}));
    assert!(reads.contains("cube = confidential + 1;") && reads.contains("half = motor_width / 2;") && !reads.contains("\nh = "), "{reads}");
}

/// A sheet has no inside and so no code: beside a solid it is left out and named, alone it is
/// refused.
#[test]
fn a_sheet_is_left_out_and_named() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 5}));
    run(&mut s, "surface.patch", json!({"sketch": "Sketch1", "body_name": "Leaf"}));
    let (_, reply) = written(&mut s, "sheet");
    assert_eq!(reply["skipped"], json!(["Leaf"]), "{reply}");
    let path = std::env::temp_dir().join(format!("solidcraft-openscad-{}-leaf.scad", std::process::id()));
    let refused = s.execute("file.export", &json!({"path": path.to_string_lossy(), "bodies": ["Leaf"]})).unwrap_err().to_string();
    assert!(refused.contains("no solid body") && !path.exists(), "{refused}");
}

/// A component moved without capturing the move is written where the view shows it.
#[test]
fn a_component_is_written_where_it_was_moved() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Block"]}));
    let placed = s.doc.occurrences.last().unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": placed, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": placed, "translate": [0, 70, 0], "capture": false}));
    let (text, _) = written(&mut s, "moved");
    assert!(text.contains("translate([0, 70, 0])"), "{text}");
}

/// A plate dimensioned by two parameters, with a boss and a bore drawn on planes offset by its
/// thickness: every one of them is where the design has it for other values of the three.
#[test]
fn planes_and_rectangles_follow_their_parameters() {
    let mut s = crate::session();
    for (name, value) in [("width", "80 mm"), ("depth", "50 mm"), ("thickness", "8 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "width"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "depth"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": "thickness"}));
    let circle = |s: &mut Session, plane: Value, radius: f64| {
        run(s, "sketch.create", plane);
        run(s, "sketch.circle.center", json!({"center": [40, 25], "radius": radius}));
    };
    circle(&mut s, json!({"plane": "XY", "offset": "thickness"}), 12.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 14, "operation": "join"}));
    circle(&mut s, json!({"plane": "XY", "offset": "thickness + 14 mm"}), 6.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch3", "distance": "thickness + 14 mm", "direction": "negative", "operation": "cut"}));
    let (text, reply) = written(&mut s, "plate");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    for says in ["translate([40, 25, thickness])", "translate([40, 25, -0.01])", "cylinder(h = thickness + 14 + 0.02, r = 6);"] {
        assert!(text.contains(says), "no `{says}` in\n{text}");
    }
    follows(&mut s, &text, &[("thickness", "8", "5")]);
    follows(&mut s, &text.replace("\nthickness = 8;", "\nthickness = 5;"), &[("width", "80", "100"), ("depth", "50", "60")]);
}

/// Holes at a dimensioned pitch, one as large as the other by a constraint, a rectangle about the
/// origin on an offset construction plane, and a revolve on an offset plane follow; a triangle whose
/// height is no multiple of its base keeps its numbers, for half of it following would be another shape.
#[test]
fn a_sketch_follows_its_dimensions_or_stays_numbers() {
    let mut s = crate::session();
    for (name, value) in [("gap", "30 mm"), ("bore", "6 mm"), ("up", "20 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"corner": [-50, -50, 0], "length": 100, "width": 100, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 20], "diameter": 6}));
    run(&mut s, "sketch.circle.center", json!({"center": [-10, 20], "diameter": 6}));
    run(&mut s, "sketch.constraint.equal", json!({"a": "c1", "b": "c2"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": "bore"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c2.center"], "type": "horizontal", "value": "gap"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "origin"], "type": "horizontal", "value": 20}));
    for circle in ["c1.center", "c2.center"] {
        run(&mut s, "sketch.dimension", json!({"entities": [circle, "origin"], "type": "vertical", "value": "up"}));
    }
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 10, "operation": "cut"}));
    let (text, _) = written(&mut s, "pitch");
    follows(&mut s, &text, &[("gap", "30", "45"), ("bore", "6", "14"), ("up", "20", "12")]);

    let mut s = crate::session();
    for (name, value) in [("wide", "40 mm"), ("deep", "20 mm"), ("up", "6 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "up", "name": "Shelf"}));
    run(&mut s, "sketch.create", json!({"plane": "Shelf"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "wide"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l4"], "value": "deep"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": "up"}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [60, 5], [70, 5], [70, 0]], "closed": true}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch2", "axis": "l1", "angle": "90 deg", "operation": "new_body"}));
    let (text, reply) = written(&mut s, "centred");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    follows(&mut s, &text, &[("wide", "40", "30"), ("deep", "20", "44"), ("up", "6", "17")]);

    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 23.094010767585033]], "closed": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l2"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "long"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l3"], "type": "angle", "value": "30 deg"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    let (text, _) = written(&mut s, "slope");
    assert!(text.contains("[0, 0], [40, 0], [40, 23.094010768]"), "{text}");
}

/// A width stays a number where its parameter turns a side too, read by the angle itself, by the dimension's own
/// name or through another parameter: at 45 degrees the height is as large as the width, and at no other width.
/// So does a width whose parameter also sets a slanted side, which the corner bends with.
#[test]
fn a_length_whose_parameter_sets_more_than_it_stays_a_number() {
    let turned = |width: &str| format!("45 deg + ({width} / 1 mm - 40) * 1 deg");
    for angle in [Some(turned("wide")), Some("tilt".to_string()), None] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "wide", "expression": "40 mm"}));
        run(&mut s, "parameters.add", json!({"name": "tilt", "expression": turned("wide")}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 40]], "closed": true}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
        run(&mut s, "sketch.constraint.vertical", json!({"line": "l2"}));
        let width = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "wide"}));
        let angle = angle.unwrap_or_else(|| turned(width["param"].as_str().unwrap()));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l3"], "type": "angle", "value": angle}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
        let (text, _) = written(&mut s, "turned");
        assert!(text.contains("[0, 0], [40, 0], [40, 40]"), "the angle is {angle}:\n{text}");
        // Written again after a change, the file has the corners of the design there, at 49 degrees.
        run(&mut s, "parameters.change", json!({"name": "wide", "expression": "44 mm"}));
        let (text, _) = written(&mut s, "turned further");
        assert!(text.contains("[0, 0], [44, 0], [44, 50.6"), "the angle is {angle}:\n{text}");
    }

    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [70, 40]], "closed": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "wide"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "wide + 10 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2.start", "l2.end"], "type": "horizontal", "value": 30}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    let (text, _) = written(&mut s, "slanted");
    assert!(text.contains("[0, 0], [40, 0], [70, 40]"), "{text}");
    run(&mut s, "parameters.change", json!({"name": "wide", "expression": "44 mm"}));
    let (text, _) = written(&mut s, "slanted further");
    assert!(text.contains("[0, 0], [44, 0], [74, 44.8"), "{text}");
}

/// The bore of a ring is as large as a circle beside it by a constraint: it follows that circle's
/// dimension, though the ring's outer circle has the same middle, and the outer one its own.
#[test]
fn a_bore_follows_the_circle_it_is_equal_to_inside_its_ring() {
    let mut s = crate::session();
    for (name, value) in [("bore", "12 mm"), ("ring", "24 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for (center, diameter) in [([20, 20], 24), ([20, 20], 12), ([-20, 20], 12)] {
        run(&mut s, "sketch.circle.center", json!({"center": center, "diameter": diameter}));
    }
    run(&mut s, "sketch.constraint.equal", json!({"a": "c2", "b": "c3"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": "ring"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c3"], "value": "bore"}));
    for circle in ["c1.center", "c3.center"] {
        for way in ["horizontal", "vertical"] {
            run(&mut s, "sketch.dimension", json!({"entities": [circle, "origin"], "type": way, "value": 20}));
        }
    }
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    let (text, reply) = written(&mut s, "ring and pin");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    follows(&mut s, &text, &[("bore", "12", "16"), ("ring", "24", "30")]);
}

/// Through All goes on through the plate when the sketch's plane moves by a parameter: down from a
/// plane above, up from one below, both ways from one inside, and both ways also where the plane
/// moves into the plate and one way alone would have done before.
#[test]
fn a_cut_through_all_reaches_the_body_from_a_plane_that_moves() {
    for (at, far, extent) in [
        ("20", "50", json!({"direction": "negative"})),
        ("-20", "-50", json!({"direction": "positive"})),
        ("5", "50", json!({"direction": "symmetric"})),
        ("20", "5", json!({"direction": "symmetric"})),
        ("-20", "5", json!({"through_all2": true})),
        ("5", "-40", json!({"through_all2": true})),
    ] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "lift", "expression": format!("{at} mm")}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "lift"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 6}));
        let mut cut = json!({"sketch": "Sketch1", "through_all": true, "operation": "cut"});
        for (key, value) in extent.as_object().unwrap() {
            cut[key.as_str()] = value.clone();
        }
        run(&mut s, "solid.extrude", cut);
        let (text, reply) = written(&mut s, "through all");
        assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
        follows(&mut s, &text, &[("lift", at, far)]);
    }
}

/// Through All on one side and a distance on the other: each keeps its own way and length. From a
/// plane outside the plate the side with the distance cuts nothing, and the plane may move in later.
#[test]
fn a_cut_through_all_keeps_the_distance_of_its_other_side() {
    for (at, far, side, wider, extent) in [
        ("-20", "5", "15", "4", json!({"through_all": true, "distance2": "side"})),
        ("20", "5", "15", "4", json!({"through_all": true, "distance2": "side", "direction": "negative"})),
        ("5", "8", "3", "6", json!({"through_all": true, "distance2": "side"})),
        ("20", "5", "3", "4", json!({"through_all2": true, "distance": "side"})),
        ("-20", "5", "3", "4", json!({"through_all2": true, "distance": "side", "direction": "negative"})),
        ("-20", "5", "3", "4", json!({"through_all2": true, "distance": "-side"})),
        // Past nought the first side goes the other way, and the one through all turns round with it.
        ("5", "5", "3", "-3", json!({"through_all2": true, "distance": "side"})),
        ("5", "5", "-3", "3", json!({"through_all2": true, "distance": "side"})),
        ("5", "5", "3", "-3", json!({"through_all2": true, "distance": "side", "direction": "negative"})),
        ("5", "5", "-3", "3", json!({"through_all2": true, "distance": "side", "direction": "negative"})),
    ] {
        let mut s = crate::session();
        for (name, value) in [("lift", at), ("side", side)] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": format!("{value} mm")}));
        }
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "lift"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 6}));
        let mut cut = json!({"sketch": "Sketch1", "operation": "cut"});
        for (key, value) in extent.as_object().unwrap() {
            cut[key.as_str()] = value.clone();
        }
        run(&mut s, "solid.extrude", cut);
        let (text, reply) = written(&mut s, "one side through all");
        assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{extent}: {reply}\n{text}");
        follows(&mut s, &text, &[("lift", at, far), ("side", side, wider)]);
    }
    // With a taper the design drafts each side from the sketch, which no one cone is: facets, and said so.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -20}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 6}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "through_all": true, "distance2": 15, "taper": "5 deg", "operation": "cut"}));
    let (text, reply) = written(&mut s, "one side tapered");
    assert!(text.contains("polyhedron") && !warnings(&reply).is_empty(), "{reply}\n{text}");
}

/// A tapered cut is one cone only where its other side stays nought. A second side that is nought now
/// and set by a parameter is drawn from facets, and said so: a cone from its end would open the hole
/// wider as that side grows, where the design keeps the sketch's radius at the sketch.
#[test]
fn a_tapered_cut_whose_other_side_may_open_is_not_one_cone() {
    for (side, cone) in [(json!("side"), false), (json!("0 mm"), true)] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "side", "expression": "0 mm"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 6}));
        let cut = json!({"sketch": "Sketch1", "through_all": true, "distance2": side, "taper": "5 deg", "operation": "cut"});
        run(&mut s, "solid.extrude", cut);
        let (text, reply) = written(&mut s, "other side of nought");
        assert_eq!((!text.contains("polyhedron"), warnings(&reply).is_empty()), (cone, cone), "{reply}\n{text}");
        // 2 mm above the sketch the radius is 6 + 2 * tan 5° = 6.17 mm, also with 4 mm on the other
        // side; a cone from the end of that side has 6.52 mm there.
        let changed = text.replace("\nside = 0;", "\nside = 4;");
        assert_ne!(changed, text, "{text}");
        let sides = [6.0, 6.35].map(|r| Reader::read(&changed).0[0]([20.0 + r, 15.0, 2.0]));
        assert_eq!(sides, [false, true], "{changed}");
        follows(&mut s, &text, &[("side", "0", "4")]);
    }
}

/// Holes placed by expressions, and the grid of their copies, go with the plate's thickness and with
/// their distance from its edges.
#[test]
fn a_hole_follows_the_expressions_of_its_place() {
    let mut s = crate::session();
    for (name, value) in [("width", "60 mm"), ("thick", "10 mm"), ("edge", "8 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": "width", "width": 40, "height": "thick"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": ["edge", "edge", "thick"], "direction": [0, 0, -1], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": "thick / 2"}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": "width - 2 * edge", "dir2": [0, 1, 0], "count2": 2, "spacing2": "40 mm - 2 * edge"}),
    );
    let (text, reply) = written(&mut s, "corners");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    follows(&mut s, &text, &[("thick", "10", "16"), ("edge", "8", "12"), ("width", "60", "75")]);
}

/// A hole placed by the last of three parameters, each set by the one before, stays on the face of a
/// plate as thick as the first: what a variable follows is looked up through all it names.
#[test]
fn a_hole_follows_the_plate_through_a_chain_of_parameters() {
    let mut s = crate::session();
    for (name, value) in [("thick", "10 mm"), ("middle", "thick"), ("top", "middle")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": "thick"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, "top"], "direction": [0, 0, -1], "diameter": 6, "depth": 4}));
    let (text, reply) = written(&mut s, "chain");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    follows(&mut s, &text, &[("thick", "10", "16")]);
}

/// The long side of a flat wedge hardly moves when its height of 0.04 mm grows by a quarter, but it
/// does when it grows to 10 mm: the height stays a number, for a corner that follows half of what
/// it says would leave the slope longer than its dimension.
#[test]
fn a_flat_wedge_does_not_follow_the_height_it_bends_with() {
    let mut s = crate::session();
    for (name, value) in [("slope", "1000 mm"), ("thin", "0.04 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [999.9999992, 0], [999.9999992, 0.04]], "closed": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l2"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "value": "slope"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "thin"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
    let (text, _) = exported(&mut s, "wedge", json!({}));
    let outline = text.split("polygon(").nth(1).unwrap_or_else(|| panic!("no outline in\n{text}")).split(");").next().unwrap();
    assert!(outline.contains("0.04") && !outline.contains("thin"), "{text}");
}

/// A cutting tool stands out of the body on each side where the cut comes out of it, so that no skin
/// is left there and the preview is clean, and nowhere else: the floor of a pocket stays where it
/// is, also when it is the copy of a hole that goes through.
#[test]
fn a_cut_stands_out_only_where_it_leaves_the_body() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 5, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    let shaft = json!({"sketch": "Sketch1", "distance": 5, "direction": "negative", "operation": "cut", "name": "Shaft"});
    run(&mut s, "solid.extrude", shaft);
    let (text, _) = written(&mut s, "through");
    assert!(text.contains("cube([30 + 0.01, 20 + 0.02, 5 + 0.01]);"), "open on four sides, not towards the block\n{text}");
    assert!(text.contains("cylinder(h = 5 + 0.02, r = 3);"), "{text}");
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Shaft"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40}));
    let (text, _) = written(&mut s, "blind");
    let (shapes, _) = Reader::read(&text);
    assert!(shapes[0]([50.0, 10.0, 4.995]) && !shapes[0]([50.0, 10.0, 5.005]), "the floor under the copy\n{text}");
    assert!(shapes[0]([30.005, 10.0, 2.0]) && shapes[0]([10.0, 3.0, 5.005]), "the walls the cut box leaves\n{text}");
}

/// A cone that cuts, drawn with a taper or as a cone, stands out of the body along its slope: the hole
/// has the same edge on the body as in the design, there and at other values. The floor of a blind one
/// and a tip stay where they are.
#[test]
fn a_tapered_cut_stands_out_along_its_slope() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 20, "height": "thick"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "thick"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
    let through = json!({"sketch": "Sketch1", "distance": "thick", "direction": "negative", "taper": "-8 deg", "operation": "cut"});
    run(&mut s, "solid.extrude", through);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "thick"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 4}));
    let blind = json!({"sketch": "Sketch2", "distance": 5, "direction": "negative", "taper": "-20 deg", "operation": "cut"});
    run(&mut s, "solid.extrude", blind);
    run(&mut s, "solid.cone", json!({"base": [50, 10, 0], "radius": 6, "top_radius": 2, "height": "thick", "operation": "cut"}));
    run(&mut s, "solid.cone", json!({"base": [70, 10, 0], "radius": 5, "height": "thick", "operation": "cut"}));
    let (text, reply) = written(&mut s, "cones");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    assert!(text.contains("cylinder(h = 5 + 0.01, r1 = ") && text.matches("cylinder(h = thick + ").count() == 3, "{text}");
    let (shapes, _) = Reader::read(&text);
    // The edge of each hole on the plate, a thousandth of a millimetre into it.
    for (x, z, radius) in [(10.0, 9.999, 4.0), (30.0, 9.999, 4.0), (50.0, 0.001, 6.0), (50.0, 9.999, 2.0), (70.0, 0.001, 5.0)] {
        let sides = [-0.001, 0.001].map(|by| shapes[0]([x + radius + by, 10.0, z]));
        assert_eq!(sides, [false, true], "the edge at x = {x}, z = {z}\n{text}");
    }
    assert!(shapes[0]([30.0, 10.0, 4.995]) && !shapes[0]([30.0, 10.0, 5.005]), "the floor of the blind one\n{text}");
    follows(&mut s, &text, &[("thick", "10", "16")]);
}

/// A cut that comes out of the body on two sides leaves what lies only past the edge between them:
/// the tip of an arm 0.002 mm away from both, which either side alone does not reach.
#[test]
fn a_cut_leaves_the_tip_past_the_edge_of_two_open_sides() {
    let mut s = crate::session();
    let block = |s: &mut Session, corner: Value, size: [f64; 3], operation: &str| {
        let mut p = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2]});
        if !operation.is_empty() {
            p["operation"] = json!(operation);
        }
        run(s, "solid.box", p);
    };
    block(&mut s, json!([0, 0, 0]), [20.0, 20.0, 10.0], "");
    block(&mut s, json!([-5, 4, 0]), [5.0, 12.0, 3.0], "join");
    block(&mut s, json!([-5, 5, 3]), [3.0, 10.0, 12.0], "join");
    block(&mut s, json!([-2, 6, 10.002]), [1.998, 8.0, 4.0], "join");
    block(&mut s, json!([0, 0, 5]), [10.0, 20.0, 5.0], "cut");
    let (text, reply) = written(&mut s, "arm");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    let (shapes, _) = Reader::read(&text);
    assert!(shapes[0]([-0.004, 10.0, 10.005]), "the tip of the arm\n{text}");
    assert!(!shapes[0]([0.5, 10.0, 7.0]), "the cut itself\n{text}");
}

/// A cone that cuts keeps cutting when a parameter brings one of its radii to nought: the end that
/// stands out of the body has none left there, where a radius below nought would draw nothing. Its
/// radius halfway and near the tip is the one worked out by hand, to 0.02 mm.
#[test]
fn a_cone_that_cuts_may_come_to_a_tip() {
    let mut s = crate::session();
    for (name, value) in [("tip", "2 mm"), ("mouth", "3 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10}));
    run(&mut s, "solid.cone", json!({"base": [15, 10, 0], "radius": 7, "top_radius": "tip", "height": 10, "operation": "cut"}));
    run(&mut s, "solid.cone", json!({"base": [40, 10, 0], "radius": "mouth", "top_radius": 8, "height": 10, "operation": "cut"}));
    let (text, reply) = written(&mut s, "tips");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    let (tips, _) = Reader::read(&text.replace("tip = 2;", "tip = 0;").replace("mouth = 3;", "mouth = 0;"));
    for (x, z, radius) in [(15.0, 0.01, 6.993), (15.0, 5.0, 3.5), (15.0, 9.0, 0.7), (40.0, 1.0, 0.8), (40.0, 5.0, 4.0), (40.0, 9.99, 7.992)] {
        let sides = [-0.02, 0.02].map(|by| tips[0]([x + radius + by, 10.0, z]));
        assert_eq!(sides, [false, true], "the radius at x = {x}, z = {z}\n{text}");
    }
}

/// A shallow cone keeps its slope when a parameter brings either radius to nought: the end goes on no
/// farther than to the tip, or the cone would be 0.2 mm wider all the way (20 mm in 1 mm of height).
#[test]
fn a_shallow_cone_keeps_its_slope_down_to_a_tip() {
    let mut s = crate::session();
    for name in ["tip", "mouth"] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": "2 mm"}));
    }
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 1}));
    run(&mut s, "solid.cone", json!({"base": [25, 25, 0], "radius": 20, "top_radius": "tip", "height": 1, "operation": "cut"}));
    run(&mut s, "solid.cone", json!({"base": [75, 25, 0], "radius": "mouth", "top_radius": 20, "height": 1, "operation": "cut"}));
    let (text, reply) = written(&mut s, "shallow");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    let (tips, _) = Reader::read(&text.replace("tip = 2;", "tip = 0;").replace("mouth = 2;", "mouth = 0;"));
    for (x, z, radius) in [(25.0, 0.01, 19.8), (25.0, 0.5, 10.0), (25.0, 0.99, 0.2), (75.0, 0.01, 0.2), (75.0, 0.5, 10.0), (75.0, 0.99, 19.8)] {
        let sides = [-0.02, 0.02].map(|by| tips[0]([x + radius + by, 25.0, z]));
        assert_eq!(sides, [false, true], "the radius at x = {x}, z = {z}\n{text}");
    }
}

/// A blind cut that leaves half a thousandth of a millimetre keeps it: the floor is nearer to the
/// cut's end than the end would stand out. A cylinder and a box, from below.
#[test]
fn the_thinnest_floor_of_a_blind_cut_stays() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [15, 15, 0], "radius": 5, "height": 9.9995, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [35, 10, 0], "length": 10, "width": 10, "height": 9.9995, "operation": "cut"}));
    let (text, reply) = written(&mut s, "thin floor");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    let (shapes, _) = Reader::read(&text);
    for x in [15.0, 40.0] {
        assert!(shapes[0]([x, 15.0, 9.99975]) && !shapes[0]([x, 15.0, 9.999]), "the floor at x = {x}\n{text}");
        assert!(!shapes[0]([x, 15.0, 0.0]), "open below at x = {x}\n{text}");
    }
}

/// A hole's depth counts from the face it enters: what moves its place along the hole alone leaves it
/// on that face, while across the hole the place follows. A depth counted from the place itself goes
/// with it, and a hole square to a slope moves along that slope.
#[test]
fn a_hole_stays_on_its_face_when_its_place_alone_leaves_it() {
    let mut s = crate::session();
    for (name, value) in [("x", "10 mm"), ("z", "10 mm"), ("above", "14 mm"), ("u", "20 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    let hole = |s: &mut Session, position: Value, direction: Value, depth: f64, from: &str| {
        let mut p = json!({"position": position, "direction": direction, "diameter": 9, "depth": depth});
        if !from.is_empty() {
            p["measure_from"] = json!(from);
        }
        run(s, "solid.hole", p);
    };
    let down = json!([0, 0, -1]);
    run(&mut s, "solid.box", json!({"length": 80, "width": 20, "height": 10, "body_name": "Plate"}));
    hole(&mut s, json!(["x", 10, "z"]), down.clone(), 4.0, "");
    hole(&mut s, json!(["x + 20 mm", 10, "above"]), down.clone(), 5.0, "");
    hole(&mut s, json!([60, 10, "z"]), down, 8.0, "position");
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 20, "operation": "new_body"}));
    hole(&mut s, json!(["u", "0.75 * u", 50]), json!([3, -4, 0]), 4.0, "");
    let (text, reply) = written(&mut s, "places");
    assert!(!text.contains("polyhedron") && warnings(&reply).is_empty(), "{reply}\n{text}");
    follows(&mut s, &text, &[("z", "10", "13"), ("x", "10", "14"), ("above", "14", "18"), ("u", "20", "28")]);
}

/// Facets follow no parameter, so a hole drilled into them from their face stays there as well.
#[test]
fn a_hole_in_facets_stays_on_their_face() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "thick"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 3}));
    run(&mut s, "solid.hole", json!({"position": [20, 10, "thick"], "direction": [0, 0, -1], "diameter": 8, "depth": 4}));
    let (text, _) = written(&mut s, "facets");
    assert_eq!(text.matches("thick = 10;").count(), 1, "{text}");
    let (thicker, _) = Reader::read(&text.replace("thick = 10;", "thick = 16;"));
    assert!(!thicker[0]([20.0, 10.0, 8.0]) && thicker[0]([20.0, 10.0, 5.0]) && thicker[0]([35.0, 10.0, 8.0]), "{text}");
}

/// Half a turn is the same placement both ways round. With a third copy the pattern goes on the way
/// the design turns it: by the sign of its angle, by which side it lies on and by whether it is reversed.
#[test]
fn a_half_turn_goes_on_the_way_the_pattern_turns() {
    for (angle, reversed, alignment) in [
        ("180 deg", false, "right"),
        ("180 deg", true, "right"),
        ("-180 deg", false, "right"),
        ("-180 deg", true, "right"),
        ("180 deg", false, "left"),
        ("-180 deg", true, "left"),
    ] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 5, "body_name": "Disc", "operation": "new_body"}));
        run(&mut s, "solid.hole", json!({"position": [28, 0, 5], "direction": [0, 0, -1], "diameter": 12, "name": "Drill"}));
        let pattern = json!({"features": ["Drill"], "axis": "Z", "count": "n", "angle": angle, "reversed": reversed, "alignment": alignment});
        run(&mut s, "solid.pattern.circular", pattern);
        let (text, _) = written(&mut s, "half turn");
        assert_eq!(text.matches("n = 2;").count(), 1, "{text}");
        run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
        let more = text.replace("n = 2;", "n = 3;");
        draws(&mut s, &Reader::read(&more).0, &format!("{angle}, reversed: {reversed}, {alignment}\n{more}"));
    }
}

/// Centred copies go to both sides by turns, which one loop does not say: two of them keep their count
/// as a number, in a row and round an axis, so that no third is drawn where the design has none.
#[test]
fn centred_copies_keep_their_count() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    run(&mut s, "parameters.add", json!({"name": "step", "expression": "14 mm"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-40, -40, 0]}));
    run(&mut s, "solid.hole", json!({"position": [-10, -30, 5], "direction": [0, 0, -1], "diameter": 9, "name": "Row"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": "n", "spacing1": "step", "alignment": "center"}),
    );
    run(&mut s, "solid.hole", json!({"position": [20, 0, 5], "direction": [0, 0, -1], "diameter": 9, "name": "Round"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Round"], "axis": "Z", "count": "n", "angle": "90 deg", "alignment": "center"}));
    let (text, _) = written(&mut s, "centred copies");
    let (more, _) = Reader::read(&text.replace("n = 2;", "n = 4;").replace("step = 14;", "step = 18;"));
    for (x, y, hole) in [(-10.0, -30.0, true), (8.0, -30.0, true), (26.0, -30.0, false), (20.0, 0.0, true), (0.0, 20.0, true), (-20.0, 0.0, false)] {
        assert_eq!(!more[0]([x, y, 2.0]), hole, "at {x}, {y}\n{text}");
    }
}
