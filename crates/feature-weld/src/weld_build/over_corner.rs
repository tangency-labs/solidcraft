//! A round bar lying on a flat face that ends on a rounded corner beside it (B19-20): a rod on a box section,
//! near its edge. The bead's leg on that face goes on round the corner at its full size, as one from a
//! sharp corner does ([`super::over_round`], W359).

use cad_geom::rounded_line::{Reached, RoundedLine};
use solidcraft_kernel::api::{Seg2, Vec2};
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{Picked, TOUCH, arr, cross, dot, lies_on, over_round, run_length, sawn, vadd, vscale, vsub, vunit};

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

/// The two faces picked in `line` with a rounded corner swapped for the flat face beside it that the other
/// one, a round bar's side, lies on: the bead beside the bar starts there. `None` for any other picks.
pub(super) fn read(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    let [a, b] = line else { return None };
    match (flat_beside(a, b, parts), flat_beside(b, a, parts)) {
        (Some(flat), _) => Some(vec![flat, *b]),
        (None, Some(flat)) => Some(vec![*a, flat]),
        (None, None) => None,
    }
}

/// Whether the two faces picked in `line` are a round bar's side and the flat face it lies on, whose weld is the
/// fillet beside the bar.
pub(super) fn bar_on_flat(line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    let [a, b] = line else { return false };
    [(a, b), (b, a)].into_iter().any(|(bar, flat)| {
        let (false, false, Some(at), Some(on)) = (bar.edge, flat.edge, bar.at, flat.at) else { return false };
        let side = parts[bar.part].1;
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(side, bar.index) else { return false };
        let Some(m) = parts[flat.part].1.face_plane_normal(flat.index).ok().flatten() else { return false };
        if lies_on(bar, at, &[(flat, on)], parts).is_empty() {
            return false;
        }
        // (a bar is round to both sides of the line it touches along; a box section's corner to one, and
        // its weld is a flare-bevel)
        let (o, a) = (arr(origin), arr(axis.vec()));
        let level = vadd(o, vscale(a, dot(vsub(at, o), a)));
        let across = vscale(cross(a, m.value), radius);
        // (its skin may be two half faces, as in many STEP files)
        let skin: Vec<usize> = (0..side.face_count())
            .filter(|&f| sawn::skin(side, f).is_some_and(|on| (on.2 - radius).abs() <= TOUCH && sawn::same_axis(&(o, a, radius), &on)))
            .collect();
        let round = |p: P3| skin.iter().any(|&f| side.point_lies_on_face(f, p.into(), TOUCH).ok().flatten().is_some());
        [vadd(level, across), vsub(level, across)].into_iter().all(round)
    })
}

/// The flat face beside the rounded corner `corner` that the round bar picked by its side as `bar` lies on, picked
/// between the two.
pub(super) fn flat_beside(corner: &Picked, bar: &Picked, parts: &[(&str, &Body)]) -> Option<Picked> {
    if corner.edge || bar.edge || corner.part == bar.part {
        return None;
    }
    let body = parts[corner.part].1;
    let Some(FaceSurface::Cylinder { .. }) = face_surface(body, corner.index) else { return None };
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(parts[bar.part].1, bar.index) else { return None };
    let (o, a, level) = (arr(origin), arr(axis.vec()), bar.at?);
    let own = corner.index as u32;
    body.edge_faces_and_points().iter().filter(|(faces, points)| faces.len() == 2 && points.len() == 2 && faces.contains(&own)).find_map(
        |(faces, points)| {
            let index = *faces.iter().find(|f| **f != own)? as usize;
            let m = body.face_plane_normal(index).ok().flatten()?.value;
            let (p, q) = (arr(points[0]), arr(points[1]));
            let way = vunit(vsub(q, p))?;
            let edge = vadd(p, vscale(way, dot(vsub(level, p), way)));
            let flat = Picked { part: corner.part, index, at: Some(edge), edge: false };
            if lies_on(bar, level, &[(&flat, edge)], parts).is_empty() {
                return None;
            }
            let under = vsub(vadd(o, vscale(a, dot(vsub(edge, o), a))), vscale(m, radius));
            // (touching where the corner starts, the two rounds are a flare-V)
            (run_length([under, edge]) > 2.0 * TOUCH).then(|| Picked { at: Some(vscale(vadd(under, edge), 0.5)), ..flat })
        },
    )
}
