//! Which end of a through bore its Hole feature drilled it from (`inspect.holes`, #41973).
//!
//! The bore keeps no record of it, and its wall doesn't tell: a cylinder's axis points either way,
//! by how its tool was built and whether its body was mirrored. The faces its two ends lie in do.
//! Just after the feature the drilling direction says which of them it starts in; a turned,
//! mirrored or copied body has them under the same names, so they tell the start there too.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use solidcraft_geom::prelude::*;
use solidcraft_kernel::{FaceSurface, affine};

use crate::eval::{ToolFrames, evaluation_values, hole_spots, targets_as_shown};
use crate::expr::Value;
use crate::persistent_name::{FaceName, Suffix};
use crate::{Document, FeatureKind, HoleKind, Model, ModelBody, ModelState};

/// The faces that meet a bore's wall at its low and its high end along a direction, by [`key`].
type Ends = [Vec<String>; 2];

/// The walls of one feature's bores in one state, by [`key`]: each face's body and index.
struct Walls {
    state: Arc<ModelState>,
    by_key: HashMap<String, Vec<(usize, usize)>>,
}

/// The starts of the bores of a design's Hole features, each worked out once.
pub struct BoreStarts<'a> {
    doc: &'a Document,
    model: &'a Model,
    values: OnceCell<BTreeMap<String, Value>>,
    /// The ends of each wall just after it was drilled, its start first, in each body it is in.
    drilled: RefCell<HashMap<String, Rc<Vec<Ends>>>>,
    /// The walls of a Hole feature in the state after a feature, by both ids, and the way it
    /// drills in the frame of that state; `None` when that is not known.
    after: RefCell<HashMap<[u64; 2], Option<Rc<(Walls, Vec3)>>>>,
    /// The walls of the body last asked about, by its name.
    now: RefCell<Option<(String, HashMap<String, Vec<usize>>)>>,
}

impl<'a> BoreStarts<'a> {
    pub fn new(doc: &'a Document, model: &'a Model) -> Self {
        BoreStarts { doc, model, values: OnceCell::new(), drilled: RefCell::default(), after: RefCell::default(), now: RefCell::default() }
    }

    /// The unit direction, along the axis of the wall `face` of `b`, a body of the final model or
    /// of the world state, from the end a Hole feature drilled that bore from into the material.
    /// `None` when no Hole feature drilled it, or the faces at its ends don't tell them apart.
    pub fn into_material(&self, b: &ModelBody, face: usize) -> Option<Vec3> {
        let names = crate::naming::face_names(b);
        let name = FaceName::parse(names.get(face)?).ok()?;
        if !name.is_hole_bore() {
            return None;
        }
        // The copies of its whole body the wall is in: the faces at its ends were copied with it.
        let copies = self.body_copies(&name)?;
        let drilled = self.drilled(&name);
        if drilled.is_empty() {
            return None;
        }
        let axis = axis_of(b, face)?;
        let walls = {
            let mut now = self.now.borrow_mut();
            if now.as_ref().is_none_or(|(body, _)| *body != b.name) {
                let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
                for (i, name) in names.iter().enumerate() {
                    if let Some(name) = FaceName::parse(name).ok().filter(FaceName::is_hole_bore) {
                        by_key.entry(key(&name, &[])).or_default().push(i);
                    }
                }
                *now = Some((b.name.clone(), by_key));
            }
            now.as_ref().and_then(|(_, by_key)| by_key.get(&key(&name, &[])).cloned())?
        };
        let [low, high] = ends(b, &walls, axis, &copies)?;
        // A face only the start lies in, found at the low end, says the bore starts there, and so
        // for the other three; one that a later feature made says nothing.
        let vote: i32 = drilled
            .iter()
            .map(|[start, exit]| {
                let side = |at: &[String]| -> i32 { at.iter().map(|f| i32::from(start.contains(f)) - i32::from(exit.contains(f))).sum() };
                side(&low) - side(&high)
            })
            .sum();
        match vote {
            0 => None,
            v if v > 0 => Some(axis),
            _ => Some(-axis),
        }
    }

    /// The ends of the bore with the wall `name` just after it was drilled; none when not known.
    fn drilled(&self, name: &FaceName) -> Rc<Vec<Ends>> {
        let key = key(name, &[]);
        if let Some(known) = self.drilled.borrow().get(&key) {
            return known.clone();
        }
        let found = Rc::new(self.find_drilled(name).unwrap_or_default());
        self.drilled.borrow_mut().insert(key, found.clone());
        found
    }

    fn find_drilled(&self, name: &FaceName) -> Option<Vec<Ends>> {
        let id = name.made_by()?.0;
        let FeatureKind::Hole { hole, .. } = &self.doc.feature(id)?.kind else { return None };
        // A copy of the hole itself is drilled again, from faces of its own.
        let mut copies: Vec<Suffix> = name.suffixes.iter().filter(|s| matches!(s, Suffix::Copy { .. })).cloned().collect();
        copies.truncate(copies.len() - self.body_copies(name)?.len());
        let first = self.after(id, id)?;
        let original = key(&FaceName { base: name.base.clone(), suffixes: Vec::new() }, &[]);
        let (walls, way) = &*first;
        let of = |walls: &Walls, wall: &str, way: &dyn Fn(Vec3) -> Vec3| -> Vec<Ends> {
            let mut bodies: Vec<(usize, Vec<usize>)> = Vec::new();
            for &(body, face) in walls.by_key.get(wall).into_iter().flatten() {
                match bodies.iter_mut().find(|(b, _)| *b == body) {
                    Some((_, faces)) => faces.push(face),
                    None => bodies.push((body, vec![face])),
                }
            }
            bodies
                .iter()
                .filter_map(|(body, faces)| {
                    let b = walls.state.bodies.get(*body)?;
                    ends(b, faces, way(axis_of(b, *faces.first()?)?), &[])
                })
                .collect()
        };
        let Some(Suffix::Copy { feature: copier, .. }) = copies.last() else {
            return Some(of(walls, &original, &|_| *way));
        };
        // A drill point's bore is built another way than a plain one, and a copy may need the
        // other, whose wall runs the other way: then the first one's doesn't tell the copy's.
        let tip = matches!(
            hole,
            HoleKind::Drilled { .. } | HoleKind::Counterbore { tip_angle: Some(_), .. } | HoleKind::Countersink { tip_angle: Some(_), .. }
        );
        if copies.len() > 1 || tip {
            return None;
        }
        // The copy is drilled by the same kind of tool, so its wall runs along or against the way
        // it was drilled as the first one's does.
        let &(body, face) = walls.by_key.get(&original)?.first()?;
        let b = walls.state.bodies.get(body)?;
        // In a sheet made from surfaces the first hole is cut into the panel's outline, by no tool.
        if walls.state.surface_sheets.iter().any(|sheet| sheet.body == b.name) {
            return None;
        }
        let along = cosine(axis_of(b, face)?, *way) > 0.0;
        let copied = self.after(id, copier.0)?;
        let copy = key(&FaceName { base: name.base.clone(), suffixes: copies }, &[]);
        Some(of(&copied.0, &copy, &|axis| if along { axis } else { -axis }))
    }

    /// The copies of its whole body the wall `name` is in, first to last, after any copy of the
    /// hole itself. `None` with a copy made another way.
    fn body_copies(&self, name: &FaceName) -> Option<Vec<Suffix>> {
        let mut out = Vec::new();
        for suffix in name.suffixes.iter().rev() {
            let Suffix::Copy { feature, .. } = suffix else { continue };
            if self.copies_features(feature.0)? {
                break;
            }
            out.insert(0, suffix.clone());
        }
        Some(out)
    }

    /// Whether the Pattern or Mirror `id` copies features by making them again; `false` when it
    /// copies bodies, and `None` for anything else.
    fn copies_features(&self, id: u64) -> Option<bool> {
        match &self.doc.feature(id)?.kind {
            FeatureKind::Pattern { features, faces, bodies, .. } if faces.is_empty() && features.is_empty() != bodies.is_empty() => {
                Some(bodies.is_empty())
            }
            FeatureKind::Mirror { features, bodies, .. } if features.is_empty() != bodies.is_empty() => Some(bodies.is_empty()),
            _ => None,
        }
    }

    /// The walls the Hole feature `hole` has in the model just after the feature `after`, and, for
    /// the hole itself, the way it drills there, both where the bodies are shown (as the evaluator
    /// drills them).
    fn after(&self, hole: u64, after: u64) -> Option<Rc<(Walls, Vec3)>> {
        if let Some(known) = self.after.borrow().get(&[hole, after]) {
            return known.clone();
        }
        let found = self.find_after(hole, after).map(Rc::new);
        self.after.borrow_mut().insert([hole, after], found.clone());
        found
    }

    fn find_after(&self, hole: u64, after: u64) -> Option<(Walls, Vec3)> {
        let result = self.model.result(after).filter(|r| !r.skipped && r.error.is_none())?;
        let before = self.model.state_before(after);
        // Only the bodies the feature changed have walls it made.
        let changed: Vec<bool> =
            result.state.bodies.iter().map(|b| !b.body.is_mesh() && before.body(&b.name).is_none_or(|old| !old.body.same_shape(&b.body))).collect();
        let (state, way) = if hole == after {
            let f = self.doc.feature(hole)?;
            let _frames = ToolFrames::install(self.doc, f, &before);
            let before = targets_as_shown(&before, f, &[]).ok()?;
            let (_, way, _) = hole_spots(self.doc, self.values.get_or_init(|| evaluation_values(self.doc).0), &before, f).ok()?;
            (Arc::new(targets_as_shown(&result.state, f, &[]).ok()?.into_owned()), way)
        } else {
            (result.state.clone(), Vec3::ZERO)
        };
        let start = format!("F{hole}:");
        let mut by_key: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for ((body, b), _) in state.bodies.iter().enumerate().zip(changed).filter(|(_, changed)| *changed) {
            for (face, name) in crate::naming::face_names(b).iter().enumerate().filter(|(_, n)| n.starts_with(&start)) {
                if let Some(name) = FaceName::parse(name).ok().filter(FaceName::is_hole_bore) {
                    by_key.entry(key(&name, &[])).or_default().push((body, face));
                }
            }
        }
        Some((Walls { state, by_key }, way))
    }
}

/// The name of a face without what tells the pieces of a split face apart, and without the last
/// `copies`; with those kept when it doesn't end in them (a face made after its body was copied).
fn key(name: &FaceName, copies: &[Suffix]) -> String {
    let mut suffixes: Vec<Suffix> = name.suffixes.iter().filter(|s| matches!(s, Suffix::Copy { .. })).cloned().collect();
    if suffixes.ends_with(copies) {
        suffixes.truncate(suffixes.len() - copies.len());
    } else {
        // Its own name would read as the face of the body copied: it is neither.
        suffixes.extend_from_slice(copies);
    }
    FaceName { base: name.base.clone(), suffixes }.to_string()
}

fn axis_of(b: &ModelBody, face: usize) -> Option<Vec3> {
    match solidcraft_kernel::face_surface(&b.body, face)? {
        FaceSurface::Cylinder { axis, .. } => Some(axis.vec()),
        _ => None,
    }
}

fn cosine(a: Vec3, b: Vec3) -> f64 {
    affine::distance_along(Vec3::ZERO.into(), b.into(), a.into())
}

/// The faces that meet the wall `faces` of `b` at its two ends along the unit `way`, the low end
/// first: those of the outermost rims only, as a bore through several walls has others between.
/// They are told by [`key`] without `copies`.
fn ends(b: &ModelBody, faces: &[usize], way: Vec3, copies: &[Suffix]) -> Option<Ends> {
    let names = crate::naming::face_names(b);
    let topology = b.body.topology();
    let mut rims: Vec<(f64, usize)> = Vec::new();
    for edge in faces.iter().flat_map(|&f| solidcraft_kernel::face_edge_indices(&b.body, f)) {
        let Some(other) = topology.edge_faces(edge).into_iter().find(|f| !faces.contains(f)) else { continue };
        let Some(curve) = b.body.edge_curve(edge) else { continue };
        let [from, to] = curve.interval();
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in (0..=8).filter_map(|k| curve.point(from + (to - from) * f64::from(k) / 8.0)) {
            let t = cosine(p, way);
            (low, high) = (low.min(t), high.max(t));
        }
        if low.is_finite() && high.is_finite() {
            rims.push(((low + high) * 0.5, other));
        }
    }
    let low = rims.iter().map(|(t, _)| *t).fold(f64::INFINITY, f64::min);
    let high = rims.iter().map(|(t, _)| *t).fold(f64::NEG_INFINITY, f64::max);
    let near = b.body.tolerance().max(1e-6);
    if !(high - low > 2.0 * near) {
        return None;
    }
    let at = |end: f64| -> Vec<String> {
        let mut out: Vec<String> = rims
            .iter()
            .filter(|(t, _)| (t - end).abs() <= near)
            .filter_map(|(_, f)| Some(key(&FaceName::parse(names.get(*f)?).ok()?, copies)))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    Some([at(low), at(high)])
}
