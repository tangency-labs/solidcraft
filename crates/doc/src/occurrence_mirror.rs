//! Mirrored occurrences: a placement kept at the mirror image of another one across a plane.
//!
//! A placement is a rigid move and a reflection is not one, so an occurrence cannot hold the
//! reflection itself. It holds the reflection across the mirror plane followed by a reflection
//! of the part in a plane of its own frame (`local`): two reflections make a rigid move. When
//! the part is symmetric about that plane of its own, the occurrence shows exactly the mirror
//! image of the source. An opposite-hand part is a component whose bodies are the source's
//! reflected in that same plane of its own: placed this way it is the mirror image of any part.
//!
//! The relation is kept in the design ([`crate::joints::Assembly::mirrors`]) and the engine
//! places the mirrored occurrence again whenever the design changes, so it follows its source
//! and the plane.

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;

use std::collections::{BTreeMap, HashMap};

use crate::expr::Value;
use crate::{DocError, Document, FeatureKind, Mat, ModelState, Occurrence, PhysicalOverride, PlaneRef, Result};

/// The most mirror relations a design keeps.
pub const MAX_MIRRORS: usize = 10_000;

/// An occurrence placed as the mirror image of another one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OccurrenceMirror {
    /// The occurrence this relation places.
    pub occurrence: u64,
    /// The occurrence it mirrors.
    pub source: u64,
    /// The mirror plane, in the frame of component `frame`.
    pub plane: PlaneRef,
    /// The component whose frame `plane` is in (0: the design's own).
    #[serde(default)]
    pub frame: u64,
    /// The reflection in the part's own frame that follows the mirror (a reflection in one of
    /// its mid-planes), so that the placement is rigid.
    pub local: Mat,
}

/// The reflection across `pl`, as a column-major matrix (the Mirror feature's map).
pub fn reflection(pl: &Plane) -> Mat {
    crate::eval::mirror_matrix(pl)
}

/// The mass override of a part's mirror image across `reflection`, a plane of the part's own frame:
/// the same mass, the centre of mass on the other side, and the inertia R I Rᵀ, which in the plane's
/// own axes changes the sign of the two products across it. `None` when its centre is past what a
/// design holds.
pub fn mirrored_override(source: &PhysicalOverride, reflection: &Mat) -> Option<PhysicalOverride> {
    let [x, y, z, _] = reflection;
    let turn = [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]];
    let com = source.com.map(|c| crate::apply_point(reflection, c.into()).into());
    let inertia = source.inertia.map(|[xx, yy, zz, xy, xz, yz]| {
        let [[xx, xy, xz], [_, yy, yz], [_, _, zz]] = solidcraft_geom::inertia::transformed(&[[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]], &turn);
        [xx, yy, zz, xy, xz, yz]
    });
    Some(PhysicalOverride { mass: source.mass, com, inertia }).filter(PhysicalOverride::is_sane)
}

impl Document {
    /// Component `component`'s mass override was `was` and has changed: the opposite-hand parts
    /// made of it, and theirs, that still had the mirror image of the old one take the new one's,
    /// as copies follow a new colour ([`Document::propagate_copy_appearances`]). One given values
    /// of its own keeps them, and so does one that does not follow its source. Returns the parts
    /// left without one because the mirrored centre is past what a design holds.
    pub fn opposite_hands_follow_override(&mut self, component: u64, was: Option<PhysicalOverride>) -> Vec<u64> {
        let given = self.components.iter().any(|c| c.id == component && c.physical_override.is_some());
        let mut lost = Vec::new();
        let parts: HashMap<u64, u64> = self.occurrences.iter().map(|o| (o.id, o.component)).collect();
        // An instance made a part of its own (a Combine used up a body of it) is no mirror image.
        let same = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
        let opposite = |part: u64, local: &Mat| {
            self.features
                .iter()
                .filter(|f| f.component == part)
                .any(|f| matches!(&f.kind, FeatureKind::Mirror { plane: PlaneRef::Custom { plane }, .. } if same(&reflection(plane), local)))
        };
        let hands: Vec<(u64, u64, Mat)> = self
            .assembly
            .mirrors
            .iter()
            .filter_map(|m| Some((*parts.get(&m.source)?, *parts.get(&m.occurrence)?, m.local)))
            .filter(|(source, part, local)| source != part && opposite(*part, local))
            .collect();
        let mut changed = vec![(component, was)];
        let mut seen = std::collections::BTreeSet::from([component]);
        while let Some((source, was)) = changed.pop() {
            let now = self.components.iter().find(|c| c.id == source).and_then(|c| c.physical_override);
            for (_, part, local) in hands.iter().filter(|(of, ..)| *of == source) {
                let image = |o: Option<PhysicalOverride>| o.and_then(|o| mirrored_override(&o, local));
                if let Some(c) = self.components.iter_mut().find(|c| c.id == *part && c.physical_override == image(was))
                    && seen.insert(*part)
                {
                    changed.push((*part, std::mem::replace(&mut c.physical_override, image(now))));
                    if given && c.physical_override.is_none() {
                        lost.push(*part);
                    }
                }
            }
        }
        lost
    }
}

/// Whether `m` is a reflection in a plane: rigid and turned inside out, as the kernel judges it,
/// finite and in range.
pub fn is_reflection(m: &Mat) -> bool {
    m.iter().flatten().all(|v| v.is_finite())
        && m[3][..3].iter().all(|v| v.abs() <= 1e9)
        && [m[0][3], m[1][3], m[2][3]].iter().all(|v| v.abs() < 1e-9)
        && (m[3][3] - 1.0).abs() < 1e-9
        && solidcraft_kernel::affine::is_rigid(m, 1e-6, 1e-9)
        && solidcraft_kernel::affine::linear_determinant(m) < 0.0
}

/// The mirror plane of `m` in world coordinates.
pub fn world_plane(doc: &Document, st: Option<&ModelState>, plane: &PlaneRef, frame: u64) -> Result<Plane> {
    world_plane_in(doc, st, plane, frame, &doc.component_transform(frame), &doc.evaluation_values())
}

/// [`world_plane`], given where component `frame` is placed in the world (`f`) and the values of
/// the design's parameters (`vals`).
fn world_plane_in(doc: &Document, st: Option<&ModelState>, plane: &PlaneRef, frame: u64, f: &Mat, vals: &BTreeMap<String, Value>) -> Result<Plane> {
    let pl = match (plane, st) {
        (PlaneRef::Face { anchor: Some(anchor), plane: saved, at, .. }, Some(st)) => {
            doc.resolve_face_anchor_saved(anchor, frame, st, Some((saved, *at)))?.0
        }
        _ => doc.resolve_plane_in(vals, plane, 0, frame, st)?,
    };
    Plane::new(crate::apply_point(f, pl.origin), crate::apply_vector(f, pl.x), crate::apply_vector(f, pl.y))
        .ok_or_else(|| DocError::Invalid("the mirror plane is degenerate".into()))
}

/// Where relation `m` places its occurrence, within that occurrence's parent: the source's
/// world placement reflected across the plane, then reflected in the part's own plane.
pub fn mirrored_transform(doc: &Document, st: Option<&ModelState>, m: &OccurrenceMirror) -> Result<Mat> {
    placed_by(&mut Lookup::searching(doc), st, m)
}

/// What placing a mirrored occurrence looks up in the design: one mirror searches the design for
/// each, and following them all gathers the lookups once ([`Lookup::gathered`]). Searching the
/// whole design for each of many mirrors cost seconds on every refresh.
struct Lookup<'a> {
    doc: &'a Document,
    gathered: Option<Gathered<'a>>,
    /// A part's mid-plane square to an axis, once worked out.
    mids: HashMap<(u64, usize), Option<Plane>>,
    /// The values of the design's parameters, once worked out: working them out for each mirror
    /// cost seconds on every refresh of a design with many parameters and mirrors.
    vals: Option<BTreeMap<String, Value>>,
}

/// The first occurrence with each id and of each component, as a search of the design finds
/// them, and where the world places the first with each id.
struct Gathered<'a> {
    at: HashMap<u64, &'a Occurrence>,
    first: HashMap<u64, &'a Occurrence>,
    worlds: HashMap<u64, Mat>,
}

impl<'a> Lookup<'a> {
    fn searching(doc: &'a Document) -> Self {
        Self { doc, gathered: None, mids: HashMap::new(), vals: None }
    }

    fn gathered(doc: &'a Document) -> Self {
        let (mut at, mut first, mut worlds) = (HashMap::new(), HashMap::new(), HashMap::new());
        for (o, world) in doc.occurrences.iter().zip(crate::joints::occurrence_worlds(doc)) {
            if let std::collections::hash_map::Entry::Vacant(e) = at.entry(o.id) {
                e.insert(o);
                worlds.insert(o.id, world);
            }
            first.entry(o.component).or_insert(o);
        }
        Self { doc, gathered: Some(Gathered { at, first, worlds }), mids: HashMap::new(), vals: None }
    }

    /// The occurrence with id `id`.
    fn occurrence(&self, id: u64) -> Option<&'a Occurrence> {
        match &self.gathered {
            Some(g) => g.at.get(&id).copied(),
            None => self.doc.occurrences.iter().find(|o| o.id == id),
        }
    }

    /// [`crate::joints::occurrence_world`] of the occurrence with id `id`.
    fn world(&self, id: u64) -> Mat {
        match &self.gathered {
            Some(g) => g.worlds.get(&id).copied().unwrap_or_else(|| crate::joints::occurrence_world(self.doc, id)),
            None => crate::joints::occurrence_world(self.doc, id),
        }
    }

    /// [`Document::component_transform`].
    fn component(&self, component: u64) -> Mat {
        match &self.gathered {
            Some(g) => crate::assembly::transform_through(component, |c| g.first.get(&c).copied()),
            None => self.doc.component_transform(component),
        }
    }

    /// [`Document::evaluation_values`]: a plane's offset or origin like `1 - w` reads its bare
    /// number in the design's unit, as the features read it (#31221).
    fn values(&mut self) -> &BTreeMap<String, Value> {
        let doc = self.doc;
        self.vals.get_or_insert_with(|| doc.evaluation_values())
    }

    /// [`mid_plane`] of what `component` shows, square to `axis`.
    fn mid(&mut self, st: &ModelState, component: u64, axis: usize) -> Option<Plane> {
        let doc = self.doc;
        *self.mids.entry((component, axis)).or_insert_with(|| mid_plane(&component_shape(doc, st, component), axis))
    }
}

/// [`mirrored_transform`], with the design's lookups made through `lookup`.
fn placed_by(lookup: &mut Lookup, st: Option<&ModelState>, m: &OccurrenceMirror) -> Result<Mat> {
    let doc = lookup.doc;
    let lost = |id: u64| DocError::Invalid(format!("occurrence {id} of a mirror no longer exists"));
    let target = lookup.occurrence(m.occurrence).ok_or_else(|| lost(m.occurrence))?;
    let Some(source_occurrence) = lookup.occurrence(m.source) else {
        return Err(lost(m.source));
    };
    if !is_reflection(&m.local) {
        return Err(DocError::Invalid("a mirror's own reflection is not a reflection".into()));
    }
    let frame = lookup.component(m.frame);
    let s = reflection(&world_plane_in(doc, st, &m.plane, m.frame, &frame, lookup.values())?);
    let source = lookup.world(m.source);
    // Another placement of the same part reflects in the mid-plane the part has now: it moves
    // when the part changes size. (An opposite hand is its own part, whose Mirror feature holds
    // the plane it was made in.)
    let mut own = m.local;
    if let Some(st) = st
        && source_occurrence.component == target.component
        && let Some(axis) = (0..3).find(|i| m.local.get(*i).and_then(|column| column.get(*i)).is_some_and(|v| *v < 0.0))
        && let Some(mid) = lookup.mid(st, target.component, axis)
    {
        own = reflection(&mid);
    }
    let world = crate::mat_mul(&crate::mat_mul(&s, &source), &own);
    let parent = lookup.component(target.parent);
    let inverse = crate::mat_inverse(&parent).ok_or_else(|| DocError::Invalid("the mirrored occurrence's parent is singular".into()))?;
    let local = crate::mat_mul(&inverse, &world);
    if !crate::valid_transfer_matrix(&local) {
        return Err(DocError::Invalid("the mirrored placement is not a rigid move".into()));
    }
    Ok(local)
}

/// What an open says of the mirrored occurrences `doc`, a design as it opened, holds elsewhere
/// than this version mirrors them. A design saved before #31221 placed them by the millimetre
/// reading of a plane offset or origin like `1 - w`; the refresh that ends the open moves them,
/// and they must not move without a word. Nothing is said, and nothing worked out, of a design
/// in millimetres or without such a plane.
pub fn moving_after_open(doc: &Document, st: Option<&ModelState>) -> Vec<String> {
    /// The most occurrences named one by one.
    const NAMED: usize = 20;
    let in_millimetres = crate::expr::unit_info(doc.units.trim()).is_none_or(|(_, scale)| scale == 1.0);
    if in_millimetres || doc.assembly.mirrors.is_empty() {
        return Vec::new();
    }
    let reads = |json: serde_json::Result<String>| json.is_ok_and(|json| crate::eval::plane_length_in_design_unit(&json));
    if !doc.assembly.mirrors.iter().any(|m| reads(serde_json::to_string(&m.plane)))
        && !doc.features.iter().any(|f| reads(serde_json::to_string(&f.kind)))
    {
        return Vec::new();
    }
    let moves: HashMap<u64, Mat> = follow(doc, st).0.into_iter().collect();
    let moving: Vec<&Occurrence> = doc
        .occurrences
        .iter()
        .filter(|o| moves.get(&o.id).is_some_and(|to| to.iter().flatten().zip(o.transform.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-6)))
        .collect();
    let mut said: Vec<String> = moving
        .iter()
        .take(NAMED)
        .map(|o| {
            format!(
                "{} is mirrored elsewhere than where the design was saved: a plane offset or origin like `1 - w` now reads its bare number in the design's unit ({})",
                o.name,
                doc.units.trim()
            )
        })
        .collect();
    if moving.len() > NAMED {
        said.push(format!("{} more mirrored occurrences are elsewhere for the same reason", moving.len() - NAMED));
    }
    said
}

/// The occurrences whose placement the design's mirror relations change, with where they go,
/// and a message for each relation that cannot be followed now. A relation whose occurrence or
/// source is gone is listed in the third value, to be dropped.
#[allow(clippy::type_complexity)]
pub fn follow(doc: &Document, st: Option<&ModelState>) -> (Vec<(u64, Mat)>, Vec<String>, Vec<usize>) {
    let (mut moves, mut notes, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    if doc.assembly.mirrors.is_empty() {
        return (moves, notes, gone);
    }
    let mut lookup = Lookup::gathered(doc);
    for (k, m) in doc.assembly.mirrors.iter().enumerate().take(MAX_MIRRORS) {
        if lookup.occurrence(m.occurrence).is_none() || lookup.occurrence(m.source).is_none() || m.occurrence == m.source {
            gone.push(k);
            continue;
        }
        match placed_by(&mut lookup, st, m) {
            Ok(t) => {
                let now = lookup.occurrence(m.occurrence).map(|o| o.transform);
                let same = now.is_some_and(|n| n.iter().flatten().zip(t.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-12));
                if !same {
                    moves.push((m.occurrence, t));
                }
            }
            Err(e) => notes.push(e.to_string()),
        }
    }
    (moves, notes, gone)
}

/// What a component shows, decided on the exact B-rep: its bodies and, through its occurrences,
/// those of the components inside it, each with where it stands in the component's own frame.
#[derive(Default)]
pub struct ComponentShape<'a> {
    /// Each body with its frame to the component's.
    parts: Vec<(&'a Body, Mat)>,
}

/// The most bodies a component's shape gathers.
const MAX_SHAPE_BODIES: usize = 10_000;

impl<'a> ComponentShape<'a> {
    /// The shape of `parts`: bodies, each with its frame to the component's. A body placed by a
    /// singular matrix is left out.
    pub fn new(parts: impl IntoIterator<Item = (&'a Body, Mat)>) -> Self {
        let parts = parts.into_iter().take(MAX_SHAPE_BODIES).filter(|(_, at)| crate::mat_inverse(at).is_some()).collect();
        Self { parts }
    }

    /// Whether the component shows nothing.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Each body placed in the component's frame, by the kernel.
    fn placed(&self) -> Option<Vec<Body>> {
        self.parts.iter().map(|(body, at)| solidcraft_kernel::transform_matrix(body, *at).ok()).collect()
    }

    /// The box of the shape in the component's frame: each placed body's exact box.
    fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut out: Option<(Vec3, Vec3)> = None;
        for body in self.placed()? {
            let b = body.exact_bounds().unwrap_or_else(|_| body.outline_bounds());
            if !(b.min.is_finite() && b.max.is_finite()) || b.min.x > b.max.x || b.min.y > b.max.y || b.min.z > b.max.z {
                continue;
            }
            out = Some(out.map_or((b.min, b.max), |(lo, hi)| (lo.min(b.min), hi.max(b.max))));
        }
        out
    }
}

/// The shape a component shows (its bodies and, through its occurrences, those of the
/// components inside it), in its own frame.
pub fn component_shape<'a>(doc: &Document, st: &'a ModelState, component: u64) -> ComponentShape<'a> {
    let mut parts = Vec::new();
    let owners = doc.model_body_components(st);
    let mut stack = vec![(component, crate::IDENTITY, 0usize)];
    while let Some((c, at, depth)) = stack.pop() {
        if depth > 64 || parts.len() >= MAX_SHAPE_BODIES {
            break;
        }
        for (b, owner) in st.bodies.iter().zip(&owners) {
            if *owner != c {
                continue;
            }
            let m = doc.model_body_offset(b).map_or(at, |offset| crate::mat_mul(&at, offset));
            parts.push((&b.body, m));
        }
        for o in doc.active_occurrences().filter(|o| o.parent == c && c != 0).take(10_000) {
            stack.push((o.component, crate::mat_mul(&at, &o.transform), depth + 1));
        }
    }
    ComponentShape::new(parts)
}

/// The plane of the part's own frame through the middle of its box, square to `axis` (0, 1,
/// 2: X, Y, Z), or `None` for a part with nothing to show.
pub fn mid_plane(shape: &ComponentShape, axis: usize) -> Option<Plane> {
    let b = shape.bounds()?;
    let c = (b.0 + b.1) * 0.5;
    let n = [Vec3::X, Vec3::Y, Vec3::Z].get(axis).copied()?;
    Plane::from_normal(c, n)
}

/// Whether the part `shape` shows is its own mirror image in `pl`, as the kernel decides on its
/// exact faces and edges. A shape the kernel cannot decide (a mesh body) is not.
pub fn symmetric_about(shape: &ComponentShape, pl: &Plane) -> bool {
    let Some(placed) = shape.placed() else { return false };
    let parts: Vec<&Body> = placed.iter().collect();
    !parts.is_empty() && solidcraft_kernel::mirror_symmetric(&parts, pl.origin, pl.normal()).ok().flatten() == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(lo: Vec3, hi: Vec3) -> Body {
        solidcraft_kernel::box_solid(lo, hi).unwrap()
    }

    fn shape(bodies: &[Body]) -> ComponentShape<'_> {
        ComponentShape::new(bodies.iter().map(|b| (b, crate::IDENTITY)))
    }

    #[test]
    fn a_reflection_in_a_plane_is_its_own_inverse_and_turns_inside_out() {
        let pl = Plane::from_normal(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
        let m = reflection(&pl);
        assert!(is_reflection(&m));
        assert!(!is_reflection(&crate::IDENTITY));
        let twice = crate::mat_mul(&m, &m);
        assert!(crate::is_identity(&twice), "{twice:?}");
        // A point on the plane stays, a point off it goes to the other side.
        let on = pl.origin + pl.x * 3.0;
        assert!((crate::apply_point(&m, on) - on).len() < 1e-12);
        let off = pl.origin + pl.normal() * 2.0;
        assert!((crate::apply_point(&m, off) - (pl.origin - pl.normal() * 2.0)).len() < 1e-12);
    }

    /// The centre (5, 6, 7) and all six entries of an inertia mirrored by hand. Across x = 20 the
    /// centre goes to x 35 and xy and xz change sign. Across the slanted plane x + y = 10 a point
    /// (x, y, z) goes to (10 - y, 10 - x, z), so xx and yy change places, xy stays, and xz and yz
    /// change places with their sign. Mirrored twice it is the source again.
    #[test]
    fn a_mirrored_override_has_the_mirrored_centre_and_inertia() {
        let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-12);
        let source = PhysicalOverride { mass: 3.0, com: Some([5.0, 6.0, 7.0]), inertia: Some([0.02, 0.03, 0.04, 0.001, 0.002, 0.003]) };
        let slanted = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0));
        let cases = [
            ((Vec3::new(20.0, 0.0, 0.0), Vec3::X), [35.0, 6.0, 7.0], [0.02, 0.03, 0.04, -0.001, -0.002, 0.003]),
            (slanted, [4.0, 5.0, 7.0], [0.03, 0.02, 0.04, 0.001, -0.003, -0.002]),
        ];
        for ((at, normal), com, inertia) in cases {
            let m = reflection(&Plane::from_normal(at, normal).unwrap());
            let image = mirrored_override(&source, &m).unwrap();
            assert_eq!(image.mass, 3.0);
            assert!(near(&image.com.unwrap(), &com) && near(&image.inertia.unwrap(), &inertia), "{normal:?}: {image:?}");
            let back = mirrored_override(&image, &m).unwrap();
            assert!(near(&back.com.unwrap(), &source.com.unwrap()) && near(&back.inertia.unwrap(), &source.inertia.unwrap()), "{back:?}");
        }
        // What is left to be worked out from the bodies stays so.
        let only_mass = PhysicalOverride { mass: 3.0, com: None, inertia: None };
        assert_eq!(mirrored_override(&only_mass, &reflection(&Plane::XY)), Some(only_mass));
    }

    #[test]
    fn a_block_is_symmetric_about_its_mid_planes_and_an_l_is_not() {
        let plate = [block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 5.0))];
        let plate = shape(&plate);
        for axis in 0..3 {
            assert!(symmetric_about(&plate, &mid_plane(&plate, axis).unwrap()), "axis {axis}");
        }
        // Not about a plane off its middle.
        assert!(!symmetric_about(&plate, &Plane::from_normal(Vec3::new(10.0, 0.0, 0.0), Vec3::X).unwrap()));
        // An L: a base and an upright at one end. Symmetric across Y only.
        let l = [block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 5.0)), block(Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 30.0, 35.0))];
        let l = shape(&l);
        assert!(!symmetric_about(&l, &mid_plane(&l, 0).unwrap()));
        assert!(symmetric_about(&l, &mid_plane(&l, 1).unwrap()));
        assert!(!symmetric_about(&l, &mid_plane(&l, 2).unwrap()));
        // A body wholly inside another, off centre, changes nothing the part shows.
        let nested = [block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)), block(Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0))];
        let nested = shape(&nested);
        for axis in 0..3 {
            assert!(symmetric_about(&nested, &mid_plane(&nested, axis).unwrap()), "nested, axis {axis}");
        }
        // A small off-centre hole, far finer than any sampling, breaks the symmetry across it.
        let drilled = solidcraft_kernel::boolean(
            &block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)),
            &block(Vec3::new(31.0, 49.95, -1.0), Vec3::new(31.1, 50.05, 11.0)),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let drilled = [drilled];
        let drilled = shape(&drilled);
        assert!(!symmetric_about(&drilled, &mid_plane(&drilled, 0).unwrap()));
        assert!(symmetric_about(&drilled, &mid_plane(&drilled, 1).unwrap()));
        assert!(!symmetric_about(&ComponentShape::default(), &Plane::XY));
        assert!(mid_plane(&ComponentShape::default(), 0).is_none());
    }

    /// The most mirrors and occurrences a design holds: 10,000 mirrors among 100,000 placements
    /// of a part, half of them inside a subassembly placed turned, half of the planes in its frame.
    /// Every refresh follows them all: each mirror looked through the whole design several times
    /// (15.9 s on the code before, on an M-series Mac); now the design is looked through once.
    /// Each mirror goes where it goes on its own.
    #[test]
    fn following_the_most_mirrors_looks_through_the_design_once() {
        let mut doc = Document::new("mirrors");
        let a = doc.add_component(Some("A"), 0).unwrap();
        let sub = doc.add_component(Some("Sub"), 0).unwrap();
        // A quarter turn about Z, and moved.
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -3.0, 2.0, 1.0]];
        doc.occurrences.iter_mut().filter(|o| o.component == sub).for_each(|o| o.transform = turned);
        let first = doc.occurrences.iter().find(|o| o.component == a).cloned().unwrap();
        while doc.occurrences.len() < 100_000 {
            let k = doc.occurrences.len();
            let mut o = first.clone();
            (o.id, o.name, o.parent) = (doc.allocate_model_id().unwrap(), format!("A:{k}"), if k.is_multiple_of(2) { sub } else { 0 });
            o.transform[3][0] = k as f64;
            doc.occurrences.push(o);
        }
        let plane = PlaneRef::Custom { plane: Plane::from_normal(Vec3::new(-7.0, 0.0, 0.0), Vec3::new(1.0, 0.2, 0.0)).unwrap() };
        let local = reflection(&Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::X).unwrap());
        let ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).collect();
        for k in 0..MAX_MIRRORS {
            let (occurrence, source) = (ids[ids.len() - 2 - 2 * k], ids[ids.len() - 1 - 2 * k]);
            let frame = if k.is_multiple_of(2) { sub } else { 0 };
            doc.assembly.mirrors.push(OccurrenceMirror { occurrence, source, plane: plane.clone(), frame, local });
        }
        let st = ModelState::default();
        let started = std::time::Instant::now();
        let (moves, notes, gone) = follow(&doc, Some(&st));
        let took = started.elapsed();
        assert_eq!((moves.len(), notes.len(), gone.len()), (MAX_MIRRORS, 0, 0));
        for (m, (id, t)) in doc.assembly.mirrors.iter().zip(&moves).step_by(97) {
            assert_eq!(*id, m.occurrence);
            assert_eq!(*t, mirrored_transform(&doc, Some(&st), m).unwrap(), "mirror of {}", m.source);
        }
        // Seconds before; a small part of one now. The bound leaves room for a slow machine.
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    }

    /// The most mirrors a design keeps, with 20,000 parameters, the planes placed by the last of
    /// them: every refresh follows them all, and worked out the parameters' values again for each
    /// mirror (seconds on the code before, on an M-series Mac); now once. Each mirror goes where
    /// it goes on its own.
    #[test]
    fn following_the_most_mirrors_works_out_the_parameters_once() {
        let mut doc = Document::new("mirrors");
        let a = doc.add_component(Some("A"), 0).unwrap();
        for k in 0..20_000 {
            doc.params.push(crate::Param {
                name: format!("p{k}"),
                expr: format!("{} mm", k + 1),
                unit: "mm".into(),
                comment: String::new(),
                model: false,
            });
        }
        let first = doc.occurrences.iter().find(|o| o.component == a).cloned().unwrap();
        while doc.occurrences.len() < 2 * MAX_MIRRORS {
            let k = doc.occurrences.len();
            let mut o = first.clone();
            (o.id, o.name) = (doc.allocate_model_id().unwrap(), format!("A:{k}"));
            o.transform[3][0] = k as f64;
            doc.occurrences.push(o);
        }
        let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: crate::Expr::new("p19999") };
        let local = reflection(&Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::X).unwrap());
        let ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).collect();
        for k in 0..MAX_MIRRORS {
            let (occurrence, source) = (ids[2 * k], ids[2 * k + 1]);
            doc.assembly.mirrors.push(OccurrenceMirror { occurrence, source, plane: plane.clone(), frame: 0, local });
        }
        let st = ModelState::default();
        let started = std::time::Instant::now();
        let (moves, notes, gone) = follow(&doc, Some(&st));
        let took = started.elapsed();
        assert_eq!((moves.len(), notes.len(), gone.len()), (MAX_MIRRORS, 0, 0));
        for (m, (id, t)) in doc.assembly.mirrors.iter().zip(&moves).step_by(97) {
            assert_eq!(*id, m.occurrence);
            assert_eq!(*t, mirrored_transform(&doc, Some(&st), m).unwrap(), "mirror of {}", m.source);
        }
        // The source at x = k is mirrored across x = 20,000 mm.
        let source = doc.occurrences.iter().find(|o| o.id == doc.assembly.mirrors[0].source).unwrap().transform[3][0];
        assert!((moves[0].1[3][0] - (40_000.0 - source)).abs() < 1e-6, "{:?}", moves[0].1[3]);
        // Many seconds before; a small part of one now. The bound leaves room for a slow machine.
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }
}
