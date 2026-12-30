//! A face that curves both ways laid flat onto a plane with the least stretch
//! ([`solidcore::develop::stretched`]), solved on its triangles.
//!
//! Such a face has no flat of its own size, so there is no exact answer to read off its surface:
//! the flat is the one of least stretch energy, and the triangles are what that is solved on, as
//! an analysis mesher's are ([`crate::mesh()`]). A face that does lie flat is
//! `solidcore_ops::develop`'s, exactly; ask that first.

use solidcore::develop::onto::{Board, Joined};
use solidcore::develop::spread::SpreadFailure;
use solidcore::develop::stretched::{FaceMesh, lay};
use solidcore_convert::{record_curve2, record_seg2};
use solidcore_record::brep::{Brep, Curve2};
use solidcore_record::{Plane, Seg2, Vec3};

use crate::{MeshSpec, TessError};

/// The triangles over the sheet's size: how far they may stand off it, their longest side, and their
/// smallest angle in degrees. About 3,000 for a face as wide as it is long.
const CHORD: f64 = 3e-3;
const SIDE: f64 = 1.0 / 20.0;
const ANGLE: f64 = 25.0;

/// Where a sheet is laid flat ([`stretched_flat`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatPlace {
    /// The plane the flat is laid in: its curves are in the plane's coordinates.
    pub plane: Plane,
    /// The point of the sheet that comes to the plane's point nearest it.
    pub at: Vec3,
    /// The direction there that takes the plane's +x; `None` keeps the plane's own x axis where it is
    /// (its y axis, where x stands too steeply on the sheet).
    pub along: Option<Vec3>,
    /// Lay the sheet seen from behind its faces, not from the side they face.
    pub behind: bool,
}

/// A curve of a flat's outline.
#[derive(Clone, Debug, PartialEq)]
pub enum FlatCurve {
    /// A line.
    Seg(Seg2),
    /// A cubic spline.
    Curve(Curve2),
}

/// A piece of the sheet and how much of it the flat has ([`StretchedFlat::pieces`]), for a picture of
/// the stretch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatPiece {
    /// The triangle's corners, raised off the sheet to the side its faces face by twice what a
    /// triangle may stand off it, so that it is drawn over it.
    pub corners: [Vec3; 3],
    /// The sheet's unit normals there.
    pub normals: [Vec3; 3],
    /// The piece's area in the flat over its area on the sheet.
    pub area: f64,
}

/// A sheet laid flat with stretch ([`stretched_flat`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StretchedFlat {
    /// The curves of each outline in turn, the longest outline first.
    pub loops: Vec<Vec<FlatCurve>>,
    /// The least and the largest ratio of a length in the flat to its length on the sheet.
    pub stretch: [f64; 2],
    /// The flat's area over the sheet's.
    pub area: f64,
    /// The sheet in small pieces.
    pub pieces: Vec<FlatPiece>,
}

/// Why a sheet was not laid flat ([`stretched_flat`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum FlatRefused {
    /// The sheet has no outline to open it at.
    #[error("the face has no edge to open it at")]
    NoOutline,
    /// The direction stands square to the sheet.
    #[error("the direction stands square to the face")]
    Direction,
    /// The sheet's triangles fold over, or one has no area.
    #[error("the face folds over itself when it is opened")]
    Folded,
    /// The sheet could not be meshed.
    #[error("{0}")]
    Mesh(String),
}

impl From<TessError> for FlatRefused {
    fn from(e: TessError) -> Self {
        FlatRefused::Mesh(e.to_string())
    }
}

/// `sheet`, one face alone of size `size` (as [`crate::plan`] takes it), laid flat in a plane with as
/// little stretch as it takes, spread evenly. Its outlines' curves run within `target` of the flat
/// they are read from. A full round is cut open at its seam, unless the face closes over a pole (a
/// dome), which opens at its rim.
///
/// # Errors
///
/// [`FlatRefused`].
pub fn stretched_flat(
    sheet: &Brep,
    size: f64,
    place: &FlatPlace,
    target: f64,
) -> Result<StretchedFlat, FlatRefused> {
    let spec = MeshSpec {
        chord: size * CHORD,
        size: Some(size * SIDE),
        min_angle: ANGLE,
    };
    let (plan, _) = crate::mesh(sheet, &spec, size, None)?;
    let (mesh, refused) = plan.evaluate();
    if let Some(r) = refused.first() {
        return Err(FlatRefused::Mesh(r.reason.clone()));
    }
    let vec = |v: &Vec3| solidcore::math::Vec3::new(v.x, v.y, v.z);
    let points: Vec<_> = mesh.positions.iter().map(vec).collect();
    let normals: Vec<_> = mesh.normals.iter().map(vec).collect();
    let edges: Vec<Vec<_>> = plan
        .edges
        .iter()
        .map(|e| e.iter().map(vec).collect())
        .collect();
    let triangles: Vec<[usize; 3]> = mesh
        .triangles
        .iter()
        .map(|&[a, b, c]| if place.behind { [a, c, b] } else { [a, b, c] })
        .map(|t| t.map(|v| v as usize))
        .collect();
    let board = Board {
        origin: vec(&place.plane.origin),
        x: vec(&place.plane.x),
        y: vec(&place.plane.y),
    };
    let face = FaceMesh {
        points: &points,
        normals: &normals,
        triangles: &triangles,
        edges: &edges,
    };
    let laid = lay(
        &face,
        &board,
        vec(&place.at),
        place.along.as_ref().map(vec),
        target,
    )
    .map_err(|why| match why {
        SpreadFailure::Direction => FlatRefused::Direction,
        SpreadFailure::NoOutline => FlatRefused::NoOutline,
        SpreadFailure::Folded | SpreadFailure::Degenerate => FlatRefused::Folded,
        SpreadFailure::Input => FlatRefused::Mesh("the face has no triangles".into()),
    })?;
    let curve = |j: Joined| match j {
        Joined::Line(seg) => FlatCurve::Seg(record_seg2(&seg)),
        Joined::Spline(c) => FlatCurve::Curve(record_curve2(c)),
    };
    let raised = |v: usize| {
        let (p, n) = (points.get(v)?, normals.get(v)?);
        let q = *p + *n * (2.0 * size * CHORD);
        Some((Vec3::new(q.x, q.y, q.z), Vec3::new(n.x, n.y, n.z)))
    };
    let pieces = laid
        .from
        .iter()
        .zip(&laid.stretch)
        .filter_map(|(t, [most, least])| {
            let [(a, l), (b, m), (c, n)] = [raised(t[0])?, raised(t[1])?, raised(t[2])?];
            Some(FlatPiece {
                corners: [a, b, c],
                normals: [l, m, n],
                area: most * least,
            })
        })
        .collect();
    Ok(StretchedFlat {
        pieces,
        loops: laid
            .loops
            .into_iter()
            .map(|l| l.into_iter().map(curve).collect())
            .collect(),
        stretch: laid
            .stretch
            .iter()
            .fold([f64::INFINITY, 0.0], |[lo, hi], [most, least]| {
                [f64::min(lo, *least), f64::max(hi, *most)]
            }),
        area: laid.area,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whole ball opens along its seam from pole to pole: two sides, and its area says how much
    /// the flat gives up. Seen from behind it is the mirror image, of the same size.
    #[test]
    fn a_ball_opens_along_its_seam_from_either_side() {
        let ball = solidcore_ops::make_sphere([0.0; 3], 20.0).expect("ball");
        let sheet = ball.to_record().expect("record").0;
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let plane = Plane {
            origin: zero,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let laid = |behind: bool| {
            let place = FlatPlace {
                plane,
                at: Vec3::new(-20.0, 0.0, 0.0),
                along: Some(Vec3::new(0.0, 0.0, 1.0)),
                behind,
            };
            stretched_flat(&sheet, 40.0 * 3f64.sqrt(), &place, 1e-2).expect("flat")
        };
        for flat in [laid(false), laid(true)] {
            assert_eq!(flat.loops.len(), 1);
            assert_eq!(flat.loops[0].len(), 2, "{:?}", flat.loops);
            assert!(flat.stretch[0] < 1.0 && flat.stretch[1] > 1.0);
            assert!((flat.area - 1.0).abs() < 0.05, "{}", flat.area);
        }
        assert!((laid(false).area - laid(true).area).abs() < 1e-3);
        // The pieces cover the ball just outside it, some larger in the flat and some smaller.
        let pieces = laid(false).pieces;
        let far = |p: &Vec3| (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
        assert!(pieces.iter().flat_map(|p| &p.corners).all(|p| {
            let off = far(p) - 20.0;
            off > 0.0 && off < 0.5
        }));
        assert!(pieces.iter().any(|p| p.area > 1.01) && pieces.iter().any(|p| p.area < 0.99));
    }

    #[test]
    fn a_sheet_that_cannot_be_meshed_is_refused() {
        let place = FlatPlace {
            plane: Plane {
                origin: Vec3::new(0.0, 0.0, 0.0),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, 1.0, 0.0),
            },
            at: Vec3::new(0.0, 0.0, 0.0),
            along: None,
            behind: false,
        };
        let ball = solidcore_ops::make_sphere([0.0; 3], 20.0).expect("ball");
        let sheet = ball.to_record().expect("record").0;
        for size in [0.0, f64::NAN] {
            assert!(stretched_flat(&sheet, size, &place, 1e-2).is_err());
        }
    }
}
