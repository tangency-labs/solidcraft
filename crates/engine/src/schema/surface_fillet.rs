//! Contract for Surface Fillet (`surface.fillet`) in `cmd/surface.rs` (#769). It replies with the
//! plain feature reply, [`super::features::FeatureResult`].
//!
//! Whether the bodies exist and at most one is a solid, the points lie on their faces, the surfaces meet and
//! the radius evaluates are the handler's to check.

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::check::whole;
use super::features::FilletPositionParam;
use super::types::{AngleExpr, FeatureCommon, LengthExpr, Point3, feature_common, present};

/// One of the two faces to round between: a surface body (of any number of faces) or a solid
/// body, and a point on the face. At most one of the two may be a solid.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FilletFace {
    /// The body, by name: a surface body (one face or several, such as a stitched or
    /// multi-segment sheet), or a solid body (the other of the two must then be a surface body). A solid is never changed: the blend rolls on its picked face (and
    /// on the faces joined to it that the seam runs on across) and is sewn to the surface, not joined to the solid.
    #[serde(deserialize_with = "body")]
    pub body: String,
    /// A point [x, y, z] in mm on the face; on a solid it picks which of its faces the blend rolls
    /// on. It also picks the side of the other surface or face that is kept: the side the rolling
    /// ball (or the bevel) stays on. Pick it farther from the seam than the round or bevel
    /// reaches: a point the round or bevel would cut away is refused.
    pub point: Point3,
}

/// The handler's message for `body` when it isn't text.
fn body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// Round the seam between two surface bodies, or between a surface body and a face of a solid
/// body: each is cut where the other meets it, keeping the side its point is on; the kept pieces
/// are sewn into `a`'s body (`b`'s is then gone) and the seam is rounded with a fillet of
/// `radius`. A surface may have several faces: the seam runs across them, one round face for each
/// stretch of the seam between one face of each surface, and a surface's own edges (where two of
/// its faces meet) are not rounded. Where the seam turns at a sharp edge of one surface, the two
/// rounds run on and meet in a mitre that carries that edge on through them; at a smooth
/// (tangent) edge they run on into each other smoothly. With a solid (`a` or `b`, not both) the solid is left
/// as it was: the round is built where the ball touches the surface and the solid's picked face
/// (where the seam runs on past that face's edges, every face of the solid it cuts through that
/// joins the picked one, the rounds meeting in a mitre at a sharp edge), and only the surface is cut back and sewn to it (or, with `trim` none, the round alone is a
/// new surface body); the result is not joined to the solid. Where the kept pieces meet along
/// more than one seam (a flat sheet across an arched one meets it along two lines), every seam is
/// rounded, each with its own round, under the same `trim`; if any seam's round does not fit,
/// nothing is made and the refusal names that seam by a point on it. Each surface must be kept in
/// one piece: a surface cut into several pieces is refused with `trim` first or none, and with a
/// solid under any `trim`. A surface that ends inside the other without cutting it through (a
/// wall standing on a larger floor) is refused by the trim. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SurfaceFilletParams {
    /// How the section meets both faces, independent of how its size is specified.
    #[serde(default)]
    pub continuity: Option<super::types::FilletContinuityParam>,
    /// One of the two faces. Its body keeps the result with `trim` both or first (when it is a
    /// surface; with a solid here, the surface `b` keeps it).
    pub a: FilletFace,
    /// The other of the two faces.
    pub b: FilletFace,
    /// The radius of the rolling ball, or the start radius for a variable fillet, a length (> 0).
    /// Required unless `hold` is given.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// Required for `variable`. The positive length at the other end of the seam.
    #[serde(default)]
    pub radius2: Option<LengthExpr>,
    /// For `variable`, a point near the start end. Defaults to the first face pick.
    #[serde(default)]
    pub start: Option<Point3>,
    /// For `variable`, reverse the start and end before measuring positions.
    #[serde(default)]
    pub swap_ends: Option<bool>,
    /// Intermediate [position, radius] pairs on one open tangent seam. A fraction runs from
    /// 0 to 1, a distance follows the entire seam, and a construction point projects to its
    /// nearest member. Up to 32 distinct interior positions with smooth interpolation.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<(FilletPositionParam, LengthExpr)>", length(max = 32))]
    pub mid: Option<Vec<(FilletPositionParam, LengthExpr)>>,
    /// A hold line in place of `radius` (#30367): {"sketch": the sketch, "curves": its curve ids in
    /// order (a piece in another sketch as {"sketch", "curve"})}, a chain of curves on `a`'s face
    /// (each point taken to the nearest point of that face) running from one end of the seam to
    /// the other. The round meets `a` along that line: at each point of it the radius is the
    /// rolling ball's that touches `a` there and `b` too, so it varies along the seam. The two
    /// surfaces must meet along one seam between one face of each; a line that touches `b`, crosses
    /// the seam, turns back along it or stops short of an end of it is refused, saying which. Draw it
    /// smooth: a slight corner builds, one of more than a degree or so is refused as a corner.
    /// The round is circular: not with `radius2`, `start`, `swap_ends` or `mid`, nor with a `type`
    /// or `continuity` other than the defaults.
    #[serde(default)]
    pub hold: Option<HoldLine>,
    /// What is left of the two surfaces. `both` (the default): each is cut back to the round and
    /// sewn to it, one body under `a`'s name (`b`'s body is gone). `first`: only `a` is cut back
    /// and sewn to the round; `b` is left as it was. `none`: neither changes, and the round alone
    /// is a new surface body, all of a seam's rounds one body (across several faces they meet in
    /// mitres or run on into each other; where they meet along several seams, one body per seam, named in
    /// the order of the rounds' face names (each round's first by name), which follow the
    /// design's history, not the order of the seams: tell the bodies apart by where they lie, not
    /// by their names' order; rounds that run into each other, as the halves of a closed seam,
    /// are one body).
    /// With a solid face, `both` and `first` alike cut back only the surface and sew it to the
    /// round, under the surface's name (the solid is never cut). With several seams, `both` and
    /// `first` sew every round.
    #[serde(default)]
    pub trim: Option<FilletTrimParam>,
    /// Default false. True extends a surface that stops short of the other so that they meet;
    /// with false such surfaces are refused.
    #[serde(default)]
    pub extend: Option<bool>,
    /// The round's cross-section, as Fillet's `type` names it. `constant` (the default): a
    /// circular arc of `radius`. `chord`: a circular arc whose chord, the width across the round
    /// between where it meets the two surfaces, is `radius`. `curvature` (also `g2`): a
    /// curvature-continuous (G2) round, meeting the surfaces where a circular one of `radius`
    /// would and matching their curvature there. `variable` changes the radius from `radius` to `radius2`.
    #[serde(default, rename = "type")]
    pub kind: Option<SurfaceFilletTypeParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Surface Fillet's hold line, as given (not `null`): one guide rail, {sketch, curves}, checked as
/// `features::guide_rails` checks a rail. Whether the sketch and curves exist is the handler's to
/// check.
#[derive(Clone, Debug, PartialEq)]
pub struct HoldLine(pub Value);

impl<'de> Deserialize<'de> for HoldLine {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if !v.is_object() {
            return Err(D::Error::custom(whole("`hold` must be a hold line: {sketch, curves: [ids]}")));
        }
        match super::types::guide_rails_problem(&Value::Array(vec![v.clone()]), None, false) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(HoldLine(v)),
        }
    }
}

/// Surface Fillet's cross-section, as the handler spells it (any case; `g2` is `curvature`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(transform = surface_fillet_alias)]
pub enum SurfaceFilletTypeParam {
    Constant,
    Chord,
    Curvature,
    Variable,
}

fn surface_fillet_alias(schema: &mut schemars::Schema) {
    if let Some(values) = schema.get_mut("enum").and_then(Value::as_array_mut) {
        values.push(Value::from("g2"));
    }
}

impl<'de> Deserialize<'de> for SurfaceFilletTypeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => match s.to_ascii_lowercase().as_str() {
                "constant" => Ok(SurfaceFilletTypeParam::Constant),
                "chord" => Ok(SurfaceFilletTypeParam::Chord),
                "variable" => Ok(SurfaceFilletTypeParam::Variable),
                "curvature" | "g2" => Ok(SurfaceFilletTypeParam::Curvature),
                _ => Err(D::Error::custom(whole("`type` must be constant, chord, curvature or variable"))),
            },
            _ => Err(D::Error::custom(whole("`type` must be constant, chord, curvature or variable"))),
        }
    }
}

impl JsonSchema for HoldLine {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "HoldLine".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let sketch = generator.subschema_for::<super::types::SketchRef>();
        schemars::json_schema!({
            "description": "A hold line: {\"sketch\": the sketch its curves are in, \"curves\": its curve ids in order, 1 to 1000}; a piece drawn in another sketch is {\"sketch\": <sketch>, \"curve\": <id>}, the pieces meeting end to end.",
            "type": "object",
            "properties": {"sketch": sketch, "curves": super::types::rail_curves_schema()},
            "required": ["sketch", "curves"],
            "additionalProperties": false
        })
    }
}

/// What Surface Fillet leaves of the two surfaces, as the handler spells it (any case).
#[derive(Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FilletTrimParam {
    Both,
    First,
    None,
}

impl<'de> Deserialize<'de> for FilletTrimParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => match s.to_ascii_lowercase().as_str() {
                "both" => Ok(FilletTrimParam::Both),
                "first" => Ok(FilletTrimParam::First),
                "none" => Ok(FilletTrimParam::None),
                _ => Err(D::Error::custom(whole("`trim` must be both, first or none"))),
            },
            _ => Err(D::Error::custom(whole("`trim` must be both, first or none"))),
        }
    }
}

/// Which surface a two-sided Surface Chamfer's first distance is along, as the handler spells it
/// (any case).
#[derive(Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChamferReferenceParam {
    Upward,
    First,
    Second,
}

impl<'de> Deserialize<'de> for ChamferReferenceParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("upward") => Ok(ChamferReferenceParam::Upward),
            Some("first") => Ok(ChamferReferenceParam::First),
            Some("second") => Ok(ChamferReferenceParam::Second),
            _ => Err(D::Error::custom(whole("`reference` must be upward, first or second"))),
        }
    }
}

/// Bevel the seam between two surface bodies, or between a surface body and a face of a solid
/// body (`surface.chamfer`, #769): each is cut where the other meets it, keeping the side its
/// point is on; the kept pieces are sewn into `a`'s body (`b`'s is then gone, with `trim` both)
/// and the seam is bevelled `distance` back along each surface, or `distance` along the
/// reference surface and `distance2` along the other, or `distance` along the reference surface
/// at `angle` to it. `reference` names the reference surface: `a` (first) or `b` (second), at
/// every seam. It is not `a` by default (upward): it is whichever of the two
/// faces has its normal, at the middle of the seam on the sewn body, pointing most upward (along
/// the design's +Z when the chamfer is made: a part tilted afterwards keeps it as it is, and so
/// does an edit that leaves both surfaces picked where they were);
/// `flip` takes the one pointing most downward (-Z) instead (with `reference` first or second, the
/// other surface). A surface may have several faces, as
/// for `surface.fillet`: the seam is bevelled across them, the bevels meeting in a mitre at a
/// sharp edge of one surface. With a solid (`a` or `b`, not both) the solid is left as it was, as for `surface.fillet`: only the
/// surface is cut back and sewn to the bevel (or the bevel alone, with `trim` none). Where they
/// meet along more than one seam, every seam is bevelled, each with its own bevel and, by default,
/// its reference surface chosen at that seam, so the reference may be `a` at one seam and `b` at
/// another; under the same `trim` (with `none`, one body per seam, as for `surface.fillet`); if
/// any seam's bevel does not fit, nothing is made and the refusal names that seam by a point on
/// it. A seam across several faces must keep one reference surface along its whole length: where
/// the default rule would pick `a` at some of its edges and `b` at others, a bevel by `distance2` or
/// `angle` is refused, naming the seam (`distance` alone, or `reference` first or second, builds
/// it); seams that touch at a point count as one seam here. Each surface must be kept in
/// one piece, as for `surface.fillet`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SurfaceChamferParams {
    /// One of the two faces (not necessarily the reference surface: see `reference`). Its body keeps
    /// the result with `trim` both or first.
    pub a: FilletFace,
    /// The other of the two faces.
    pub b: FilletFace,
    /// A length (> 0). Alone: how far back along each of the two surfaces the bevel reaches.
    /// With `distance2` or `angle`: how far back along the reference surface (by default the one
    /// facing most upward, along the design's +Z when the chamfer is made; most downward with
    /// `flip`; see `reference`).
    pub distance: LengthExpr,
    /// A length (> 0): how far back along the other surface (not the reference surface) the
    /// bevel reaches. Not with `angle`.
    #[serde(default)]
    pub distance2: Option<LengthExpr>,
    /// The angle the bevel makes with the reference surface; `distance` is along the reference
    /// surface and the reach along the other follows from the angle. Strictly between 0 and 180 degrees (checked when the bevel is built).
    /// Not with `distance2`.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Which surface is the reference, for `distance` with `distance2` or `angle`. `upward` (the
    /// default): the one facing most upward, as `flip` describes. `first`: `a`; `second`: `b`; each
    /// at every seam and along all of it, whichever way the surfaces face, also where one of them is
    /// a solid's face. No effect on an equal bevel (`distance` alone).
    #[serde(default)]
    pub reference: Option<ChamferReferenceParam>,
    /// Default false: with `reference` upward, the reference surface (for `distance` with
    /// `distance2` or `angle`) is the face whose normal at the middle of the seam points most upward, along the design's +Z when
    /// the chamfer is made (a part tilted afterwards keeps it); where there are
    /// several seams, chosen at each seam on its own, so it may be `a` at one and `b` at
    /// another; a seam across several faces whose edges would not all choose the same surface is
    /// refused. Which way a surface's normal points is the way it was made or sewn. True: the face
    /// pointing most downward (-Z). Where both lean alike in a tilted part, `a` is the reference, so
    /// there the order of the two decides (with a solid the surface is, in either order; on a seam
    /// across several faces, the one its other edges have); in a part that is not tilted, the seam's
    /// first face is. True always swaps the two, also with `reference` first or second. No
    /// effect on an equal bevel (`distance` alone). It does not change what `a`, `b` or `trim`
    /// first mean.
    #[serde(default)]
    pub flip: Option<bool>,
    /// What is left of the two surfaces, as for `surface.fillet`. Default: both. `first` always
    /// means `a`, whichever surface is the reference. With a solid face, `both` and `first` alike
    /// cut back only the surface (the solid is never cut).
    #[serde(default)]
    pub trim: Option<FilletTrimParam>,
    /// Default false. True extends a surface that stops short of the other so that they meet;
    /// with false such surfaces are refused.
    #[serde(default)]
    pub extend: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
