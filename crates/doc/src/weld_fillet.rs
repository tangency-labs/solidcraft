//! Fillet welds (T244): one weld's beads along joints picked on one part, as one body of their
//! own, built by the kernel's exact bead through solidcraft-kernel's [`bead`] calls. The part is
//! only read.
//!
//! - A joint is picked as an edge (a point on it), or as two faces (a point on each): the bead
//!   lies between them, along every edge they share.
//! - An edge picked alone takes its inside corner. An edge with two (a T of sheets: three faces at
//!   one edge) takes the corner of its first flange in the part's face order, and the other side
//!   ([`FilletWeld::other_side`]) the other (Q281). A solid's edge has one corner: its other side
//!   is another edge, so the weld builds on the edge picked and says so.
//! - The size is the throat `a` or the legs `z1`, `z2` (`z1` along the corner's first face); a
//!   throat's legs come from the angle between the faces, read by the kernel (Q279).
//! - The face is flat, convex or concave by its height `h` (Q282); a convex face higher than ISO
//!   5817 or AWS D1.1 allow for the weld's size still builds, with a notice.
//! - Spans and end shapes as the kernel lays them (Q280).

pub use solidcraft_kernel::bead::End;
use solidcraft_kernel::bead::{self, Run, Size};
use solidcraft_kernel::{Body, KernelError, profiles};

use crate::weld_tolerance::{Family, Level};

/// The default height of a convex or concave fillet face when none was used before (Q282).
pub const DEFAULT_HEIGHT: f64 = 1.0;

/// How a joint of a fillet weld is picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletPick {
    /// A point on the joint's edge.
    Edge([f64; 3]),
    /// A point on each of the two faces the bead lies between, the first leg's face first.
    Faces([[f64; 3]; 2]),
}

/// A fillet weld's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletSize {
    /// The throat `a`, the legs equal.
    Throat(f64),
    /// The legs `z1`, `z2`.
    Legs([f64; 2]),
}

/// A fillet weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletFace {
    Flat,
    /// Convex, `height` over the chord between the toes.
    Convex {
        height: f64,
    },
    /// Concave, `depth` under the chord between the toes.
    Concave {
        depth: f64,
    },
}

/// One fillet weld on one part.
#[derive(Debug, Clone)]
pub struct FilletWeld<'a> {
    pub part: &'a Body,
    pub picks: Vec<FilletPick>,
    pub size: FilletSize,
    pub face: FilletFace,
    /// The other side of each joint picked as an edge (Q281).
    pub other_side: bool,
    /// The spans of each edge, as fractions of its length from its start, in order; none: the
    /// whole edge.
    pub spans: Vec<[f64; 2]>,
    /// The ends of each span: at its start and at its end.
    pub ends: [End; 2],
    /// The document's standard family and the weld's quality level, for the notices.
    pub family: Family,
    pub level: Level,
}

/// What a fillet weld says while it builds.
#[derive(Debug, Clone, PartialEq)]
pub enum FilletNotice {
    /// Joint `joint` (1-based) was picked as a solid's edge: its other side is another edge, so
    /// the bead lies on the side picked.
    OtherSideIsAnotherEdge { joint: usize },
    /// The convex face's height `height` passes `limit`, the largest `source` allows for this weld's
    /// face width on joint `joint`.
    ConvexityPastStandard { joint: usize, height: f64, limit: f64, source: &'static str },
}

/// Why a fillet weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FilletRefusal {
    /// A size, height, span or pick the weld cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// Joint `joint` (1-based) has no inside corner to lie in: an outside or flat edge.
    #[error("joint {joint} has no inside corner: a fillet weld lies in the corner between two faces")]
    NoCorner { joint: usize },
    /// A face point of joint `joint` lies on no face of the part.
    #[error("a point of joint {joint} lies on no face of the part")]
    NoFace { joint: usize },
    /// The two faces of joint `joint` share no edge.
    #[error("the two faces of joint {joint} meet at no edge: pick two faces that touch")]
    FacesApart { joint: usize },
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, FilletRefusal>;

/// A fillet weld's body and its notices.
#[derive(Debug)]
pub struct Fillet {
    pub body: Body,
    pub notices: Vec<FilletNotice>,
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The body of `weld`.
///
/// # Errors
/// [`FilletRefusal::Invalid`] for no picks, a size, height or span that is not usable;
/// [`FilletRefusal::NoCorner`], [`FilletRefusal::NoFace`], [`FilletRefusal::FacesApart`] for picks
/// that name no joint; the kernel's refusals (a size past its faces names the size that fits).
pub fn fillet_weld(weld: &FilletWeld) -> Result<Fillet> {
    if weld.picks.is_empty() {
        return Err(FilletRefusal::Invalid("a fillet weld needs at least one joint"));
    }
    let size = match weld.size {
        FilletSize::Throat(a) if positive(a) => Size::Throat(a),
        FilletSize::Legs([z1, z2]) if positive(z1) && positive(z2) => Size::Legs([z1, z2]),
        _ => return Err(FilletRefusal::Invalid("a fillet weld size that is not finite and positive")),
    };
    let sagitta = match weld.face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } if positive(height) => height,
        FilletFace::Concave { depth } if positive(depth) => -depth,
        _ => return Err(FilletRefusal::Invalid("a fillet weld face height that is not finite and positive")),
    };
    if !weld.spans.iter().all(|&[from, to]| from.is_finite() && to.is_finite() && from < to) {
        return Err(FilletRefusal::Invalid("a fillet weld span whose ends are not finite and in order"));
    }
    let mut runs = Vec::new();
    let mut joints = Vec::new();
    let mut notices = Vec::new();
    for (i, pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                let edges = bead::edges_at(weld.part, &[p])?;
                let Some(&edge) = edges.first() else {
                    return Err(FilletRefusal::NoCorner { joint });
                };
                let corners = bead::corners(weld.part, edge)?;
                let faces = match (corners.as_slice(), weld.other_side) {
                    ([], _) => return Err(FilletRefusal::NoCorner { joint }),
                    ([only], other) => {
                        if other {
                            notices.push(FilletNotice::OtherSideIsAnotherEdge { joint });
                        }
                        *only
                    }
                    ([first, _, ..], false) => *first,
                    ([_, second, ..], true) => *second,
                };
                runs.push(Run { edge, faces: Some(faces), size });
                joints.push(joint);
            }
            FilletPick::Faces([p, q]) => {
                let reach = profiles::zone_tolerance()?;
                let face = |at: [f64; 3]| -> Result<usize> { weld.part.face_within(at.into(), reach)?.ok_or(FilletRefusal::NoFace { joint }) };
                let (f, g) = (face(p)?, face(q)?);
                if f == g {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                let shared: Vec<usize> = weld
                    .part
                    .edge_faces_and_points()
                    .iter()
                    .enumerate()
                    .filter(|(_, (faces, _))| faces.contains(&(f as u32)) && faces.contains(&(g as u32)))
                    .map(|(e, _)| e)
                    .collect();
                if shared.is_empty() {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                for edge in shared {
                    runs.push(Run { edge, faces: Some([f, g]), size });
                    joints.push(joint);
                }
            }
        }
    }
    if sagitta > 0.0 {
        for (run, &joint) in runs.iter().zip(&joints) {
            let angle = bead::angle(weld.part, run.edge, run.faces)?;
            let width = face_width(size, angle);
            let (limit, source) = convexity_limit(weld.family, weld.level, width);
            if sagitta > limit {
                notices.push(FilletNotice::ConvexityPastStandard { joint, height: sagitta, limit, source });
            }
        }
        notices.dedup();
    }
    let body = bead::weld(weld.part, &runs, sagitta, &weld.spans, weld.ends)?;
    Ok(Fillet { body, notices })
}

/// The width of a fillet's face, between its toes, at the angle `angle` (radians) between its
/// faces: equal legs `z` from a throat `a`, `z = a / cos(angle / 2)`, give `2 a tan(angle / 2)`;
/// legs `z1`, `z2` the third side of their triangle.
fn face_width(size: Size, angle: f64) -> f64 {
    match size {
        Size::Throat(a) => 2.0 * a * (angle / 2.0).tan(),
        Size::Legs([z1, z2]) => (z1 * z1 + z2 * z2 - 2.0 * z1 * z2 * angle.cos()).max(0.0).sqrt(),
        _ => 0.0,
    }
}

/// The largest convex height a fillet weld's face of width `width` may have, and its source
/// (PROVISIONAL until the Weld tolerance and gaps table has these rows, Q190):
/// - ISO documents: ISO 5817 Table 1, excess convexity of a fillet weld (reference 503 of ISO
///   6520-1): level B `1 + 0.1 b`, at most 3 mm; C `1 + 0.15 b`, at most 4 mm; D `1 + 0.25 b`, at
///   most 5 mm;
/// - AWS documents: AWS D1.1 fillet weld convexity, by face width W (D1.1:2006 5.24.3, as AWS
///   Inspection Trends, July 2010, tabulates it): W up to and at 5/16 in (8 mm) 1/16 in (1.6 mm);
///   W past 5/16 in and under 1 in (25 mm) 1/8 in (3.2 mm); W of 1 in and more 3/16 in (4.8 mm).
///   So a face exactly 25 mm wide is in the widest band.
fn convexity_limit(family: Family, level: Level, width: f64) -> (f64, &'static str) {
    match family {
        Family::Iso => {
            let (k, max, source) = match level {
                Level::B => (0.1, 3.0, "ISO 5817 level B (excess convexity, 503)"),
                Level::C => (0.15, 4.0, "ISO 5817 level C (excess convexity, 503)"),
                Level::D => (0.25, 5.0, "ISO 5817 level D (excess convexity, 503)"),
            };
            ((1.0 + k * width).min(max), source)
        }
        Family::Aws => {
            let limit = if width <= 8.0 {
                1.6
            } else if width < 25.0 {
                3.2
            } else {
                4.8
            };
            (limit, "AWS D1.1 (fillet weld convexity)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::api::Vec3;
    use solidcraft_kernel::{BoolOp, box_solid};

    /// A web 10 thick and 50 high standing on a base plate 100 wide and 10 thick, 100 long along
    /// y: inside corners along y at x = 45 and x = 55, z = 10.
    fn tee() -> Body {
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        solidcraft_kernel::boolean(&base, &web, BoolOp::Union).unwrap().unwrap()
    }

    fn weld<'a>(part: &'a Body, picks: Vec<FilletPick>, size: FilletSize, face: FilletFace) -> FilletWeld<'a> {
        FilletWeld { part, picks, size, face, other_side: false, spans: Vec::new(), ends: [End::Square; 2], family: Family::Iso, level: Level::C }
    }

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} against {want}");
    }

    /// An edge picked alone, sized by its throat or its legs, and the same joint picked by its
    /// two faces: the bead is the triangle along the edge (legs `a sqrt 2` at 90 degrees), two
    /// joints give one body with both, and the part is unchanged.
    #[test]
    fn a_fillet_weld_is_its_triangle_along_each_joint_and_leaves_the_part() {
        let part = tee();
        let before = part.record().clone();
        let leg = 6.0;
        let one = 0.5 * leg * leg * 100.0;
        let left = FilletPick::Edge([45.0, 50.0, 10.0]);
        let right = FilletPick::Edge([55.0, 50.0, 10.0]);
        let faces = FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]]);
        for (picks, size, want) in [
            (vec![left], FilletSize::Legs([leg, leg]), one),
            (vec![left], FilletSize::Throat(leg / 2.0_f64.sqrt()), one),
            (vec![faces], FilletSize::Legs([leg, leg]), one),
            (vec![left, right], FilletSize::Legs([leg, leg]), 2.0 * one),
        ] {
            let got = fillet_weld(&weld(&part, picks.clone(), size, FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), want, &format!("{picks:?} {size:?}"));
            assert!(got.notices.is_empty(), "{:?}", got.notices);
        }
        assert!(part.record() == &before, "the part changed");
    }

    /// A convex face within ISO 5817 level C builds silently; one past it builds with the notice
    /// naming the limit; the other side of a solid's edge builds on the edge picked and says so.
    #[test]
    fn a_convex_face_past_the_standard_and_a_solid_s_other_side_build_with_notices() {
        let part = tee();
        let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        // face width 6 sqrt 2 = 8.49: level C allows 1 + 0.15 * 8.49 = 2.27
        let fine = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 1.0 })).unwrap();
        assert!(fine.notices.is_empty(), "{:?}", fine.notices);
        let high = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 2.5 })).unwrap();
        assert!(
            matches!(high.notices.as_slice(), [FilletNotice::ConvexityPastStandard { joint: 1, limit, .. }] if (limit - (1.0 + 0.15 * 72.0_f64.sqrt())).abs() < 1e-9),
            "{:?}",
            high.notices
        );
        let mut other = weld(&part, pick, legs, FilletFace::Flat);
        other.other_side = true;
        let got = fillet_weld(&other).unwrap();
        assert_eq!(got.notices, vec![FilletNotice::OtherSideIsAnotherEdge { joint: 1 }]);
    }

    /// Spans lay their share of the edge; tapered and rounded ends build.
    #[test]
    fn spans_and_shaped_ends_build() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.spans = vec![[0.1, 0.4], [0.6, 0.9]];
        let got = fillet_weld(&w).unwrap();
        close(got.body.volume_at(1e-9).unwrap(), 18.0 * 100.0 * 0.6, "spans");
        for ends in [[End::Taper; 2], [End::Round; 2]] {
            w.ends = ends;
            w.face = FilletFace::Convex { height: 1.0 };
            assert!(fillet_weld(&w).unwrap().body.volume_at(1e-9).unwrap() > 0.0, "{ends:?}");
        }
    }

    /// No picks, sizes and heights that are not positive, spans out of order, an outside edge, a
    /// face point off the part and two faces that do not touch are refused.
    #[test]
    fn picks_and_sizes_that_name_no_weld_are_refused() {
        let part = tee();
        let edge = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let flat = FilletFace::Flat;
        let invalid = |w: FilletWeld| matches!(fillet_weld(&w), Err(FilletRefusal::Invalid(_)));
        assert!(invalid(weld(&part, Vec::new(), legs, flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Throat(0.0), flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Legs([6.0, f64::NAN]), flat)));
        assert!(invalid(weld(&part, edge.clone(), legs, FilletFace::Convex { height: -1.0 })));
        let mut spans = weld(&part, edge, legs, flat);
        spans.spans = vec![[0.5, 0.2]];
        assert!(invalid(spans));
        // the base's outer top edge at x = 0 is an outside edge
        let outside = weld(&part, vec![FilletPick::Edge([0.0, 50.0, 10.0])], legs, flat);
        assert_eq!(fillet_weld(&outside).unwrap_err(), FilletRefusal::NoCorner { joint: 1 });
        let off = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [45.0, 50.0, 500.0]])], legs, flat);
        assert_eq!(fillet_weld(&off).unwrap_err(), FilletRefusal::NoFace { joint: 1 });
        // the web's left side and the base's bottom do not touch
        let apart = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [50.0, 50.0, 0.0]])], legs, flat);
        assert_eq!(fillet_weld(&apart).unwrap_err(), FilletRefusal::FacesApart { joint: 1 });
    }

    /// AWS D1.1's convexity bands by face width W: 1/16 in up to and at 5/16 in (8 mm), 1/8 in
    /// past it and under 1 in (25 mm), 3/16 in from 1 in on. A face exactly 25 mm wide is in the
    /// widest band (W >= 1 in), one just under it in the middle band.
    #[test]
    fn the_aws_convexity_bands_change_just_past_8_mm_and_at_25_mm() {
        let aws = |w: f64| convexity_limit(Family::Aws, Level::C, w).0;
        for (w, want) in [(8.0, 1.6), (8.001, 3.2), (24.999, 3.2), (25.0, 4.8), (40.0, 4.8)] {
            let got = aws(w);
            assert!((got - want).abs() < 1e-12, "W {w}: {got}, want {want}");
        }
    }
}
