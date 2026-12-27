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
            while let Some(d) = chars.next_if(|d| d.is_ascii_alphanumeric() || "_.".contains(*d)) {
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
}

impl Reader {
    /// Reads the file: the shapes it draws, one a statement at the top.
    fn read(text: &str) -> (Vec<Holds>, Scope) {
        let mut r = Reader { words: words(text), modules: BTreeMap::new() };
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
            // A range `[a : b]`, or a list.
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
                let to = self.expr(&mut at, scope).num();
                (0..).map(|k| from + f64::from(k)).take_while(|v| *v <= to).map(Val::Num).collect()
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
        while ["*", "/"].contains(&self.words[*i].as_str()) {
            let over = self.words[*i] == "/";
            *i += 1;
            let b = self.atom(i, scope).num();
            a = Val::Num(if over { a.num() / b } else { a.num() * b });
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
                Val::Num(match (w, a.as_slice()) {
                    ("tan", [a]) => a.to_radians().det_tan(),
                    ("sqrt", [a]) => a.sqrt(),
                    ("floor", [a]) => a.floor(),
                    ("max", [a, b]) => a.max(*b),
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

/// The design written out: the text and the reply. Each body the world shows is one statement, in
/// order, and holds the points of a grid through its box that the body holds.
fn written(s: &mut Session, name: &str) -> (String, Value) {
    let folder = std::env::temp_dir().join(format!("solidcraft-openscad-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.scad"));
    let reply = run(s, "file.export", json!({"path": path.to_string_lossy()}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let (shapes, _) = Reader::read(&text);
    let world = s.world_state().unwrap();
    assert_eq!(shapes.len(), world.bodies.len(), "{text}");
    for (body, holds) in world.bodies.iter().zip(&shapes) {
        let b = body.body.exact_bounds().unwrap();
        let points = cad_geom::csg::spread(b.min, b.max, 17);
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
    (text, reply)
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
    for says in ["for (i = [1 : 5 - 1]) rotate(a = i * (360 / 5), v = [0, 0, 1])", "rotate_extrude(angle = 120)", "square([8, 4]);"] {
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
