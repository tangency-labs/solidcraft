//! A weld's blended face where the two parts' skins stand at an angle: one curve from the one to the other, along each of
//! them at its end, that turns one way all along.

use cad_values::{Seg2, Vec2};

use crate::{det::DetMath, vec_geom::Vec2Geom};

/// How much of the groove's width its foot lies farther out: so that a wide groove's face comes round into it easily.
const WIDE: f64 = 0.25;
/// The least turn from the one skin to the other (its cosine, 45 degrees): flatter, they lie end to end.
const TURNED: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// How far out on the other part the face's foot lies, over a groove `open` wide, a face `height` high whose toes are to run
/// out `run`.
#[must_use]
pub fn foot(height: f64, run: f64, open: f64) -> f64 {
    height + run + WIDE * open
}

/// Whether the way `on` along one skin turns up, counter-clockwise, into the way `up` along the next by more than parts end to
/// end do.
#[must_use]
pub fn turns_in(on: Vec2, up: Vec2) -> bool {
    match (on.normalized(), up.normalized()) {
        (Some(on), Some(up)) => on.cross(up) > 0.0 && on.dot(up) < TURNED,
        _ => false,
    }
}

/// The curve that leaves `from` along the way given with it and comes to `to` along that one's: a conic of an even turn, a
/// circle's arc where both lie as far from the ways' corner. `None` where the ways do not meet between the two.
#[must_use]
pub fn curve((from, on): (Vec2, Vec2), (to, up): (Vec2, Vec2)) -> Option<Seg2> {
    let (on, up) = (on.normalized()?, up.normalized()?);
    let turn = on.cross(up);
    let (along, back) = ((to - from).cross(up) / turn, on.cross(to - from) / turn);
    (along > 0.0 && back > 0.0 && along.is_finite() && back.is_finite()).then(|| Seg2::Conic {
        a: from,
        apex: from + on * along,
        b: to,
        w: (0.5 * (1.0 + on.dot(up))).sqrt(),
    })
}

/// How high (along y) the tip between `s` and `t` lies and how high the middle of the face that runs out to it, where that face
/// ([`curve`]) comes round up or down a skin: the thin toe between the two is hardly any metal. `None` for any other corner, and
/// where the middle does not stand past the edge the skin starts at.
#[must_use]
pub fn run_out(s: &Seg2, t: &Seg2) -> Option<[f64; 2]> {
    use crate::profile::Seg2Geom as _;
    let (on, off) = (
        s.derivative(1.0).normalized()?,
        t.derivative(0.0).normalized()?,
    );
    let (edge, face) = match s {
        Seg2::Line { a, .. } => (*a, t),
        _ => (t.end(), s),
    };
    let (tip, middle) = (t.start().y, face.point_at(0.5).y);
    // (at a toe's tip the way turns right back)
    let toe = on.dot(off) < 1e-6 - 1.0 && on.y.abs() > on.x.abs();
    (toe && (tip - middle) * (middle - edge.y) > 0.0).then_some([tip, middle])
}

/// The arc from `a` to `b` that stands `rise` out to the right of the way there; it dips to the left where that is negative.
/// `None` for one point or no rise.
#[must_use]
pub fn bowed(a: Vec2, b: Vec2, rise: f64) -> Option<Seg2> {
    let (way, half) = ((b - a).normalized()?, a.dist(b) / 2.0);
    let radius = (half * half + rise * rise) / (2.0 * rise.abs());
    let center = a + way * half + Vec2::new(way.y, -way.x) * (rise - radius.copysign(rise));
    let from = a - center;
    radius.is_finite().then(|| Seg2::Arc {
        center,
        radius,
        start: from.y.det_atan2(from.x),
        sweep: (4.0 * (rise.abs() / half).det_atan()).copysign(rise),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    /// From 9 up a wall to 9 out on a level plate: a quarter circle of radius 9, 9 (√2 - 1) off the corner; 9 and 4.75, the
    /// quarter of an ellipse. Ways that part give none; a skin 30 degrees up from the other's lies end to end with it.
    #[test]
    fn one_curve_comes_round_from_skin_to_skin() {
        let at = |x: f64, y: f64| Vec2::new(x, y);
        let round =
            |out: f64| curve((at(0.0, 9.0), at(0.0, -1.0)), (at(out, 0.0), at(1.0, 0.0))).unwrap();
        let root = 0.5_f64.sqrt();
        assert!(
            round(9.0)
                .point_at(0.5)
                .dist(at(9.0 * (1.0 - root), 9.0 * (1.0 - root)))
                < 1e-12
        );
        assert!(
            round(4.75)
                .point_at(0.5)
                .dist(at(4.75 * (1.0 - root), 9.0 * (1.0 - root)))
                < 1e-12
        );
        assert!(curve((at(0.0, 9.0), at(0.0, 1.0)), (at(4.0, 0.0), at(1.0, 0.0))).is_none());
        assert!((foot(1.0, 2.0, 7.0) - 4.75).abs() < 1e-12);
        assert!(turns_in(at(1.0, 0.0), at(0.0, 1.0)) && !turns_in(at(1.0, 0.0), at(0.0, -1.0)));
        assert!(!turns_in(at(1.0, 0.0), at(3.0_f64.sqrt(), 1.0)));
        // up 6 with 1 to the right, and 1 to the left: from end to end, its middle 1 off
        for rise in [1.0, -1.0] {
            let arc = bowed(at(0.0, 0.0), at(0.0, 6.0), rise).unwrap();
            for (t, on) in [
                (0.0, at(0.0, 0.0)),
                (0.5, at(rise, 3.0)),
                (1.0, at(0.0, 6.0)),
            ] {
                assert!(arc.point_at(t).dist(on) < 1e-9, "{rise}, {t}");
            }
        }
    }
}
