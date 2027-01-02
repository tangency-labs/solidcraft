//! A design written as OpenSCAD code (#14193): its parameters as variables, a module for each
//! step that shapes a body, and the bodies where the design has them.
//!
//! Each step is written the way it was modelled (a plate as `cube`, a hole as the cylinder it
//! takes away) and kept beside a solid that says which points lie in it ([`Solid`]). That solid is
//! then asked about points on both sides of the body's faces and spread through its box, and has
//! to answer as the body does. After a step that only changes a body, the faces that are new and
//! the places of the tools and of the faces that went or came are asked: the rest was compared before, and
//! asking for all of it again after each step made the export slower than the evaluation. A step that OpenSCAD has no word for (a fillet, a loft), or whose
//! code does not answer the same, is written as the body's facets, and [`ScadFile::left_out`]
//! names it: what is written is never a guess.
//!
//! No outside sources: the design follows this evaluator and the language's published manual.

use std::collections::BTreeSet;
use std::f64::consts::TAU;
use std::fmt::Write as _;

use cad_geom::csg::{self, Facets, Solid};
use cad_geom::ring::Ring;
use cad_values::Seg2;
use solidcraft_sketch::PatternAlignment;

use super::*;
use crate::expr::scad::{FUNCTIONS, Scad, number, translated};
use crate::{Direction, HoleKind, Operation, PatternKind};

/// How far off a face its two test points lie (mm), at most.
const ASIDE: f64 = 0.02;
/// Faces of a body tested at most, evenly picked, and test points through its box a side.
const FACES_TESTED: usize = 400;
const SPREAD: u32 = 9;
/// Test points through the whole box a side after a step that only changes the body, and in the
/// places it changes, all of them together.
const SPREAD_AGAIN: u32 = 3;
const SPREAD_CHANGED: usize = 125;
/// A body's own answers for this many points times faces, at most, through its box.
const POINTS_BY_FACES: usize = 100_000;
/// Points the body is asked about at once where the code and a face's direction disagree.
const ASKED_AT_ONCE: usize = 16;
/// Joins and cuts by turns nest the solid the code is compared with. Past this many in each other
/// the body's facets stand for it, which end the nesting before the stack does.
const DEEPEST: usize = 64;
/// How far a cutting tool stands out of the body, so that no skin is left over the cut and the
/// preview does not flicker where the two faces lie in one plane.
const PROUD: f64 = 0.01;
/// Nearer the end of a tool than this, a face of the body lies in the end's own plane. Just past
/// what the kernel grows a face's box by, so that a floor of half a thousandth of a millimetre
/// under a blind cut is still seen and stays.
const FLUSH: f64 = 0.000_05;
/// Dimensions of a sketch tried, at most: each takes two solves of the sketch.
const DIMENSIONS_TRIED: usize = 48;

/// The ends that may stand out, by [`PROUD`].
fn standing_out(ends: [bool; 2]) -> [Option<Scad>; 2] {
    ends.map(|may| may.then(|| PROUD.into()))
}

/// A design in OpenSCAD's language.
#[derive(Clone, Debug, Default)]
pub struct ScadFile {
    pub text: String,
    /// The bodies written.
    pub bodies: usize,
    /// The steps written as facets, in the timeline's order.
    pub left_out: Vec<ScadLeftOut>,
    /// The bodies asked for that are not solids (sheets), which have no code.
    pub skipped: Vec<String>,
    /// How many points the kernel was asked about, the most of what an export costs.
    pub asked: usize,
    /// How many solids held each other at most in what the bodies were compared with.
    pub deepest: usize,
}

/// A step written as facets: the feature and the body it gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScadLeftOut {
    pub feature: String,
    pub body: String,
}

/// Code and the solid it makes.
#[derive(Clone, Debug)]
struct Shape {
    code: String,
    solid: Arc<Solid>,
    /// For a cutting tool that stands out of the body: itself without that, and the places it
    /// stands out into, which hold no material. A pattern may bring it where they do.
    flush: Option<Arc<(Shape, Vec<[Vec3; 2]>)>>,
}

/// A coordinate of a sketch: a number, and dimensions of the sketch each some halves of times.
#[derive(Clone, Debug, PartialEq)]
struct Coordinate {
    constant: f64,
    halves: Vec<f64>,
}

/// Where the corners and circles of a profile stand by the sketch's dimensions.
#[derive(Default)]
struct Places {
    dimensions: Vec<Scad>,
    /// Each corner or middle, by its coordinates, and the radius of a circle.
    points: Vec<(Vec2, [Coordinate; 3])>,
}

impl Places {
    fn at(&self, p: Vec2) -> Option<&[Coordinate; 3]> {
        self.points.iter().find(|(q, _)| csg::same_spot(*q, p, 1e-9)).map(|(_, says)| says)
    }

    fn says(&self, c: &Coordinate) -> Scad {
        self.dimensions.iter().zip(&c.halves).filter(|(_, halves)| **halves != 0.0).fold(Scad::Number(c.constant), |sum, (d, halves)| {
            let part = d.clone().times(halves.abs()).over(2.0);
            let part = if halves.abs() == 2.0 { d.clone() } else { part };
            if *halves > 0.0 { sum.plus(part) } else { sum.less(part) }
        })
    }

    /// The point's two coordinates, as numbers where it stands by no dimension.
    fn point(&self, p: Vec2) -> [Scad; 2] {
        match self.at(p) {
            Some([x, y, _]) => [self.says(x), self.says(y)],
            None => [p.x.into(), p.y.into()],
        }
    }

    /// The radius of the circle this large about `middle`, where it follows a dimension: another
    /// circle may have the same middle.
    fn radius(&self, middle: Vec2, r: f64) -> Option<Scad> {
        let about = self.points.iter().filter(|(q, _)| csg::same_spot(*q, middle, 1e-9));
        about.map(|(_, [.., says])| self.says(says)).find(|says| says.follows() && (says.value() - r).abs() < 1e-7)
    }

    /// A rectangle's low corner and sides, while its corners stay square to each other whatever the
    /// dimensions are.
    fn rectangle(&self, ring: &[Vec2], low: Vec2) -> Option<[[Scad; 2]; 2]> {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let corners: Vec<(Vec2, &[Coordinate; 3])> = ring.iter().map(|p| Some((*p, self.at(*p)?))).collect::<Option<_>>()?;
        let (mut at, mut sides) = (Vec::new(), Vec::new());
        for (k, floor) in [low.x, low.y].into_iter().enumerate() {
            let of = |upper: bool| {
                let mut all = corners.iter().filter(|(p, _)| near([p.x, p.y][k], floor) != upper).map(|(_, says)| &says[k]);
                let first = all.next()?;
                all.all(|c| c == first).then_some(first)
            };
            let (from, to) = (of(false)?, of(true)?);
            at.push(self.says(from));
            sides.push(self.says(&to.less(from)));
        }
        Some([at.try_into().ok()?, sides.try_into().ok()?])
    }
}

impl Coordinate {
    fn less(&self, other: &Coordinate) -> Coordinate {
        Coordinate { constant: settled(self.constant - other.constant), halves: self.halves.iter().zip(&other.halves).map(|(a, b)| a - b).collect() }
    }
}

/// By which part of itself a dimension is changed to see what it moves: `part` of it, and a
/// millimetre at the least. A small one changed by a quarter bends a slope too little to tell it
/// from a straight move, and a larger value would put the corner elsewhere.
fn step_of(part: f64, dimension: f64) -> f64 {
    part.max(1.0 / dimension.abs())
}

/// A number without the last digits a solve leaves.
fn settled(v: f64) -> f64 {
    (v * 1e9).round() / 1e9
}

struct Module {
    name: String,
    comment: String,
    code: String,
}

/// What a feature does to the bodies, as far as it can be written.
#[derive(Clone, Default)]
struct Step {
    /// Tools joined to a body, cut from it or crossed with it, one operation after another.
    tools: Vec<(Operation, Vec<Shape>)>,
    /// Bodies it copies or moves, where it puts them.
    copies: Vec<Shape>,
}

struct Writer<'a> {
    doc: &'a Document,
    /// What a bare number is in this design.
    bare: expr::Defaults,
    /// The parameters: their values and what stands for them.
    known: BTreeMap<String, (Value, Scad)>,
    /// The parameters as the design has them: the expression of each name.
    written: BTreeMap<&'a str, &'a str>,
    /// The place of each variable in the file, and of those that its line names. What those name in turn
    /// is looked up where it is asked for: kept for each, a long chain would take its square in memory.
    variables: BTreeMap<String, usize>,
    named: Vec<Vec<usize>>,
    /// The parameters each module of code reads, through all it names, by their places in the file. A
    /// module of facets reads none: it follows nothing.
    reads: BTreeMap<String, BTreeSet<usize>>,
    modules: Vec<Module>,
    /// Modules of facets, which go to the end of the file.
    facets: Vec<Module>,
    names: BTreeSet<String>,
    /// Each body as last written: its content's key and its shape.
    now: BTreeMap<String, (u64, Shape)>,
    /// The boxes of each such body's faces, when the kernel gives them.
    faces: BTreeMap<String, BTreeSet<Box3>>,
    /// What stands for a body when the facets are left out: its last step written as code.
    plain: BTreeMap<String, String>,
    /// The bodies the step at hand changes, with the boxes of the faces it leaves them.
    changing: Vec<(String, Option<Vec<Box3>>)>,
    /// The tools of each feature written, for the patterns that repeat it.
    made: BTreeMap<u64, Step>,
    /// The steps written as facets, each with the module that draws them.
    left_out: Vec<(String, ScadLeftOut)>,
    asked: usize,
    deepest: usize,
}

/// The bodies of `model` (`only` these, by their names in the world; all when empty) as OpenSCAD
/// code, placed as `doc` has its components. The whole design is written with every parameter of
/// the user's; chosen bodies with those they read, so that a part given away tells nothing of the
/// rest.
pub fn write_openscad(doc: &Document, model: &Model, only: &[String]) -> Result<ScadFile> {
    let mut writer = Writer {
        doc,
        bare: expr::Defaults { len: doc.evaluation_values().get(DESIGN_LEN).map_or(1.0, |v| v.v), ..expr::Defaults::default() },
        known: BTreeMap::new(),
        written: doc.params.iter().map(|p| (p.name.as_str(), p.expr.as_str())).collect(),
        variables: BTreeMap::new(),
        named: Vec::new(),
        reads: BTreeMap::new(),
        modules: Vec::new(),
        facets: Vec::new(),
        names: BTreeSet::new(),
        now: BTreeMap::new(),
        faces: BTreeMap::new(),
        plain: BTreeMap::new(),
        changing: Vec::new(),
        made: BTreeMap::new(),
        left_out: Vec::new(),
        asked: 0,
        deepest: 0,
    };
    let variables = writer.parameters()?;
    let defs = doc.param_defs();
    for (i, f) in doc.features.iter().enumerate() {
        let Some(result) = model.result(f.id).filter(|r| !r.skipped && r.error.is_none()) else { continue };
        go_on()?;
        let before = model.state_before(f.id);
        writer.step(f, || evaluation_values_for_state(doc, i, &before, &defs, &doc.driven_params()).0, &before, &result.state)?;
    }
    writer.file(&model.state(), only, &variables)
}

/// The export goes on, unless it was cancelled.
fn go_on() -> Result<()> {
    if crate::progress::cancelled() {
        return Err(DocError::Kernel(kernel::KernelError::Stopped("export: cancelled".into())));
    }
    Ok(())
}

/// The ways to write what `regions` give: drawn together, then each of them alone, for regions
/// apart from each other make a body each. `shapes` are the likeliest ways for the regions it is
/// given, always in one order.
fn apart(regions: &[Region2], shapes: impl Fn(&[Region2]) -> Vec<Shape>) -> Vec<Vec<Shape>> {
    let mut out: Vec<Vec<Shape>> = shapes(regions).into_iter().map(|s| vec![s]).collect();
    if regions.len() > 1 {
        let each: Vec<Vec<Shape>> = regions.chunks(1).map(shapes).collect();
        let ways = each.iter().map(Vec::len).min().unwrap_or(0);
        out.extend((0..ways).filter_map(|way| each.iter().map(|all| all.get(way).cloned()).collect::<Option<Vec<Shape>>>()));
    }
    out
}

/// `text` with every line two spaces in.
fn inner(text: &str) -> String {
    text.lines().map(|l| format!("  {l}\n")).collect::<String>().trim_end().to_string()
}

/// `head { … }` round these.
fn group(head: &str, children: &[&str]) -> String {
    let mut out = format!("{head}() {{\n");
    for child in children {
        let _ = writeln!(out, "{}", inner(child));
    }
    out.push('}');
    out
}

fn list(parts: &[Scad]) -> String {
    let parts: Vec<String> = parts.iter().map(Scad::to_string).collect();
    format!("[{}]", parts.join(", "))
}

fn numbers(parts: &[f64]) -> String {
    let parts: Vec<String> = parts.iter().map(|v| number(*v)).collect();
    format!("[{}]", parts.join(", "))
}

/// Lines of at most eight entries, two spaces in.
fn wrapped(entries: &[String]) -> String {
    let lines: Vec<String> = entries.chunks(8).map(|row| format!("  {}", row.join(", "))).collect();
    lines.join(",\n")
}

fn moved(by: [f64; 3]) -> crate::Mat {
    let mut m = crate::IDENTITY;
    let [x, y, z] = by;
    m[3] = [x, y, z, 1.0];
    m
}

fn values([x, y, z]: &[Scad; 3]) -> [f64; 3] {
    [x.value(), y.value(), z.value()]
}

fn coordinates(p: Vec3) -> [Scad; 3] {
    [p.x.into(), p.y.into(), p.z.into()]
}

fn nought() -> [Scad; 3] {
    coordinates(Vec3::ZERO)
}

/// Whether a move by this is none, whatever the parameters are.
fn stands(by: &[Scad; 3]) -> bool {
    !by.iter().any(|v| v.follows() || v.value() != 0.0)
}

/// The code of a move in the plane of a sketch, none where it stays.
fn moved_flat([x, y]: &[Scad; 2]) -> String {
    let by = [x.clone(), y.clone()];
    if stands(&[x.clone(), y.clone(), 0.0.into()]) { String::new() } else { format!("translate({}) ", list(&by)) }
}

/// The code of a turn by `turn` about the line along `axis` through `there`.
fn about(there: &[Scad; 3], axis: Vec3, turn: &Scad) -> String {
    let turn = format!("rotate(a = {turn}, v = {})", numbers(&[axis.x, axis.y, axis.z]));
    if stands(there) {
        return turn;
    }
    let back = there.clone().map(Scad::negated);
    format!("translate({}) {turn} translate({})", list(there), list(&back))
}

/// A pattern, with the line a circular one turns about as the model has it now.
type Layout<'p> = (&'p PatternKind, Option<Vec3>);

/// The count of a loop over the copies. Centred copies go to both sides by turns, which one loop does
/// not say, so theirs stays a number.
fn looped(count: Scad, side: PatternAlignment) -> Scad {
    if side == PatternAlignment::Center { count.value().into() } else { count }
}

/// Copies at equal steps, one way or two, as code: how the loop over them runs, and what places
/// the one that many steps along each way.
struct Repeat<'a> {
    range: String,
    head: Box<dyn Fn([Scad; 2]) -> String + 'a>,
    /// Of each copy, how many steps it is along each way.
    steps: Vec<[usize; 2]>,
    /// Whether the place of a copy follows a parameter.
    follows: bool,
}

impl Repeat<'_> {
    fn every(&self) -> String {
        format!("{} {}", self.range, (self.head)(["i", "j"].map(|n| Scad::Variable(n.into(), 1.0))))
    }
}

/// A name OpenSCAD takes for `text`.
fn identifier(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '_' };
        if !(c == '_' && out.ends_with('_')) {
            out.push(c);
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) { format!("p_{out}") } else { out.to_string() }
}

/// The names a piece of code reads, each with whether it is called (a module or a function) or is a
/// variable: `cube` in `cube(r = 2)` is no variable, and `r` there is the name of an argument.
fn names(code: &str) -> impl Iterator<Item = (&str, bool)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut rest = code;
    std::iter::from_fn(move || {
        loop {
            let (_, from) = rest.split_at(rest.find(word)?);
            let (name, after) = from.split_at(from.find(|c| !word(c)).unwrap_or(from.len()));
            rest = after;
            let next = after.trim_start();
            let assigned = next.starts_with('=') && !next.starts_with("==");
            if name.starts_with(|c: char| c.is_ascii_alphabetic()) && !assigned {
                return Some((name, next.starts_with('(')));
            }
        }
    })
}

impl Shape {
    fn new(code: String, solid: Solid) -> Shape {
        Shape { code, solid: Arc::new(solid), flush: None }
    }

    /// Moved to `at` after the turn (or mirroring) of `turn`.
    fn placed(&self, at: &[Scad; 3], turn: &crate::Mat) -> Option<Shape> {
        let [x, y, z, _] = turn;
        let turn = [*x, *y, *z, [0.0, 0.0, 0.0, 1.0]];
        let back = crate::mat_inverse(&crate::mat_mul(&moved(values(at)), &turn))?;
        let mut head = String::new();
        if !stands(at) {
            let _ = write!(head, "translate({}) ", list(at));
        }
        if !csg::same_placement(&turn, &crate::IDENTITY) {
            match csg::quarter_turns(&turn) {
                Some(turns) => {
                    let _ = write!(head, "rotate({}) ", numbers(&turns.map(|t| f64::from(t) * 90.0)));
                }
                None => {
                    let row = |i: usize| numbers(&[x, y, z].map(|c| c.get(i).copied().unwrap_or(0.0)));
                    let _ = write!(head, "multmatrix([{}, {}, {}]) ", row(0), row(1), row(2));
                }
            }
        }
        let code = if head.is_empty() { self.code.clone() } else { format!("{}\n{}", head.trim_end(), inner(&self.code)) };
        Some(Shape { code, solid: Solid::placed(back, self.solid.clone()), flush: None })
    }

    /// Placed by `m`, which `head` says in code.
    fn under(&self, head: &str, m: &crate::Mat) -> Option<Shape> {
        Some(Shape { code: format!("{head}\n{}", inner(&self.code)), solid: self.at(m)?.solid, flush: None })
    }

    fn at(&self, m: &crate::Mat) -> Option<Shape> {
        let [_, _, _, [x, y, z, _]] = *m;
        self.placed(&[x.into(), y.into(), z.into()], m)
    }

    fn of(head: &str, parts: &[Shape], solid: fn(Vec<Arc<Solid>>) -> Solid) -> Shape {
        match parts {
            [only] => only.clone(),
            _ => {
                let codes: Vec<&str> = parts.iter().map(|p| p.code.as_str()).collect();
                Shape::new(group(head, &codes), solid(parts.iter().map(|p| p.solid.clone()).collect()))
            }
        }
    }
    fn union(parts: &[Shape]) -> Shape {
        Shape::of("union", parts, Solid::joined)
    }

    /// It with these tools.
    fn with(&self, operation: Operation, tools: &[Shape]) -> Shape {
        let mut parts = vec![self.clone()];
        match operation {
            Operation::Cut => {
                parts.extend_from_slice(tools);
                Shape::of("difference", &parts, Solid::cut)
            }
            Operation::Intersect => {
                parts.push(Shape::union(tools));
                Shape::of("intersection", &parts, Solid::Intersection)
            }
            Operation::Join | Operation::NewBody => {
                parts.extend_from_slice(tools);
                Shape::union(&parts)
            }
        }
    }

    /// A cylinder or a cone along Z from `from`, `height` high.
    fn round([bottom, top]: [Scad; 2], from: Scad, height: Scad) -> Option<Shape> {
        let [r1, r2, h] = [&bottom, &top, &height].map(Scad::value);
        if !(r1 >= 0.0 && r2 >= 0.0 && r1 + r2 > 0.0 && h > 0.0) {
            return None;
        }
        let code = if bottom == top {
            format!("cylinder(h = {height}, r = {bottom});")
        } else {
            format!("cylinder(h = {height}, r1 = {bottom}, r2 = {top});")
        };
        Shape::new(code, Solid::Cone { bottom: r1, top: r2, height: h }).placed(&[0.0.into(), 0.0.into(), from], &crate::IDENTITY)
    }
}

/// A closed outline drawn in 2D: its code and its points.
struct Outline {
    code: String,
    ring: Vec<Vec2>,
    /// Its middle and radius, for a whole circle.
    circle: Option<([Scad; 2], Scad)>,
}

/// Whether an extrude takes its solid away.
fn extrude_cuts(f: &Feature) -> bool {
    feature_operation(f) == Some(Operation::Cut)
}

/// The middle and the radius of a loop that is one whole circle.
fn whole_circle(l: &Loop2) -> Option<(Vec2, f64)> {
    let arc = |s: &Seg2| match *s {
        Seg2::Arc { center, radius, sweep, .. } => Some((center, radius, sweep)),
        _ => None,
    };
    csg::whole_circle(l.segs.iter().map(arc).collect::<Option<Vec<_>>>()?)
}

/// Those of the lengths `names` whose parameters set nothing else in the sketch: nothing that reads `others`, and no
/// length that is not among them. `behind` holds the parameters behind each length of the sketch.
fn alone<'n>(mut names: BTreeSet<&'n String>, behind: &BTreeMap<&'n String, BTreeSet<String>>, others: &BTreeSet<String>) -> BTreeSet<&'n String> {
    let mut others = others.clone();
    others.extend(behind.iter().filter(|(name, _)| !names.contains(*name)).flat_map(|(_, reads)| reads.iter().cloned()));
    loop {
        let shared: Vec<&String> = names.iter().copied().filter(|name| behind.get(name).is_some_and(|reads| !reads.is_disjoint(&others))).collect();
        if shared.is_empty() {
            return names;
        }
        for name in shared {
            names.remove(name);
            others.extend(behind.get(name).into_iter().flatten().cloned());
        }
    }
}

impl Writer<'_> {
    /// The names that these expressions read, directly or through the parameters they name.
    fn read_by<'e>(&self, expressions: impl IntoIterator<Item = &'e str>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut next: Vec<String> = expressions.into_iter().flat_map(expr::references).collect();
        while let Some(name) = next.pop() {
            let more = self.written.get(name.as_str()).map(|e| expr::references(e)).unwrap_or_default();
            if found.insert(name) {
                next.extend(more);
            }
        }
        found
    }

    /// The parameters as assignments, each after those it reads, with the names in it. Each
    /// expression is searched for names once, and each parameter written once.
    fn parameters(&mut self) -> Result<Vec<(String, String)>> {
        let vals = self.doc.evaluation_values();
        let params: Vec<(&crate::Param, Value, Kind)> = self
            .doc
            .params
            .iter()
            .filter_map(|p| {
                let value = *vals.get(&p.name)?;
                let kind @ (Kind::Length | Kind::Angle | Kind::Unitless) = value.kind()? else { return None };
                Some((p, value, kind))
            })
            .collect();
        let at: BTreeMap<&str, usize> = params.iter().enumerate().map(|(i, (p, ..))| (p.name.as_str(), i)).collect();
        let mut readers: Vec<Vec<usize>> = vec![Vec::new(); params.len()];
        let mut waits: Vec<usize> = Vec::with_capacity(params.len());
        for (i, (p, ..)) in params.iter().enumerate() {
            go_on()?;
            let reads: BTreeSet<usize> = expr::references(&p.expr).iter().filter_map(|w| at.get(w.as_str()).copied()).filter(|j| *j != i).collect();
            waits.push(reads.len());
            for j in reads {
                readers[j].push(i);
            }
        }
        let mut ready: BTreeSet<usize> = (0..params.len()).filter(|i| waits[*i] == 0).collect();
        let mut order = Vec::with_capacity(params.len());
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &reader in &readers[i] {
                waits[reader] -= 1;
                if waits[reader] == 0 {
                    ready.insert(reader);
                }
            }
        }
        // Two that read each other have no value; should two still wait here, they are numbers.
        order.extend((0..params.len()).filter(|i| waits[*i] > 0));
        let mut taken: BTreeSet<String> = [
            "module", "function", "if", "else", "for", "let", "each", "true", "false", "undef", "use", "include", "assert", "echo", "PI", "facets",
            "i", "j", "m",
        ]
        .into_iter()
        .chain(FUNCTIONS.iter().map(|(name, _)| *name))
        .map(String::from)
        .collect();
        let mut out = Vec::with_capacity(params.len());
        for i in order {
            go_on()?;
            let (p, value, kind) = params[i];
            let says = self.expression(&p.expr, kind, value.v);
            let mut name = identifier(&p.name);
            while !taken.insert(name.clone()) {
                name.push('_');
            }
            let comment = p.comment.lines().next().filter(|c| !c.trim().is_empty()).map(|c| format!("  // {}", c.trim())).unwrap_or_default();
            let says_so = says.to_string();
            let named: BTreeSet<usize> = names(&says_so).filter(|(_, called)| !called).filter_map(|(w, _)| self.variables.get(w).copied()).collect();
            self.named.push(named.into_iter().collect());
            self.variables.insert(name.clone(), out.len());
            out.push((name.clone(), format!("{name} = {says};{comment}")));
            self.known.insert(p.name.clone(), (value, Scad::Variable(name, says.value())));
        }
        Ok(out)
    }

    /// `e`, whose value is `value` (millimetres, radians or a number).
    fn expression(&self, e: &str, kind: Kind, value: f64) -> Scad {
        translated(e, (kind, value), self.bare, &|name| self.known.get(name).cloned())
    }
    fn read(&self, vals: &BTreeMap<String, Value>, e: &str, kind: Kind) -> Result<Scad> {
        Ok(self.expression(e, kind, val(vals, e, kind)?))
    }
    fn length(&self, vals: &BTreeMap<String, Value>, e: &str) -> Result<Scad> {
        self.read(vals, e, Kind::Length)
    }
    fn point(&self, vals: &BTreeMap<String, Value>, [x, y, z]: &crate::PointExpr) -> Result<[Scad; 3]> {
        Ok([self.length(vals, x)?, self.length(vals, y)?, self.length(vals, z)?])
    }
    /// The point `at`, by the expressions it was placed with where they still say so.
    fn stays(&self, vals: &BTreeMap<String, Value>, e: &crate::PointExpr, at: Vec3) -> [Scad; 3] {
        let says = self.point(vals, e).unwrap_or_else(|_| nought());
        let same = values(&says).iter().zip([at.x, at.y, at.z]).all(|(a, b)| (a - b).abs() < 1e-9);
        if same { says } else { coordinates(at) }
    }

    /// The parameters that this code follows, through all it names.
    fn behind(&self, code: &str) -> BTreeSet<usize> {
        let mut found: BTreeSet<usize> = BTreeSet::new();
        let mut next: Vec<usize> = Vec::new();
        for (w, called) in names(code).collect::<BTreeSet<_>>() {
            if called {
                found.extend(self.reads.get(w).into_iter().flatten());
            } else {
                next.extend(self.variables.get(w));
            }
        }
        while let Some(at) = next.pop() {
            if found.insert(at) {
                next.extend(self.named.get(at).into_iter().flatten());
            }
        }
        found
    }

    /// Where a hole along `dir` starts, `at` now. Its depths count from the face it enters, wherever
    /// along the hole its place is given. So the coordinate along it is written by its expression only
    /// when the bodies read a parameter of it too, as the thickness of a plate: else the face stays,
    /// and the hole with it.
    fn entry(&self, vals: &BTreeMap<String, Value>, e: &crate::PointExpr, at: Vec3, dir: Vec3) -> [Scad; 3] {
        let along = [dir.x, dir.y, dir.z].map(|d| d.abs() > 1e-9);
        // A slanted hole keeps its line only when all three go together.
        if along.iter().filter(|a| **a).count() != 1 {
            return self.stays(vals, e, at);
        }
        let says = self.point(vals, e).unwrap_or_else(|_| nought());
        let bodies: BTreeSet<usize> =
            self.changing.iter().filter_map(|(name, _)| self.now.get(name)).flat_map(|(_, body)| self.behind(&body.code)).collect();
        let mut out = coordinates(at);
        for ((now, says), along) in out.iter_mut().zip(says).zip(along) {
            let goes = !along || !self.behind(&says.to_string()).is_disjoint(&bodies);
            if goes && (says.value() - now.value()).abs() < 1e-9 {
                *now = says;
            }
        }
        out
    }

    fn module_name(&mut self, wanted: &str) -> String {
        let base = identifier(wanted);
        let mut name = base.clone();
        let mut n = 2;
        while !self.names.insert(name.clone()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        name
    }

    /// Writes what feature `f` made of each body it changed.
    fn step(&mut self, f: &Feature, vals: impl FnOnce() -> BTreeMap<String, Value>, before: &ModelState, after: &ModelState) -> Result<()> {
        let changed: Vec<&ModelBody> = after.bodies.iter().filter(|b| self.now.get(&b.name).is_none_or(|(key, _)| *key != b.key)).collect();
        // Bodies taken into others by a join, before they are forgotten.
        let gone: Vec<Shape> =
            before.bodies.iter().filter(|b| after.body(&b.name).is_none()).filter_map(|b| self.now.get(&b.name)).map(|(_, s)| s.clone()).collect();
        self.changing = changed.iter().map(|b| (b.name.clone(), b.body.face_boxes().map(|all| all.iter().map(box3).collect()))).collect();
        let ways = if changed.is_empty() { Vec::new() } else { self.ways(f, &vals(), before) };
        // A copy or a moved body is not made from the one of its name.
        let again = ways.iter().all(|way| way.copies.is_empty());
        for (k, body) in changed.into_iter().enumerate() {
            go_on()?;
            // Only solids have an inside to write.
            if body.sheet {
                self.now.remove(&body.name);
                self.faces.remove(&body.name);
                continue;
            }
            // The same content under another name.
            if let Some(other) = before.bodies.iter().find(|b| b.key == body.key)
                && let Some((_, shape)) = self.now.get(&other.name).cloned()
            {
                self.now.insert(body.name.clone(), (body.key, shape));
                if let Some(faces) = self.faces.get(&other.name).cloned() {
                    self.faces.insert(body.name.clone(), faces);
                }
                continue;
            }
            let was = before.body(&body.name).and_then(|b| self.now.get(&b.name)).map(|(_, s)| s.clone());
            let boxes = self.changing.get_mut(k).and_then(|(_, boxes)| boxes.take());
            let faces: Option<BTreeSet<Box3>> = boxes.as_ref().map(|all| all.iter().copied().collect());
            let old = self.faces.remove(&body.name).filter(|_| was.is_some() && again);
            let found = if ways.is_empty() {
                None
            } else {
                Test::of(&body.body, boxes.as_deref().zip(old.as_ref()))?.first(&ways, was.as_ref(), &gone, &mut self.asked)?
            };
            if let Some(faces) = faces {
                self.faces.insert(body.name.clone(), faces);
            }
            let name = self.module_name(&format!("{}_{}", body.name, f.name));
            let comment = f.name.clone();
            let shape = match found {
                Some((shape, way)) => {
                    self.made.entry(f.id).or_insert_with(|| way.clone());
                    self.reads.insert(name.clone(), self.behind(&shape.code));
                    self.modules.push(Module { name: name.clone(), comment, code: shape.code });
                    self.plain.insert(body.name.clone(), name.clone());
                    let depth = shape.solid.depth();
                    self.deepest = self.deepest.max(depth);
                    if depth > DEEPEST { facets(&body.body)?.1 } else { shape.solid }
                }
                None => {
                    self.left_out.push((name.clone(), ScadLeftOut { feature: f.name.clone(), body: body.name.clone() }));
                    let (code, solid) = facets(&body.body)?;
                    let mesh = self.module_name(&format!("{name}_facets"));
                    self.facets.push(Module { name: mesh.clone(), comment: comment.clone(), code });
                    let otherwise = self.plain.get(&body.name).map(|p| format!("\nelse {p}();")).unwrap_or_default();
                    let code = format!("if (facets) {mesh}();{otherwise}");
                    self.modules.push(Module { name: name.clone(), comment: format!("{comment}: no OpenSCAD code for it, so its facets"), code });
                    solid
                }
            };
            self.now.insert(body.name.clone(), (body.key, Shape { code: format!("{name}();"), solid: shape, flush: None }));
        }
        self.now.retain(|name, _| after.body(name).is_some());
        self.faces.retain(|name, _| after.body(name).is_some());
        Ok(())
    }

    /// The ways to write what `f` does, the likeliest first. None for a feature that can't be.
    fn ways(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Vec<Step> {
        let operation = feature_operation(f).unwrap_or(Operation::Cut);
        let tools = |tools: Vec<Shape>| Step { tools: vec![(operation, tools)], copies: Vec::new() };
        let found = match &f.kind {
            FeatureKind::Extrude { .. } => self.extrude(f, vals, st).map(|all| all.into_iter().map(tools).collect()),
            FeatureKind::Revolve { .. } => self.revolve(f, vals, st).map(|all| all.into_iter().map(tools).collect()),
            FeatureKind::Hole { .. } => self.hole(f, vals, st).map(|t| vec![tools(t)]),
            FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. } => self.repeated(f, vals, st).map(|s| vec![s]),
            FeatureKind::Move { .. } => self.shifted(f, vals, st).map(|copies| vec![Step { tools: Vec::new(), copies }]),
            // A tool grown by a clearance is another shape than the body it is made of.
            FeatureKind::Combine { offset: Some(e), .. } if !val(vals, e, Kind::Length).is_ok_and(|v| v == 0.0) => Ok(Vec::new()),
            FeatureKind::Combine { tools: names, operation, .. } => {
                let shapes = names.iter().filter_map(|n| self.now.get(n.trim())).map(|(_, s)| s.clone()).collect();
                Ok(vec![Step { tools: vec![(*operation, shapes)], copies: Vec::new() }])
            }
            _ => self.primitive(f, vals, st).map(|t| t.map(|t| tools(vec![t])).into_iter().collect()),
        };
        // What can't be read here was still evaluated: the body's facets are written.
        found.unwrap_or_default()
    }

    fn primitive(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Option<Shape>> {
        let cuts = feature_operation(f) == Some(Operation::Cut);
        let upright = |axis: &crate::DirExpr| -> Result<(Vec3, Option<crate::Mat>)> {
            let axis = super::direction(vals, axis, "axis")?;
            Ok((axis, csg::axis_frame(Vec3::ZERO, axis)))
        };
        Ok(match &f.kind {
            FeatureKind::Box { corner, length, width, height, centred, turn, .. } => {
                let sides = [self.length(vals, length)?, self.length(vals, width)?, self.length(vals, height)?];
                let size = values(&sides);
                if cuts && !centred {
                    return Ok(self.block(&sides, &self.point(vals, corner)?, turn.as_ref().unwrap_or(&crate::IDENTITY)));
                }
                let mut shape = Shape::new(format!("cube({}{});", list(&sides), if *centred { ", center = true" } else { "" }), Solid::Block(size));
                if *centred {
                    shape.solid = Solid::placed(moved(size.map(|v| v * 0.5)), shape.solid);
                }
                shape.placed(&self.point(vals, corner)?, turn.as_ref().unwrap_or(&crate::IDENTITY))
            }
            FeatureKind::Cylinder { base, axis, radius, height, .. } => {
                let (axis, turn) = upright(axis)?;
                let r = self.length(vals, radius)?;
                let at = self.stays(vals, base, cylinder_base(vals, st, f, base, axis)?);
                let Some(turn) = turn else { return Ok(None) };
                let place = crate::mat_mul(&moved(values(&at)), &turn);
                let across = [Vec2::new(-r.value(), -r.value()), Vec2::new(r.value(), r.value())];
                let make = |from: Scad, height: Scad, _| Shape::round([r.clone(), r.clone()], from, height).and_then(|s| s.placed(&at, &turn));
                self.standing(standing_out([cuts; 2]), (&0.0.into(), &self.length(vals, height)?), across, &place, &make)
            }
            FeatureKind::Cone { base, axis, radius, top_radius, height, .. } => {
                let (axis, turn) = upright(axis)?;
                let radii = [self.length(vals, radius)?, self.length(vals, top_radius)?];
                let at = self.stays(vals, base, cylinder_base(vals, st, f, base, axis)?);
                let height = self.length(vals, height)?;
                let Some(turn) = turn else { return Ok(None) };
                let place = crate::mat_mul(&moved(values(&at)), &turn);
                let steep = (radii[1].clone().less(radii[0].clone()).over(height.clone()), true);
                let there = |s: Shape, from: Scad| s.placed(&[0.0.into(), 0.0.into(), from], &crate::IDENTITY).and_then(|s| s.placed(&at, &turn));
                self.cone([cuts; 2], (&0.0.into(), &height), (&radii, &steep), [0.0; 2], &place, &there)
            }
            FeatureKind::Sphere { center, radius, .. } => {
                let r = self.length(vals, radius)?;
                Shape::new(format!("sphere(r = {r});"), Solid::Ball(r.value())).placed(&self.point(vals, center)?, &crate::IDENTITY)
            }
            FeatureKind::Torus { center, major, minor, .. } => {
                let (major, minor) = (self.length(vals, major)?, self.length(vals, minor)?);
                let circle = Seg2::Arc { center: Vec2::new(major.value(), 0.0), radius: minor.value(), start: 0.0, sweep: TAU };
                let mut ring = cad_geom::sketch::seg_polyline(&circle, ASIDE / 8.0);
                ring.pop();
                let code = format!("rotate_extrude()\n  translate([{major}, 0]) circle(r = {minor});");
                Shape::new(code, Solid::Turned(vec![Ring::new(ring)], TAU)).placed(&self.point(vals, center)?, &crate::IDENTITY)
            }
            _ => None,
        })
    }

    /// Whether the step at hand leaves no material in this box: no face of a body it changes
    /// reaches into it, so that it lies in or out as a whole, and it lies out.
    fn open(&self, place: [Vec3; 2]) -> bool {
        let middle = csg::middle(place);
        self.changing.iter().all(|(name, faces)| {
            faces.as_ref().is_some_and(|all| !all.iter().any(|b| csg::boxes_overlap(corners(*b), place)))
                && self.now.get(name).is_none_or(|(_, body)| !body.solid.contains(middle))
        })
    }

    /// A tool that stands on its sketch from `from`, `height` high, made by `make` and placed by
    /// `place`, `across` being the box round it there. Each of its `ends` that may stand out by a
    /// length does where the cut comes out of the body, `make` being told whether by [`PROUD`].
    fn standing(
        &self,
        ends: [Option<Scad>; 2],
        (from, height): (&Scad, &Scad),
        [low, high]: [Vec2; 2],
        place: &crate::Mat,
        make: &dyn Fn(Scad, Scad, [f64; 2]) -> Option<Shape>,
    ) -> Option<Shape> {
        let flush = make(from.clone(), height.clone(), [0.0; 2])?;
        let (bottom, top) = (from.value(), from.value() + height.value());
        let beyond = [(bottom - PROUD, bottom - FLUSH), (top + FLUSH, top + PROUD)];
        let [below, above] = [0, 1].map(|k: usize| {
            let (a, b) = beyond[k];
            let there = csg::box_at(place, [[low.x, low.y, a], [high.x, high.y, b]]);
            (ends[k].is_some() && self.open(there)).then_some(there)
        });
        let by = [below, above].map(|there| if there.is_some() { PROUD } else { 0.0 });
        let out: Vec<[Vec3; 2]> = below.into_iter().chain(above).collect();
        if out.is_empty() {
            return Some(flush);
        }
        let [low, high] = ends;
        let (low, high) = (low.filter(|_| below.is_some()), high.filter(|_| above.is_some()));
        let from = low.iter().fold(from.clone(), |from, by| from.less(by.clone()));
        let longer = match (low, high) {
            (Some(Scad::Number(a)), Some(Scad::Number(b))) => height.clone().plus(a + b),
            (low, high) => low.into_iter().chain(high).fold(height.clone(), Scad::plus),
        };
        let proud = make(from, longer, by)?;
        Some(Shape { flush: Some(Arc::new((flush, out))), ..proud })
    }

    /// A cone about `middle` that cuts, with its radii at the lower and the upper end. For each
    /// millimetre up (or down, where the flag is false) it is wider by `steep`. An end that stands
    /// out goes on along the slope, so that the cone leaves the body where it did, and no farther than
    /// to the tip, which another value may bring nearer than [`PROUD`]. A tip has no way on and stays.
    fn cone(
        &self,
        ends: [bool; 2],
        (from, height): (&Scad, &Scad),
        (radii, (steep, up)): (&[Scad; 2], &(Scad, bool)),
        middle: [f64; 2],
        place: &crate::Mat,
        there: &dyn Fn(Shape, Scad) -> Option<Shape>,
    ) -> Option<Shape> {
        let [bottom, top] = radii;
        let on = |r: &Scad, by: f64, wider: bool| {
            if by == 0.0 {
                return r.clone();
            }
            let more = Scad::from(by).times(steep.clone());
            let r = if wider { r.clone().plus(more) } else { r.clone().less(more) };
            // OpenSCAD draws nothing for a radius below nought, which another value may give.
            if r.follows() { Scad::call("max", vec![0.0.into(), r]) } else { r }
        };
        let reach = [on(bottom, PROUD, !up), on(top, PROUD, *up)].map(|r| r.value());
        // Up to the tip where that is nearer: the slope stays the design's.
        let by = |r: &Scad, wider: bool| -> Scad {
            let narrows = if wider { steep.clone().negated() } else { steep.clone() };
            if !on(r, PROUD, wider).follows() {
                return PROUD.into();
            }
            Scad::call("min", vec![PROUD.into(), r.clone().over(Scad::call("max", vec![narrows, 1e-9.into()]))])
        };
        let may = [ends[0] && reach[0] > 0.0, ends[1] && reach[1] > 0.0];
        let ends = [may[0].then(|| by(bottom, !up)), may[1].then(|| by(top, *up))];
        let widest = reach.into_iter().fold(bottom.value().max(top.value()), f64::max);
        let make = |from: Scad, height: Scad, [below, above]: [f64; 2]| {
            Shape::round([on(bottom, below, !up), on(top, above, *up)], 0.0.into(), height).and_then(|s| there(s, from))
        };
        self.standing(ends, (from, height), csg::circle_box(middle, widest), place, &make)
    }

    /// A box that cuts, standing out a little on each side where the cut comes out of the body.
    fn block(&self, sides: &[Scad; 3], corner: &[Scad; 3], turn: &crate::Mat) -> Option<Shape> {
        let make =
            |corner: &[Scad; 3], sides: &[Scad; 3]| Shape::new(format!("cube({});", list(sides)), Solid::Block(values(sides))).placed(corner, turn);
        let flush = make(corner, sides)?;
        let place = crate::mat_mul(&moved(values(corner)), turn);
        let size = values(sides);
        let (mut from, mut long, mut out) = (nought(), sides.clone(), Vec::new());
        // The box as far as it stands out by now: the next side is asked about over all of it, so
        // that the edge where two sides stand out is looked at too.
        let (mut least, mut most) = ([0.0; 3], size);
        for k in 0..3 {
            for (upper, [a, b]) in [(false, [-PROUD, -FLUSH]), (true, [size[k] + FLUSH, size[k] + PROUD])] {
                let (mut low, mut high) = (least, most);
                (low[k], high[k]) = (a, b);
                let there = csg::box_at(&place, [low, high]);
                if self.open(there) {
                    out.push(there);
                    long[k] = sides[k].clone().plus(if long[k] == sides[k] { PROUD } else { 2.0 * PROUD });
                    if upper {
                        most[k] = b;
                    } else {
                        least[k] = a;
                        from[k] = Scad::Number(-PROUD);
                    }
                }
            }
        }
        if out.is_empty() {
            return Some(flush);
        }
        let upright = csg::same_placement(turn, &crate::IDENTITY);
        let proud = if upright {
            let at = [0, 1, 2].map(|k| if from[k].value() == 0.0 { corner[k].clone() } else { corner[k].clone().less(PROUD) });
            make(&at, &long)?
        } else {
            let own = Shape::new(format!("cube({});", list(&long)), Solid::Block(values(&long))).placed(&from, &crate::IDENTITY)?;
            own.placed(corner, turn)?
        };
        Some(Shape { flush: Some(Arc::new((flush, out))), ..proud })
    }

    /// How far a sketch plane lies along its normal from one that stays where it is, whatever the
    /// parameters are. `None` where nothing says so, such as on a face of the model.
    fn raised(&self, vals: &BTreeMap<String, Value>, plane: &crate::PlaneRef, deep: usize) -> Option<Scad> {
        use crate::PlaneRef::{Construction, Custom, Flipped, Offset, Origin, Placed};
        if deep > DEEPEST {
            return None;
        }
        match plane {
            Origin { .. } | Custom { .. } => Some(0.0.into()),
            Placed { origin, .. } => self.point(vals, origin).ok().filter(|at| !at.iter().any(Scad::follows)).map(|_| 0.0.into()),
            Offset { base, distance } => Some(self.raised(vals, base, deep + 1)?.plus(self.length(vals, distance).ok()?)),
            Flipped { base, .. } => self.raised(vals, base, deep + 1).map(Scad::negated),
            Construction { feature, .. } => match &self.doc.feature(feature.0)?.kind {
                FeatureKind::ConstructionPlane { plane } => self.raised(vals, plane, deep + 1),
                _ => None,
            },
            _ => None,
        }
    }

    /// The height of a sketch's plane where it follows a parameter.
    fn height(&self, vals: &BTreeMap<String, Value>, sketch: u64) -> Option<Scad> {
        let FeatureKind::Sketch { plane, .. } = &self.doc.feature(sketch)?.kind else { return None };
        self.raised(vals, plane, 0).filter(Scad::follows)
    }

    /// Where the corners and circles of these profiles stand by the sketch's dimensions. The sketch
    /// is solved again with each dimension changed: one is written only where every corner moves
    /// by halves of it, up and down alike, and where all of them changed together give what is
    /// written. Everything stays a number in a sketch with other curves, with corners the
    /// dimensions leave free, or with geometry projected from the model, which moves by itself.
    fn places(&self, vals: &BTreeMap<String, Value>, ss: &SolvedSketch, regions: &[Region2]) -> Result<Places> {
        let sketch = &ss.sketch;
        if sketch.links.iter().any(|l| !matches!(l.source, solidcraft_sketch::LinkSource::Origin)) {
            return Ok(Places::default());
        }
        // Each corner or middle: the points of the sketch there, and the circle round it.
        let mut marks: Vec<(Vec2, Vec<usize>, Option<usize>)> = Vec::new();
        for l in regions.iter().flat_map(Region2::loops) {
            let round = whole_circle(l);
            let corners = match round {
                Some((c, _)) => vec![c],
                None => {
                    let corner = |s: &Seg2| if let Seg2::Line { a, .. } = s { Some(*a) } else { None };
                    let Some(all) = l.segs.iter().map(corner).collect::<Option<Vec<Vec2>>>() else { return Ok(Places::default()) };
                    all
                }
            };
            for at in corners {
                let here = |p: Vec2| csg::same_spot(p, at, 1e-9);
                let points: Vec<usize> = sketch.points.iter().enumerate().filter(|(_, p)| here(p.pos)).map(|(i, _)| i).collect();
                let circle = round.and_then(|(_, r)| {
                    sketch
                        .curves
                        .iter()
                        .position(|c| matches!(c.kind, CurveKind::Circle { c, r: own } if points.contains(&c) && (own - r).abs() < 1e-9))
                });
                let settled = points.iter().all(|i| ss.report.point_determined.get(*i) == Some(&true));
                if points.is_empty() || !settled || round.is_some() && circle.is_none() {
                    return Ok(Places::default());
                }
                marks.push((at, points, circle));
            }
        }
        // A trial changes one length alone. Where its parameter also sets something that no trial changes (an angle, a
        // point, a pattern), more moves with the parameter than the trial shows, so that length stays a number.
        let lengths = sketch.constraints.iter().filter(|c| !c.driven && !c.kind.is_angle()).filter_map(|c| c.param.as_ref());
        let behind: BTreeMap<&String, BTreeSet<String>> = lengths.clone().map(|name| (name, self.read_by([name.as_str()]))).collect();
        let angles = sketch.constraints.iter().filter(|c| !c.driven && c.kind.is_angle()).filter_map(|c| c.param.as_deref());
        let points = sketch.points.iter().filter_map(|p| p.exprs.as_deref()).flat_map(|e| e.list());
        let placed = points.chain(sketch.equations.iter().flat_map(|e| e.list())).map(|(_, e)| e.as_str());
        let others = self.read_by(angles.chain(placed).chain(crate::params::pattern_expressions(sketch)));
        let length = |name: &String| vals.get(name).filter(|v| v.kind() == Some(Kind::Length) && v.v.abs() > 1e-6).map(|v| v.v);
        let mut names = alone(lengths.clone().filter(|&name| self.known.contains_key(name) && length(name).is_some()).collect(), &behind, &others);
        let tried: Vec<(&String, f64)> = lengths.filter(|&name| names.remove(name)).filter_map(|name| Some((name, length(name)?))).collect();
        if tried.is_empty() || tried.len() > DIMENSIONS_TRIED {
            return Ok(Places::default());
        }
        let stored = sketch.driving_values();
        let read = |sketch: &solidcraft_sketch::Sketch| -> Option<Vec<[f64; 3]>> {
            let one = |(_, points, circle): &(Vec2, Vec<usize>, Option<usize>)| {
                let mut all = points.iter().filter_map(|i| sketch.points.get(*i)).map(|p| p.pos);
                let first = all.next()?;
                let r = match circle.and_then(|c| sketch.curves.get(c)).map(|c| &c.kind) {
                    Some(CurveKind::Circle { r, .. }) => *r,
                    _ => 0.0,
                };
                all.all(|p| csg::same_spot(p, first, 1e-7)).then_some([first.x, first.y, r])
            };
            marks.iter().map(one).collect()
        };
        // The marks with these dimensions multiplied; `None` where the sketch does not take it.
        let with = |changes: &[(&String, f64)]| -> Result<Option<Vec<[f64; 3]>>> {
            go_on()?;
            let (mut vals, mut sketch) = (vals.clone(), sketch.clone());
            for (name, by) in changes {
                if let Some(v) = vals.get_mut(*name) {
                    v.v *= by;
                }
            }
            let solved = self.doc.solve_sketch_with_analysis(&vals, &mut sketch, &stored, None, solidcraft_sketch::Analysis::StatusOnly);
            Ok(solved.ok().filter(solidcraft_sketch::SolveReport::ok).and_then(|_| read(&sketch)))
        };
        let Some(now) = read(sketch) else { return Ok(Places::default()) };
        let mut kept: Vec<(&String, f64, Vec<[f64; 3]>)> = Vec::new();
        // The lengths that corners go straight with, those that move none of them included.
        let mut straight: BTreeSet<&String> = BTreeSet::new();
        for (name, value) in tried {
            let far = step_of(0.25, value);
            let (Some(more), Some(less)) = (with(&[(name, 1.0 + far)])?, with(&[(name, 0.8)])?) else { continue };
            let halves = csg::halves_moved(&now, &more, far * value);
            let lands = |to: &[[f64; 3]], by: f64| csg::all_near(&csg::moved_by_halves(&now, &[(&halves, by * value)]), to, 1e-6);
            if lands(&more, far) && lands(&less, -0.2) {
                straight.insert(name);
                if halves.iter().flatten().any(|h| *h != 0.0) {
                    kept.push((name, value, halves));
                }
            }
        }
        // A corner that bends with a length left out bends with the parameters behind it, whatever else follows them.
        let straight = alone(straight, &behind, &others);
        kept.retain(|(name, ..)| straight.contains(name));
        // All of them larger at once, neighbours by different parts so that they don't make up for each other.
        let part = |i: usize| if i.is_multiple_of(2) { 0.1 } else { 0.2 };
        let changes: Vec<(&String, f64)> = kept.iter().enumerate().map(|(i, (name, value, _))| (*name, 1.0 + step_of(part(i), *value))).collect();
        let together = if kept.is_empty() { None } else { with(&changes)? };
        let Some(together) = together else { return Ok(Places::default()) };
        // The marks where the dimensions kept are changed by these parts of themselves.
        let at = |by: &dyn Fn(usize) -> f64| {
            let parts: Vec<(&[[f64; 3]], f64)> = kept.iter().enumerate().map(|(d, (_, value, halves))| (halves.as_slice(), value * by(d))).collect();
            csg::moved_by_halves(&now, &parts)
        };
        if !csg::all_near(&at(&|d| changes[d].1 - 1.0), &together, 1e-6) {
            return Ok(Places::default());
        }
        let points = marks.iter().zip(at(&|_| -1.0)).enumerate().map(|(i, ((mark, ..), rest))| {
            let coordinate = |k: usize| Coordinate { constant: settled(rest[k]), halves: kept.iter().map(|(.., halves)| halves[i][k]).collect() };
            (*mark, [0, 1, 2].map(coordinate))
        });
        let points = points.collect();
        Ok(Places { dimensions: kept.iter().map(|(name, value, _)| self.expression(name, Kind::Length, *value)).collect(), points })
    }

    /// The radius of a circle of the sketch, by its dimension when it has one.
    fn radius(&self, vals: &BTreeMap<String, Value>, ss: &SolvedSketch, center: Vec2, r: f64) -> Scad {
        use solidcraft_sketch::ConstraintKind::{Diameter, Radius};
        let here = |c: usize| {
            matches!(ss.sketch.curves.get(c).map(|c| &c.kind), Some(CurveKind::Circle { c, r: own }) if (own - r).abs() < 1e-9
                && ss.sketch.points.get(*c).is_some_and(|p| (p.pos.x - center.x).abs() + (p.pos.y - center.y).abs() < 1e-9))
        };
        let named = ss.sketch.constraints.iter().filter(|c| !c.driven).find_map(|k| {
            let (c, share) = match k.kind {
                Radius { c, .. } => (c, 1.0),
                Diameter { c, .. } => (c, 2.0),
                _ => return None,
            };
            let name = k.param.as_ref().filter(|_| here(c))?;
            let value = vals.get(name)?;
            Some(self.expression(name, Kind::Length, value.v).over(share))
        });
        named.filter(|n| (n.value() - r).abs() < 1e-7).unwrap_or(Scad::Number(r))
    }

    fn outline(&self, vals: &BTreeMap<String, Value>, ss: &SolvedSketch, places: &Places, l: &Loop2) -> Outline {
        let mut ring: Vec<Vec2> = Vec::new();
        for s in &l.segs {
            let mut points = cad_geom::sketch::seg_polyline(s, ASIDE / 8.0);
            points.pop();
            ring.append(&mut points);
        }
        if let Some((c, r)) = whole_circle(l) {
            // A circle as large as another by a constraint has no dimension of its own.
            let own = self.radius(vals, ss, c, r);
            let equal = if own.follows() { None } else { places.radius(c, r) };
            let (c, r) = (places.point(c), equal.unwrap_or(own));
            return Outline { code: format!("{}circle(r = {r});", moved_flat(&c)), ring, circle: Some((c, r)) };
        }
        let rectangle = csg::upright_rectangle(&ring).and_then(|(at, sides)| {
            if places.points.is_empty() { Some([[at.x.into(), at.y.into()], sides.map(Scad::from)]) } else { places.rectangle(&ring, at) }
        });
        let code = match rectangle {
            Some([at, sides]) => format!("{}square({});", moved_flat(&at), list(&sides)),
            None => {
                let points: Vec<String> = ring.iter().map(|p| list(&places.point(*p))).collect();
                format!("polygon([\n{}\n]);", wrapped(&points))
            }
        };
        Outline { code, ring, circle: None }
    }

    /// The profiles' outlines as one 2D shape, and their rings.
    fn outlines(&self, vals: &BTreeMap<String, Value>, ss: &SolvedSketch, places: &Places, regions: &[Region2]) -> (String, Vec<Vec<Vec2>>) {
        let mut rings = Vec::new();
        let mut codes = Vec::new();
        for r in regions {
            let all: Vec<Outline> = std::iter::once(&r.outer).chain(&r.holes).map(|l| self.outline(vals, ss, places, l)).collect();
            let parts: Vec<&str> = all.iter().map(|o| o.code.as_str()).collect();
            codes.push(if let [one] = parts.as_slice() { (*one).to_string() } else { group("difference", &parts) });
            rings.extend(all.into_iter().map(|o| o.ring));
        }
        let parts: Vec<&str> = codes.iter().map(String::as_str).collect();
        (if let [one] = parts.as_slice() { (*one).to_string() } else { group("union", &parts) }, rings)
    }

    fn extrude(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Vec<Vec<Shape>>> {
        let FeatureKind::Extrude { sketch, profiles, extent, thin: None, .. } = &f.kind else { return Ok(Vec::new()) };
        if extent.to.is_some() || extent.to2.is_some() || extent.from.is_some() || extent.to_next || extent.taper2.is_some() {
            return Ok(Vec::new());
        }
        let ss = constructor_profile_in_frame(self.doc, require_sketch(self.doc, st, sketch.0, "sketch")?, f)?;
        let regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, profiles)?);
        let places = self.places(vals, &ss, &regions)?;
        let start = match &extent.start_offset {
            Some(e) => self.length(vals, e)?,
            None => 0.0.into(),
        };
        let reach =
            if extent.through_all || extent.through_all2 { Some(through_all_distance(st, &ss.plane, start.value(), &[])?.ceil()) } else { None };
        // From a plane that stays, by the height of the sketch's own above it.
        let raised = self.height(vals, sketch.0).unwrap_or(Scad::Number(0.0));
        let base = csg::plane_frame(&ss.plane, -raised.value());
        let start = raised.plus(start);
        // From where along the sketch's normal, how high, and which ends may lie in a face: a reach
        // through all is past them already.
        let cuts = extrude_cuts(f);
        let mut spans: Vec<(Scad, Scad, [bool; 2])> = Vec::new();
        // Whether it leaves the sketch both ways, now or once a variable that is nought changes.
        let goes = |distance: &Scad| distance.follows() || distance.value() != 0.0;
        let both_ways;
        if let Some(reach) = reach {
            // The sketch may move away from the model, which stays: each way reaches at least as far
            // as it does from where the sketch is now.
            let here = start.value();
            let (above, below, whole): (Scad, Scad, Scad) = if start.follows() {
                let at_least = |to_there: Scad| Scad::call("max", vec![reach.into(), to_there]);
                let above = at_least(Scad::from(settled(here + reach)).less(start.clone()));
                let floor = settled(here - reach);
                let below = at_least(if floor < 0.0 { start.clone().plus(-floor) } else { start.clone().less(floor) });
                let whole = below.clone().plus(above.clone());
                (above, below, whole)
            } else {
                (reach.into(), reach.into(), (2.0 * reach).into())
            };
            // One side may end at a distance of its own: how far, and whether the other goes up, `None`
            // where a variable may turn that. That side cuts nothing while the sketch lies outside the
            // body, and does once it moves in.
            let own = match &extent.distance2 {
                Some(far) if !extent.through_all2 => Some((self.length(vals, far)?, Some(extent.direction != Direction::Negative))),
                _ if !extent.through_all => Some(match self.length(vals, &extent.distance)? {
                    far if far.follows() => (far, None),
                    far => {
                        let turned = far.value() < 0.0;
                        (if turned { far.negated() } else { far }, Some((extent.direction == Direction::Negative) != turned))
                    }
                }),
                _ => None,
            };
            both_ways = own.as_ref().map_or(extent.through_all2 || extent.direction == Direction::Symmetric, |(far, _)| goes(far));
            match own {
                Some((far, Some(true))) => spans.push((start.less(far.clone()), above.plus(far), [cuts, false])),
                Some((far, Some(false))) => spans.push((start.less(below.clone()), below.plus(far), [false, cuts])),
                // Below nought the distance goes the other way, and the design turns the side through all
                // round with it (`extent_sides`).
                Some((far, None)) => {
                    let (sign, end, up, down) = if extent.direction == Direction::Negative {
                        ('>', start.clone().less(far.clone()), above.plus(far.clone()), below.clone().less(far.clone()))
                    } else {
                        ('<', start.clone().plus(far.clone()), above.less(far.clone()), below.clone().plus(far.clone()))
                    };
                    let goes_up = Scad::Binary(sign, Box::new(far), Box::new(0.0.into()));
                    let ends = if goes_up.value() == 0.0 { [false, cuts] } else { [cuts, false] };
                    let one = |up: Scad, down: Scad| Scad::Choice(Box::new([goes_up.clone(), up, down]));
                    spans.push((one(end, start.less(below)), one(up, down), ends));
                }
                None => {
                    let up = (start.clone(), above, [cuts, false]);
                    let down = (start.clone().less(below.clone()), below.clone(), [false, cuts]);
                    let both = (start.less(below), whole, [false; 2]);
                    // What goes both ways is written so first: from above the body one way alone is as
                    // right, until the sketch moves into it.
                    spans.extend(match extent.direction {
                        Direction::Symmetric => [both, up, down],
                        _ if extent.through_all2 => [both, up, down],
                        Direction::Negative => [down, up, both],
                        Direction::Positive => [up, down, both],
                    });
                }
            }
        } else {
            let d = self.length(vals, &extent.distance)?;
            if extent.direction == Direction::Symmetric {
                both_ways = true;
                let half = if extent.convention.symmetric_half_distance(1.0) == 1.0 { d } else { d.over(2.0) };
                spans.push((start.less(half.clone()), Scad::from(2.0).times(half), [cuts; 2]));
            } else {
                let second = extent.distance2.as_ref().map(|e| self.length(vals, e)).transpose()?;
                let (mut up, mut down) = (d, second.unwrap_or(Scad::Number(0.0)));
                both_ways = goes(&up) && goes(&down);
                if extent.direction == Direction::Negative {
                    std::mem::swap(&mut up, &mut down);
                }
                // A distance below nought goes the other way.
                if down.value() == 0.0 && up.value() < 0.0 || up.value() == 0.0 && down.value() < 0.0 {
                    (up, down) = (down.negated(), up.negated());
                }
                spans.push((start.less(down.clone()), up.plus(down), [cuts; 2]));
            }
        }
        let taper = extent.taper.as_ref().map(|e| self.read(vals, e, Kind::Angle)).transpose()?.filter(|t| t.value() != 0.0);
        // The design drafts each side from the sketch, and a cone has its radius there at one end only.
        if taper.is_some() && both_ways {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (from, height, ends) in spans {
            out.extend(apart(&regions, |regions| self.prisms(vals, (&ss, &places), regions, (&from, &height, ends), taper.as_ref(), &base)));
        }
        Ok(out)
    }

    /// The ways to write `regions` drawn up from `from` by `height`; `ends` may stand out.
    fn prisms(
        &self,
        vals: &BTreeMap<String, Value>,
        (ss, places): (&SolvedSketch, &Places),
        regions: &[Region2],
        (from, height, ends): (&Scad, &Scad, [bool; 2]),
        taper: Option<&Scad>,
        base: &crate::Mat,
    ) -> Vec<Shape> {
        let from_there =
            |shape: Shape, [x, y]: &[Scad; 2], from: Scad| shape.placed(&[x.clone(), y.clone(), from], &crate::IDENTITY).and_then(|s| s.at(base));
        // A circle alone is a cylinder, or with a taper a cone.
        let circle = match regions {
            [r] if r.holes.is_empty() => self.outline(vals, ss, places, &r.outer).circle,
            _ => None,
        };
        match (circle, taper) {
            (Some((c, r)), None) => {
                let across = csg::circle_box(c.each_ref().map(Scad::value), r.value());
                let make =
                    |from: Scad, height: Scad, _| Shape::round([r.clone(), r.clone()], 0.0.into(), height).and_then(|s| from_there(s, &c, from));
                self.standing(standing_out(ends), (from, height), across, base, &make).into_iter().collect()
            }
            (Some((c, r)), Some(t)) => {
                let steep = Scad::call("tan", vec![t.clone()]);
                let grows = height.clone().times(steep.clone());
                let [wider, narrower] = [r.clone().plus(grows.clone()), r.clone().less(grows)];
                let middle = c.each_ref().map(Scad::value);
                let there = |s: Shape, from: Scad| from_there(s, &c, from);
                // The radius of the sketch is at one end or the other, and the taper opens or closes.
                let ways =
                    [([r.clone(), wider.clone()], true), ([wider, r.clone()], false), ([r.clone(), narrower.clone()], false), ([narrower, r], true)];
                let cone = |(radii, up)| self.cone(ends, (from, height), (&radii, &(steep.clone(), up)), middle, base, &there);
                ways.into_iter().filter_map(cone).collect()
            }
            (None, None) => {
                let (code, rings) = self.outlines(vals, ss, places, regions);
                let rings: Vec<Ring<Vec2>> = rings.into_iter().map(Ring::new).collect();
                let across = csg::outlines_box(&rings);
                let make = |from: Scad, height: Scad, _| {
                    let solid = Solid::Prism(rings.clone(), height.value());
                    from_there(Shape::new(format!("linear_extrude(height = {height})\n{}", inner(&code)), solid), &[0.0.into(), 0.0.into()], from)
                };
                self.standing(standing_out(ends), (from, height), across, base, &make).into_iter().collect()
            }
            (None, Some(_)) => Vec::new(),
        }
    }

    fn revolve(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Vec<Vec<Shape>>> {
        let FeatureKind::Revolve { sketch, profiles, axis, angle, angle2, symmetric, convention, .. } = &f.kind else { return Ok(Vec::new()) };
        let (ss, regions, o, d) = revolve_profile(self.doc, vals, st, f, *sketch, profiles, axis)?;
        let turn = self.read(vals, angle, Kind::Angle)?;
        let angles = (val(vals, angle, Kind::Angle)?, angle2.as_ref().map(|a| val(vals, a, Kind::Angle)).transpose()?);
        let line = (cad_geom::sketch::plane_to_world(&ss.plane, o), cad_geom::sketch::plane_dir_to_world(&ss.plane, d));
        let extent = revolve_extent_with_convention(st, &ss.plane, &regions, line, angles, *symmetric, None, *convention)?;
        // Turned on a plane that stays, then lifted to the height of its own.
        let Some(raised) = self.height(vals, sketch.0) else {
            return Ok(apart(&regions, |regions| self.turnings(vals, &ss, regions, ((o, d), line.1), (&turn, &extent))));
        };
        let n = ss.plane.normal();
        let by = [n.x, n.y, n.z].map(|v| {
            if v.abs() < 1e-12 {
                Scad::Number(0.0)
            } else if v < 0.0 {
                raised.clone().times(-v).negated()
            } else {
                raised.clone().times(v)
            }
        });
        let mut below = ss;
        below.plane = below.plane.offset(-raised.value());
        let lifted = |s: Shape| s.placed(&by, &crate::IDENTITY);
        Ok(apart(&regions, |regions| {
            self.turnings(vals, &below, regions, ((o, d), line.1), (&turn, &extent)).into_iter().filter_map(lifted).collect()
        }))
    }

    /// The ways to write `regions` turned about the line `about` (in the sketch) along its
    /// direction in space by `extent`, `turn` being the angle asked for.
    fn turnings(
        &self,
        vals: &BTreeMap<String, Value>,
        ss: &SolvedSketch,
        regions: &[Region2],
        (about, line): ((Vec2, Vec2), Vec3),
        (turn, extent): (&Scad, &RevolveExtent),
    ) -> Vec<Shape> {
        let (code, rings) = self.outlines(vals, ss, &Places::default(), regions);
        let whole = extent.sweep.abs() > TAU - 1e-9;
        let sweep = extent.sweep.abs().min(TAU);
        let says =
            if (turn.value().abs() - sweep.to_degrees()).abs() < 1e-9 && turn.value() > 0.0 { turn.clone() } else { sweep.to_degrees().into() };
        // A whole turn that follows a parameter may be less of one later: it starts where the design's
        // does, which nothing in the shape it has now would tell.
        let follows = whole && says.follows();
        let own = if extent.sweep < 0.0 { -extent.rotation_axis } else { extent.rotation_axis };
        let begins = if extent.sweep < 0.0 { -extent.start } else { extent.start };
        let mut out = Vec::new();
        // The profile is turned from its own plane: only the side it starts on differs.
        for axis in if follows { [own, -own] } else { [line, -line] } {
            let Some((frame, turned)) = csg::turned_frame(&ss.plane, about, axis, &rings) else { return Vec::new() };
            let points: Vec<Vec<Vec2>> = turned;
            // The outlines keep their own code where the sketch already lies the way they turn.
            let as_drawn = csg::same_outlines(&points, &rings);
            let code = if as_drawn { code.clone() } else { polygons(&points) };
            let head = if whole && !follows { "rotate_extrude()".to_string() } else { format!("rotate_extrude(angle = {says})") };
            let shape = Shape::new(format!("{head}\n{}", inner(&code)), Solid::Turned(points.into_iter().map(Ring::new).collect(), sweep));
            // A start that is the turn, or half of it, back follows it.
            let mut starts = vec![(0.0, Scad::Number(0.0)), (-sweep, says.clone().negated()), (-sweep * 0.5, says.clone().over(2.0).negated())];
            let others = [extent.start, -extent.start, extent.start - sweep, -extent.start - sweep];
            starts.extend(others.map(|start| (start, Scad::from(start.to_degrees()))));
            if follows {
                starts = starts.into_iter().find(|(start, _)| (start - begins).abs() < 1e-9).into_iter().collect();
            } else if whole {
                starts.truncate(1);
            }
            for (start, turned_by) in starts {
                let turned = if start == 0.0 {
                    Some(shape.clone())
                } else {
                    let back = crate::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, -start);
                    let code = format!("rotate([0, 0, {turned_by}])\n{}", inner(&shape.code));
                    Some(Shape { code, solid: Solid::placed(back, shape.solid.clone()), flush: None })
                };
                out.extend(turned.and_then(|s| s.at(&frame)));
            }
            if whole {
                break;
            }
        }
        out
    }

    fn hole(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Vec<Shape>> {
        let FeatureKind::Hole { at, points, references, diameter, depth, hole, to: None, to_ref: None, far: None, measure_from, .. } = &f.kind else {
            return Ok(Vec::new());
        };
        let (spots, dir, _) = hole_spots(self.doc, vals, st, f)?;
        let r = self.length(vals, diameter)?.over(2.0);
        let deep = match depth {
            Some(e) => self.length(vals, e)?,
            None => {
                let size = st.bodies.iter().map(|b| b.body.size()).fold(1.0, f64::max);
                Scad::from((size * 1.1 + 1.0).ceil())
            }
        };
        let proud = || Scad::Number(-PROUD);
        let half = |angle: &str| -> Result<Scad> { Ok(Scad::call("tan", vec![self.read(vals, angle, Kind::Angle)?.over(2.0)])) };
        let mut parts = vec![Shape::round([r.clone(), r.clone()], proud(), deep.clone().plus(PROUD))];
        let tip = match hole {
            HoleKind::Simple => None,
            HoleKind::Drilled { tip_angle } => Some(tip_angle),
            HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle, .. } => {
                let wide = self.length(vals, cb_diameter)?.over(2.0);
                parts.push(Shape::round([wide.clone(), wide], proud(), self.length(vals, cb_depth)?.plus(PROUD)));
                tip_angle.as_ref()
            }
            HoleKind::Countersink { cs_diameter, cs_angle, tip_angle, head_clearance } => {
                let wide = self.length(vals, cs_diameter)?.over(2.0);
                let clear = head_clearance.as_ref().map(|e| self.length(vals, e)).transpose()?.unwrap_or(Scad::Number(0.0));
                parts.push(Shape::round([wide.clone(), r.clone()], clear.clone(), wide.clone().less(r.clone()).over(half(cs_angle)?)));
                parts.push(Shape::round([wide.clone(), wide], proud(), clear.plus(PROUD)));
                tip_angle.as_ref()
            }
        };
        if let (Some(tip), Some(_)) = (tip, depth) {
            parts.push(Shape::round([r.clone(), 0.0.into()], deep, r.over(half(tip)?)));
        }
        let Some(parts) = parts.into_iter().collect::<Option<Vec<Shape>>>() else { return Ok(Vec::new()) };
        let drill = Shape::union(&parts);
        let Some(turn) = csg::axis_frame(Vec3::ZERO, dir) else { return Ok(Vec::new()) };
        // By the expressions it was placed with; a sketch's points and a place off edges are found on the model.
        let given = at.as_ref().filter(|_| points.is_none() && references.is_empty());
        let place = |spot: Vec3| match (given, measure_from) {
            (None, _) => coordinates(spot),
            (Some(e), crate::HoleMeasure::EntryFace) => self.entry(vals, e, spot, dir),
            (Some(e), crate::HoleMeasure::Position) => self.stays(vals, e, spot),
        };
        Ok(spots.iter().filter_map(|s| drill.placed(&place(s.at), &turn)).collect())
    }

    /// Bodies moved or copied by a Move.
    fn shifted(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Vec<Shape>> {
        let FeatureKind::Move { bodies, translate, angle: turn, origin: pivot, rotate_about, follows_bodies, .. } = &f.kind else {
            return Ok(Vec::new());
        };
        let (t, origin, axis, angle) = move_motion(self.doc, vals, st, f, &mut None)?;
        let m = crate::rigid(t, origin, axis, angle);
        // A turn that follows a parameter is written as one, about its own line.
        let turn = turn.as_ref().map(|e| self.read(vals, e, Kind::Angle)).transpose()?.filter(Scad::follows);
        if let Some(turn) = turn {
            // A line or a middle found again on the model is where it is now.
            let there = match pivot.as_ref().filter(|_| rotate_about.is_none() && follows_bodies.is_none()) {
                Some(pivot) => self.stays(vals, pivot, origin),
                None => coordinates(origin),
            };
            let (by, turn) = (self.stays(vals, translate, t), about(&there, axis, &turn));
            let head = if stands(&by) { turn } else { format!("translate({}) {turn}", list(&by)) };
            let shapes = bodies.iter().filter_map(|b| self.now.get(b.trim()));
            return Ok(shapes.filter_map(|(_, s)| s.under(&head, &m)).collect());
        }
        let [_, _, _, [x, y, z, _]] = m;
        let at = self.stays(vals, translate, Vec3::new(x, y, z));
        Ok(bodies.iter().filter_map(|b| self.now.get(b.trim())).filter_map(|(_, s)| s.placed(&at, &m)).collect())
    }

    /// What a pattern or a mirror repeats: the tools of its features, or its bodies.
    fn repeated(&self, f: &Feature, vals: &BTreeMap<String, Value>, st: &ModelState) -> Result<Step> {
        let (features, bodies, mats, pattern, join) = match &f.kind {
            FeatureKind::Mirror { features, plane, bodies, combine, .. } => {
                (features, bodies, vec![mirror_copy(self.doc, vals, st, f, plane)?], None, *combine)
            }
            FeatureKind::Pattern { features, bodies, pattern, join, .. } => {
                (features, bodies, own_copies(self.doc, vals, st, f)?, Some(pattern), *join)
            }
            _ => return Ok(Step::default()),
        };
        if mats.is_empty() {
            return Ok(Step::default());
        }
        let pattern = pattern.map(|p| (p, pattern_axis(self.doc, vals, st, f.component, p).ok().map(|(_, line)| line)));
        let shapes: Vec<&Shape> = bodies.iter().filter_map(|b| self.now.get(b.trim())).map(|(_, s)| s).collect();
        if !shapes.is_empty() {
            // Each copy is a body of its own, whose place follows the pattern's spacing.
            let repeat = self.repeat(vals, &mats, pattern).filter(|r| !join && r.follows);
            let copy = |s: &Shape, (k, m): (usize, &crate::Mat)| match repeat.as_ref().and_then(|r| Some((r, r.steps.get(k)?))) {
                Some((r, steps)) => s.under(&(r.head)(steps.map(|n| Scad::from(n as f64))), m),
                None => s.at(m),
            };
            let copies: Vec<Shape> = shapes.iter().flat_map(|s| mats.iter().enumerate().filter_map(|m| copy(s, m))).collect();
            let tools =
                if join { vec![(Operation::Join, shapes.iter().filter_map(|s| self.loops(vals, s, &mats, pattern)).collect())] } else { Vec::new() };
            return Ok(Step { tools, copies });
        }
        let mut tools = Vec::new();
        for id in features {
            let Some(step) = self.made.get(&id.0) else { return Ok(Step::default()) };
            for (operation, seeds) in &step.tools {
                let Some(repeated) = self.repeated_tool(vals, seeds, &mats, pattern) else { return Ok(Step::default()) };
                tools.push((*operation, vec![repeated]));
            }
        }
        Ok(Step { tools, copies: Vec::new() })
    }

    /// Tools at each of the placements, as a loop. They stand out of the body only when every copy
    /// comes out where the first one does.
    fn repeated_tool(&self, vals: &BTreeMap<String, Value>, seeds: &[Shape], mats: &[crate::Mat], pattern: Option<Layout<'_>>) -> Option<Shape> {
        let tool = self.loops(vals, &Shape::union(seeds), mats, pattern)?;
        let out: Vec<[Vec3; 2]> = seeds
            .iter()
            .filter_map(|s| s.flush.as_deref())
            .flat_map(|(_, out)| out)
            .flat_map(|[low, high]| mats.iter().map(|m| csg::box_at(m, [(*low).into(), (*high).into()])))
            .collect();
        if out.is_empty() {
            return Some(tool);
        }
        let flush: Vec<Shape> = seeds.iter().map(|s| s.flush.as_deref().map_or_else(|| s.clone(), |(flush, _)| flush.clone())).collect();
        let flush = self.loops(vals, &Shape::union(&flush), mats, pattern)?;
        Some(if out.iter().all(|place| self.open(*place)) { Shape { flush: Some(Arc::new((flush, out))), ..tool } } else { flush })
    }

    /// `shape` at each of the placements, as a loop.
    fn loops(&self, vals: &BTreeMap<String, Value>, shape: &Shape, mats: &[crate::Mat], pattern: Option<Layout<'_>>) -> Option<Shape> {
        let copies = mats.iter().map(|m| shape.at(m)).collect::<Option<Vec<Shape>>>()?;
        let only = <&[Shape; 1]>::try_from(copies.as_slice()).ok();
        // One copy is a loop too where its count or its step may change.
        let repeats = only.is_none() || matches!(pattern, Some((PatternKind::Rectangular { .. } | PatternKind::Circular { .. }, _)));
        let head = repeats.then(|| self.repeat(vals, mats, pattern)).flatten().map(|r| r.every());
        if let (None, Some([only])) = (&head, only) {
            return Some(only.clone());
        }
        let head = head.unwrap_or_else(|| {
            let rows: Vec<String> = mats
                .iter()
                .map(|[x, y, z, t]| {
                    let row = |i: usize| numbers(&[x, y, z, t].map(|c| c.get(i).copied().unwrap_or(0.0)));
                    format!("  [{}, {}, {}]", row(0), row(1), row(2))
                })
                .collect();
            format!("for (m = [\n{}\n]) multmatrix(m)", rows.join(",\n"))
        });
        Some(Shape::new(format!("{head}\n{}", inner(&shape.code)), Solid::Union(copies.into_iter().map(|c| c.solid).collect())))
    }

    fn repeat<'r>(&self, vals: &BTreeMap<String, Value>, mats: &[crate::Mat], pattern: Option<Layout<'_>>) -> Option<Repeat<'r>> {
        self.row(vals, mats, pattern).or_else(|| self.ring(vals, mats, pattern))
    }

    /// A row or a grid: placements that only move, by whole steps of one or two.
    fn row<'r>(&self, vals: &BTreeMap<String, Value>, mats: &[crate::Mat], pattern: Option<Layout<'_>>) -> Option<Repeat<'r>> {
        let first = mats.first()?;
        let there = csg::Moves::new(mats);
        let step = |m: &crate::Mat| [m[3][0], m[3][1], m[3][2]];
        let held = |by: [f64; 3]| there.find(by).is_some();
        let times = |n: usize, d: [f64; 3]| d.map(|v| v * n as f64);
        let one = step(first);
        let across = (1..=mats.len()).take_while(|n| held(times(*n, one))).count();
        // The second way: the first placement that is no whole number of steps along the first.
        let along: Vec<crate::Mat> = (1..=across).map(|n| moved(times(n, one))).collect();
        let along = csg::Moves::new(&along);
        let other = mats.iter().map(step).find(|t| along.find(*t).is_none());
        let two = other.unwrap_or([0.0; 3]);
        let down = if other.is_some() { (1..=mats.len()).take_while(|n| held(times(*n, two))).count() } else { 0 };
        let at = |i: usize, j: usize| {
            let (a, b) = (times(i, one), times(j, two));
            [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
        };
        if across == 0 || (across + 1) * (down + 1) != mats.len() + 1 {
            return None;
        }
        let mut steps = vec![[0; 2]; mats.len()];
        for (i, j) in (0..=across).flat_map(|i| (0..=down).map(move |j| (i, j))).skip(1) {
            *steps.get_mut(there.find(at(i, j))?)? = [i, j];
        }
        // The count and the spacing by their expressions, where they say the same.
        let mut written = [(across, one, None, None), (down, two, None, None)];
        if let Some((PatternKind::Rectangular { dir1, count1, spacing1, alignment, dir2, count2, spacing2, alignment2, .. }, _)) = pattern {
            // Each way by its own direction: two ways that agree now need not agree later. Two
            // along one line cannot be told apart, so they stay numbers.
            let runs = |a: &crate::Dir, b: [f64; 3]| cad_geom::affine::directions_parallel(a.0.into(), b, 1e-6);
            let one_line = dir2.as_ref().is_some_and(|d| runs(dir1, d.0.into()));
            for (n, by, count, spacing) in &mut written {
                for (d, c, s, side) in
                    [(Some(dir1), Some(count1), Some(spacing1), alignment), (dir2.as_ref(), count2.as_ref(), spacing2.as_ref(), alignment2)]
                {
                    let (Some(d), Some(c), Some(s)) = (d, c, s) else { continue };
                    if one_line || !runs(d, *by) {
                        continue;
                    }
                    let (Ok(c), Ok(s)) = (self.read(vals, c, Kind::Unitless), self.length(vals, s)) else { continue };
                    let along =
                        by.iter().filter(|v| **v != 0.0).count() == 1 && by.iter().any(|v| (v.abs() - s.value().abs()).abs() < 1e-9 && *v != 0.0);
                    if count.is_none() && along && c.value() == *n as f64 + 1.0 {
                        (*count, *spacing) = (Some(looped(c, *side)), Some(s));
                    }
                }
            }
        }
        let last = |n: usize, count: &Option<Scad>| count.clone().map_or(Scad::from(n as f64), |c| c.less(1.0));
        let part = |k: usize, by: [f64; 3], spacing: &Option<Scad>, index: Scad| {
            let v = by.get(k).copied().unwrap_or(0.0);
            match spacing {
                _ if v == 0.0 || index == Scad::Number(0.0) => Scad::Number(0.0),
                Some(s) if (s.value() - v).abs() < 1e-9 => index.times(s.clone()),
                Some(s) => index.times(s.clone()).negated(),
                None => index.times(v),
            }
        };
        let [(n, one, c1, s1), (m, two, c2, s2)] = written;
        let range = if m == 0 {
            format!("for (i = [1 : 1 : {}])", last(n, &c1))
        } else {
            format!("for (i = [0 : 1 : {}], j = [0 : 1 : {}]) if (i + j > 0)", last(n, &c1), last(m, &c2))
        };
        let follows = [&s1, &s2].into_iter().flatten().any(Scad::follows);
        let head = Box::new(move |[i, j]: [Scad; 2]| {
            let by = [0, 1, 2].map(|k| part(k, one, &s1, i.clone()).plus(part(k, two, &s2, j.clone())));
            format!("translate({})", list(&by))
        });
        Some(Repeat { range, head, steps, follows })
    }

    /// Placements that turn about one axis by whole steps.
    fn ring<'r>(&self, vals: &BTreeMap<String, Value>, mats: &[crate::Mat], pattern: Option<Layout<'_>>) -> Option<Repeat<'r>> {
        let Some((PatternKind::Circular { origin, count, angle, alignment, reversed, .. }, Some(line))) = pattern else { return None };
        let (axis, step) = csg::turn_about(mats.first()?, line)?;
        let at = super::point(vals, origin).ok()?;
        let turned = |n: usize| crate::rigid(Vec3::ZERO, at, axis, step * n as f64);
        if !mats.iter().enumerate().all(|(i, m)| csg::same_placement(m, &turned(i + 1))) {
            return None;
        }
        let count = self.read(vals, count, Kind::Unitless).ok().filter(|c| c.value() == mats.len() as f64 + 1.0).map(|c| looped(c, *alignment));
        // The step as the design works it out: a whole turn is shared by all of them, less of one by
        // the gaps between the first and the last.
        let total = self.read(vals, angle, Kind::Angle).ok();
        let shared = count.clone().zip(total).map(|(c, total)| {
            let whole = (total.value().abs() - 360.0).abs() < 1e-7;
            let (all, gaps) = (c.clone(), c.less(1.0));
            if total.follows() {
                let off = Scad::call("abs", vec![Scad::call("abs", vec![total.clone()]).less(360.0)]);
                let whole = Scad::Binary('<', Box::new(off), Box::new(Scad::from(1e-7)));
                total.over(Scad::Choice(Box::new([whole, all, gaps])))
            } else {
                let total = if whole { Scad::from(360.0_f64.copysign(total.value())) } else { total };
                total.over(if whole { all } else { gaps })
            }
        });
        // The placement tells the step only up to whole turns: one of 270 degrees reads as -90.
        let now = step.to_degrees();
        let same = |s: f64| (s - now - 360.0 * ((s - now) / 360.0).round()).abs() < 1e-7;
        // Half a turn is the same placement both ways round: there the pattern says which way it goes.
        let back = alignment.multiplier(1, *reversed) < 0.0;
        let by = match shared {
            Some(s) if same(s.value()) && !(back && same(-s.value())) => s,
            Some(s) if same(-s.value()) => s.negated(),
            _ => now.into(),
        };
        let last = count.map_or(Scad::from(mats.len() as f64), |c| c.less(1.0));
        let there = self.stays(vals, origin, at);
        let follows = by.follows() || there.iter().any(Scad::follows);
        Some(Repeat {
            range: format!("for (i = [1 : 1 : {last}])"),
            head: Box::new(move |[i, _]: [Scad; 2]| about(&there, axis, &i.times(by.clone()))),
            steps: (1..=mats.len()).map(|i| [i, 0]).collect(),
            follows,
        })
    }

    /// The whole file: what the bodies asked for need, and nothing else.
    fn file(self, st: &ModelState, only: &[String], variables: &[(String, String)]) -> Result<ScadFile> {
        let mut placed: Vec<(String, String)> = Vec::new();
        let mut skipped = Vec::new();
        let mut everywhere = self.doc.placements();
        if !everywhere.iter().any(|(c, ..)| *c == 0) {
            everywhere.insert(0, (0, Vec::new(), crate::IDENTITY));
        }
        for body in &st.bodies {
            // A sheet's facets close no volume, so they would be no solid there either.
            let shape = self.now.get(&body.name).filter(|_| body.is_closed()).map(|(_, shape)| shape);
            let component = self.doc.model_body_component(body);
            for (_, path, m) in everywhere.iter().filter(|(c, ..)| *c == component) {
                let name = self.doc.world_body_name(st, &body.name, component, path);
                if !only.is_empty() && !only.contains(&name) {
                    continue;
                }
                let Some(shape) = shape else {
                    skipped.push(name);
                    continue;
                };
                let m = self.doc.model_body_offset(body).map_or(*m, |offset| crate::mat_mul(m, offset));
                let shape = shape.at(&m).ok_or_else(|| DocError::Invalid(format!("the placement of `{name}` has no inverse")))?;
                placed.push((name, shape.code));
            }
        }
        // Everything a piece of code names, and what that names in turn.
        let all: BTreeMap<&str, &Module> = self.modules.iter().chain(&self.facets).map(|m| (m.name.as_str(), m)).collect();
        let assigned: BTreeMap<&str, &str> = variables.iter().map(|(n, line)| (n.as_str(), line.split("  //").next().unwrap_or(line))).collect();
        // The names used, modules and variables apart: a parameter may be called `cube`.
        let mut used: BTreeSet<(&str, bool)> = BTreeSet::new();
        let own: BTreeSet<&str> = self
            .doc
            .params
            .iter()
            .filter(|p| !p.model && only.is_empty())
            .filter_map(|p| self.known.get(&p.name))
            .filter_map(|(_, s)| if let Scad::Variable(n, _) = s { Some(n.as_str()) } else { None })
            .collect();
        let mut open: Vec<&str> = placed.iter().map(|(_, code)| code.as_str()).chain(own.iter().copied()).collect();
        while let Some(code) = open.pop() {
            for (w, called) in names(code) {
                let next = if called { all.get(w).map(|m| m.code.as_str()) } else { assigned.get(w).copied() };
                if let Some(next) = next
                    && used.insert((w, called))
                {
                    open.push(next);
                }
            }
        }
        let mut text = format!("// {}: written by SolidCraft.\n// Lengths are in millimetres, angles in degrees.\n\n", one_line(&self.doc.name));
        let lines: Vec<&str> = variables.iter().filter(|(n, _)| used.contains(&(n.as_str(), false))).map(|(_, l)| l.as_str()).collect();
        if !lines.is_empty() {
            let _ = writeln!(text, "// Parameters\n{}\n", lines.join("\n"));
        }
        text.push_str(
            "/* [Hidden] */\n// How finely circles are drawn: at most so many degrees, or so many millimetres, a side.\n$fa = 4;\n$fs = 0.4;\n",
        );
        let meshes: Vec<&Module> = self.facets.iter().filter(|m| used.contains(&(m.name.as_str(), true))).collect();
        if !meshes.is_empty() {
            text.push_str("// Steps without OpenSCAD code are drawn from their facets, which don't follow the\n// parameters; false leaves those steps out.\nfacets = true;\n");
        }
        let mut functions = String::new();
        for &(name, code) in FUNCTIONS {
            let read = |code: &str| names(code).any(|w| w == (name, true));
            let by_code =
                used.iter().any(|(u, called)| if *called { all.get(u).map(|m| m.code.as_str()) } else { assigned.get(u).copied() }.is_some_and(read));
            if by_code || read(&functions) {
                let _ = writeln!(functions, "{code}");
            }
        }
        text.push_str(&functions);
        text.push('\n');
        for (name, code) in &placed {
            let _ = writeln!(text, "// {}\n{code}", one_line(name));
        }
        for m in self.modules.iter().filter(|m| used.contains(&(m.name.as_str(), true))).chain(meshes) {
            let _ = writeln!(text, "\n// {}\nmodule {}() {{\n{}\n}}", one_line(&m.comment), m.name, inner(&m.code));
        }
        let left_out = self.left_out.iter().filter(|(module, _)| used.contains(&(module.as_str(), true))).map(|(_, l)| l.clone()).collect();
        Ok(ScadFile { text, bodies: placed.len(), left_out, skipped, asked: self.asked, deepest: self.deepest })
    }
}

/// `text` without the line breaks that would end a comment.
fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_control()).collect::<Vec<_>>().join(" ")
}

/// Outlines as one polygon, a ring inside another its hole.
fn polygons(rings: &[Vec<Vec2>]) -> String {
    let points: Vec<String> = rings.iter().flatten().map(|p| numbers(&[p.x, p.y])).collect();
    if rings.len() == 1 {
        return format!("polygon([\n{}\n]);", wrapped(&points));
    }
    let mut from = 0;
    let paths: Vec<String> = rings
        .iter()
        .map(|r| {
            let path: Vec<String> = (from..from + r.len()).map(|i| i.to_string()).collect();
            from += r.len();
            format!("[{}]", path.join(", "))
        })
        .collect();
    format!("polygon(points = [\n{}\n], paths = [\n  {}\n]);", wrapped(&points), paths.join(",\n  "))
}

impl Step {
    /// The solids it may leave of a body that was `was`; `gone` are the bodies it used up.
    fn gives(&self, was: Option<&Shape>, gone: &[Shape]) -> Vec<Shape> {
        let mut out = Vec::new();
        let tools: Vec<Shape> = self.tools.iter().flat_map(|(_, t)| t.iter().cloned()).collect();
        match was {
            Some(was) if !tools.is_empty() => {
                let joined = self.tools.iter().fold(was.clone(), |s, (operation, t)| s.with(*operation, t));
                if !gone.is_empty() && self.tools.iter().any(|(o, _)| *o == Operation::Join) {
                    let all: Vec<Shape> = gone.iter().chain(&tools).cloned().collect();
                    out.push(was.with(Operation::Join, &all));
                }
                out.push(joined);
            }
            // Each alone first: a second solid beside the body is the harder to see.
            None if !tools.is_empty() => {
                let all = Shape::union(&tools);
                if tools.len() > 1 {
                    out.extend(tools);
                }
                out.push(all);
            }
            _ => {}
        }
        out.extend(self.copies.iter().cloned());
        out
    }
}

/// A box in millionths of a millimetre, to tell a face that stayed from one that is new.
type Box3 = [i64; 6];

fn box3(b: &cad_geom::Aabb3) -> Box3 {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(|v| (v * 1e6).round() as i64)
}

fn corners([x0, y0, z0, x1, y1, z1]: Box3) -> [Vec3; 2] {
    let [x0, y0, z0, x1, y1, z1] = [x0, y0, z0, x1, y1, z1].map(|v| v as f64 / 1e6);
    [Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1)]
}

/// What a body is asked, to tell whether code makes it.
struct Test<'a> {
    body: &'a Body,
    /// Points close by the faces looked at, and the side of the body the face says they are on.
    beside: Vec<(Vec3, bool)>,
    /// Points through the body's box.
    through: Vec<Vec3>,
    /// The places of the faces a step took away or made, so that a tool that stops inside a hole is
    /// seen; `None` when the whole body is looked at.
    remade: Option<Vec<[Vec3; 2]>>,
    low: Vec3,
    high: Vec3,
    aside: f64,
    /// The body's answers so far, for the next way to write it.
    answers: BTreeMap<[u64; 3], Option<bool>>,
}

impl<'a> Test<'a> {
    /// `faces` are the boxes of the body's faces and those of the body it was before the step,
    /// whose code is known to make it: only the faces that are new are looked at then.
    fn of(body: &'a Body, faces: Option<(&[Box3], &BTreeSet<Box3>)>) -> Result<Test<'a>> {
        let aside = ASIDE.min(body.size() * 1e-3);
        let count = body.face_count();
        let looked_at: Vec<usize> = match faces {
            Some((now, old)) => (0..count).filter(|i| now.get(*i).is_none_or(|b| !old.contains(b))).collect(),
            None => (0..count).collect(),
        };
        let asked: Vec<usize> = looked_at.iter().copied().step_by(looked_at.len().div_ceil(FACES_TESTED).max(1)).collect();
        go_on()?;
        // A face without such a point or normal is covered by the others and by the spread.
        let found = match body.points_inside_faces(&asked) {
            Err(e @ kernel::KernelError::Stopped(_)) => return Err(e.into()),
            found => found.unwrap_or_default(),
        };
        let beside = found.into_iter().flatten().flat_map(|(p, n)| csg::either_side(p, n, aside).into_iter().zip([false, true])).collect();
        let bounds = body.exact_bounds()?;
        let remade = faces.map(|(now, old)| {
            let now: BTreeSet<Box3> = now.iter().copied().collect();
            old.symmetric_difference(&now).map(|b| corners(*b)).collect::<Vec<_>>()
        });
        let side = if remade.is_some() {
            SPREAD_AGAIN
        } else {
            [SPREAD, 7, 5].into_iter().find(|n| n.pow(3) as usize * count <= POINTS_BY_FACES).unwrap_or(4)
        };
        Ok(Test {
            body,
            beside,
            through: csg::spread(bounds.min, bounds.max, side),
            remade,
            low: bounds.min,
            high: bounds.max,
            aside,
            answers: BTreeMap::new(),
        })
    }

    /// The first solid of the ways that is this body, with its way.
    fn first<'w>(mut self, ways: &'w [Step], was: Option<&Shape>, gone: &[Shape], asked: &mut usize) -> Result<Option<(Shape, &'w Step)>> {
        let mut found = None;
        'ways: for way in ways {
            let changed = self.changed(way, gone);
            for shape in way.gives(was, gone) {
                if self.passes(&shape.solid, &changed)? {
                    found = Some((shape, way));
                    break 'ways;
                }
            }
        }
        *asked += self.answers.len();
        Ok(found)
    }

    /// Points in the places a step says it changes and in those where a face went or came, so that a
    /// tool too many and one too few are both seen.
    fn changed(&self, way: &Step, gone: &[Shape]) -> Vec<Vec3> {
        let Some(remade) = &self.remade else { return Vec::new() };
        let tools = way.tools.iter().flat_map(|(_, t)| t).chain(gone).flat_map(|t| t.solid.boxes());
        let all: Vec<[Vec3; 2]> = remade.iter().copied().chain(tools).filter_map(|b| csg::clipped(b, self.low, self.high)).collect();
        let step = all.len().div_ceil(SPREAD_CHANGED).max(1);
        let places = all.len().div_ceil(step);
        let side = (1..=5_u32).rev().find(|n| n.pow(3) as usize * places <= SPREAD_CHANGED).unwrap_or(1);
        all.into_iter().step_by(step).flat_map(|[from, to]| csg::spread(from, to, side)).collect()
    }

    /// Whether the body answers for these points as the solid does. Points on its surface say
    /// nothing.
    fn agrees(&mut self, solid: &Solid, points: &[Vec3]) -> Result<bool> {
        let key = |p: &Vec3| [p.x, p.y, p.z].map(f64::to_bits);
        let new: Vec<Vec3> = points.iter().copied().filter(|p| !self.answers.contains_key(&key(p))).collect();
        if !new.is_empty() {
            go_on()?;
            for (p, side) in new.iter().zip(self.body.classify_points(&new)?) {
                let side = match side {
                    kernel::PointClass::Inside => Some(true),
                    kernel::PointClass::Outside => Some(false),
                    kernel::PointClass::OnBoundary => None,
                };
                self.answers.insert(key(p), side);
            }
        }
        Ok(points.iter().all(|p| self.answers.get(&key(p)).copied().flatten().is_none_or(|side| side == solid.contains(*p))))
    }

    fn passes(&mut self, solid: &Solid, changed: &[Vec3]) -> Result<bool> {
        // The face's direction answers for a point beside it, but where the body is thinner than
        // that: the body itself is asked only where the code says otherwise.
        let other: Vec<Vec3> = self.beside.iter().filter(|(p, inside)| solid.contains(*p) != *inside).map(|(p, _)| *p).collect();
        for some in other.chunks(ASKED_AT_ONCE) {
            if !self.agrees(solid, some)? {
                return Ok(false);
            }
        }
        if solid.reaches_past(self.low, self.high, self.aside, SPREAD) {
            return Ok(false);
        }
        let through = std::mem::take(&mut self.through);
        let same = self.agrees(solid, &through);
        self.through = through;
        Ok(same? && self.agrees(solid, changed)? && (!self.beside.is_empty() || self.answers.values().any(|side| *side == Some(true))))
    }
}

/// A body's facets as a `polyhedron`.
fn facets(body: &Body) -> Result<(String, Arc<Solid>)> {
    let (Mesh { positions, triangles, .. }, _) = body.export_mesh(&kernel::MeshSpec::chord(ASIDE.min(body.size() * 1e-3) / 2.0))?;
    let solid = Facets::welded(positions.iter().copied(), &triangles);
    let listed: Vec<String> = solid.points().iter().map(|p| numbers(p)).collect();
    // OpenSCAD wants a face's corners clockwise seen from outside.
    let faces: Vec<String> = solid.triangles().iter().map(|[a, b, c]| format!("[{a}, {c}, {b}]")).collect();
    let code = format!("polyhedron(points = [\n{}\n], faces = [\n{}\n]);", wrapped(&listed), wrapped(&faces));
    Ok((code, Arc::new(Solid::Facets(Arc::new(solid)))))
}
