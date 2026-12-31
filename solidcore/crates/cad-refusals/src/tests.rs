//! The words of every refusal, pinned: they moved here from solidcore unchanged, and a user reads
//! them (a failing feature's saved outcome keeps them), so they stay byte for byte.

use crate::{DatumRefusal, DomeRefusal};

#[test]
fn every_datum_refusal_keeps_its_words() {
    use DatumRefusal as R;
    let words = [
        (R::ParallelPlanes, "the planes are parallel"),
        (R::ParallelLines, "the lines are parallel"),
        (R::LineParallelToPlane, "the line is parallel to the plane"),
        (R::LineSquareToPlane, "the line is square to the plane"),
        (R::CoincidentPoints, "the points coincide"),
        (R::CollinearPoints, "the points are on one line"),
        (R::PointOnAxis, "the point is on the axis"),
        (R::NotCoplanar, "the lines are not in one plane"),
        (
            R::NotStraight { edge: Some(3) },
            "the edge 3 is not straight",
        ),
        (R::NotStraight { edge: None }, "the curve is not straight"),
        (
            R::NotCircular { edge: Some(4) },
            "the edge 4 is not circular",
        ),
        (R::NotCircular { edge: None }, "the curve is not circular"),
        (
            R::ReferenceAlongAxis,
            "the reference direction is parallel to the axis",
        ),
        (R::BehindApex, "the point is behind the cone's apex"),
        (
            R::ArcLengthNotSolved,
            "the arc-length solve did not converge",
        ),
        (
            R::LengthBelowFloor {
                asked: 0.001,
                floor: 0.25,
            },
            "the tolerance needs the length to 0.001, but it is certified no closer than 0.25",
        ),
        (R::NoDirection, "the direction has no length"),
        (R::NoVertex, "the body has no vertex"),
        (
            R::NoAxis { face: Some(5) },
            "the face 5 is not a cylinder, cone or torus",
        ),
        (
            R::NoAxis { face: None },
            "the surface is not a cylinder, cone or torus",
        ),
        (
            R::NoCentre { face: Some(6) },
            "the face 6 is not a sphere or torus",
        ),
        (
            R::NoCentre { face: None },
            "the surface is not a sphere or torus",
        ),
        (
            R::NotAnalytic { face: Some(7) },
            "the face 7 is not a plane, cylinder, cone, sphere or torus",
        ),
        (
            R::NotAnalytic { face: None },
            "the surface is not a plane, cylinder, cone, sphere or torus",
        ),
        (
            R::PastEnd { fraction: 1.5 },
            "the fraction 1.5 is outside 0 (the start) to 1 (the end)",
        ),
        (
            R::ChainNotConnected { after: 2 },
            "the curve 2 of the chain does not end where the next one starts",
        ),
    ];
    for (refusal, text) in words {
        assert_eq!(refusal.to_string(), text, "{refusal:?}");
    }
}

#[test]
fn every_dome_refusal_keeps_its_words() {
    use DomeRefusal as R;
    let words = [
        (R::NotPlanar, "the face is not planar"),
        (
            R::Holes,
            "the face has holes, and a dome takes one outline or a ring between two concentric circles",
        ),
        (
            R::RingTooNarrow,
            "a spherical dome on a ring can be at most as high as half the ring's width; an elliptical one can be higher",
        ),
        (
            R::OpenOutline,
            "the face's outline does not close, or an edge has no curve the kernel can read",
        ),
        (
            R::NotStar,
            "the face's outline is not star-shaped about its centre, so the dome would fold over",
        ),
        (R::NonPositiveHeight, "the height must be positive"),
        (R::NonFiniteHeight, "the height is not a finite number"),
        (
            R::SphericalNeedsCircle,
            "a spherical dome needs a circular face",
        ),
        (
            R::ReverseNotSupported,
            "a dome cut into the body is not supported yet",
        ),
    ];
    for (refusal, text) in words {
        assert_eq!(refusal.to_string(), text, "{refusal:?}");
    }
}
