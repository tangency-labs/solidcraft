//! Endplate Connectors: a reusable end plate type applied to many frame member ends, each end
//! getting an end plate (and a face plate when the type has one) drilled with the type's holes.
use crate::{DocError, Document, Expr, Feature, ModelState, PlaneRef, Result};
use serde::{Deserialize, Serialize};

/// Most ends one Endplate Connector fits.
pub const MAX_ENDS: usize = 256;
/// Most holes one Endplate Connector has.
pub const MAX_HOLES: usize = 64;

/// One fitted end: the member's planar end face, the member, and its number in the plate names
/// (`EP-1.3`), kept when other ends are removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub plane: PlaneRef,
    pub member: crate::end_cap::Member,
    pub number: u32,
}

/// A plate's chamfers, mm; 0 = none. `top` and `bottom` are the edges on the outer face and on
/// the face against the member, `hole_top` and `hole_bottom` the same for the holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Chamfers {
    #[walk(length = "Corner Chamfer")]
    pub corner: Expr,
    #[walk(length = "Top Chamfer")]
    pub top: Expr,
    #[walk(length = "Bottom Chamfer")]
    pub bottom: Expr,
    #[walk(length = "Hole Top Chamfer")]
    pub hole_top: Expr,
    #[walk(length = "Hole Bottom Chamfer")]
    pub hole_bottom: Expr,
}

/// A plate's outline in the end face's plane (from the profile's centre, along its x and y),
/// thickness, hole diameter and chamfers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Plate {
    #[walk(length = "X0")]
    pub x0: Expr,
    #[walk(length = "X1")]
    pub x1: Expr,
    #[walk(length = "Y0")]
    pub y0: Expr,
    #[walk(length = "Y1")]
    pub y1: Expr,
    #[walk(length = "Thickness")]
    pub thickness: Expr,
    /// The hole diameter. None: on the end plate, the bolt's diameter + 2 mm; on the face plate,
    /// the end plate's hole diameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hole Diameter")]
    pub hole: Option<Expr>,
    pub chamfer: Chamfers,
}

/// A hole's centre on the plate, and whether its slot (if any) runs along y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Hole {
    #[walk(length = "Hole X")]
    pub x: Expr,
    #[walk(length = "Hole Y")]
    pub y: Expr,
    #[serde(default)]
    pub vertical: bool,
}

/// The face plate: its own outline, thickness, chamfers and hole diameter, and its own slot
/// length (0 = round holes), at the type's hole positions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct FacePlate {
    pub plate: Plate,
    #[walk(length = "Slot")]
    pub slot: Expr,
}

/// The profile axis an end's cut tilts about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum TiltAxis {
    X,
    Y,
}

/// Which ends fit the type, from the first end picked: the member's profile, the angle (rad,
/// 0..π/2) between the end face's normal and the member's axis, the profile axis it tilts about,
/// and which way the face slopes (only for a profile not symmetric about that axis).
///
/// A fingerprint, not an input: it holds the profile with its dimensions as plain resolved
/// numbers, captured when the type is made, and is not editable. So it walks nothing: no
/// parameters, references or geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub profile: crate::frame::MemberProfile,
    pub tilt: f64,
    pub axis: TiltAxis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign: Option<i8>,
}

impl crate::walk::Walk for Variant {}

/// Builds the plates of a `FrameEndPlate` feature.
pub(crate) fn evaluate(
    _doc: &Document,
    _vals: &std::collections::BTreeMap<String, crate::expr::Value>,
    _f: &Feature,
    _st: &mut ModelState,
) -> Result<()> {
    // Task 5 builds the plates.
    Err(DocError::Invalid("not built yet".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Expr, FeatureKind, PlaneRef};
    use solidcore_record::{Plane, Vec3};
    use solidcraft_geom::prelude::*;

    fn e(s: &str) -> Expr {
        Expr::from(s)
    }

    fn plate() -> Plate {
        Plate {
            x0: e("-60"),
            x1: e("60"),
            y0: e("-80"),
            y1: e("80"),
            thickness: e("12"),
            hole: None,
            chamfer: Chamfers { corner: e("5"), top: e("1"), bottom: e("0"), hole_top: e("0.5"), hole_bottom: e("0") },
        }
    }

    #[test]
    fn end_plate_feature_round_trips() {
        let top = Plane::new(Vec3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y).unwrap();
        let end = End {
            plane: PlaneRef::Face { plane: top, at: Vec3::new(5.0, 5.0, 10.0), name: None, anchor: None },
            member: crate::end_cap::Member { feature: crate::FeatureId(3), line: "l1".into() },
            number: 1,
        };
        let kind = FeatureKind::FrameEndPlate {
            mark: "EP-1".into(),
            variant: Variant {
                profile: crate::frame::MemberProfile::Sketch { sketch: crate::SketchId(1), profiles: crate::document::all_profiles() },
                tilt: 0.0,
                axis: TiltAxis::Y,
                sign: Some(-1),
            },
            ends: vec![end],
            plate: plate(),
            holes: vec![Hole { x: e("-40"), y: e("60"), vertical: false }, Hole { x: e("40"), y: e("60"), vertical: true }],
            bolt: e("16"),
            slot: e("0"),
            face: Some(FacePlate { plate: Plate { hole: Some(e("20")), ..plate() }, slot: e("10") }),
            direction: crate::end_cap::Direction::Inward,
        };
        let json = serde_json::to_value(&kind).unwrap();
        let back: FeatureKind = serde_json::from_value(json).unwrap();
        assert_eq!(back, kind);
        let labels: Vec<_> = kind.inputs().into_iter().map(|(label, ..)| label).collect();
        for want in ["Thickness", "Hole X", "Slot"] {
            assert!(labels.contains(&want), "{want} missing from {labels:?}");
        }
    }
}
