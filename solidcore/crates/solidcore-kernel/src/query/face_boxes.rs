//! The loose boxes of a B-rep's faces, worked out once and kept for the closest-point passes
//! that ask for them again (not upstream; solidcraft#44782).
//!
//! [`super::api_queries::faces_closest_distances_within`] rules faces out by their box
//! ([`face_bounding_box`]). A caller that asks point after point on one B-rep had every face's
//! box worked out for every point: 400 picks on a plate with 400 holes boxed its 402 faces
//! hundreds of times, the two large ones by all their hole edges each time.
//!
//! **When a kept box is given back.** Only where the box worked out now would be the same, bit
//! for bit:
//!
//! 1. The kernel's settings are those it was made under, and nothing was written to the B-rep
//!    since ([`Brep::write_stamps`]: every mutable access counts, another B-rep put in its place
//!    too). Anything else drops every box (`stand_on`).
//! 2. The one exception is the pass's own solves, which may write lazily on the B-rep: they make
//!    missing UV trim curves, fill gap caches and may raise tolerances, and change no curve, no
//!    surface and no topology. A box reads none of the trims and gaps, so after a pass
//!    (`after_solves`) each box whose own inputs are as they were stays (the
//!    tolerances of the face, its edges and vertices, and beside them every number and entity of
//!    the boundary it reads), and the others go. Without this, picks on faces one after the
//!    other, each making its own face's trims, would drop every box every time.
//!
//! A face whose box cannot be made keeps nothing: each ask works it out again and fails as the
//! first did.

use std::collections::BTreeMap;

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::{Kernel, Tolerances, UpstreamFixes};
use crate::query::api_queries::face_bounding_box;
use crate::topology::face::p2 as face;
use crate::topology::{edge, vertex, Brep, EdgeuseId, FaceId, LoopuseStart, VertexId, WriteStamps};

/// The kept boxes of one B-rep's faces (see the module's documentation).
#[derive(Debug, Default)]
pub struct FaceBoxes {
    /// What the kept boxes were made from: `None` before the first pass.
    of: Option<Box<MadeFrom>>,
    kept: BTreeMap<FaceId, KeptBox>,
    /// How many boxes were worked out (a measure only; no result reads it).
    made: u64,
}

/// The kernel settings and the B-rep, as it was, that boxes were made from.
#[derive(Debug, PartialEq)]
struct MadeFrom {
    tolerances: Tolerances,
    fixes: UpstreamFixes,
    /// The context's zone tolerance, model size estimate and size ratio, by their bits.
    context: [u64; 3],
    doing_boolean: bool,
    brep: WriteStamps,
}

impl MadeFrom {
    fn now(k: &Kernel, b: &Brep) -> Self {
        let c = &k.context;
        Self {
            tolerances: k.tolerances,
            fixes: k.fixes,
            context: [
                c.this_zone_tol_3d().to_bits(),
                c.stored_model_size_estimate().to_bits(),
                c.stored_large_small_size_ratio().to_bits(),
            ],
            doing_boolean: c.doing_boolean(),
            brep: b.write_stamps(),
        }
    }

    /// Whether `other` has the same settings, whatever was written to the B-rep.
    fn same_settings(&self, other: &Self) -> bool {
        self.tolerances == other.tolerances
            && self.fixes == other.fixes
            && self.context == other.context
            && self.doing_boolean == other.doing_boolean
    }
}

#[derive(Debug)]
struct KeptBox {
    box3: Extent3d,
    /// [`box_inputs`] when the box was made; `None` where they cannot be read, and the box then
    /// stays only while nothing at all is written.
    inputs: Option<Vec<u64>>,
}

impl FaceBoxes {
    /// None kept yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many boxes were worked out so far: a kept one given back is not counted.
    #[must_use]
    pub const fn made(&self) -> u64 {
        self.made
    }

    /// Before a pass over `b`: drops every box unless they were made from `b` as it is now, under
    /// `k`'s settings as they are now.
    pub(crate) fn stand_on(&mut self, k: &Kernel, b: &Brep) {
        let now = MadeFrom::now(k, b);
        if self.of.as_deref() != Some(&now) {
            self.kept.clear();
            self.of = Some(Box::new(now));
        }
    }

    /// The loose box of `face` ([`face_bounding_box`]): the kept one, else worked out and kept.
    /// Only between [`FaceBoxes::stand_on`] of the same `b` and the first write to it.
    ///
    /// # Errors
    ///
    /// Those of [`face_bounding_box`], the same at every ask.
    pub(crate) fn of_face(&mut self, k: &Kernel, b: &Brep, face: FaceId) -> Result<Extent3d> {
        if let Some(kept) = self.kept.get(&face) {
            return Ok(kept.box3);
        }
        self.made = self.made.saturating_add(1);
        let box3 = face_bounding_box(k, b, face, false)?;
        let inputs = box_inputs(b, face).ok();
        self.kept.insert(face, KeptBox { box3, inputs });
        Ok(box3)
    }

    /// After a pass over `b` that wrote nothing to it but its solves' lazy edits since
    /// [`FaceBoxes::stand_on`]: keeps the boxes whose inputs are as they were. A pass that ends
    /// early does not come here, and what it wrote then drops every box at the next one.
    pub(crate) fn after_solves(&mut self, k: &Kernel, b: &Brep) {
        let now = MadeFrom::now(k, b);
        let Some(of) = self.of.as_deref() else {
            return;
        };
        if *of == now {
            return;
        }
        if of.same_settings(&now) {
            self.kept.retain(|&face, kept| {
                kept.inputs
                    .as_ref()
                    .is_some_and(|was| box_inputs(b, face).is_ok_and(|is| is == *was))
            });
        } else {
            self.kept.clear();
        }
        self.of = Some(Box::new(now));
    }
}

/// What the loose box of `f` reads of `b` beside its curves and surface, each number by its bits,
/// in the order the box reads them: the face's tolerance and UV domain; and for each use of its
/// boundary the vertex with its point and tolerance and the edge with its interval, its tolerance
/// and whether it has a curve.
///
/// # Errors
///
/// Those of the topology reads; [`crate::SolidError::InvalidInput`] for a loop that does not
/// close.
fn box_inputs(b: &Brep, f: FaceId) -> Result<Vec<u64>> {
    let domain = face::uv_domain(b, f)?;
    let mut read: Vec<u64> = [
        face::tolerance(b, f)?,
        domain.min.x,
        domain.min.y,
        domain.max.x,
        domain.max.y,
    ]
    .into_iter()
    .map(f64::to_bits)
    .collect();
    let Some(fu) = face::upward_faceuse(b, f)? else {
        return Ok(read);
    };
    for &lu in &b.faceuse(fu)?.loopuses {
        // (which loop use what follows is of)
        read.push(u64::from(lu.index()));
        match b.loopuse(lu)?.start {
            LoopuseStart::Vertexuse(Some(vu)) => {
                if let Some(v) = b.vertexuse(vu)?.vertex {
                    vertex_inputs(b, v, &mut read)?;
                }
            }
            LoopuseStart::Edgeuse(Some(start)) => loop_inputs(b, start, &mut read)?,
            // (no boundary to read)
            _ => {}
        }
    }
    Ok(read)
}

/// [`box_inputs`] of the loop of edge uses from `start`.
fn loop_inputs(b: &Brep, start: EdgeuseId, read: &mut Vec<u64>) -> Result<()> {
    let mut left = b.edgeuses().len();
    let mut at = Some(start);
    while let Some(eu) = at {
        let used = b.edgeuse(eu)?;
        if let Some(vu) = used.vertexuse {
            if let Some(v) = b.vertexuse(vu)?.vertex {
                vertex_inputs(b, v, read)?;
            }
        }
        if let Some(e) = used.edge {
            let interval = edge::interval(b, e)?;
            read.extend([
                u64::from(e.index()),
                u64::from(b.edge(e)?.curve.is_some()),
                interval.min().to_bits(),
                interval.max().to_bits(),
                edge::tolerance(b, e)?.to_bits(),
            ]);
        }
        at = used.ccw.filter(|next| *next != start);
        if at.is_some() {
            left = left.checked_sub(1).ok_or_else(|| {
                crate::SolidError::invalid_input("query::face_boxes", "a loop does not close")
            })?;
        }
    }
    Ok(())
}

fn vertex_inputs(b: &Brep, v: VertexId, read: &mut Vec<u64>) -> Result<()> {
    let point = vertex::point(b, v)?;
    read.extend([
        u64::from(v.index()),
        point.x.to_bits(),
        point.y.to_bits(),
        point.z.to_bits(),
        vertex::tolerance(b, v)?.to_bits(),
    ]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::query::api_queries::{
        faces_closest_distances_kept, faces_closest_distances_within, get_faces,
    };
    use crate::topology::BrepId;

    const ID: BrepId = BrepId::from_index(0);

    /// A 37 x 23 x 6 plate with three holes of radius 2.5 through it.
    fn holed(k: &mut Kernel) -> Brep {
        let mut plate = create_box(k, Point3::ZERO, 37.0, 23.0, 6.0).unwrap();
        for x in [6.0, 17.0, 29.0] {
            let hole = create_cylinder(k, Point3::new(x, 11.0, -1.0), 2.5, 8.0).unwrap();
            plate = crate::boolean::api_brep::boolean_difference(k, plate, hole).unwrap();
        }
        plate
    }

    /// `b` with its UV trims dropped, as a body made from a record comes: solves make them.
    fn without_trims(mut b: Brep) -> Brep {
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for eu in uses {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        b
    }

    /// Asked point after point on, near and off its faces, edges and corners, with solves that
    /// make trims in between, a plate answers with kept boxes as it does with none, to the bit,
    /// and works each face's box out about once, not once a question (27 of them): only a
    /// tolerance a solve raises has one made again. Each kept box is the one worked out at the end.
    #[test]
    fn kept_boxes_answer_as_boxes_made_for_every_point() {
        let mut k = Kernel::default();
        let made = holed(&mut k);
        for bare in [false, true] {
            let mut kept = made.clone_standing_for_self().unwrap();
            if bare {
                kept = without_trims(kept);
            }
            let mut fresh = kept.clone_standing_for_self().unwrap();
            let faces = get_faces(&kept).unwrap();
            let mut boxes = FaceBoxes::new();
            for p in [
                Point3::new(8.5, 11.0, 3.0),
                Point3::new(17.0, 13.5, 2.0),
                Point3::new(29.0, 8.4, 5.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(37.0, 7.0, 6.0),
                Point3::new(8.5, 11.0, 6.0),
                Point3::new(12.0, 20.0, 6.3),
                Point3::new(12.0, 40.0, 3.0),
                Point3::new(6.0, 11.0, 3.0),
            ] {
                for reach in [1.0, 8.0, 500.0] {
                    let with = faces_closest_distances_kept(
                        &mut k,
                        &mut kept,
                        ID,
                        &faces,
                        &[p],
                        reach,
                        &mut boxes,
                    )
                    .unwrap();
                    let without =
                        faces_closest_distances_within(&mut k, &mut fresh, ID, &faces, &[p], reach)
                            .unwrap();
                    let bits = |rows: &[Vec<Option<f64>>]| -> Vec<Option<u64>> {
                        rows.iter().flatten().map(|d| d.map(f64::to_bits)).collect()
                    };
                    assert_eq!(bits(&with), bits(&without), "{p:?} within {reach}, {bare}");
                }
            }
            for &f in &faces {
                let now = face_bounding_box(&k, &kept, f, false).unwrap();
                assert_eq!(boxes.of_face(&k, &kept, f).unwrap(), now, "{f:?}");
            }
            let made = boxes.made();
            assert!(made < 3 * faces.len() as u64, "{made} boxes, bare: {bare}");
        }
    }

    /// A write that is not a pass's own drops the boxes, one that seems to change nothing too: a
    /// box moved under kept boxes answers from where it is, and a tolerance raised is in the box.
    #[test]
    fn a_change_of_the_body_drops_its_boxes() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 9.0, 5.0, 4.0).unwrap();
        let faces = get_faces(&b).unwrap();
        let mut boxes = FaceBoxes::new();
        let at = Point3::new(4.0, 2.0, 4.5);
        let ask = |k: &mut Kernel, b: &mut Brep, boxes: &mut FaceBoxes| -> Option<f64> {
            faces_closest_distances_kept(k, b, ID, &faces, &[at], 1.0, boxes)
                .unwrap()
                .into_iter()
                .flatten()
                .flatten()
                .min_by(f64::total_cmp)
        };
        assert!((ask(&mut k, &mut b, &mut boxes).unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(boxes.made(), 6);
        ask(&mut k, &mut b, &mut boxes);
        assert_eq!(boxes.made(), 6, "nothing changed");
        let up = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 20.0, 1.0],
        ];
        crate::topology::brep::mirror::transform_matrix(&mut k, &mut b, &up, true).unwrap();
        assert_eq!(ask(&mut k, &mut b, &mut boxes), None, "it moved away");
        assert_eq!(boxes.made(), 12);
        b.face_mut(faces[0]).unwrap().tolerance = 0.25;
        boxes.stand_on(&k, &b);
        let raised = face_bounding_box(&k, &b, faces[0], false).unwrap();
        assert_eq!(boxes.of_face(&k, &b, faces[0]).unwrap(), raised);
        // another body in its place
        b = create_box(&mut k, Point3::ZERO, 9.0, 5.0, 4.2).unwrap();
        assert!((ask(&mut k, &mut b, &mut boxes).unwrap() - 0.3).abs() < 1e-9);
    }

    /// After a pass's own writes the boxes of the faces it raised a tolerance of go, and the
    /// others stay: the top of a box of six, and an edge of it that a second face shares.
    #[test]
    fn a_raised_tolerance_drops_the_boxes_that_read_it() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 9.0, 5.0, 4.0).unwrap();
        let faces = get_faces(&b).unwrap();
        let mut boxes = FaceBoxes::new();
        let fill = |k: &Kernel, b: &Brep, boxes: &mut FaceBoxes| {
            for &f in &faces {
                assert_eq!(
                    boxes.of_face(k, b, f).unwrap(),
                    face_bounding_box(k, b, f, false).unwrap()
                );
            }
        };
        boxes.stand_on(&k, &b);
        fill(&k, &b, &mut boxes);
        assert_eq!(boxes.made(), 6);
        b.face_mut(faces[0]).unwrap().tolerance = 0.01;
        boxes.after_solves(&k, &b);
        fill(&k, &b, &mut boxes);
        assert_eq!(boxes.made(), 7, "one face");
        let edge = b.edge_list()[0];
        b.edge_mut(edge).unwrap().tolerance = 0.02;
        boxes.after_solves(&k, &b);
        fill(&k, &b, &mut boxes);
        assert_eq!(boxes.made(), 9, "the edge's two faces");
        // other settings: every box again
        k.tolerances.zone_tol_3d *= 2.0;
        boxes.stand_on(&k, &b);
        fill(&k, &b, &mut boxes);
        assert_eq!(boxes.made(), 15);
    }

    /// A face whose box cannot be made fails each ask alike, and keeps nothing.
    #[test]
    fn a_face_without_a_box_fails_every_time() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 9.0, 5.0, 4.0).unwrap();
        let faces = get_faces(&b).unwrap();
        b.face_mut(faces[2]).unwrap().surface = None;
        let at = [Point3::new(4.0, 2.0, 4.5)];
        let alone = faces_closest_distances_within(&mut k, &mut b, ID, &faces, &at, 1.0)
            .unwrap_err()
            .to_string();
        let mut boxes = FaceBoxes::new();
        for ask in 1..=3 {
            let e = faces_closest_distances_kept(&mut k, &mut b, ID, &faces, &at, 1.0, &mut boxes)
                .unwrap_err();
            assert_eq!(e.to_string(), alone, "ask {ask}");
        }
    }
}
