//! Pasting a Point to Point Move together with bodies its points are on: the points go to the
//! copies, also those picked on a further placement of a part (`Block (Part:2)`).

use std::collections::BTreeMap;

use solidcraft_doc::construct::{GeoRef, move_delta, saved_copied_from, saved_move_frame};
use solidcraft_doc::{BodyName, Document, Feature, FeatureKind, Mat, ModelState, mat_inverse, mat_mul};

use crate::Session;

/// What a paste has copied so far, and where it puts it.
pub(super) struct Copies<'a> {
    /// The component pasted into, and the placement of it.
    pub(super) comp: u64,
    pub(super) path: &'a [u64],
    /// The copies' bodies and features, by the originals'.
    pub(super) bodies: &'a BTreeMap<String, String>,
    pub(super) features: &'a BTreeMap<u64, u64>,
    /// How each copied feature's geometry goes into the component's frame, the paste's own move
    /// included.
    pub(super) frames: &'a BTreeMap<u64, Mat>,
    /// The same without that move, by the originals' component; none for `comp`, which keeps it.
    pub(super) frame_change: &'a BTreeMap<u64, Mat>,
}

/// The placements in which the points find the copies.
struct Spots<'a> {
    doc: &'a Document,
    copies: &'a Copies<'a>,
    /// Each part's placement the points came from, by the placement they go to and the part.
    from: BTreeMap<(Vec<u64>, u64), Vec<u64>>,
    /// No two placements of a part were taken for one.
    apart: bool,
}

impl Spots<'_> {
    /// The placement of the component pasted into that shows the copy of what was picked in
    /// `component` at `path`: the one that has it where the original is, else the one pasted into.
    fn of(&mut self, component: u64, path: &[u64]) -> Vec<u64> {
        let at = if component == self.copies.comp { path.to_vec() } else { self.over(component, path).unwrap_or_else(|| self.copies.path.to_vec()) };
        for (i, id) in path.iter().enumerate() {
            let Some(o) = self.doc.occurrences.iter().find(|o| o.id == *id) else { continue };
            let above = path.get(..=i).unwrap_or(path);
            let from = self.from.entry((at.clone(), o.component)).or_insert_with(|| above.to_vec());
            self.apart &= from.as_slice() == above;
        }
        at
    }

    fn over(&self, component: u64, path: &[u64]) -> Option<Vec<u64>> {
        let change = self.copies.frame_change.get(&component)?;
        let original = self.doc.path_transform(component, path)?;
        let lies = |m: &Mat| {
            let copy = mat_mul(m, change);
            copy.iter().flatten().zip(original.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-9 * (1.0 + b.abs()))
        };
        let placements = self.doc.placements().into_iter().filter(|(c, _, m)| *c == self.copies.comp && lies(m));
        placements.map(|(_, at, _)| at).min_by_key(|at| at != self.copies.path)
    }

    /// The way in the world from the original of copied `feature`'s geometry, in `frame`, to the
    /// copy at `at`.
    fn way(&self, feature: u64, frame: &Mat, at: &[u64]) -> Option<Mat> {
        let copied = mat_mul(self.copies.frames.get(&feature)?, &mat_inverse(frame)?);
        Some(mat_mul(&self.doc.path_transform(self.copies.comp, at)?, &copied))
    }
}

/// Points the picks of `kind`, the copy of the Point to Point Move `f`, at the copies of what they
/// are on, where those lie, and has it measure in the placement of its own copied part. A pick on
/// something the paste left behind stays there. False where the copies can't tell the picks
/// apart: they were made in several placements of a part that is copied once, or on a sketch that
/// is shown in another placement than the one pasted into. The offset is then the one the
/// original has now, and the points are not to be kept.
pub(super) fn follow_copies(s: &Session, f: &Feature, kind: &mut FeatureKind, copies: &Copies) -> bool {
    let (
        FeatureKind::Move { bodies, body_features, copy_frames, point_to_point: Some(old), .. },
        FeatureKind::Move { translate, point_to_point: Some(points), .. },
    ) = (&f.kind, kind)
    else {
        return true;
    };
    let doc = s.design_document();
    let (before, now) = (s.model.state_before(f.id), s.model.state());
    let placed = doc.body_frames_with_source(&before);
    let first = doc.first_path(copies.comp);
    let mut spots = Spots { doc: &doc, copies, from: BTreeMap::new(), apart: true };
    // It measures in the part of the first body it moves, or a copying one in the part it is in.
    let measured_in = if copy_frames.is_empty() {
        let named = bodies.iter().find_map(|n| before.body(n.as_ref()));
        named
            .or_else(|| body_features.iter().flat_map(|id| before.feature_body_names(id.0)).find_map(|n| before.body(n)))
            .filter(|b| copies.bodies.contains_key(&b.name))
            .map(|b| doc.model_body_component(b))
    } else {
        Some(f.component)
    };
    if let Some(component) = measured_in {
        let path = if old.placement.is_empty() { doc.first_path(component) } else { old.placement.clone() };
        let at = spots.of(component, &path);
        points.placement = if at == first { Vec::new() } else { at };
    }
    for (pick, old) in points.picks.iter_mut().zip(&old.picks) {
        let mut way = None;
        for (name, was) in pick.bodies_mut().zip(old.clone().bodies_mut()) {
            let Some((_, own, component, path, frame)) = placed.iter().find(|(shown, ..)| *shown == was.0) else { continue };
            let Some(copy) = copies.bodies.get(own) else { continue };
            let at = spots.of(*component, path);
            *name = BodyName(doc.world_body_name(&now, copy, copies.comp, &at));
            way = before.body(own).and_then(|b| spots.way(b.feature, frame, &at));
        }
        if let Some(id) = drawn_on(&old.geo).filter(|id| copies.features.contains_key(id))
            && let Some(drawn) = s.clipboard.iter().find(|x| x.id == id)
        {
            let path = doc.first_path(drawn.component);
            let at = spots.of(drawn.component, &path);
            // A sketch or construction point is shown in its part's first placement alone.
            spots.apart &= at == first;
            way = doc.path_transform(drawn.component, &path).and_then(|frame| spots.way(id, &frame, &at));
        }
        if let Some(way) = way {
            pick.geo.map_points(&mut |at| *at = solidcraft_doc::apply_point(&way, *at), &mut |_| {});
        }
    }
    if !spots.apart
        && let Some(offset) = offset_now(&s.doc, f, &before)
    {
        *translate = solidcraft_doc::point_expr(offset);
        points.captured = translate.each_ref().map(|e| e.as_str().to_owned());
    }
    spots.apart
}

/// The sketch or construction point a pick is on.
fn drawn_on(geo: &GeoRef) -> Option<u64> {
    match geo {
        GeoRef::SketchPoint { sketch, .. } | GeoRef::SketchCurve { sketch, .. } => Some(*sketch),
        GeoRef::ConstructPoint { feature } => Some(feature.0),
        GeoRef::Snap { of, .. } => drawn_on(of),
        _ => None,
    }
}

/// The offset the points of the Move `f` give in `before`, the model just before it. None where
/// one of them is gone: the saved offset is the last one measured then.
fn offset_now(doc: &Document, f: &Feature, before: &ModelState) -> Option<cad_values::Vec3> {
    let FeatureKind::Move { point_to_point: Some(points), .. } = &f.kind else { return None };
    let world = solidcraft_doc::world_state(doc, before).ok()?;
    let frame = saved_move_frame(doc, before, f).ok()?;
    let taken = |i| saved_copied_from(doc, before, &world, f, i).ok();
    move_delta(doc, &world, &points.picks, &frame, &[taken(0)?, taken(1)?]).ok()
}
