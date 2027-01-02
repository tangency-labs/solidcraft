//! The walks over a feature: its expressions (`params`), its references to the rest of the design
//! (`feature_refs`) and its geometry (`feature_geometry`). `#[derive(Walk)]`
//! (`solidcraft-derive`) generates them from `#[walk(...)]` roles on the fields of `FeatureKind`
//! and the types inside it, so what a field is, is written once, where it is declared. The
//! traits here carry the walks through the types the fields have: options, lists, arrays, planes
//! and construction definitions.

pub(crate) use cad_values::Vec3;

pub(crate) use crate::ProfileSel;
use crate::construct::{AxisDef, GeoRef, PointDef};
pub(crate) use crate::expr::Kind;
pub(crate) use crate::feature_geometry::Geo;
pub(crate) use crate::feature_refs::Ref;
pub(crate) use crate::params::ExprRole;
use crate::{BodyName, Dir, Expr, FacePick, FeatureId, FeatureName, PlaneRef, PointExpr, Position, SketchId};

/// An expression: its label, the expression, its kind and its role.
pub(crate) type ExprItem<'a> = (&'static str, &'a Expr, Kind, ExprRole);
pub(crate) type ExprItemMut<'a> = (&'static str, &'a mut Expr, Kind, ExprRole);
pub(crate) type RefItem<'a> = Ref<&'a SketchId, &'a FeatureId, &'a FeatureName, &'a BodyName>;
pub(crate) type RefItemMut<'a> = Ref<&'a mut SketchId, &'a mut FeatureId, &'a mut FeatureName, &'a mut BodyName>;
pub(crate) type GeoItem<'a> = Geo<&'a Vec3, &'a PlaneRef, &'a GeoRef, &'a PointExpr, &'a ProfileSel>;
pub(crate) type GeoItemMut<'a> = Geo<&'a mut Vec3, &'a mut PlaneRef, &'a mut GeoRef, &'a mut PointExpr, &'a mut ProfileSel>;

/// A value's expressions, references and geometry, each walked in order. A type with none of
/// them implements it empty.
pub(crate) trait Walk {
    fn walk_exprs<'a>(&'a self, _: &mut dyn FnMut(ExprItem<'a>)) {}
    fn walk_exprs_mut<'a>(&'a mut self, _: &mut dyn FnMut(ExprItemMut<'a>)) {}
    fn walk_refs<'a>(&'a self, _: &mut dyn FnMut(RefItem<'a>)) {}
    fn walk_refs_mut<'a>(&'a mut self, _: &mut dyn FnMut(RefItemMut<'a>)) {}
    fn walk_geometry<'a>(&'a self, _: &mut dyn FnMut(GeoItem<'a>)) {}
    fn walk_geometry_mut<'a>(&'a mut self, _: &mut dyn FnMut(GeoItemMut<'a>)) {}
}

impl Walk for String {}
impl Walk for std::sync::Arc<str> {}
impl Walk for bool {}
impl Walk for u64 {}
impl Walk for i8 {}
impl Walk for f64 {}
impl Walk for usize {}
impl Walk for cad_values::Region2 {}
impl Walk for crate::PatternAddress {
    fn walk_refs<'a>(&'a self, visit: &mut dyn FnMut(RefItem<'a>)) {
        if let Self::Steps(steps) = self {
            for step in steps.iter().skip(1) {
                step.0.walk_refs(visit);
            }
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, visit: &mut dyn FnMut(RefItemMut<'a>)) {
        if let Self::Steps(steps) = self {
            for step in steps.iter_mut().skip(1) {
                step.0.walk_refs_mut(visit);
            }
        }
    }
}
impl Walk for crate::PatternMember {
    fn walk_refs<'a>(&'a self, visit: &mut dyn FnMut(RefItem<'a>)) {
        self.0.walk_refs(visit);
        if self.1 != FeatureId::DANGLING {
            self.1.walk_refs(visit);
        }
        if let crate::PatternMemberKey::Stable(identity) = &self.2 {
            match identity {
                crate::PatternMemberIdentity::SketchPoint { sketch, .. } | crate::PatternMemberIdentity::Profile { sketch, .. } => {
                    sketch.walk_refs(visit)
                }
                crate::PatternMemberIdentity::Body { body, .. } => body.walk_refs(visit),
                crate::PatternMemberIdentity::Single => {}
            }
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, visit: &mut dyn FnMut(RefItemMut<'a>)) {
        self.0.walk_refs_mut(visit);
        if self.1 != FeatureId::DANGLING {
            self.1.walk_refs_mut(visit);
        }
        if let crate::PatternMemberKey::Stable(identity) = &mut self.2 {
            match identity {
                crate::PatternMemberIdentity::SketchPoint { sketch, .. } | crate::PatternMemberIdentity::Profile { sketch, .. } => {
                    sketch.walk_refs_mut(visit)
                }
                crate::PatternMemberIdentity::Body { body, .. } => body.walk_refs_mut(visit),
                crate::PatternMemberIdentity::Single => {}
            }
        }
    }
}
impl Walk for u32 {}
impl Walk for crate::newer_file::RawFeature {}
impl<T: Walk> Walk for Box<T> {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        self.as_ref().walk_exprs(f)
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        self.as_mut().walk_exprs_mut(f)
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.as_ref().walk_refs(f)
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.as_mut().walk_refs_mut(f)
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        self.as_ref().walk_geometry(f)
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        self.as_mut().walk_geometry_mut(f)
    }
}
impl Walk for ProfileSel {}
impl Walk for std::collections::BTreeMap<String, String> {}
impl Walk for std::collections::BTreeMap<String, f64> {}
impl Walk for std::collections::BTreeMap<String, u64> {}
impl Walk for crate::frame::Anchor {}
impl Walk for crate::frame::UpAxis {}
impl Walk for Box<crate::joint_rules::Use> {}
impl Walk for crate::frame::CornerType {}
impl Walk for crate::frame::Side {}
impl Walk for crate::frame::TrimEnd {}
impl Walk for crate::frame_cope::End {}
impl Walk for solidcraft_sketch::Sketch {
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        if let Some(delta) = &self.plane_translation {
            f(Geo::Dir(delta));
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        if let Some(delta) = &mut self.plane_translation {
            f(Geo::Dir(delta));
        }
    }
}
impl Walk for solidcraft_sketch::PatternAlignment {}
impl Walk for solidcraft_kernel::StepNode {}
// An import kept as records holds no expressions, references or names to walk.
impl Walk for Option<solidcraft_kernel::SharedRecords> {}
impl Walk for crate::document::Operation {}
impl Walk for crate::hardware_catalog::HardwareKind {}
impl Walk for solidcraft_kernel::Continuity {}
impl Walk for solidcraft_kernel::DraftCorner {}
impl Walk for solidcraft_kernel::OffsetCorners {}
impl Walk for crate::MorphMapMode {}
impl Walk for crate::document::Direction {}
impl Walk for crate::document::HoleMeasure {}
impl Walk for crate::document::PatternDistance {}
// A sheet pick names a sheet metal joint, not a body, sketch or feature, and holds no expression.
impl Walk for crate::document::SheetPick {}
impl Walk for crate::document::CellGridMode {}
impl Walk for crate::document::SolidSweepMotion {}
impl Walk for solidcraft_feature_cell_grid::data::CellShape {}
impl Walk for solidcraft_feature_cell_grid::data::DotGrid {}
impl Walk for solidcraft_feature_cell_grid::data::Clip {}
impl Walk for solidcraft_feature_cell_grid::living_hinge::data::HingeClip {}
impl Walk for crate::document::FilletFit {}
impl Walk for crate::document::FilletCorner {}
impl Walk for crate::document::FilletTurn {}
impl Walk for crate::document::FilletOverflow {}
impl Walk for crate::SavedRadii {}
impl Walk for crate::document::ChamferCorner {}
impl Walk for crate::document::ChamferMeasure {}
impl Walk for crate::dogbone::DogboneStyle {}
impl Walk for crate::dogbone::DogboneSide {}
impl Walk for crate::document::TabSlotRelief {}
impl Walk for crate::document::MeshData {}
impl Walk for crate::document::MeshConvertMethod {}
impl Walk for crate::document::RevolveConvention {}
impl Walk for crate::document::LoftTip {}
// A loft connector names the sections' own curves and edges, and holds no expression.
impl Walk for crate::document::LoftConnector {}
impl Walk for crate::document::LoftEndLeave {}
impl Walk for crate::document::RailFit {}
impl Walk for crate::document::DomeShape {}
impl Walk for crate::document::PartingMethod {}
impl Walk for crate::document::CoilSection {}
impl Walk for crate::document::CoilEndCut {}
impl Walk for crate::document::ThinSide {}
impl Walk for crate::document::ThinEnds {}
impl Walk for crate::document::PickedPlacement {}
impl Walk for crate::document::ExtendMode {}
impl Walk for crate::document::NetCounts {}
impl Walk for crate::document::NetContinuity {}
// A given net is data, not expressions, references or picks; a frame change maps its points
// (`FeatureKind::transform_geometry`).
impl Walk for crate::document::SharedNet {}
// Its displacement vectors are [f64; 3], not walked: `FeatureKind::transform_geometry` turns them.
impl Walk for crate::document::EditField {}
impl Walk for crate::document::EditFaceBase {}
// A point's index in the net and its weight: a frame change leaves both.
impl Walk for crate::document::DrivenPoint {}
impl Walk for crate::document::SplitSheet {}
impl Walk for crate::document::RuledMode {}
impl Walk for crate::document::RuledCorners {}
impl Walk for crate::document::FilletTrim {}
impl Walk for crate::document::ChamferReference {}
impl Walk for crate::document::SurfaceFilletType {}
impl Walk for crate::document::ExtrudeConvention {}
impl Walk for crate::document::FoldSide {}
impl Walk for crate::document::OffsetEdges {}
impl Walk for crate::shaft_spline::SplineForm {}
impl Walk for crate::shaft_spline::SplineMake {}
impl Walk for crate::shaft_spline::SplineCorner {}
impl Walk for crate::shaft_spline::SplineMaster {}
impl Walk for crate::thread_forms::ThreadItem {}
impl Walk for crate::thread_forms::ThreadHand {}
impl Walk for crate::thread_forms::ThreadTip {}
impl Walk for crate::thread_forms::SteepFlank {}
impl Walk for crate::MoveSpace {}
// An Align frame's joint origin: picks in its component's coordinates, found by their names.
/// A joint origin's expressions: those of the plane it is on (an offset plane's distance
/// can name a parameter), so a rename reaches a Combine's placement references and a joint origin
/// feature (#23542). Its faces and edges are persistent names, not feature references.
impl Walk for crate::joints::JointOrigin {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        self.snap.walk_exprs(f)
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        self.snap.walk_exprs_mut(f)
    }
}

impl Walk for crate::joints::Snap {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        use crate::joints::Snap;
        match self {
            Snap::Plane { plane, .. } => plane.walk_exprs(f),
            Snap::BetweenFaces { snap: Some(inner), .. } => inner.walk_exprs(f),
            _ => {}
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        use crate::joints::Snap;
        match self {
            Snap::Plane { plane, .. } => plane.walk_exprs_mut(f),
            Snap::BetweenFaces { snap: Some(inner), .. } => inner.walk_exprs_mut(f),
            _ => {}
        }
    }
}
// A Combine placement's rule (#23542).
impl Walk for crate::joints::Constraint {}

/// A reference walks itself: a sketch, a feature or a body.
macro_rules! reference {
    ($t:ty, $role:ident) => {
        impl Walk for $t {
            fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
                f(Ref::$role(self))
            }
            fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
                f(Ref::$role(self))
            }
        }
    };
}

reference!(SketchId, Sketch);
reference!(FeatureId, Feature);
reference!(FeatureName, FeatureName);
reference!(BodyName, Body);

/// A point walks itself with its role: a face pick, a position or a direction. As a plain
/// `Vec3` it also serves a field whose attribute gives it another role (`pinned`, `pick_if`).
macro_rules! point {
    ($t:ty, $role:ident) => {
        impl Walk for $t {
            fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
                f(Geo::$role(&self.0))
            }
            fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
                f(Geo::$role(&mut self.0))
            }
        }

        impl Each<Vec3> for $t {
            fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Vec3)) {
                f(&self.0)
            }
            fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut Vec3)) {
                f(&mut self.0)
            }
        }

        // An optional one, as a field that is a pick only sometimes (`pick_if`) holds it.
        impl Each<Vec3> for Option<$t> {
            fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Vec3)) {
                if let Some(t) = self {
                    f(&t.0)
                }
            }
            fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut Vec3)) {
                if let Some(t) = self {
                    f(&mut t.0)
                }
            }
        }
    };
}

point!(FacePick, Pick);
point!(Position, Pos);
point!(Dir, Dir);

/// Containers walk what they hold, in order.
macro_rules! walk_each {
    ($([$($g:tt)*] $t:ty),*) => {$(
        impl<$($g)*> Walk for $t {
            fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
                for t in self {
                    t.walk_exprs(f)
                }
            }
            fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
                for t in self {
                    t.walk_exprs_mut(f)
                }
            }
            fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
                for t in self {
                    t.walk_refs(f)
                }
            }
            fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
                for t in self {
                    t.walk_refs_mut(f)
                }
            }
            fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
                for t in self {
                    t.walk_geometry(f)
                }
            }
            fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
                for t in self {
                    t.walk_geometry_mut(f)
                }
            }
        }
    )*};
}

walk_each!([T: Walk] Option<T>, [T: Walk] Vec<T>, [T: Walk, const N: usize] [T; N]);

/// The values of a field with a role (`T`, an optional one or a list), in order.
pub(crate) trait Each<T> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T));
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T));
}

impl<T> Each<T> for T {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        f(self)
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        f(self)
    }
}

impl<T> Each<T> for Option<T> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        if let Some(t) = self {
            f(t)
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        if let Some(t) = self {
            f(t)
        }
    }
}

impl<T> Each<T> for Vec<T> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        for t in self {
            f(t)
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        for t in self {
            f(t)
        }
    }
}

impl<T, const N: usize> Each<T> for [T; N] {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        for t in self {
            f(t)
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        for t in self {
            f(t)
        }
    }
}

impl<T, const N: usize> Each<T> for Option<[T; N]> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        if let Some(a) = self {
            for t in a {
                f(t)
            }
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        if let Some(a) = self {
            for t in a {
                f(t)
            }
        }
    }
}

impl<T> Each<T> for Option<Vec<T>> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a T)) {
        for t in self.iter().flatten() {
            f(t)
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(&'a mut T)) {
        for t in self.iter_mut().flatten() {
            f(t)
        }
    }
}

/// The expressions of an expression field, each with its index and their count (for its label).
pub(crate) trait ExprField {
    fn each<'a>(&'a self, f: &mut dyn FnMut(usize, usize, &'a Expr));
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(usize, usize, &'a mut Expr));
}

impl ExprField for Expr {
    fn each<'a>(&'a self, f: &mut dyn FnMut(usize, usize, &'a Expr)) {
        f(0, 1, self)
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(usize, usize, &'a mut Expr)) {
        f(0, 1, self)
    }
}

/// A position along an edge with its radius (a variable fillet's mid radii).
impl ExprField for (f64, Expr) {
    fn each<'a>(&'a self, f: &mut dyn FnMut(usize, usize, &'a Expr)) {
        f(0, 1, &self.1)
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(usize, usize, &'a mut Expr)) {
        f(0, 1, &mut self.1)
    }
}

impl<T: ExprField> ExprField for Option<T> {
    fn each<'a>(&'a self, f: &mut dyn FnMut(usize, usize, &'a Expr)) {
        if let Some(t) = self {
            t.each(f)
        }
    }
    fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(usize, usize, &'a mut Expr)) {
        if let Some(t) = self {
            t.each_mut(f)
        }
    }
}

/// Lists and arrays number their elements.
macro_rules! expr_list {
    ($([$($g:tt)*] $t:ty),*) => {$(
        impl<$($g)*> ExprField for $t {
            fn each<'a>(&'a self, f: &mut dyn FnMut(usize, usize, &'a Expr)) {
                let n = self.len();
                for (i, t) in self.iter().enumerate() {
                    t.each(&mut |_, _, e| f(i, n, e));
                }
            }
            fn each_mut<'a>(&'a mut self, f: &mut dyn FnMut(usize, usize, &'a mut Expr)) {
                let n = self.len();
                for (i, t) in self.iter_mut().enumerate() {
                    t.each_mut(&mut |_, _, e| f(i, n, e));
                }
            }
        }
    )*};
}

expr_list!([T: ExprField] Vec<T>, [T: ExprField, const N: usize] [T; N]);

/// An expression's label: one for every element, one per element, or worked out from the
/// element's index and the count.
pub(crate) trait Label {
    fn at(&self, i: usize, n: usize) -> &'static str;
}

impl Label for &'static str {
    fn at(&self, _: usize, _: usize) -> &'static str {
        self
    }
}

impl<const N: usize> Label for [&'static str; N] {
    fn at(&self, i: usize, _: usize) -> &'static str {
        self.get(i).copied().unwrap_or("")
    }
}

impl<F: Fn(usize, usize) -> &'static str> Label for F {
    fn at(&self, i: usize, n: usize) -> &'static str {
        self(i, n)
    }
}

/// The offsets and angles of a plane, outermost first, and an explicit origin's coordinates
/// (nesting is capped like every walk over a plane), the construction plane it is built on, and
/// the plane itself. Feature references also reach the geometry used to construct a plane.
impl Walk for PlaneRef {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        let mut p = self;
        for _ in 0..64 {
            match p {
                PlaneRef::Offset { base, distance } => {
                    f(("Offset", distance, Kind::Length, ExprRole::Input));
                    p = base;
                }
                PlaneRef::AtAngle { base, angle, axis_origin, .. } => {
                    f(("Angle", angle, Kind::Angle, ExprRole::Input));
                    for (label, e) in ["Axis X", "Axis Y", "Axis Z"].into_iter().zip(axis_origin) {
                        f((label, e, Kind::Length, ExprRole::Placement));
                    }
                    p = base;
                }
                PlaneRef::AlongPath { t, distance, .. } => {
                    f(("Distance (0 to 1)", t, Kind::Unitless, ExprRole::Input));
                    if let Some(distance) = distance {
                        f(("Distance", distance, Kind::Length, ExprRole::Input));
                    }
                    return;
                }
                PlaneRef::SquareToLine { distance: Some(distance), .. } => return f(("Distance", distance, Kind::Length, ExprRole::Input)),
                PlaneRef::Tangent { angle: Some(angle), .. } => return f(("Angle", angle, Kind::Angle, ExprRole::Input)),
                // A plane seen from behind keeps its base's expressions (a sketch made with
                // `flip` on an offset plane did not follow the offset's parameter).
                PlaneRef::Flipped { base, .. } | PlaneRef::ThroughPoint { base, .. } => p = base,
                PlaneRef::Attached { base, attachment } => {
                    if let Some(values) = &attachment.offset {
                        for (label, e) in ["Offset X", "Offset Y", "Offset Z"].into_iter().zip(values) {
                            f((label, e, Kind::Length, ExprRole::Input));
                        }
                    }
                    if let Some(values) = &attachment.rotation {
                        for (label, e) in ["Rotation X", "Rotation Y", "Rotation Z"].into_iter().zip(values) {
                            f((label, e, Kind::Angle, ExprRole::Input));
                        }
                    }
                    p = base;
                }
                PlaneRef::Placed { origin, .. } => {
                    for (label, e) in ["X", "Y", "Z"].into_iter().zip(origin) {
                        f((label, e, Kind::Length, ExprRole::Placement));
                    }
                    return;
                }
                _ => return,
            }
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        let mut p = self;
        for _ in 0..64 {
            match p {
                PlaneRef::Offset { base, distance } => {
                    f(("Offset", distance, Kind::Length, ExprRole::Input));
                    p = base;
                }
                PlaneRef::AtAngle { base, angle, axis_origin, .. } => {
                    f(("Angle", angle, Kind::Angle, ExprRole::Input));
                    for (label, e) in ["Axis X", "Axis Y", "Axis Z"].into_iter().zip(axis_origin) {
                        f((label, e, Kind::Length, ExprRole::Placement));
                    }
                    p = base;
                }
                PlaneRef::AlongPath { t, distance, .. } => {
                    f(("Distance (0 to 1)", t, Kind::Unitless, ExprRole::Input));
                    if let Some(distance) = distance {
                        f(("Distance", distance, Kind::Length, ExprRole::Input));
                    }
                    return;
                }
                PlaneRef::SquareToLine { distance: Some(distance), .. } => return f(("Distance", distance, Kind::Length, ExprRole::Input)),
                PlaneRef::Tangent { angle: Some(angle), .. } => return f(("Angle", angle, Kind::Angle, ExprRole::Input)),
                // A plane seen from behind keeps its base's expressions (a sketch made with
                // `flip` on an offset plane did not follow the offset's parameter).
                PlaneRef::Flipped { base, .. } | PlaneRef::ThroughPoint { base, .. } => p = base,
                PlaneRef::Attached { base, attachment } => {
                    if let Some(values) = &mut attachment.offset {
                        for (label, e) in ["Offset X", "Offset Y", "Offset Z"].into_iter().zip(values) {
                            f((label, e, Kind::Length, ExprRole::Input));
                        }
                    }
                    if let Some(values) = &mut attachment.rotation {
                        for (label, e) in ["Rotation X", "Rotation Y", "Rotation Z"].into_iter().zip(values) {
                            f((label, e, Kind::Angle, ExprRole::Input));
                        }
                    }
                    p = base;
                }
                PlaneRef::Placed { origin, .. } => {
                    for (label, e) in ["X", "Y", "Z"].into_iter().zip(origin) {
                        f((label, e, Kind::Length, ExprRole::Placement));
                    }
                    return;
                }
                _ => return,
            }
        }
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.walk_feature_refs(f, 0);
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.walk_feature_refs_mut(f, 0);
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        f(Geo::Plane(self))
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        f(Geo::Plane(self))
    }
}

impl PlaneRef {
    fn walk_feature_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Construction { feature, .. } => f(Ref::Feature(feature)),
            Self::Offset { base, .. } | Self::Flipped { base, .. } => base.walk_feature_refs(f, depth + 1),
            Self::Attached { base, attachment } => {
                base.walk_feature_refs(f, depth + 1);
                for point in attachment.refs() {
                    point.walk_feature_refs(f, depth + 1);
                }
            }
            Self::ThroughPoint { base, point } => {
                base.walk_feature_refs(f, depth + 1);
                point.walk_feature_refs(f, depth + 1);
            }
            Self::AtAngle { base, line, pivot, .. } => {
                base.walk_feature_refs(f, depth + 1);
                if let Some(g) = line {
                    g.walk_feature_refs(f, depth + 1);
                }
                if let Some(g) = pivot {
                    g.walk_feature_refs(f, depth + 1);
                }
            }
            Self::Midplane { a, b, .. }
            | Self::TwoEdges { a, b }
            | Self::AxisPoint { axis: a, point: b }
            | Self::Perpendicular { plane: a, line: b }
            | Self::SquareToLine { line: a, point: b, .. } => {
                a.walk_feature_refs(f, depth + 1);
                b.walk_feature_refs(f, depth + 1);
            }
            Self::BestFit { points } => points.iter().for_each(|g| g.walk_feature_refs(f, depth + 1)),
            Self::ThreePoints { a, b, c } => {
                a.walk_feature_refs(f, depth + 1);
                b.walk_feature_refs(f, depth + 1);
                c.walk_feature_refs(f, depth + 1);
            }
            Self::Tangent { face, reference, point, .. } => {
                face.walk_feature_refs(f, depth + 1);
                for r in [reference, point].into_iter().flatten() {
                    r.walk_feature_refs(f, depth + 1);
                }
            }
            Self::AlongPath { path, .. } => path.walk_feature_refs(f, depth + 1),
            Self::Sketch { sketch } => f(Ref::Sketch(sketch)),
            Self::Origin { .. } | Self::Custom { .. } | Self::Datum { .. } | Self::Placed { .. } | Self::Face { .. } => {}
        }
    }

    fn walk_feature_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Construction { feature, .. } => f(Ref::Feature(feature)),
            Self::Offset { base, .. } | Self::Flipped { base, .. } => base.walk_feature_refs_mut(f, depth + 1),
            Self::Attached { base, attachment } => {
                base.walk_feature_refs_mut(f, depth + 1);
                for point in attachment.refs_mut() {
                    point.walk_feature_refs_mut(f, depth + 1);
                }
            }
            Self::ThroughPoint { base, point } => {
                base.walk_feature_refs_mut(f, depth + 1);
                point.walk_feature_refs_mut(f, depth + 1);
            }
            Self::AtAngle { base, line, pivot, .. } => {
                base.walk_feature_refs_mut(f, depth + 1);
                if let Some(g) = line {
                    g.walk_feature_refs_mut(f, depth + 1);
                }
                if let Some(g) = pivot {
                    g.walk_feature_refs_mut(f, depth + 1);
                }
            }
            Self::Midplane { a, b, .. }
            | Self::TwoEdges { a, b }
            | Self::AxisPoint { axis: a, point: b }
            | Self::Perpendicular { plane: a, line: b }
            | Self::SquareToLine { line: a, point: b, .. } => {
                a.walk_feature_refs_mut(f, depth + 1);
                b.walk_feature_refs_mut(f, depth + 1);
            }
            Self::BestFit { points } => points.iter_mut().for_each(|g| g.walk_feature_refs_mut(f, depth + 1)),
            Self::ThreePoints { a, b, c } => {
                a.walk_feature_refs_mut(f, depth + 1);
                b.walk_feature_refs_mut(f, depth + 1);
                c.walk_feature_refs_mut(f, depth + 1);
            }
            Self::Tangent { face, reference, point, .. } => {
                face.walk_feature_refs_mut(f, depth + 1);
                for r in [reference, point].into_iter().flatten() {
                    r.walk_feature_refs_mut(f, depth + 1);
                }
            }
            Self::AlongPath { path, .. } => path.walk_feature_refs_mut(f, depth + 1),
            Self::Sketch { sketch } => f(Ref::Sketch(sketch)),
            Self::Origin { .. } | Self::Custom { .. } | Self::Datum { .. } | Self::Placed { .. } | Self::Face { .. } => {}
        }
    }
}

impl GeoRef {
    // Carry the depth across GeoRef -> PlaneRef -> GeoRef, rather than restarting its cap.
    fn walk_feature_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Axis { feature } | Self::ConstructPoint { feature } => f(Ref::Feature(feature)),
            Self::Plane { plane } => plane.walk_feature_refs(f, depth + 1),
            Self::Snap { of, .. } => of.walk_feature_refs(f, depth + 1),
            Self::PlacedEdge { body, .. } | Self::Face { body: Some(body), .. } => f(Ref::Body(body)),
            Self::Point { .. }
            | Self::CloudPoint { .. }
            | Self::Datum { .. }
            | Self::Origin
            | Self::Vertex { .. }
            | Self::Edge { .. }
            | Self::Face { .. }
            | Self::World { .. }
            | Self::SketchPoint { .. }
            | Self::SketchCurve { .. }
            | Self::SketchPlane { .. } => {}
        }
    }

    fn walk_feature_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Axis { feature } | Self::ConstructPoint { feature } => f(Ref::Feature(feature)),
            Self::Plane { plane } => plane.walk_feature_refs_mut(f, depth + 1),
            Self::Snap { of, .. } => of.walk_feature_refs_mut(f, depth + 1),
            Self::PlacedEdge { body, .. } | Self::Face { body: Some(body), .. } => f(Ref::Body(body)),
            Self::Point { .. }
            | Self::CloudPoint { .. }
            | Self::Datum { .. }
            | Self::Origin
            | Self::Vertex { .. }
            | Self::Edge { .. }
            | Self::Face { .. }
            | Self::World { .. }
            | Self::SketchPoint { .. }
            | Self::SketchCurve { .. }
            | Self::SketchPlane { .. } => {}
        }
    }
}

/// What a pick stands on, as it holds it: a sketch's point or curve by its id, or a face, edge or
/// vertex by its persistent name. The feature's references ([`Ref`]) list none of them.
#[derive(Clone, Copy)]
pub(crate) enum PickOn<'a> {
    SketchPoint { sketch: u64, point: &'a str },
    SketchCurve { sketch: u64 },
    Named(&'a str),
}

impl PlaneRef {
    /// Whether anything the plane is picked on is a `hit`. A pick nested too deep to read counts as
    /// one, so a caller that refuses on a pick refuses what it cannot check.
    pub(crate) fn stands_on(&self, hit: &dyn Fn(PickOn<'_>) -> bool, depth: usize) -> bool {
        if depth >= 64 {
            return true;
        }
        let geo = |g: &GeoRef| g.stands_on(hit, depth + 1);
        match self {
            Self::Offset { base, .. } | Self::Flipped { base, .. } => base.stands_on(hit, depth + 1),
            Self::Attached { base, attachment } => base.stands_on(hit, depth + 1) || attachment.refs().any(geo),
            Self::ThroughPoint { base, point } => base.stands_on(hit, depth + 1) || geo(point),
            Self::AtAngle { base, line, pivot, .. } => base.stands_on(hit, depth + 1) || line.as_deref().into_iter().chain(pivot.as_deref()).any(geo),
            Self::Midplane { a, b, .. }
            | Self::TwoEdges { a, b }
            | Self::AxisPoint { axis: a, point: b }
            | Self::Perpendicular { plane: a, line: b }
            | Self::SquareToLine { line: a, point: b, .. } => geo(a) || geo(b),
            Self::ThreePoints { a, b, c } => geo(a) || geo(b) || geo(c),
            Self::BestFit { points } => points.iter().any(geo),
            Self::Tangent { face: on, reference, point, .. } => geo(on) || reference.as_deref().into_iter().chain(point.as_deref()).any(geo),
            Self::AlongPath { path, .. } => geo(path),
            Self::Face { name, anchor, .. } => name.iter().chain(anchor.as_ref().map(|a| &a.target.name)).any(|n| hit(PickOn::Named(n))),
            Self::Origin { .. }
            | Self::Custom { .. }
            | Self::Datum { .. }
            | Self::Placed { .. }
            | Self::Construction { .. }
            | Self::Sketch { .. } => false,
        }
    }
}

impl GeoRef {
    /// See [`PlaneRef::stands_on`]. The plane a sketch lies on is no point or curve of it.
    pub(crate) fn stands_on(&self, hit: &dyn Fn(PickOn<'_>) -> bool, depth: usize) -> bool {
        if depth >= 64 {
            return true;
        }
        match self {
            Self::SketchPoint { sketch, point } => hit(PickOn::SketchPoint { sketch: *sketch, point }),
            Self::SketchCurve { sketch, .. } => hit(PickOn::SketchCurve { sketch: *sketch }),
            Self::Edge { name, .. } | Self::Face { name, .. } => name.as_deref().is_some_and(|n| hit(PickOn::Named(n))),
            Self::PlacedEdge { name, .. } => hit(PickOn::Named(name)),
            Self::Vertex { edges, .. } => edges.iter().flatten().any(|n| hit(PickOn::Named(n))),
            Self::Plane { plane } => plane.stands_on(hit, depth + 1),
            Self::Snap { of, .. } => of.stands_on(hit, depth + 1),
            Self::Point { .. }
            | Self::CloudPoint { .. }
            | Self::Datum { .. }
            | Self::Origin
            | Self::World { .. }
            | Self::Axis { .. }
            | Self::ConstructPoint { .. }
            | Self::SketchPlane { .. } => false,
        }
    }
}

/// The persistent names of the faces, edges and vertices a pick stands on, at any depth
/// ([`PlaneRef::stands_on`] asks about one).
impl PlaneRef {
    pub(crate) fn walk_names<'a>(&'a self, f: &mut dyn FnMut(&'a str), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Offset { base, .. } | Self::Flipped { base, .. } => base.walk_names(f, depth + 1),
            Self::Attached { base, attachment } => {
                base.walk_names(f, depth + 1);
                for g in attachment.refs() {
                    g.walk_names(f, depth + 1);
                }
            }
            Self::ThroughPoint { base, point } => {
                base.walk_names(f, depth + 1);
                point.walk_names(f, depth + 1);
            }
            Self::AtAngle { base, line, pivot, .. } => {
                base.walk_names(f, depth + 1);
                for g in [line, pivot].into_iter().flatten() {
                    g.walk_names(f, depth + 1);
                }
            }
            Self::Midplane { a, b, .. }
            | Self::TwoEdges { a, b }
            | Self::AxisPoint { axis: a, point: b }
            | Self::Perpendicular { plane: a, line: b }
            | Self::SquareToLine { line: a, point: b, .. } => {
                a.walk_names(f, depth + 1);
                b.walk_names(f, depth + 1);
            }
            Self::BestFit { points } => points.iter().for_each(|g| g.walk_names(f, depth + 1)),
            Self::ThreePoints { a, b, c } => {
                for g in [a, b, c] {
                    g.walk_names(f, depth + 1);
                }
            }
            Self::Tangent { face, reference, point, .. } => {
                face.walk_names(f, depth + 1);
                for g in [reference, point].into_iter().flatten() {
                    g.walk_names(f, depth + 1);
                }
            }
            Self::AlongPath { path, .. } => path.walk_names(f, depth + 1),
            Self::Face { name, anchor, .. } => name.iter().chain(anchor.as_ref().map(|a| &a.target.name)).for_each(|name| f(name)),
            Self::Origin { .. }
            | Self::Custom { .. }
            | Self::Datum { .. }
            | Self::Placed { .. }
            | Self::Construction { .. }
            | Self::Sketch { .. } => {}
        }
    }
}

impl GeoRef {
    /// See [`PlaneRef::walk_names`].
    pub(crate) fn walk_names<'a>(&'a self, f: &mut dyn FnMut(&'a str), depth: usize) {
        if depth >= 64 {
            return;
        }
        match self {
            Self::Edge { name, .. } | Self::Face { name, .. } => name.iter().for_each(|name| f(name)),
            Self::PlacedEdge { name, .. } => f(name),
            Self::Vertex { edges, .. } => edges.iter().flatten().for_each(|name| f(name)),
            Self::Plane { plane } => plane.walk_names(f, depth + 1),
            Self::Snap { of, .. } => of.walk_names(f, depth + 1),
            Self::Point { .. }
            | Self::CloudPoint { .. }
            | Self::Datum { .. }
            | Self::Origin
            | Self::World { .. }
            | Self::Axis { .. }
            | Self::ConstructPoint { .. }
            | Self::SketchPoint { .. }
            | Self::SketchCurve { .. }
            | Self::SketchPlane { .. } => {}
        }
    }
}

/// Construction axes and points: the expressions of the planes they are built from (and a point
/// along a path's distance), and their feature and geometry references. Copies still remap
/// sketch ids and persistent topology names through their geometry (`Feature::remap_clone`).
fn plane_exprs<'a>(refs: Vec<&'a GeoRef>, f: &mut dyn FnMut(ExprItem<'a>)) {
    for r in refs {
        if let GeoRef::Plane { plane } = r {
            plane.walk_exprs(f);
        }
    }
}

fn plane_exprs_mut<'a>(refs: Vec<&'a mut GeoRef>, f: &mut dyn FnMut(ExprItemMut<'a>)) {
    for r in refs {
        if let GeoRef::Plane { plane } = r {
            plane.walk_exprs_mut(f);
        }
    }
}

macro_rules! construct_geometry {
    () => {
        fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
            for r in self.refs() {
                r.walk_feature_refs(f, 0);
            }
        }
        fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
            for r in self.refs_mut() {
                r.walk_feature_refs_mut(f, 0);
            }
        }
        fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
            for r in self.refs() {
                f(Geo::Construct(r));
            }
        }
        fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
            for r in self.refs_mut() {
                f(Geo::Construct(r));
            }
        }
    };
}

impl Walk for AxisDef {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        plane_exprs(self.refs(), f)
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        plane_exprs_mut(self.refs_mut(), f)
    }
    construct_geometry!();
}

/// A Scale's base point: its pick walks as a construction reference does; the bodies' centre has
/// nothing to walk.
impl Walk for crate::document::ScaleAbout {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            at.walk_exprs(f)
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            at.walk_exprs_mut(f)
        }
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            at.walk_feature_refs(f, 0)
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            at.walk_feature_refs_mut(f, 0)
        }
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            f(Geo::Construct(at))
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        if let crate::document::ScaleAbout::Pick { at } = self {
            f(Geo::Construct(at))
        }
    }
}

/// An extrude's To / From Object reference walks as a construction reference does, so a rename
/// or a copy of the plane or point it names follows it.
impl Walk for crate::document::ObjectRef {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        self.0.walk_exprs(f)
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        self.0.walk_exprs_mut(f)
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.0.walk_feature_refs(f, 0)
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.0.walk_feature_refs_mut(f, 0)
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        f(Geo::Construct(&self.0))
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        f(Geo::Construct(&mut self.0))
    }
}

/// A feature's own reference to the model (a revolve's or circular pattern's axis on an edge or
/// round face): walked like a construction axis's.
impl Walk for GeoRef {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        if let Self::PlacedEdge { body, .. } = self {
            f(Ref::Body(body));
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        if let Self::PlacedEdge { body, .. } = self {
            f(Ref::Body(body));
        }
    }
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        plane_exprs(vec![self], f)
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        plane_exprs_mut(vec![self], f)
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        f(Geo::Construct(self))
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        f(Geo::Construct(self))
    }
}

/// A rectangular row end follows its own reference, including a construction plane.
impl Walk for crate::PatternEnd {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.target.walk_feature_refs(f, 0);
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.target.walk_feature_refs_mut(f, 0);
    }
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        self.target.walk_exprs(f);
        f(("Offset from", &self.offset, Kind::Length, ExprRole::Input));
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        self.target.walk_exprs_mut(f);
        f(("Offset from", &mut self.offset, Kind::Length, ExprRole::Input));
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        self.target.walk_geometry(f);
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        self.target.walk_geometry_mut(f);
    }
}

/// A frame member's pair of points (#15705): its ends walk as a construction point's
/// references do, the construction points they name included, so a rename follows.
impl Walk for crate::frame::MemberPair {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.a.walk_feature_refs(f, 0);
        self.b.walk_feature_refs(f, 0);
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.a.walk_feature_refs_mut(f, 0);
        self.b.walk_feature_refs_mut(f, 0);
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        f(Geo::Construct(&self.a));
        f(Geo::Construct(&self.b));
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        f(Geo::Construct(&mut self.a));
        f(Geo::Construct(&mut self.b));
    }
}

/// The two points a Point to Point move was picked on (#45135) walk as a frame member's pair does.
impl Walk for crate::construct::PointPair {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(RefItem<'a>)) {
        self.from.walk_feature_refs(f, 0);
        self.to.walk_feature_refs(f, 0);
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(RefItemMut<'a>)) {
        self.from.walk_feature_refs_mut(f, 0);
        self.to.walk_feature_refs_mut(f, 0);
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(GeoItem<'a>)) {
        f(Geo::Construct(&self.from));
        f(Geo::Construct(&self.to));
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(GeoItemMut<'a>)) {
        f(Geo::Construct(&mut self.from));
        f(Geo::Construct(&mut self.to));
    }
}

impl Walk for PointDef {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(ExprItem<'a>)) {
        match self {
            PointDef::AlongPath { t, .. } => f(("Distance (0 to 1)", t, Kind::Unitless, ExprRole::Input)),
            other => plane_exprs(other.refs(), f),
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(ExprItemMut<'a>)) {
        match self {
            PointDef::AlongPath { t, .. } => f(("Distance (0 to 1)", t, Kind::Unitless, ExprRole::Input)),
            other => plane_exprs_mut(other.refs_mut(), f),
        }
    }
    construct_geometry!();
}
