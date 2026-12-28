//! The face over a box corner's filled relief ([`super::corner_fill`]): as high or deep as fits, and what is told of it; which layers of
//! its sheets are filled; and its two halves made one body.

use cad_geom::symmetry::MirrorPlane;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{BuiltWeld, ReliefFace, WeldNotice, arr, dot, level, relief_face, whole_depth};
use crate::weld::WeldSettings;
use crate::weld_edge::FLUSH_MARK;
use crate::weld_tolerance::{Family, sagging};

type P3 = [f64; 3];

/// Two directions whose cosine is this near 1 are one.
const ALIKE: f64 = 1e-6;

/// How much of a corner's sheets a weld in their cutout fills: all, or partial penetration that deep, level with
/// the bends' inner or outer skins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Layer {
    Whole,
    Inner(f64),
    Outer(f64),
}

impl Layer {
    /// The skins of a bend of `radii` that it fills between.
    pub(super) fn of(self, [r, big]: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Whole => [r, big],
            Self::Inner(depth) => [r, r + depth],
            Self::Outer(depth) => [big - depth, big],
        }
    }
}

/// The layers a weld fills a corner in, each with the weld's settings there, and what is told of them.
pub(super) type Asked = (Vec<(Layer, WeldSettings)>, Vec<WeldNotice>);

/// How deep `s` is asked to go, a butt weld with partial penetration.
pub(super) fn depth_asked(s: &WeldSettings) -> Option<f64> {
    if s.weld_type == "butt" && s.penetration == "partial" { s.size.get("s").copied() } else { None }
}

/// The layers the weld `s` fills a corner of sheets `sheet` thick in. Partial penetration lies level with the skin on
/// the side clicked (AlexanderMech, 24 Dec 2026: "depends where you click"), `inner`: the bends' inner skins; Other side
/// swaps it, Both is one on each side. Where no pick tells the side it is the corner's inside, told: the bends' inner
/// skins where the walls stand round the corner (`around`), their outer ones where they turn away from it.
pub(super) fn layers(s: &WeldSettings, sheet: f64, inner: Option<bool>, around: bool) -> Asked {
    let Some(depth) = depth_asked(s) else { return (vec![(Layer::Whole, s.clone())], Vec::new()) };
    let (both, other) = (s.both_sides, s.side == "other");
    let faced = relief_face(s).is_some();
    let mut told: Vec<WeldNotice> = whole_depth(Some(depth), sheet).into_iter().collect();
    if told.is_empty() && both && 2.0 * depth >= sheet - 1e-6 {
        told.push(WeldNotice::Curved(format!(
            "Both sides {depth:.2} mm deep meet in the {sheet:.2} mm thickness: the corner is filled right through, as one weld."
        )));
    }
    let near = inner.unwrap_or(around);
    if !told.is_empty() {
        // (the whole corner has its face on the outside, wherever it was clicked)
        if faced && (both || (near != other) == around) {
            told.push(WeldNotice::Curved(FLAT_INSIDE.to_owned()));
        }
        return (vec![(Layer::Whole, s.clone())], told);
    }
    let sides = if both { vec![near, !near] } else { vec![near != other] };
    if inner.is_none() && !both {
        let level = if sides[0] == around { "inside" } else { "outside" };
        told.push(WeldNotice::Curved(format!(
            "The picks do not tell which side of this corner was clicked: the weld lies level with its {level}. Click nearer to one skin, or change the side."
        )));
    }
    let own = |inner: bool| {
        let layer = if inner { Layer::Inner(depth) } else { Layer::Outer(depth) };
        // shortcut: a raised or hollow face on the corner's outside alone, as on a whole fill; upgrade with W112's
        let flat = faced && inner == around;
        (layer, if flat { WeldSettings { face: "flat".into(), blend_toes: false, ..s.clone() } } else { s.clone() })
    };
    if faced && sides.contains(&around) {
        told.push(WeldNotice::Curved(FLAT_INSIDE.to_owned()));
    }
    (sides.into_iter().map(own).collect(), told)
}

/// The layers of a weld `deep` up from the root of a corner under an open seam, `thick` on its sheets of `sheet` (AlexanderMech, 26 Dec 2026:
/// "always from inside", also where the corner is clicked alone; it was the side clicked). It is one weld from either side. The face is laid
/// with the seam's; without that it is flat.
pub(super) fn from_root(s: &WeldSettings, sheet: f64, [deep, thick]: [f64; 2]) -> Asked {
    let mut told = Vec::new();
    if s.both_sides || s.side == "other" {
        told.push(WeldNotice::OtherSideNotBuilt { why: "partial penetration fills a corner under an open seam from its root, once".to_owned() });
    }
    if thick >= sheet - 1e-3 {
        told.push(right_through(deep));
        return (vec![(Layer::Whole, s.clone())], told);
    }
    if relief_face(s).is_some() {
        told.push(WeldNotice::Curved(FLAT_INSIDE.to_owned()));
    }
    (vec![(Layer::Inner(thick), WeldSettings { face: "flat".into(), blend_toes: false, ..s.clone() })], told)
}

/// Told of a depth from the root that leaves nothing open.
pub(super) fn right_through(deep: f64) -> WeldNotice {
    WeldNotice::Curved(format!("The depth asked, {deep:.2} mm, reaches the walls' outer edges: the corner is filled right through."))
}

/// Told of a raised or hollow face asked on the inside of a filled corner.
pub(super) const FLAT_INSIDE: &str =
    "On the inside of this corner the weld is drawn flat: a raised or hollow face is laid on its outside only for now.";

/// The weld that `fill` lays in each of the layers `asked`.
pub(super) fn in_layers((layers, told): Asked, fill: impl Fn(&WeldSettings, Layer) -> Option<BuiltWeld>) -> Option<BuiltWeld> {
    let mut all = BuiltWeld { bodies: Vec::new(), notices: told };
    for (layer, own) in layers {
        let one = fill(&own, layer)?;
        all.bodies.extend(one.bodies);
        for notice in one.notices {
            if !all.notices.contains(&notice) {
                all.notices.push(notice);
            }
        }
    }
    Some(all)
}

/// The face `s` asks for between two bends of `radii`, as high or deep as fits, and what the user is
/// told of it. Higher or deeper than `r / (2 √2)`, `r` the smaller outside radius, it would not close
/// round the corner. A dip also leaves the sheet [`FLUSH_MARK`] thick where it is deepest, as an edge
/// weld's concave face does (B2-4: 2 deep in a 1 mm sheet was a hole); no dip where the sheet is no
/// thicker than that. `lean`: how far the bends run to the mitre for what they do at a square corner
/// ([`cad_geom::bend_corner::mitre_lean`]), a face closing over a shorter run only as much lower.
pub(super) fn fitted(s: &WeldSettings, [p, q]: [[f64; 2]; 2], lean: f64) -> (Option<ReliefFace>, Vec<WeldNotice>) {
    let closes = p[1].min(q[1]) / (2.0 * std::f64::consts::SQRT_2) * lean.min(1.0);
    let sheet = (p[1] - p[0]).min(q[1] - q[0]);
    fitted_to(s, sheet, closes)
}

/// [`fitted`] in a sheet `sheet` thick, where a face up to `closes` high or deep closes round the corner.
pub(super) fn fitted_to(s: &WeldSettings, sheet: f64, closes: f64) -> (Option<ReliefFace>, Vec<WeldNotice>) {
    let lowered = |asked: f64| if asked > closes { vec![WeldNotice::FaceHeightReduced { asked, height: closes }] } else { Vec::new() };
    match relief_face(s) {
        None => (None, Vec::new()),
        Some(ReliefFace::Convex(asked)) => (Some(ReliefFace::Convex(asked.min(closes))), lowered(asked)),
        Some(ReliefFace::Blended(asked)) => (Some(ReliefFace::Blended(asked.min(closes))), lowered(asked)),
        Some(ReliefFace::Concave(asked)) => {
            let depth = asked.min(closes).min(sheet - FLUSH_MARK).max(0.0);
            let mut notices = Vec::new();
            if asked > depth {
                notices.push(WeldNotice::FaceDepthReduced { asked, depth });
            }
            if depth <= 0.0 {
                return (None, notices);
            }
            let level = level(s);
            let (limit, source) = sagging(Family::of_weld(&s.symbol_standard, s.quality.as_deref()), level, sheet);
            // (the dip is the shape asked for: told only past what the level allows, not for the rounding of
            // the radii the sheet's thickness is read from)
            if depth > limit.unwrap_or(0.0) + 1e-6 {
                notices.push(WeldNotice::FaceBelowSheets { depth, level, limit, source });
            }
            (Some(ReliefFace::Concave(depth)), notices)
        }
    }
}

/// `half` of a relief corner and its mirror image over the mitre, the plane through `c` square to
/// `across`, in one body: both flat faces on the mitre taken off and the rest sewn. A union searched
/// the two skins for where they cross along the crease they share (0.35 to 1 s; this takes 0.1 s).
/// `None` where it does not close.
pub(super) fn with_its_image(half: &Body, c: P3, across: P3) -> Option<Body> {
    let mitre = MirrorPlane::through(c.into(), across.into())?;
    let column = |way: P3| {
        let [x, y, z] = P3::from(mitre.reflect_vector(way.into()));
        [x, y, z, 0.0]
    };
    let [x, y, z] = P3::from(mitre.reflect([0.0; 3].into()));
    let image = [column([1.0, 0.0, 0.0]), column([0.0, 1.0, 0.0]), column([0.0, 0.0, 1.0]), [x, y, z, 1.0]];
    let image = solidcraft_kernel::transform_matrix(half, image).ok()?;
    let normal = P3::from(mitre.normal());
    let opened = |body: &Body| {
        let on_mitre = |&f: &usize| match face_surface(body, f) {
            Some(FaceSurface::Plane { normal: n, .. }) => dot(arr(n.vec()), normal).abs() > 1.0 - ALIKE,
            _ => false,
        };
        let faces: Vec<usize> = (0..body.face_count()).filter(on_mitre).collect();
        if faces.len() == 1 { solidcraft_kernel::remove_faces(body, &faces).ok() } else { None }
    };
    let sewn = solidcraft_kernel::stitch(&[&opened(half)?, &opened(&image)?], 0.0).ok()?;
    (sewn.open_edge_count().ok()? == 0).then_some(sewn)
}
