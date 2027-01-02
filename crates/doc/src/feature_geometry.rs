//! The geometry a feature holds, each piece with its role: the points that pick faces (moved
//! with the feature, and the source of its persistent face names), other positions, directions,
//! planes, construction references, a primitive's placement point and its profile selections.
//! The walk (`crate::walk`) is behind `transform_geometry`, `face_points`, `profile_sels` and
//! `point_expr`.

use cad_values::Vec3;

use crate::walk::{PickOn, Walk};
use crate::{AxisRef, FeatureKind, PatternKind, PointExpr, ProfileSel};

/// Keep a Thread's saved pick bits when resolving its persistent face name only rounds the point.
/// An upstream move, or a refused distance, keeps the newly resolved point instead.
pub fn restored_thread_pick(saved: Vec3, resolved: Vec3) -> Vec3 {
    let saved_coords = [saved.x, saved.y, saved.z];
    let resolved_coords = [resolved.x, resolved.y, resolved.z];
    let (Ok(change), Ok(saved_scale), Ok(resolved_scale)) = (
        solidcraft_kernel::points::point_distance(saved_coords, resolved_coords),
        solidcraft_kernel::points::point_distance(saved_coords, [0.0; 3]),
        solidcraft_kernel::points::point_distance(resolved_coords, [0.0; 3]),
    ) else {
        return resolved;
    };
    let roundoff = 8.0 * f64::EPSILON * saved_scale.value.max(resolved_scale.value).max(1.0);
    if roundoff.is_finite() && change.value <= roundoff { saved } else { resolved }
}

/// A piece of a feature's geometry: `V` is `&Vec3` or `&mut Vec3`, and so on for the others.
pub(crate) enum Geo<V, P, G, E, S> {
    /// A point that picks a face: it moves with the feature and names the face it picks.
    Pick(V),
    /// A point that picks a face but stays where it is when the feature is moved (an Emboss
    /// cylinder, chosen in its component's frame).
    Pinned(V),
    /// Any other position (an edge pick, an axis origin, a fold line): it moves with the feature.
    Pos(V),
    /// A direction: it turns with the feature.
    Dir(V),
    Plane(P),
    /// A construction axis's or point's reference to the model.
    Construct(G),
    /// A primitive's placement point (length expressions).
    Placement(E),
    /// A primitive's axis (unitless expressions): it turns with the feature, and never moves.
    DirExpr(E),
    /// A profile selection, with its sketch.
    Profiles(u64, S),
}

impl FeatureKind {
    /// The points that pick faces (shell, draft, offset and replace faces, a hole's placement and
    /// `to`, an extrude's `to` and `from`…), in the order of the feature's persistent face names.
    pub fn face_points_mut(&mut self) -> Vec<&mut Vec3> {
        let mut v = Vec::new();
        self.walk_geometry_mut(&mut |g| {
            if let Geo::Pick(p) | Geo::Pinned(p) = g {
                v.push(p);
            }
        });
        v
    }

    /// The fields of the picks a feature that names no body finds its body by. A patch's `points` are
    /// not: they only guide its surface.
    pub const BODY_PICKS: [&'static str; 4] = ["faces", "face", "edges", "position"];

    /// Whether `edited` names no body either and has the same picks to find it by: a saved feature
    /// edited so stays on the body it was made on ([`crate::Feature::exact_box_pick`]).
    pub fn finds_body_as(&self, edited: &FeatureKind) -> bool {
        let (Ok(was), Ok(now)) = (serde_json::to_value(self), serde_json::to_value(edited)) else { return false };
        now.get("body").is_none_or(serde_json::Value::is_null) && Self::BODY_PICKS.iter().all(|field| was.get(field) == now.get(field))
    }

    /// Read-only view of [`FeatureKind::face_points_mut`].
    pub fn face_points(&self) -> Vec<Vec3> {
        let mut v = Vec::new();
        self.walk_geometry(&mut |g| {
            if let Geo::Pick(p) | Geo::Pinned(p) = g {
                v.push(*p);
            }
        });
        v
    }

    /// The fields of this kind that hold face points (a feature's `faces`, a hole's `position`,
    /// an extrude's `extent.to`: a dotted path reaches into a nested field, so an edit of only
    /// `extent.distance` is not one): the fields whose names an edit that sends them stores fresh, even when the point sent is
    /// the stored one (#16661). A field this lists but the kind has no point in is harmless. The faces a
    /// sweep is square to are not one: they are sent whole with every change of its angle, and count as
    /// picked again only where a point or their body is another ([`FeatureKind::same_sweep_faces`]).
    pub fn face_point_fields(&self) -> &'static [&'static str] {
        match self {
            FeatureKind::Fillet { .. }
            | FeatureKind::Shell { .. }
            | FeatureKind::Draft { .. }
            | FeatureKind::OffsetFace { .. }
            | FeatureKind::DeleteFace { .. }
            | FeatureKind::ReplaceFace { .. }
            | FeatureKind::SurfaceOffset { .. }
            | FeatureKind::SurfaceMidsurface { .. }
            | FeatureKind::SurfaceMatch { .. }
            | FeatureKind::SurfaceFair { .. }
            | FeatureKind::SurfaceRebuild { .. }
            | FeatureKind::SurfaceConvertToNurbs { .. }
            | FeatureKind::Pattern { .. } => &["faces"],
            FeatureKind::SurfaceMorph { .. } => &["faces", "base_face", "control_face"],
            FeatureKind::PartingDraft { .. } => &["exclude"],
            FeatureKind::SplitFace { .. } => &["faces", "face_bodies", "tool"],
            FeatureKind::Split { .. } => &["tool", "tool_faces"],
            FeatureKind::SurfaceTrim { .. } => &["tool"],
            FeatureKind::SurfaceFillet { .. } | FeatureKind::SurfaceChamfer { .. } => &["a", "b"],
            FeatureKind::Hole { .. } => &["position", "to"],
            FeatureKind::Boss { .. } | FeatureKind::SnapFit { .. } | FeatureKind::Rest { .. } => &["position"],
            FeatureKind::Thread { .. } => &["face", "up_to"],
            FeatureKind::ShaftSpline { .. } => &["shaft", "shaft_start", "bore", "bore_start"],
            FeatureKind::SheetConvert { .. } | FeatureKind::Lip { .. } | FeatureKind::SurfaceUntrim { .. } | FeatureKind::SurfaceRuled { .. } => {
                &["face"]
            }
            FeatureKind::Emboss { .. } | FeatureKind::Dome { .. } | FeatureKind::TransformFace { .. } => &["face"],
            FeatureKind::EditFace { .. } => &["face"],
            FeatureKind::Revolve { .. } => &["to"],
            FeatureKind::Extrude { .. } | FeatureKind::SurfaceExtrude { .. } => &["extent.to", "extent.from", "extent.to2"],
            FeatureKind::SurfaceExtend { .. } => &["face", "up_to"],
            _ => &[],
        }
    }

    /// Whether `edited` is square to the same picks of the same body as this sweep, whatever their
    /// angle: its saved face names stay good, where the points can be out of date (an earlier
    /// feature moved the faces). `true` for two features that are square to none.
    pub fn same_sweep_faces(&self, edited: &FeatureKind) -> bool {
        match (self.sweep_faces(), edited.sweep_faces()) {
            (Some(was), Some(now)) => was.body == now.body && was.faces == now.faces,
            (was, now) => was.is_none() && now.is_none(),
        }
    }

    /// The body a feature that works on one body's faces names (shell, draft, split, offset,
    /// delete and replace face, surface offset, the placed plastic features, sheet metal
    /// conversion, ruled surface, untrim, Split Body's tool face): its face points pick faces of
    /// that body.
    pub fn face_body(&self) -> Option<&str> {
        match self {
            FeatureKind::Fillet { body, .. }
            | FeatureKind::Shell { body, .. }
            | FeatureKind::Dome { body, .. }
            | FeatureKind::Draft { body, .. }
            | FeatureKind::PartingDraft { body, .. }
            | FeatureKind::Dogbone { body, .. }
            | FeatureKind::OffsetFace { body, .. }
            | FeatureKind::DeleteFace { body, .. }
            | FeatureKind::ReplaceFace { body, .. }
            | FeatureKind::SurfaceOffset { body, .. }
            | FeatureKind::SurfaceMidsurface { body, .. }
            | FeatureKind::Boss { body, .. }
            | FeatureKind::Lip { body, .. }
            | FeatureKind::SnapFit { body, .. }
            | FeatureKind::Rest { body, .. } => body.as_deref(),
            FeatureKind::SplitFace { body, face_bodies, .. } if face_bodies.is_empty() => body.as_deref(),
            FeatureKind::TransformFace { body, .. }
            | FeatureKind::SheetConvert { body, .. }
            | FeatureKind::SheetSurfaceConvert { body, .. }
            | FeatureKind::SheetRecognize { body, .. }
            | FeatureKind::SurfaceRuled { body, .. }
            | FeatureKind::SurfaceExtend { body, .. }
            | FeatureKind::SurfaceMatch { body, .. }
            | FeatureKind::SurfaceRebuild { body, .. }
            | FeatureKind::SurfaceConvertToNurbs { body, .. }
            | FeatureKind::EditFace { body, .. } => Some(body.as_ref()),
            FeatureKind::SurfaceUntrim { face, .. } | FeatureKind::Split { tool: Some(face), .. } => Some(face.body.as_ref()),
            FeatureKind::Pattern { faces, faces_body, .. } if !faces.is_empty() => faces_body.as_deref(),
            _ => None,
        }
    }

    /// Whether face point `slot` of a Shaft Spline, in the order the geometry walk gives its points, is a face
    /// the teeth start from (`shaft_start`, `bore_start`). Such a face only says which end of the round face the
    /// teeth start at, and the point saved for it says so as well.
    pub fn spline_start_slot(&self, slot: usize) -> bool {
        let FeatureKind::ShaftSpline { shaft, shaft_start, bore, bore_start, .. } = self else { return false };
        let points = [(shaft.is_some(), false), (shaft_start.is_some(), true), (bore.is_some(), false), (bore_start.is_some(), true)];
        points.into_iter().filter(|(given, _)| *given).nth(slot).is_some_and(|(_, start)| start)
    }

    /// The recorded body for a Thread target face slot; its optional Up To face has no target body.
    pub fn thread_target_body(&self, slot: usize) -> Option<&str> {
        let FeatureKind::Thread { target_bodies, up_to, .. } = self else { return None };
        let has_up_to = matches!(up_to, Some(crate::ThreadLimit::Face(_)));
        if slot == 1 && has_up_to {
            return None;
        }
        let index = if slot == 0 { 0 } else { slot.checked_sub(usize::from(has_up_to))? };
        target_bodies.get(index).map(AsRef::as_ref)
    }

    /// Whether face point `slot` of a Thread picks a face to thread (its first face and each
    /// added one), not its optional Up To face.
    pub fn thread_face_slot(&self, slot: usize) -> bool {
        let FeatureKind::Thread { up_to, .. } = self else { return false };
        !(slot == 1 && matches!(up_to, Some(crate::ThreadLimit::Face(_))))
    }

    /// The face point slot of the face a Surface Extend goes up to: after its reference face, where
    /// it has one (#35407). `None` for an extension up to anything else, and for another feature.
    pub fn extend_target_slot(&self) -> Option<usize> {
        match self {
            FeatureKind::SurfaceExtend { face, up_to: Some(crate::ExtendTo::Face(_)), .. } => Some(usize::from(face.is_some())),
            _ => None,
        }
    }

    /// The body a face point slot picks a face of, when each slot names its own body: a Thread's
    /// target faces, Split Face across bodies, the `a` and `b` faces of Surface Fillet and Surface Chamfer, the faces a
    /// sweep is square to, the tool face of Split Face, Surface Trim and Surface Extend, a Surface Extend's reference
    /// face, which comes before its tool face, and the reference faces of Morph. The point is named, and found again, on
    /// that body only.
    pub fn face_slot_body(&self, slot: usize) -> Option<&str> {
        match self {
            FeatureKind::SurfaceFillet { a, b, .. } | FeatureKind::SurfaceChamfer { a, b, .. } => match slot {
                0 => Some(a.body.0.as_str()),
                1 => Some(b.body.0.as_str()),
                _ => None,
            },
            FeatureKind::SplitFace { faces, face_bodies, tool, .. } => {
                if slot == faces.len() {
                    tool.as_ref().map(|tool| tool.body.as_ref())
                } else {
                    face_bodies.get(slot).map(AsRef::as_ref)
                }
            }
            FeatureKind::SurfaceTrim { tool: Some(face), .. } if slot == 0 => Some(face.body.as_ref()),
            FeatureKind::SurfaceExtend { body, face: Some(_), .. } if slot == 0 => Some(body.as_ref()),
            FeatureKind::SurfaceExtend { up_to: Some(crate::ExtendTo::Face(face)), .. } if self.extend_target_slot() == Some(slot) => {
                Some(face.body.as_ref())
            }
            FeatureKind::Sweep { .. } | FeatureKind::SurfaceSweep { .. } => {
                self.sweep_faces().filter(|on| slot < on.faces.len()).map(|on| on.body.as_ref())
            }
            // After the faces it morphs: the base face, then the target face, each only when picked.
            FeatureKind::SurfaceMorph { faces, base, base_face, control, control_face, .. } => {
                let base = base_face.is_some().then_some(base.0.as_str());
                let control = control_face.is_some().then_some(control.0.as_str());
                base.into_iter().chain(control).nth(slot.checked_sub(faces.len())?)
            }
            _ => self.thread_target_body(slot),
        }
    }

    /// The feature's profile selections, each with its sketch.
    pub fn profile_sels_mut(&mut self) -> Vec<(u64, &mut ProfileSel)> {
        let mut v = Vec::new();
        self.walk_geometry_mut(&mut |g| {
            if let Geo::Profiles(sketch, sel) = g {
                v.push((sketch, sel));
            }
        });
        v
    }

    /// Read-only view of [`FeatureKind::profile_sels_mut`].
    pub fn profile_sels(&self) -> Vec<(u64, &ProfileSel)> {
        let mut v = Vec::new();
        self.walk_geometry(&mut |g| {
            if let Geo::Profiles(sketch, sel) = g {
                v.push((sketch, sel));
            }
        });
        v
    }

    /// The construction axis the feature turns about, found again on each evaluation as one placement
    /// of its component has it, and the path of that placement, empty for the first
    /// ([`crate::Document::axis_author_path`]). A Form Revolve always has it from the first.
    pub fn placed_axis(&self) -> Option<(crate::FeatureId, &[u64])> {
        match self {
            FeatureKind::Revolve { axis: AxisRef::Construction { feature, author_path }, .. }
            | FeatureKind::SurfaceRevolve { axis: AxisRef::Construction { feature, author_path }, .. }
            | FeatureKind::Coil { axis_ref: Some(AxisRef::Construction { feature, author_path }), .. }
            | FeatureKind::Pattern { pattern: PatternKind::Circular { axis_feature: Some(feature), author_path, .. }, .. } => {
                Some((*feature, author_path))
            }
            _ => None,
        }
    }

    /// [`FeatureKind::placed_axis`], its path to change.
    pub fn placed_axis_mut(&mut self) -> Option<(crate::FeatureId, &mut Vec<u64>)> {
        match self {
            FeatureKind::Revolve { axis: AxisRef::Construction { feature, author_path }, .. }
            | FeatureKind::SurfaceRevolve { axis: AxisRef::Construction { feature, author_path }, .. }
            | FeatureKind::Coil { axis_ref: Some(AxisRef::Construction { feature, author_path }), .. }
            | FeatureKind::Pattern { pattern: PatternKind::Circular { axis_feature: Some(feature), author_path, .. }, .. } => {
                Some((*feature, author_path))
            }
            _ => None,
        }
    }

    /// Whether a pick inside the feature's definition (a construction's reference, a plane, an
    /// axis on the model, a To object) stands on a point or curve of sketch `sketch`, which it
    /// holds by that point's or curve's id, or on a face, edge or vertex whose persistent name
    /// contains `face`. Neither is among [`FeatureKind::input_sketches`] or the feature's own
    /// face and edge names. A pick nested too deep to read counts as one.
    pub fn picks_named(&self, sketch: u64, face: &str) -> bool {
        self.stands_on(&|on| match on {
            PickOn::SketchPoint { sketch: of, .. } | PickOn::SketchCurve { sketch: of } => of == sketch,
            PickOn::Named(name) => name.contains(face),
        })
    }

    /// Whether a pick inside the feature's definition is a `hit` ([`FeatureKind::picks_named`]
    /// says which picks those are).
    pub(crate) fn stands_on(&self, hit: &dyn Fn(PickOn<'_>) -> bool) -> bool {
        let mut found = false;
        self.walk_geometry(&mut |g| match g {
            Geo::Construct(g) => found |= g.stands_on(hit, 0),
            Geo::Plane(p) => found |= p.stands_on(hit, 0),
            _ => {}
        });
        found
    }

    /// A primitive's placement point (length expressions). Its coordinates are not inputs:
    /// they get no parameter names and keep bare numbers in mm whatever the design's units, as
    /// every other position does; renames and users still find them.
    pub fn point_expr_mut(&mut self) -> Option<&mut PointExpr> {
        let mut found = None;
        self.walk_geometry_mut(&mut |g| {
            if let Geo::Placement(p) = g {
                found = Some(p);
            }
        });
        found
    }

    /// Read-only view of [`FeatureKind::point_expr_mut`].
    pub fn point_expr(&self) -> Option<&PointExpr> {
        let mut found = None;
        self.walk_geometry(&mut |g| {
            if let Geo::Placement(p) = g {
                found = Some(p);
            }
        });
        found
    }
}
