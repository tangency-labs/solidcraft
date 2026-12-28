//! A round bar lying on a flat face that ends on a rounded corner beside it (B19-20): a rod on a box section,
//! near its edge. The bead's leg on that face goes on round the corner at its full size, as one from a
//! sharp corner does ([`super::over_round`], W359).

use cad_geom::rounded_line::{Reached, RoundedLine};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::{Seg2, Vec2};

use super::over_round;

type P3 = [f64; 3];

/// Where the leg on the flat face ends on the rounding that face runs on into.
pub(super) struct Over {
    line: RoundedLine,
    end: Reached,
    /// How far out from under the bar's axis the leg starts, signed.
    from: f64,
    /// The toe, and a place a little short of it, in the section of [`super::LyingRun`].
    pub(super) toe: Vec2,
    pub(super) held: Vec2,
}

impl Over {
    /// The `leg` measured from under the bar's side, `reach` out from its axis on `side` (1 or -1), on the
    /// flat face `face` of `body` (its place there and its normal). `run`: the point on it under the axis,
    /// the way along the bar and the way out over the face; `at`: how far along the bar it is read.
    /// `None` where the leg ends on the flat, past the rounding, or where the bead's face to `other`, the toe on
    /// the bar, `dip` under the line between the two, would cut into the rounding.
    pub(super) fn of(
        body: &Body,
        face: (usize, P3),
        [origin, along, way]: [P3; 3],
        at: f64,
        (side, reach, leg): (f64, f64, f64),
        (other, dip): (Vec2, f64),
    ) -> Option<Self> {
        let [flat, radius, turn] = over_round::rounding(body, face, [origin, along], way, [at, at])?;
        if reach + leg <= flat {
            return None;
        }
        // (the flat may end before the leg starts: that start then stands over the rounding)
        let line = RoundedLine { way: Vec2::new(side, 0.0), out: Vec2::new(0.0, 1.0), flat: flat - reach, radius, turn };
        let (end, short) = (line.end(leg)?, line.end(0.98 * leg)?);
        let from = side * reach;
        let clear = end.clears(Vec2::new(other.x - from, other.y), dip);
        let placed = |p: Vec2| Vec2::new(p.x + from, p.y);
        clear.then(|| Self { toe: placed(end.at), held: placed(short.at), line, end, from })
    }

    /// The outline from the toe back round the corner and over the flat to `start`. `None` where the flat
    /// ends before that.
    pub(super) fn wall(&self, start: Vec2) -> Option<Vec<Seg2>> {
        let foot = Vec2::new(self.from + self.line.way.x * self.line.flat, 0.0);
        if foot.x.abs() <= start.x.abs() {
            return None;
        }
        let Some(&Seg2::Arc { center, radius, start: angle, sweep }) = self.line.back(&self.end).first() else { return None };
        let arc = Seg2::Arc { center: Vec2::new(center.x + self.from, center.y), radius, start: angle, sweep };
        Some(vec![arc, Seg2::Line { a: foot, b: start }])
    }
}
