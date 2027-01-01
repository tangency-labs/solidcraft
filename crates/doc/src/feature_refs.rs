//! References from a feature to the rest of the design: the sketches it is built from (by id),
//! the features it names (patterned and mirrored features and construction planes by id since
//! #1134, construction axes and points since #28953; frame corner members, still by name) and the bodies it
//! works on (by name). The walk (`crate::walk`) is behind
//! `input_sketches`, `remap_refs` and `remap_bodies`.

use std::collections::BTreeMap;

use crate::walk::Walk;
use crate::{BodyName, Document, FeatureId, FeatureKind, FeatureName, PathEntry, PatternKind, SketchId, SweepRail};

/// A reference a feature holds: `S` is `&SketchId` or `&mut SketchId`, and so on. `Feature`
/// carries a feature id (pattern and mirror seeds, construction planes, axes and points);
/// `FeatureName` carries a feature name, for the references that are still keyed by name (frame
/// corner members).
pub(crate) enum Ref<S, F, N, B> {
    Sketch(S),
    Feature(F),
    FeatureName(N),
    Body(B),
}

/// How a feature that has the whole of a sketch line is left with one piece of it when a Break or
/// Trim cuts the line ([`Document::left_on_one_piece`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOn {
    /// A Frame Member that lists the line: its member there (`body`, where the member has a name of
    /// its own) ends at the cut.
    ListedLine { body: Option<String> },
    /// A Frame Member on every line of the sketch: the same, and each other piece gets a new member.
    /// `turned`: the line's member has a turn of its own, which the new ones don't get.
    EveryLine { body: Option<String>, turned: bool },
    /// An edge flange or a hem on the side of a sheet that the line draws.
    SheetSide,
}

/// References inside the joint-origin frames used by the new tool features. Align keeps its
/// existing walk; a tool's sketch-point snap is an input sketch even though JointOrigin's
/// general walk only carries expressions.
fn amalgam_frame_dependencies(frame: &crate::AlignFrame) -> (Vec<u64>, Vec<u64>) {
    fn walk(value: &impl Walk, sketches: &mut Vec<u64>, features: &mut Vec<u64>) {
        value.walk_refs(&mut |reference| match reference {
            Ref::Sketch(id) => {
                sketches.push(id.0);
                features.push(id.0);
            }
            Ref::Feature(id) => features.push(id.0),
            _ => {}
        });
    }
    let (mut sketches, mut features) = (Vec::new(), Vec::new());
    let crate::AlignFrame::Origin { origin } = frame else { return (sketches, features) };
    for name in origin.snap.face_names() {
        // With the pattern that copied the face and the features a piece of it is told apart by.
        match crate::persistent_name::FaceName::parse(name) {
            Ok(name) => features.extend(name.features().into_iter().map(|id| id.0)),
            Err(_) => features.extend(crate::persistent_name::made_by(name)),
        }
    }
    let mut snap = &origin.snap;
    loop {
        use crate::joints::{AlignmentRef, AxisRef, AxisTarget, Snap, XRef};
        let x = match snap {
            Snap::FaceCenter { x, .. }
            | Snap::CircleCenter { x, .. }
            | Snap::SketchPoint { x, .. }
            | Snap::Plane { x, .. }
            | Snap::Axis { x, .. } => x.as_ref(),
            _ => None,
        };
        if let Some(XRef::Reference { reference, .. }) = x {
            match reference {
                AlignmentRef::SketchLine { sketch, .. } => {
                    sketches.push(*sketch);
                    features.push(*sketch);
                }
                AlignmentRef::Construction { feature } | AlignmentRef::ConstructionPlane { feature } => features.push(*feature),
                _ => {}
            }
        }
        match snap {
            Snap::SketchPoint { sketch, .. } => {
                sketches.push(*sketch);
                features.push(*sketch);
            }
            Snap::Plane { plane, .. } => walk(plane.as_ref(), &mut sketches, &mut features),
            Snap::Axis { axis, .. } => match axis.as_ref() {
                AxisRef::Target(AxisTarget::Construction { feature }) => features.push(feature.0),
                AxisRef::Target(AxisTarget::Geo { geo }) => walk(geo, &mut sketches, &mut features),
                _ => {}
            },
            Snap::BetweenFaces { snap: Some(inner), .. } => {
                snap = inner;
                continue;
            }
            _ => {}
        }
        break;
    }
    (sketches, features)
}

fn remap_amalgam_frame(frame: &mut crate::AlignFrame, ids: &BTreeMap<u64, u64>) {
    fn walk(value: &mut impl Walk, ids: &BTreeMap<u64, u64>) {
        value.walk_refs_mut(&mut |reference| match reference {
            Ref::Sketch(id) => {
                if let Some(mapped) = ids.get(&id.0) {
                    id.0 = *mapped;
                }
            }
            Ref::Feature(id) => {
                if let Some(mapped) = ids.get(&id.0) {
                    id.0 = *mapped;
                }
            }
            _ => {}
        });
    }
    let crate::AlignFrame::Origin { origin } = frame else { return };
    if let Some(sketch) = origin.snap.sketch_feature_mut()
        && let Some(mapped) = ids.get(sketch)
    {
        *sketch = *mapped;
    }
    if let Some(feature) = origin.snap.secondary_axis_feature_mut()
        && let Some(mapped) = ids.get(feature)
    {
        *feature = *mapped;
    }
    let mut snap = &mut origin.snap;
    loop {
        use crate::joints::{AxisRef, AxisTarget, Snap};
        match snap {
            Snap::Plane { plane, .. } => walk(plane.as_mut(), ids),
            Snap::Axis { axis, .. } => match axis.as_mut() {
                AxisRef::Target(AxisTarget::Construction { feature }) => {
                    if let Some(mapped) = ids.get(&feature.0) {
                        feature.0 = *mapped;
                    }
                }
                AxisRef::Target(AxisTarget::Geo { geo }) => walk(geo, ids),
                _ => {}
            },
            Snap::BetweenFaces { snap: Some(inner), .. } => {
                snap = inner;
                continue;
            }
            _ => {}
        }
        break;
    }
}

impl Document {
    /// The features, by name, that a cut of the line `curve` of sketch `sketch` in several pieces
    /// leaves on the one that keeps its id, where [`Self::follow_split_curve`] gives the pieces to
    /// others. A flange with a profile of its own is left out: it need not run along the whole side.
    /// So is one whose edge isn't named by the line, as on a sheet recognized in a solid, where the
    /// pieces stay one side.
    pub fn left_on_one_piece(&self, sketch: u64, curve: &str) -> Vec<(String, LeftOn)> {
        let active = || self.features.iter().filter(|f| !f.suppressed);
        let sides: Vec<String> = active()
            .filter(|f| matches!(&f.kind, FeatureKind::SheetBase { sketch: s, .. } if s.0 == sketch))
            .map(|f| format!("F{}:side:{curve}", f.id))
            .collect();
        let on_side = |edges: &[String]| edges.iter().any(|name| name.split('|').any(|face| sides.iter().any(|side| side == face)));
        let turned_by_a_step = |frame: u64| {
            active().any(|f| matches!(&f.kind, FeatureKind::FrameMemberTurn { member, .. } if member.feature.0 == frame && member.line == curve))
        };
        let left = |f: &crate::Feature| match &f.kind {
            FeatureKind::FrameMember { path_sketch: Some(s), continuous: false, names, turns, .. } if s.0 == sketch => {
                let groups = crate::frame::member_groups(&f.kind);
                let body = names.get(curve).cloned();
                if groups.iter().any(|g| g.lines.iter().any(|l| l == curve)) {
                    Some(LeftOn::ListedLine { body })
                } else if groups.iter().all(|g| g.lines.is_empty()) {
                    Some(LeftOn::EveryLine { body, turned: turns.contains_key(curve) || turned_by_a_step(f.id) })
                } else {
                    None
                }
            }
            FeatureKind::SheetFlange { profile: None, .. } | FeatureKind::SheetHem { .. } => on_side(&f.edge_names).then_some(LeftOn::SheetSide),
            _ => None,
        };
        active().filter_map(|f| Some((f.name.clone(), left(f)?))).collect()
    }

    /// Input sketches with saved joint-origin seeds resolved in this design.
    pub fn feature_input_sketches(&self, kind: &FeatureKind) -> Vec<u64> {
        let mut sketches = kind.input_sketches();
        if let FeatureKind::Amalgamate { seeds, .. } = kind {
            for seed in seeds {
                if let crate::amalgam::AmalgamSeed::SavedOrigin { .. } = seed
                    && let Ok(frame) = seed.frame(self)
                {
                    sketches.extend(amalgam_frame_dependencies(&frame).0);
                }
            }
        }
        sketches.sort_unstable();
        sketches.dedup();
        sketches
    }

    /// Sketches whose deletion deletes this feature, including a saved origin's sketch.
    pub fn feature_deleted_with_sketches(&self, kind: &FeatureKind) -> Vec<u64> {
        if matches!(kind, FeatureKind::SurfaceTspline { .. }) { Vec::new() } else { self.feature_input_sketches(kind) }
    }

    /// Timeline references with a saved origin's live geometry included.
    pub fn feature_references(&self, kind: &FeatureKind) -> Vec<u64> {
        let mut features = kind.referenced_features();
        if let FeatureKind::Amalgamate { seeds, .. } = kind {
            for seed in seeds {
                if let crate::amalgam::AmalgamSeed::SavedOrigin { .. } = seed
                    && let Ok(frame) = seed.frame(self)
                {
                    features.extend(amalgam_frame_dependencies(&frame).1);
                }
            }
        }
        features.sort_unstable();
        features.dedup();
        features
    }

    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces`: every feature that
    /// lists the curve now lists all of them.
    pub fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let changed: Vec<(u64, FeatureKind)> = self
            .features
            .iter()
            .filter_map(|f| {
                let mut kind = f.kind.clone();
                kind.follow_split_curve(sketch, curve, pieces);
                (kind != f.kind).then_some((f.id, kind))
            })
            .collect();
        for (id, kind) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.kind = kind;
            }
        }
    }
}

/// A curve a Fillet or Chamfer drew across a corner: `sides` are the ids of the curves that end
/// at its two ends, and `gone` the curves it used up whole (removed, or left as construction).
struct Joined<'a> {
    sides: [&'a [String]; 2],
    gone: &'a [String],
    new: &'a str,
}

impl Joined<'_> {
    /// Where the new curve goes in a list whose curves of the edited sketch are `mine` (`None`
    /// for another sketch's): the places to drop, and the place to put it, both counted in the
    /// list as it is. `None` when the list does not run through the corner.
    fn place(&self, mine: &[Option<&str>]) -> Option<(Vec<usize>, usize)> {
        let side = |ids: &[String]| mine.iter().position(|c| c.is_some_and(|c| ids.iter().any(|i| i == c)));
        let drop: Vec<usize> = mine.iter().enumerate().filter(|(_, c)| c.is_some_and(|c| self.gone.iter().any(|g| g == c))).map(|(i, _)| i).collect();
        let [a, b] = self.sides.map(side);
        let at = match (a, b) {
            // The corner where a closed list's last curve meets its first: the new one goes last.
            (Some(a), Some(b)) if a != b && self.wraps(mine, a.min(b), a.max(b)) => mine.len(),
            (Some(a), Some(b)) if a != b => a.min(b) + 1,
            (Some(_), _) | (_, Some(_)) => *drop.first()?,
            // Both sides used up whole, so no curve meets the new one: the list named them both.
            _ if drop.len() > 1 => *drop.first()?,
            _ => return None,
        };
        Some((drop, at))
    }

    /// Whether the sides at `lo` and `hi` are the first and last curves the list keeps, and the
    /// list closes there: a curve it keeps lies between them, or a used-up one outside them.
    fn wraps(&self, mine: &[Option<&str>], lo: usize, hi: usize) -> bool {
        let gone = |c: &Option<&str>| c.is_some_and(|c| self.gone.iter().any(|g| g == c));
        let (mut between, mut outside) = ((false, false), false);
        for (i, c) in mine.iter().enumerate() {
            if i < lo || i > hi {
                if !gone(c) {
                    return false;
                }
                outside = true;
            } else if i > lo && i < hi {
                if gone(c) { between.0 = true } else { between.1 = true }
            }
        }
        !between.0 && (between.1 || outside)
    }

    fn put<T>(list: &mut Vec<T>, (drop, at): (Vec<usize>, usize), new: T) {
        let at = at.saturating_sub(drop.iter().filter(|&&i| i < at).count());
        for i in drop.into_iter().rev() {
            if i < list.len() {
                list.remove(i);
            }
        }
        list.insert(at.min(list.len()), new);
    }

    fn ids(&self, list: &mut Vec<String>) {
        let mine: Vec<Option<&str>> = list.iter().map(|c| Some(c.as_str())).collect();
        if list.iter().all(|c| c != self.new)
            && let Some(place) = self.place(&mine)
        {
            Self::put(list, place, self.new.to_string());
        }
    }
}

impl Document {
    /// A Fillet or Chamfer in sketch `sketch` drew curve `new` across a corner: every list of
    /// curves that runs through the corner lists it too. `sides` are the curves ending at its two
    /// ends and `gone` those the corner used up.
    pub fn follow_joined_curve(&mut self, sketch: u64, sides: [&[String]; 2], gone: &[String], new: &str) {
        let joined = Joined { sides, gone, new };
        let changed: Vec<(u64, FeatureKind)> = self
            .features
            .iter()
            .filter_map(|f| {
                let mut kind = f.kind.clone();
                kind.follow_joined_curve(sketch, &joined);
                (kind != f.kind).then_some((f.id, kind))
            })
            .collect();
        for (id, kind) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.kind = kind;
            }
        }
    }
}

/// A list of a feature's curves: the ids of one sketch's curves, or a path's entries, each with
/// its sketch.
enum CurveList<'a> {
    Ids(SketchId, &'a mut Vec<String>),
    Path(SketchId, &'a mut Vec<PathEntry>),
}

impl FeatureKind {
    /// The sheet metal body that a feature working on one sheet names, `Some(None)` where it leaves
    /// it to its pick. `None` for another feature, and for a tab, a bead and a corner join, which
    /// find their sheet by trying each.
    pub(crate) fn sheet_body(&self) -> Option<&Option<BodyName>> {
        match self {
            FeatureKind::SheetFlange { body, .. }
            | FeatureKind::SheetHem { body, .. }
            | FeatureKind::SheetPath { body, .. }
            | FeatureKind::SheetFold { body, .. }
            | FeatureKind::SheetJog { body, .. }
            | FeatureKind::SheetPerforate { body, .. }
            | FeatureKind::SheetUnfold { body, .. } => Some(body),
            _ => None,
        }
    }

    /// [`Self::sheet_body`], to change.
    pub(crate) fn sheet_body_mut(&mut self) -> Option<&mut Option<BodyName>> {
        match self {
            FeatureKind::SheetFlange { body, .. }
            | FeatureKind::SheetHem { body, .. }
            | FeatureKind::SheetPath { body, .. }
            | FeatureKind::SheetFold { body, .. }
            | FeatureKind::SheetJog { body, .. }
            | FeatureKind::SheetPerforate { body, .. }
            | FeatureKind::SheetUnfold { body, .. } => Some(body),
            _ => None,
        }
    }

    /// The frames an Amalgam Tag reads: its seat.
    fn amalgam_frames(&self) -> Vec<&crate::AlignFrame> {
        match self {
            FeatureKind::AmalgamTag { seat, .. } => seat.iter().collect(),
            FeatureKind::Amalgamate { seeds, .. } => seeds
                .iter()
                .filter_map(|seed| match seed {
                    crate::amalgam::AmalgamSeed::Frame { frame, .. } => Some(frame),
                    crate::amalgam::AmalgamSeed::SavedOrigin { .. } => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn follow_joined_curve(&mut self, sketch: u64, joined: &Joined) {
        match self {
            // The line and the curves are one chain.
            FeatureKind::Split { sketch: Some(s), line: Some(line), curves, .. } if s.0 == sketch => {
                let mut all: Vec<String> = std::iter::once(line.clone()).chain(curves.iter().cloned()).collect();
                joined.ids(&mut all);
                if !all.is_empty() {
                    *line = all.remove(0);
                    *curves = all;
                }
            }
            // A boundary has one side for each curve, at most four: it takes no more.
            FeatureKind::SurfaceBoundary { .. } => {}
            // A patch's 3D loop is found by its ids, sorted (#34059).
            FeatureKind::Patch { sketch: Some(s), spatial_loops, .. } if s.0 == sketch => {
                for curves in spatial_loops {
                    joined.ids(curves);
                    curves.sort_unstable();
                }
            }
            _ => self.curve_lists(&mut |list| match list {
                CurveList::Ids(of, ids) if of.0 == sketch => joined.ids(ids),
                CurveList::Ids(..) => {}
                CurveList::Path(path_sketch, entries) => {
                    let mine: Vec<Option<&str>> = entries
                        .iter()
                        .map(|e| {
                            let (of, c) = e.split(path_sketch);
                            (of.0 == sketch).then_some(c)
                        })
                        .collect();
                    if mine.contains(&Some(joined.new)) {
                        return;
                    }
                    let Some(place) = joined.place(&mine) else { return };
                    // The new entry is saved as its neighbours are.
                    let other_sketch = mine.iter().zip(entries.iter()).any(|(m, e)| m.is_some() && matches!(e, PathEntry::OfSketch { .. }));
                    let new = if other_sketch {
                        PathEntry::OfSketch { sketch: SketchId(sketch), curve: joined.new.to_string() }
                    } else {
                        PathEntry::OfPathSketch(joined.new.to_string())
                    };
                    Joined::put(entries, place, new);
                }
            }),
        }
    }

    /// Every list of curves the feature runs along, is built from or is trimmed by.
    fn curve_lists(&mut self, visit: &mut dyn FnMut(CurveList)) {
        let rails = |rails: &mut Vec<SweepRail>, visit: &mut dyn FnMut(CurveList)| {
            for r in rails {
                visit(CurveList::Path(r.sketch, &mut r.curves));
            }
        };
        match self {
            FeatureKind::Extrude { sketch: s, thin: Some(thin), .. } => visit(CurveList::Ids(*s, &mut thin.curves)),
            FeatureKind::Loft { rails: r, centerline, .. } => {
                rails(r, visit);
                if let Some(line) = centerline {
                    visit(CurveList::Path(line.sketch, &mut line.curves));
                }
            }
            FeatureKind::SurfaceFillet { hold: Some(line), .. } => visit(CurveList::Path(line.sketch, &mut line.curves)),
            FeatureKind::Sweep { path_sketch, path, rails: r, .. } => {
                visit(CurveList::Path(*path_sketch, path));
                rails(r, visit);
            }
            FeatureKind::SurfaceSweep { sketch: s, curves, path_sketch, path, rails: r, .. } => {
                visit(CurveList::Ids(*s, curves));
                visit(CurveList::Ids(*path_sketch, path));
                rails(r, visit);
            }
            FeatureKind::Pipe { path_sketch, path, .. } | FeatureKind::Pattern { pattern: PatternKind::Path { path_sketch, path, .. }, .. } => {
                visit(CurveList::Ids(*path_sketch, path))
            }
            FeatureKind::SolidSweep { path_sketch: Some(path_sketch), path, .. } => visit(CurveList::Ids(*path_sketch, path)),
            FeatureKind::Split { sketch: Some(s), curves, .. } => visit(CurveList::Ids(*s, curves)),
            FeatureKind::Rib { sketch: s, curves, .. }
            | FeatureKind::SheetContour { sketch: s, curves, .. }
            | FeatureKind::SheetPath { sketch: s, curves, .. }
            | FeatureKind::SheetBead { sketch: s, curves, .. }
            | FeatureKind::SurfaceExtrude { sketch: s, curves, .. }
            | FeatureKind::SurfaceRevolve { sketch: s, curves, .. }
            | FeatureKind::SurfaceBoundary { sketch: s, curves, .. } => visit(CurveList::Ids(*s, curves)),
            FeatureKind::SurfaceNetwork { u, v, .. } => {
                for c in u.iter_mut().chain(v) {
                    if let Some(s) = c.sketch {
                        visit(CurveList::Ids(s, &mut c.curves));
                    }
                }
            }
            FeatureKind::SurfaceLoft { sections, rails: r, centerline, .. } => {
                for section in sections {
                    visit(CurveList::Ids(section.sketch, &mut section.curves));
                }
                rails(r, visit);
                if let Some(line) = centerline {
                    visit(CurveList::Path(line.sketch, &mut line.curves));
                }
            }
            FeatureKind::SurfaceTrim { curves: Some(t), .. } => visit(CurveList::Ids(t.sketch, &mut t.curves)),
            // Separate members would become more members; only a continuous chain stays one.
            FeatureKind::FrameMember { path_sketch: Some(s), lines, continuous: true, .. } => visit(CurveList::Ids(*s, lines)),
            _ => {}
        }
    }

    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces` (in order along it):
    /// every list of curves that names it names all the pieces instead, so a path, a wall or a
    /// sheet drawn along it keeps its whole run.
    fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let ids = |of: u64, list: &mut Vec<String>| {
            if of == sketch
                && let Some(i) = list.iter().position(|c| c == curve)
            {
                list.splice(i..=i, pieces.iter().cloned());
            }
        };
        let entries = |path_sketch: SketchId, list: &mut Vec<PathEntry>| {
            let found = list.iter().position(|e| {
                let (of, c) = e.split(path_sketch);
                of.0 == sketch && c == curve
            });
            if let Some(i) = found {
                let new: Vec<PathEntry> = match list.get(i) {
                    Some(PathEntry::OfSketch { sketch: of, .. }) => {
                        pieces.iter().map(|c| PathEntry::OfSketch { sketch: *of, curve: c.clone() }).collect()
                    }
                    _ => pieces.iter().map(|c| PathEntry::OfPathSketch(c.clone())).collect(),
                };
                list.splice(i..=i, new);
            }
        };
        match self {
            FeatureKind::Split { sketch: Some(s), line, curves, .. } if s.0 == sketch && line.as_deref() == Some(curve) => {
                // `line` stays one of the pieces; the others join its chain.
                let mut rest = pieces.to_vec();
                if let Some(i) = rest.iter().position(|p| p == curve) {
                    rest.remove(i);
                } else if !rest.is_empty() {
                    *line = Some(rest.remove(0));
                } else if !curves.is_empty() {
                    *line = Some(curves.remove(0));
                }
                curves.extend(rest);
            }
            // A loop of three or four sides. A bridge between two curves can't take a side in
            // pieces, so it is left as it is.
            FeatureKind::SurfaceBoundary { sketch: s, curves, orders, .. } => {
                if curves.len() >= 3 {
                    if s.0 == sketch
                        && orders.len() == curves.len()
                        && let Some(i) = curves.iter().position(|c| c == curve)
                        && let Some(order) = orders.get(i).copied()
                    {
                        orders.splice(i..=i, pieces.iter().map(|_| order));
                    }
                    ids(s.0, curves);
                }
            }
            // A patch's 3D loop is found by its ids, sorted. A curve deleted (no pieces) stays named:
            // its loop is gone, and the refusal says which curves it was made of (#34059).
            FeatureKind::Patch { sketch: Some(s), spatial_loops, .. } if !pieces.is_empty() => {
                for curves in spatial_loops {
                    ids(s.0, curves);
                    curves.sort_unstable();
                }
            }
            // A T-spline side along sketch curves keeps its whole run: the pieces take the cut
            // curve's place, and the kernel puts them end to end.
            FeatureKind::SurfaceTspline { attached, .. } => {
                for a in attached {
                    if let crate::tspline_surface::AttachTo::Curves { curves } = &mut a.to
                        && let Some(i) = curves.iter().position(|c| c.sketch.0 == sketch && c.curve == curve)
                    {
                        let named = pieces.iter().map(|p| crate::tspline_surface::AttachedCurve { sketch: SketchId(sketch), curve: p.clone() });
                        curves.splice(i..=i, named);
                    }
                }
            }
            _ => self.curve_lists(&mut |list| match list {
                CurveList::Ids(of, list) => ids(of.0, list),
                CurveList::Path(path_sketch, list) => entries(path_sketch, list),
            }),
        }
    }

    /// Sketches the feature is built from (profiles, paths, points): deleting one of them
    /// deletes the feature.
    pub fn input_sketches(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Sketch(id) = r {
                v.push(id.0);
            }
        });
        for frame in self.amalgam_frames() {
            for sketch in amalgam_frame_dependencies(frame).0 {
                if !v.contains(&sketch) {
                    v.push(sketch);
                }
            }
        }
        v
    }

    /// The sketches whose deletion deletes the feature with them ([`crate::Document::delete_feature`]):
    /// its [`FeatureKind::input_sketches`], but a T-spline Surface's. Its sides only run along
    /// sketch curves: the sheet, and its hand-shaped cage, stay, and such a side asks for its curves
    /// to be picked again ([`crate::tspline_surface`]).
    pub fn deleted_with_sketches(&self) -> Vec<u64> {
        match self {
            FeatureKind::SurfaceTspline { .. } => Vec::new(),
            _ => self.input_sketches(),
        }
    }

    /// Whether the feature refers to the feature `id` (by id: a patterned or mirrored feature,
    /// the construction plane a plane is built on) or names it (`name`: a construction axis or
    /// point it is built from). Used to refuse a feature built on itself (#3567).
    pub fn names_feature(&self, id: u64, name: &str) -> bool {
        let mut found = false;
        self.walk_refs(&mut |r| match r {
            Ref::Feature(x) => found |= x.0 == id,
            Ref::FeatureName(n) => found |= n.as_ref() == name,
            _ => {}
        });
        found
    }

    /// Bodies the feature works on (by name).
    pub fn input_bodies(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Body(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Sketches and features referenced by ID (`SketchId` / `FeatureId`).
    pub fn referenced_features(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| match r {
            Ref::Sketch(id) => v.push(id.0),
            Ref::Feature(id) => v.push(id.0),
            _ => {}
        });
        for frame in self.amalgam_frames() {
            for feature in amalgam_frame_dependencies(frame).1 {
                if !v.contains(&feature) {
                    v.push(feature);
                }
            }
        }
        v
    }

    /// Feature names referenced by name (`FeatureName`).
    pub fn referenced_feature_names(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::FeatureName(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Point references to sketches and features (both by id) at their copies, and references
    /// that are still keyed by name at a feature's new name (`timeline.rename`).
    pub fn remap_refs(&mut self, ids: &BTreeMap<u64, u64>, names: &BTreeMap<String, String>) {
        // The walk already gives an Amalgamate's seeds their new sketch, so what their copies'
        // faces are named after is read before it.
        let copy_names: Vec<Option<String>> = match self {
            FeatureKind::Amalgamate { seeds, .. } => seeds.iter().map(|seed| seed.copy_name().ok()).collect(),
            _ => Vec::new(),
        };
        self.walk_refs_mut(&mut |r| match r {
            Ref::Sketch(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = SketchId(*n);
                }
            }
            Ref::Feature(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = FeatureId(*n);
                }
            }
            Ref::FeatureName(name) => {
                if let Some(n) = names.get(name.as_ref()) {
                    *name = FeatureName(n.clone());
                }
            }
            Ref::Body(_) => {}
        });
        match self {
            FeatureKind::AmalgamTag { seat: Some(frame), .. } => remap_amalgam_frame(frame, ids),
            FeatureKind::Amalgamate { seeds, .. } => {
                for (seed, before) in seeds.iter_mut().zip(copy_names) {
                    if let crate::amalgam::AmalgamSeed::Frame { frame, .. } = seed {
                        remap_amalgam_frame(frame, ids);
                    }
                    seed.keep_name(before);
                }
            }
            _ => {}
        }
        // The axis a revolve or coil turns about can be a line of another sketch. The feature is not
        // built from that sketch (`input_sketches`), so the walk does not list it.
        if let Some(axis) = self.turning_axis_mut() {
            axis.remap_owner(ids);
        }
    }

    /// Point references to bodies (by name) at their copies.
    pub fn remap_bodies(&mut self, bodies: &BTreeMap<String, String>) {
        self.walk_refs_mut(&mut |r| {
            if let Ref::Body(name) = r
                && let Some(n) = bodies.get(name.as_ref())
            {
                *name = BodyName(n.clone());
            }
        });
    }
}
