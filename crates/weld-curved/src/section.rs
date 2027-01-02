//! One section of the bead, square to its root: the two legs, each followed along its part's own
//! faces from the root to its toe (where a leg gauge's chord from the root touches), and the
//! bead's face between the toes. A leg that crosses onto the next face of its part is in pieces,
//! one to a face; at a sharp edge of its part it ends.

use cad_geom::about_line::{arc_under, lean, less_along, off_line};
use cad_geom::det::DetMath;
use cad_geom::round_form::flat_rows;
use cad_geom::stock_surf::{along_crossing, leftward, meet, sides, strips_turn};
use cad_geom::vector::clamped_acos;
use std::cell::{Cell, RefCell};

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{EdgeCurve, PointClass};

use crate::stock::{Face, Part, Rim};
use crate::surf::Surf;
use crate::{Corner, Cover, Ends, Finish, Length, ROOT_STRIPS, Refusal};

/// Thinner than this (mm) no bead is laid: the weld tolerance (0.1 mm, half the tightest fillet
/// size limit of ISO 5817:2023 Table 1, No. 1.20 level C, 0.2 mm).
pub(crate) const THIN: f64 = 0.1;
/// A root this near its seat's surface lies on it (mm): the weld builder's `TOUCH`.
const OFF_SEAT: f64 = 0.05;
/// The least sine of the angle between the two faces at the root for their sides to be told.
const SIDE: f64 = 0.02;
/// Two faces of a part whose normals are within this cosine (3 degrees) at their shared edge
/// carry a leg on from one to the other.
const SMOOTH: f64 = 0.998_63;
/// The least sine of the angle at which the bead's face leaves its part at a toe: the face
/// stands the weld tolerance (0.1 mm) off its part a millimetre from its toe (5.7 degrees).
/// Under that it is a film on the part. Run 5 let it down to 1 degree: wherever the asked
/// depth did not fit, a concave face was held back to just that, and on the post it lay
/// thinner than the picture's mesh, with the tube showing through it in specks.
const TURN_OUT: f64 = THIN;
/// A rim crossing this near (mm) a leg piece's start is the start itself: a root's end lies on
/// the edge between two of its seat's faces only to the model's own rounding.
const ON_RIM: f64 = 1e-4;
/// How far along its leg (mm) a seat leg that starts on its face's rim is asked for.
const PROBE: f64 = 0.02;
/// How near (mm) that point lies on the face to be on it.
const ON_FACE: f64 = 1e-4;
/// How near (mm) the next bead's seat must lie to this one's all along the root for the two to be
/// one surface there: a tenth of what the sewing joins.
const FLUSH: f64 = 1e-7;
/// The sections (half a millimetre apart) either side over which a face that stands prouder than
/// asked is evened out along the root.
const EVEN: usize = 3;
/// How much (a share of it) is added to what such a face stands prouder, for what lies between
/// two of those sections.
const SPARE: f64 = 0.02;
/// The most faces one leg crosses.
const MAX_PIECES: usize = 6;
/// The most rows a leg is laid in on a ball, a cone or a ring ([`rows_on`]): 5 mm on one bent as tight
/// as 5 mm takes 8.
const MOST_ROWS: usize = 12;
/// How far (mm) past a sharp edge of its face a leg is looked at for another part there...
const BEYOND: f64 = 0.05;
/// ...on its face's own surface carried on, and this far (mm) under it.
const INTO: f64 = 0.02;
/// How far past such an edge an opening is looked for besides (mm): of one whose corner the leg clips [`BEYOND`] may lie past
/// its other side.
const CLIPPED: f64 = 0.002;
/// How far (mm) along the bead's face from a toe the two points are that tell whether the bead
/// lies in another part there.
const NEAR_TOE: f64 = 0.05;
const OFF_TOE: f64 = 0.3;

/// Where the joint opens wider than this (radians, 135 degrees) the bead narrows, to nothing where
/// the two faces are flush: from there on a joint is a butt joint, not a fillet's (AWS D1.1:2025's
/// joint tables). With its legs whole to the end, the bead ended as a wide film over the seam.
pub(crate) const NARROWS: f64 = 0.75 * std::f64::consts::PI;
/// A joint that opens wider than this (radians, 165 degrees) at a root's end has taken half the
/// bead's width away already: an end there is out to flush ([`Tracer::end_as`]).
const ALL_BUT_FLUSH: f64 = 165.0 / 180.0 * std::f64::consts::PI;
/// How many legs long a tapered end and a rounded one are (AlexanderMech's choice from pictures, 16 Dec
/// 2026: D4 and B4).
const TAPER_LEGS: f64 = 4.5;
const ROUND_LEGS: f64 = 1.4;
/// How much higher a proud face stands at the tip of a rounded end than along the bead.
const DOME: f64 = 0.4;
/// How far a square end goes of the way out to flush (his A1): the flat rest is a butt joint's.
const SQUARE_OUT: f64 = 0.62;
/// The least leg (mm) at the tip of a tapered or rounded end.
const TIP: f64 = 0.3;
/// The least share of its legs that tip keeps, as the other fillets' ends do.
const END_FLOOR: f64 = 0.05;
/// The least leg (mm) at the tip of an end that runs out to flush, and how far (mm) short of the
/// flat the tip is: at the flat itself, 0.3 mm wide to each side, it was a blunt stub that ran on
/// over the corner.
const FLUSH_TIP: f64 = 0.15;
const FLUSH_STOP: f64 = 0.5;

/// The share of its legs a bead keeps where the joint opens to `open` (radians): all of them up to
/// [`NARROWS`], leaving that with no kink, and evenly down to none at flush.
pub(crate) fn open_share(open: f64) -> f64 {
    let left = (std::f64::consts::PI - open) / (std::f64::consts::PI - NARROWS);
    (left.clamp(0.0, 1.0) * std::f64::consts::FRAC_PI_2).det_sin()
}

/// The share of its legs a shaped end keeps at `u` of the way in from its tip (0 there, 1 where
/// the bead is whole), `floor` at the tip: a ramp that leaves the bead with no kink, or a quarter
/// of an ellipse.
fn end_share(end: End, u: f64, floor: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    match end {
        End::Taper => floor + (1.0 - floor) * (u * std::f64::consts::FRAC_PI_2).det_sin(),
        End::Round => {
            // from where the ellipse is `floor` high
            let tip = 1.0 - (1.0 - floor * floor).sqrt();
            let v = tip + (1.0 - tip) * u;
            (1.0 - (1.0 - v) * (1.0 - v)).sqrt()
        }
        _ => 1.0,
    }
}

/// How long (mm) a tapered or rounded end of a bead with these legs is, where the root has room for it.
fn end_long(end: End, legs: [f64; 2]) -> f64 {
    let times = if end == End::Taper { TAPER_LEGS } else { ROUND_LEGS };
    times * legs[0].max(legs[1])
}

/// The share of its legs a shaped end keeps at its tip, where the joint opens to `open` and the lesser leg
/// would be `leg`: the tip's throat stays over [`THIN`], however wide the joint opens; at a flush end, where
/// it has none, the face stands proud.
fn tip_share(open: f64, leg: f64, flush: bool) -> f64 {
    let least = if flush { FLUSH_TIP } else { TIP.max(1.2 * THIN / (0.5 * open).det_cos()) };
    (least / leg).clamp(if flush { 0.0 } else { END_FLOOR }, 1.0)
}

/// How long (mm) an end shaped as `end` is on the root's point `r`, whose direction is `tan`, and the share
/// of its legs the bead keeps at its tip there. `None` where the faces cannot be told apart or are all but
/// flush: such an end is [`Tracer::end_as`]'s.
pub(crate) fn shaped_end(wall: &Surf, seat: &Surf, r: Vec3, tan: Vec3, legs: [f64; 2], end: End) -> Option<(f64, f64)> {
    let (_, _, up, along) = sides(wall, seat, r, tan)?;
    let open = lean(up, along).clamp(-1.0, 1.0).det_acos();
    (open <= ALL_BUT_FLUSH).then(|| (end_long(end, legs), tip_share(open, legs[0].min(legs[1]) * open_share(open), false)))
}

/// How much prouder than asked the face is made at each of the sections read along a root, from
/// the least it needs at each (`need`): never less, and with no kink along the bead. A face that
/// took the least everywhere was seen as waves where a bead goes over a tube's rounded corner. At
/// the root's two ends it is the least itself, which the next bead there has too.
pub(crate) fn evened(need: &[f64]) -> Vec<f64> {
    let last = need.len().saturating_sub(1);
    (0..need.len())
        .map(|i| {
            let k = EVEN.min(i).min(last - i);
            let most = |j: usize| need.iter().take(j + k + 1).skip(j.saturating_sub(k)).copied().fold(0.0, f64::max);
            let mean = (i - k..=i + k).map(most).sum::<f64>() / (2 * k + 1) as f64;
            mean * (1.0 + SPARE * k as f64 / EVEN as f64)
        })
        .collect()
}

/// How much further (1 the least) than it must a bead takes to turn its sections into an upright edge
/// at its end ([`Upright`]), how many of its wall legs at least, and the most of its half root.
const TURN_EASE: f64 = 1.4;
const TURN_LEGS: f64 = 2.0;
const TURN_ROOM: f64 = 0.9;

/// The value at `x` (0 the first) of the smooth curve through `values`.
fn through(values: &[f64], x: f64) -> f64 {
    let last = values.len().saturating_sub(1);
    let i = (x.max(0.0) as usize).min(last.saturating_sub(1));
    let at = |j: usize| values.get(j).copied().unwrap_or(0.0);
    let rate = |j: usize| {
        let (lo, hi) = (j.saturating_sub(1), (j + 1).min(last));
        (at(hi) - at(lo)) / hi.saturating_sub(lo).max(1) as f64
    };
    let u = (x - i as f64).clamp(0.0, 1.0);
    let v = 1.0 - u;
    at(i) * (1.0 + 2.0 * u) * v * v + rate(i) * u * v * v + at(i + 1) * u * u * (3.0 - 2.0 * u) - rate(i + 1) * u * u * v
}

/// Why a section carries no bead.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Flaw {
    /// The root has no point or direction here.
    NoPoint,
    /// The named face has a form no leg is laid on.
    Surface(&'static str),
    /// The root lies this far (mm) off its seat.
    OffSeat(f64),
    /// Nothing lies under the root ([`Tracer::open_under`]).
    NoSeat,
    /// The two faces run into each other: their opening angle (degrees).
    Flat(f64),
    /// The named leg cannot be laid.
    NoLeg(&'static str),
    /// A sharp edge of its part cuts the named leg to this length (mm).
    Cut(&'static str, f64),
    /// The bead is this thin (mm).
    Thin(f64),
    /// The bead's face would cut into a part.
    FaceInStock,
    /// The bead steps: where the faces under the legs change, its wall toe, its seat toe and its
    /// face each move this far (mm) at once. The bead is whole either side of the step.
    Step([f64; 3]),
}

impl std::fmt::Display for Flaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Flaw::NoPoint => write!(f, "the root has no direction there"),
            Flaw::Surface(which) => write!(f, "the {which} face is not flat, round, conical, a ball's or an elbow's"),
            Flaw::OffSeat(gap) => write!(f, "the root lies {gap:.3} mm off its seat (more than {OFF_SEAT} mm)"),
            Flaw::NoSeat => write!(f, "nothing of the part under it lies there (an opening in it, or past its end)"),
            Flaw::Flat(open) => write!(f, "the two faces open to {open:.1} degrees, too flat on each other for a fillet's two sides"),
            Flaw::NoLeg(which) => write!(f, "the {which} leg finds no face to lie on"),
            Flaw::Cut(which, long) => write!(f, "a sharp edge of its part cuts the {which} leg to {long:.3} mm (under {THIN} mm)"),
            Flaw::Thin(size) => write!(f, "the bead would be {size:.3} mm thin (under {THIN} mm)"),
            Flaw::FaceInStock => write!(f, "the bead's face would cut into a part"),
            Flaw::Step([wall, seat, face]) => write!(
                f,
                "the bead steps where the faces under the legs change: its wall toe moves {wall:.3} mm, its seat toe {seat:.3} mm, its face {face:.3} mm"
            ),
        }
    }
}

/// One leg: its points from the root (`pts[0]`) to the toe, the face each piece lies on, and the
/// rim edge each piece ends on (`None` for a toe reached at the leg's size).
#[derive(Clone, Debug)]
pub(crate) struct Leg {
    pub pts: Vec<Vec3>,
    pub faces: Vec<usize>,
    pub exits: Vec<Option<usize>>,
}

impl Leg {
    pub(crate) fn toe(&self) -> Vec3 {
        self.pts.last().copied().unwrap_or(Vec3::ZERO)
    }

    /// Whether the leg ends at a sharp edge of its part, short of its size.
    pub(crate) fn short(&self) -> bool {
        self.exits.last().is_some_and(Option::is_some)
    }
}

/// The faces a section's legs lie on and the rim edges they cross, and the shaped end it is in:
/// sections with the same one have the same faces, in the same order, and no kink between them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sig(Vec<usize>, Vec<Option<usize>>, Vec<usize>, Vec<Option<usize>>, bool, Option<usize>, usize);

impl Sig {
    /// The part the seat leg lies on ([`Tracer::seat_of`]).
    pub(crate) fn seat_part(&self) -> usize {
        self.6
    }
}

/// One section of the bead at the root's parameter `t`.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub t: f64,
    pub r: Vec3,
    pub tan: Vec3,
    pub wall: Leg,
    pub seat: Leg,
    /// The bead's face from the wall toe (`face[0]`) to the seat toe, one more point than strips.
    pub face: Vec<Vec3>,
    /// The root of a penetration, which the bead then ends at in the legs' place, from the wall toe to the
    /// seat toe ([`ROOT_STRIPS`]); empty for a bead that ends at its legs.
    pub root: Vec<Vec3>,
    /// The angle the two faces open to at the root (radians).
    pub open: f64,
    /// Whether the section lies past an end of the root, where the bead runs on into another
    /// part ([`Tracer::guide`]).
    pub beyond: bool,
    /// The shaped end the section is in, or the end where it turns into an upright edge (0 the
    /// root's start, 1 its end).
    pub shaped: Option<usize>,
    /// The part the seat leg lies on ([`Tracer::seat_of`]).
    pub on: usize,
    /// How much (mm) prouder than asked the face stands to stay clear of the parts.
    pub prouder: f64,
    /// How far (mm) the middle of the face stands proud of the line between the toes, below 0 where it dips.
    pub sag: f64,
}

impl Section {
    /// The throat (mm) the legs leave here: from the root to the line between the toes, less what the face dips.
    pub(crate) fn throat(&self) -> f64 {
        let (wall, seat) = (self.wall.toe(), self.seat.toe());
        cad_geom::vec_geom::line_point_distance(wall, seat - wall, self.r) + self.sag.min(0.0)
    }

    pub(crate) fn sig(&self) -> Sig {
        Sig(self.wall.faces.clone(), self.wall.exits.clone(), self.seat.faces.clone(), self.seat.exits.clone(), self.beyond, self.shaped, self.on)
    }

    /// Every point of the section a curve runs through along the bead, in one order for all
    /// sections of one [`Sig`]: the root, the wall leg's points after it, the seat leg's, then the
    /// face's points between the toes and those of a penetration's root.
    pub(crate) fn rails(&self) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(self.wall.pts.len() + self.seat.pts.len() + self.face.len());
        out.push(self.r);
        out.extend(self.wall.pts.iter().skip(1));
        out.extend(self.seat.pts.iter().skip(1));
        out.extend(self.face.iter().skip(1).take(self.face.len().saturating_sub(2)));
        out.extend(self.root.iter().skip(1).take(self.root.len().saturating_sub(2)));
        out
    }

    /// Points for telling whether the section lies in another part: the root, two points of the
    /// bead's face a little way from each toe, the middle of the face, and a point inside the
    /// bead (a bead whose every curve lies on another part's skin is still in that part). The
    /// toes themselves say nothing of a part that stands on the same face as the bead: they lie
    /// on the face that part stands on, on its skin. (Run 4's concave beads on the brace ran
    /// 0.4 mm into the foot of the flat bar unseen, and the check then threw them out.)
    pub(crate) fn probes(&self) -> [Vec3; 7] {
        let (wall, seat) = (self.wall.toe(), self.seat.toe());
        let n = self.face.len();
        let middle = if n > 2 { self.face.get(n / 2).copied().unwrap_or(wall) } else { (wall + seat) * 0.5 };
        let along = |toe: Vec3, next: Vec3, far: f64| {
            let way = next - toe;
            let long = way.len();
            if long > far { toe + way * (far / long) } else { next }
        };
        let (after_wall, before_seat) = (self.face.get(1).copied().unwrap_or(seat), self.face.get(n.saturating_sub(2)).copied().unwrap_or(wall));
        [
            self.r,
            along(wall, after_wall, NEAR_TOE),
            along(wall, after_wall, OFF_TOE),
            along(seat, before_seat, NEAR_TOE),
            along(seat, before_seat, OFF_TOE),
            middle,
            (self.r + middle) * 0.5,
        ]
    }

    /// What rail `rail` is, for a notice.
    pub(crate) fn rail_name(&self, rail: usize) -> String {
        let (wall, seat) = (self.wall.faces.len(), self.seat.faces.len());
        match rail {
            0 => "the root".to_string(),
            k if k <= wall => format!("the wall leg's point {k} of {wall}"),
            k if k <= wall + seat => format!("the seat leg's point {} of {seat}", k - wall),
            k if k > wall + seat + self.face.len().saturating_sub(2) => "a point of the penetration's root".to_string(),
            k => format!("the face's point {} of {}", k - wall - seat, self.face.len().saturating_sub(1)),
        }
    }

    /// The rail of the wall leg's point `k` (0 the root).
    pub(crate) fn wall_rail(&self, k: usize) -> usize {
        k
    }

    /// The rail of the seat leg's point `k` (0 the root).
    pub(crate) fn seat_rail(&self, k: usize) -> usize {
        if k == 0 { 0 } else { self.wall.faces.len() + k }
    }

    /// The rail of the face's point `q` (0 the wall toe, the last the seat toe).
    pub(crate) fn face_rail(&self, q: usize) -> usize {
        let (wall, seat) = (self.wall.faces.len(), self.seat.faces.len());
        if q == 0 {
            wall
        } else if q + 1 >= self.face.len() {
            wall + seat
        } else {
            wall + seat + q
        }
    }

    /// The rail of the point `q` of a penetration's root (0 the wall toe, the last the seat toe).
    pub(crate) fn root_rail(&self, q: usize) -> usize {
        if q == 0 {
            self.face_rail(0)
        } else if q + 1 >= self.root.len() {
            self.face_rail(self.face.len())
        } else {
            self.wall.faces.len() + self.seat.faces.len() + self.face.len().saturating_sub(2) + q
        }
    }
}

/// The bead's face between the toes `w` and `s`, as `strips + 1` points: straight, or the arc of
/// a circle whose middle stands `sag` off the chord along `m` (the unit vector away from the root,
/// square to the chord): a convex face for a positive `sag`, a concave one for a negative.
pub(crate) fn profile(w: Vec3, s: Vec3, m: Vec3, sag: f64, strips: usize) -> Vec<Vec3> {
    let n = strips.max(1);
    let chord = s - w;
    let long = chord.len();
    if sag.abs() < 1e-9 || long < 1e-9 {
        return (0..=n).map(|k| if k == n { s } else { w + chord * (k as f64 / n as f64) }).collect();
    }
    let c = chord / long;
    let rho = (0.25 * long * long + sag * sag) / (2.0 * sag.abs());
    let apex = m * sag.signum();
    let centre = (w + s) * 0.5 + m * (sag - sag.signum() * rho);
    let alpha = (0.5 * long / rho).min(1.0).det_asin();
    (0..=n)
        .map(|k| {
            if k == 0 {
                w
            } else if k == n {
                s
            } else {
                let b = alpha * (2.0 * k as f64 / n as f64 - 1.0);
                centre + (apex * b.det_cos() + c * b.det_sin()) * rho
            }
        })
        .collect()
}

/// Whether the half of a face with this sagitta is made flat, in one strip.
pub(crate) fn is_flat(sag: f64) -> bool {
    sag.abs() <= 1e-6
}

/// [`profile`] of a face of two halves ([`Finish::Halves`]), `strips + 1` points: an arc from the
/// wall's toe `w` to the middle between the toes and one from there to `s`, that middle raised
/// `lift` along `m`. `keeps`: the share left here of a depth and of a height.
pub(crate) fn halves(w: Vec3, s: Vec3, m: Vec3, sags: [f64; 2], keeps: [f64; 2], lift: f64, strips: usize) -> Vec<Vec3> {
    let n = match sags.map(is_flat) {
        [true, _] => 1,
        [_, true] => strips.saturating_sub(1),
        _ => strips / 2,
    }
    .max(1);
    let middle = (w + s) * 0.5 + m * lift;
    let half = |a: Vec3, b: Vec3, sag: f64, n: usize| {
        let long = (b - a).len();
        let out = cad_geom::about_line::less_along(m, (b - a) / long.max(1e-9), 1.0).unwrap_or(m);
        let sag = sag * if sag < 0.0 { keeps[0] } else { keeps[1] };
        profile(a, b, out, sag.max(-0.45 * long).min(0.45 * long), n)
    };
    let mut points = half(w, middle, sags[0], n);
    points.pop();
    points.extend(half(middle, s, sags[1], strips.saturating_sub(n).max(1)));
    points
}

/// How far (radians) the bead's face `face` (as [`profile`] gives it) turns from toe to toe. Its
/// strips turn evenly, so its first and last strips differ by one strip's share less.
pub(crate) fn turn(face: &[Vec3]) -> f64 {
    strips_turn(face)
}

/// The way out of a joint that the bead's face stands along: `out` (the two faces' normals at the
/// root, added) less its part along the root's direction `tan` and its part along the line
/// between the toes `c`, so that it lies in the section's own plane. The normals alone do not:
/// they are square to the true root, the section to the model's edge, and an edge fitted to a
/// root is micro-radians off it everywhere but at the ends it was traced to (5e-6 at the far end
/// of tube 16's root over rail 10, which the post's cope cut out of a longer edge). A proud or
/// dipped face along a way that leans out of the section leaves its plane, and the bead's flat
/// end there is no plane: round 9 lost the whole of roots 50 and 58 to that (their far ends 1.4
/// to 2.9e-6 mm off flat, where the sewing takes 1e-6).
fn way_out(out: Vec3, tan: Vec3, c: Vec3) -> Option<Vec3> {
    less_along(off_line(out, Vec3::ZERO, tan), c, 1.0)
}

/// The rows a leg of `leg` mm is laid in on the ball, cone or ring `face` of `part`, along the points
/// `root`: as many as keep each of them within [`crate::slack`] of the face, and of the one beside it the
/// leg may run on to. One on any other face.
pub(crate) fn rows_on(part: &Part<'_>, face: usize, root: &[Vec3], leg: f64) -> usize {
    let data = part.face(face);
    let Some(Surf::Round { form, .. }) = data.surf else { return 1 };
    let beside = data.rims.iter().filter(|rim| root.iter().any(|p| !rim.far(*p, leg))).filter_map(|rim| match part.face(rim.other?).surf? {
        Surf::Round { form, .. } => Some(form.tightest(rim.middle()?)),
        _ => None,
    });
    let tightest = root.iter().map(|p| form.tightest(*p)).chain(beside).fold(f64::INFINITY, f64::min);
    flat_rows(tightest, leg, crate::slack(leg)).min(MOST_ROWS)
}

/// What reads the sections of one root.
pub(crate) struct Tracer<'a> {
    pub wall: Part<'a>,
    pub seat: Part<'a>,
    pub curve: EdgeCurve,
    pub edge: usize,
    pub wall_face: usize,
    pub seat_face: usize,
    /// The wall leg's size and the seat leg's.
    pub legs: [f64; 2],
    /// The rows each of the two is laid in where it lies on a ball, a cone or a ring ([`rows_on`]).
    pub rows: [usize; 2],
    pub finish: Finish,
    /// The throat with penetration, where the bead is fused past its legs.
    pub deep: Option<f64>,
    /// Strips across the bead's face.
    pub strips: Cell<usize>,
    /// Sections read so far.
    pub count: Cell<usize>,
    /// Whether a face had to stand prouder than asked, or would have with more than one strip.
    pub bulged: Cell<bool>,
    /// What was met along the way that the bead's notices should say.
    pub notes: RefCell<Vec<String>>,
    /// The other parts at the joint: a leg carries on past a sharp edge of its face that has one
    /// of them beyond it.
    pub others: &'a [&'a Cover],
    /// The root's parameter at its two ends, and the millimetres of root to one unit of it.
    pub span: [f64; 2],
    pub pace: f64,
    /// Where the bead runs on past its root's start and its end: the root's point and direction
    /// there. `None` for an end the bead stops at.
    pub ends: [Option<(Vec3, Vec3)>; 2],
    /// The shapes of the bead's two ends; `None` for a square one.
    pub shapes: [Option<EndShape>; 2],
    /// For a root that runs out to flush: the sine of half the angle the joint opens to where the
    /// bead is last whole. From there on it keeps its width ([`Tracer::whole_share`]).
    pub widest: Option<f64>,
    /// The other parts the seat leg may lie on ([`Tracer::lie_over`]), and where along the root
    /// the root lies on the seat's own face.
    pub over: Vec<Over<'a>>,
    pub on_seat: Vec<[f64; 2]>,
    /// How much prouder than asked the face is made along the root: the root's parameter at the
    /// first and last of the values, and the values, evenly apart ([`evened`]).
    pub prouder: RefCell<Option<([f64; 2], Vec<f64>)>>,
    /// The bead's two ends at an upright edge of the wall that the weld goes on round
    /// ([`Tracer::stand_upright`]).
    pub upright: [Option<Upright>; 2],
    /// Where along the root nothing lies under it ([`Tracer::open_under`]).
    pub bare: Vec<[f64; 2]>,
    /// The stretches of the root, by its parameter, where a leg (0 the wall's, 1 the seat's) runs on over an
    /// opening in its part's face to its size ([`crate::openings`]), and whether each does at the section read.
    pub openings: RefCell<Vec<([f64; 2], usize)>>,
    pub running: Cell<[bool; 2]>,
}

/// An end of a bead at the foot of an upright edge of its wall that the weld goes on round. Square
/// to its own root, the section there leans out of the edge wherever the root slopes (a post on a
/// round tube): the two beads that meet there then ended on two planes with the corner open between
/// them, or a leg ran off the wall and the bead thinned to nothing. Towards such an end the sections
/// turn, all the way at the end itself, until they stand in the edge.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Upright {
    at: Vec3,
    along: Vec3,
    /// How far (mm) from the corner the turn starts.
    reach: f64,
    /// The wall leg at the corner over the leg asked ([`Corner::lift`]).
    lift: f64,
}

impl Upright {
    /// How much of the way into the edge the section at `p` is turned: all of it (1) at the corner,
    /// none (0) from `reach` on, which it leaves with no kink.
    fn share(&self, p: Vec3) -> f64 {
        let u = (1.0 - (p - self.at).len() / self.reach).clamp(0.0, 1.0);
        u * u
    }
}

/// A part the next bead at an end of the root lies on, its seat flush with this bead's.
pub(crate) struct Over<'a> {
    part: Part<'a>,
    face: usize,
    /// Where along the root the root lies on that face.
    on: Vec<[f64; 2]>,
}

/// A tapered or rounded end of a bead.
#[derive(Clone, Copy, Debug)]
pub struct EndShape {
    pub end: End,
    /// The root's point at the tip, and its parameter where the shape is done. (The tip of a length may
    /// lie on the root before this one: the shape then runs on over both.)
    pub tip: Vec3,
    pub until: f64,
    /// How far (mm) that is from the tip. Measured in space: along a curved edge the parameter
    /// runs unevenly, and made one end of a bead three times as long as the other.
    pub reach: f64,
    /// The share of its legs the bead keeps at the tip.
    pub floor: f64,
}

impl<'a> Tracer<'a> {
    /// Takes in the seats (a part among the joint's others, its face) the next beads at the root's
    /// ends lie on, where they are flush with this one's all along the root. Where the two parts
    /// meet, a leg then lies on whichever of them is the higher under its toe, so at the change
    /// from one seat to the other both beads end in the same section. (Each kept to its own part:
    /// on a post over two tubes one toe ran down the tube's rounded corner inside the other tube,
    /// and the beads ended 0.6 mm apart.)
    pub(crate) fn lie_over(&mut self, seats: &[(usize, usize)]) {
        let Some(own) = self.seat.face(self.seat_face).surf else { return };
        let [a, b] = self.span;
        let along: Vec<Vec3> = (0..=8).filter_map(|k| self.curve.point(a + (b - a) * f64::from(k) / 8.0)).map(|p| own.onto(p)).collect();
        let beside = self.beside();
        for &(k, face) in seats.iter().chain(beside.iter().filter(|seat| !seats.contains(seat))) {
            let Some(cover) = self.others.get(k) else { continue };
            let part = Part::new(&cover.body);
            let Some(surf) = part.face(face).surf else { continue };
            let flush = |p: &Vec3| surf.off(*p).abs() <= FLUSH && own.carries_on(&surf, *p, SMOOTH);
            if along.iter().all(flush) {
                let on = self.lies_on(&part, face);
                self.over.push(Over { part, face, on });
            }
        }
        if !self.over.is_empty() {
            self.on_seat = self.lies_on(&self.seat, self.seat_face);
        }
    }

    /// The other parts (their places among the joint's others, and their faces) under the root where it
    /// runs on past its own seat: one edge of a branch over two pipes that touch. Its seat leg, laid on
    /// the first pipe's surface carried on, was cut off at that pipe's end (B46-6).
    pub(crate) fn beside(&self) -> Vec<(usize, usize)> {
        const STEPS: u32 = 32;
        let [a, b] = self.span;
        let points: Vec<Vec3> = (0..=STEPS)
            .filter_map(|k| self.curve.point(a + (b - a) * f64::from(k) / f64::from(STEPS)))
            .filter(|p| self.others.iter().any(|other| other.boxed(*p)))
            .collect();
        let mut out = Vec::new();
        if points.is_empty() {
            return out;
        }
        let on = self.seat.body.points_within_faces(&points, OFF_SEAT).unwrap_or_default();
        for (p, _) in points.into_iter().zip(on).filter(|(_, on)| !on) {
            for (k, other) in self.others.iter().enumerate().filter(|(_, other)| other.boxed(p)) {
                if let Some(face) = other.body.face_within(p, OFF_SEAT).ok().flatten()
                    && !out.contains(&(k, face))
                {
                    out.push((k, face));
                }
            }
        }
        out
    }

    /// The stretches of the root (its parameter) that lie on `face` itself, not only on its
    /// surface: read once, some tens of questions to the kernel, so that no section asks it.
    fn lies_on(&self, part: &Part<'_>, face: usize) -> Vec<[f64; 2]> {
        const STEPS: u32 = 32;
        let [a, b] = self.span;
        let holds = |t: f64| self.curve.point(t).is_some_and(|p| part.body.point_lies_on_face(face, p, ON_FACE).ok().flatten().is_some());
        let mut out: Vec<[f64; 2]> = Vec::new();
        let (mut before, mut was) = (a, holds(a));
        let mut from = a;
        for k in 1..=STEPS {
            let t = if k == STEPS { b } else { a + (b - a) * f64::from(k) / f64::from(STEPS) };
            let is = holds(t);
            if is != was {
                let (mut lo, mut hi) = (before, t);
                for _ in 0..20 {
                    let mid = 0.5 * (lo + hi);
                    if holds(mid) == was { lo = mid } else { hi = mid }
                }
                if was {
                    out.push([from, lo]);
                }
                from = hi;
            }
            (before, was) = (t, is);
        }
        if was {
            out.push([from, b]);
        }
        out
    }

    /// The stretches of the root between the parameters `a` and `b` with nothing under them: over a
    /// slot or a hole in its seat, or past the seat's end (B14-7: a bead was laid in the air there).
    /// Read at `steps` steps and closed in on: where the root lies on its seat's face, the seat leg's
    /// line leaves the face once more than it comes onto it. The kernel is asked once a stretch, half
    /// way along it: there the root may lie beside the face on a part flush with it.
    /// A round seat is asked otherwise ([`Tracer::open_round`]).
    pub(crate) fn open_under(&self, [a, b]: [f64; 2], steps: usize) -> Vec<[f64; 2]> {
        let data = self.seat.face(self.seat_face);
        let (Some(seat @ Surf::Plane { normal, .. }), Some(wall)) = (data.surf, self.wall.face(self.wall_face).surf) else {
            return self.open_round([a, b], steps);
        };
        let leg = |t: f64| {
            let (r, tan) = (self.curve.point(t)?, self.curve.tangent(t)?);
            Some((r, tan, sides(&wall, &seat, r, tan)?.3))
        };
        let off = |t: f64| {
            let Some((r, tan, toward)) = leg(t) else { return false };
            let mut hits = Vec::new();
            for rim in &data.rims {
                rim.crossings(r, tan, &mut hits);
            }
            hits.iter().filter(|x| lean(**x - r, toward) > ON_RIM).count() % 2 == 0
        };
        // the parameter where the root leaves its seat, from one on it to one off it
        let edge = |mut on: f64, mut away: f64| {
            for _ in 0..48 {
                let mid = 0.5 * (on + away);
                if off(mid) { away = mid } else { on = mid }
            }
            away
        };
        let mut bare: Vec<[f64; 2]> = Vec::new();
        let (mut before, mut from) = (a, off(a).then_some(a));
        for k in 1..=steps {
            let t = if k == steps { b } else { a + (b - a) * k as f64 / steps as f64 };
            match (from, off(t)) {
                (None, true) => from = Some(edge(before, t)),
                (Some(start), false) => {
                    bare.push([start, edge(t, before)]);
                    from = None;
                }
                _ => {}
            }
            before = t;
        }
        bare.extend(from.map(|start| [start, b]));
        bare.retain(|[from, to]| {
            leg(0.5 * (from + to)).is_some_and(|(r, _, toward)| {
                let under = r + toward * PROBE - normal * (OFF_SEAT + INTO);
                matches!(self.seat.body.classify_point(under), Ok(PointClass::Outside)) && !self.others.iter().any(|other| other.holds(under))
            })
        });
        bare
    }

    /// [`Tracer::open_under`] on a round seat (a branch over an open joint of its run, B46-7). A
    /// section's line over it closes on itself, so its crossings tell nothing: the kernel is asked, at
    /// the steps near an edge of the seat, the only places where the root can leave it.
    fn open_round(&self, [a, b]: [f64; 2], steps: usize) -> Vec<[f64; 2]> {
        let at = |k: usize| if k == steps { b } else { a + (b - a) * k as f64 / steps as f64 };
        let data = self.seat.face(self.seat_face);
        // (within two steps; an edge bows off the points read along it by under an eighth of their spacing)
        let step = 2.0 * (b - a) * self.pace / steps as f64 + OFF_SEAT;
        let near = |p: Vec3| {
            data.rims.iter().any(|rim| rim.points().windows(2).any(|w| p.dist_to_segment(w[0], w[1]) <= step + 0.125 * (w[1] - w[0]).len()))
        };
        // (a part that cannot be asked is taken to lie there)
        let on =
            |body: &solidcraft_kernel::Body, points: &[Vec3]| body.points_within_faces(points, OFF_SEAT).ok().filter(|on| on.len() == points.len());
        let own = |points: &[Vec3]| on(self.seat.body, points).unwrap_or_else(|| vec![true; points.len()]);
        let lies = |p: Vec3| self.others.iter().any(|other| other.boxed(p) && on(&other.body, &[p]).is_none_or(|on| on.first() == Some(&true)));
        let mut places: Vec<(f64, Vec3, bool)> = (0..=steps).filter_map(|k| self.curve.point(at(k)).map(|p| (at(k), p, near(p)))).collect();
        if let Some(first) = places.first_mut() {
            first.2 = true;
        }
        let edges: Vec<Vec3> = places.iter().filter(|(.., near)| *near).map(|(_, p, _)| *p).collect();
        let mut on_seat = own(&edges).into_iter();
        // (off its seat the root may come onto another part anywhere, or leave it: asked at every step until it is back on
        // the seat, past an edge of that. A pipe across an open joint from the seat got no bead, W673)
        let (mut asked, mut away): (Vec<(f64, bool)>, bool) = (Vec::new(), false);
        for (t, p, near) in places {
            if near {
                away = !on_seat.next().unwrap_or(true);
            }
            if near || away {
                asked.push((t, !away || lies(p)));
            }
        }
        let mut bare = Vec::new();
        let mut from = asked.first().is_some_and(|(_, on)| !on).then_some(a);
        for pair in asked.windows(2) {
            let &[(mut lo, was), (mut hi, is)] = pair else { continue };
            if was == is {
                continue;
            }
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                let on = self.curve.point(mid).is_some_and(|p| own(&[p]).first() == Some(&true) || lies(p));
                if on == was { lo = mid } else { hi = mid }
            }
            if is {
                bare.extend(from.take().map(|start| [start, lo]));
            } else {
                from = Some(hi);
            }
        }
        bare.extend(from.map(|start| [start, b]));
        bare
    }

    /// The part a section's seat leg lies on: the seat (0), or one of the parts it may lie over.
    pub(crate) fn seat_of(&self, on: usize) -> &Part<'a> {
        on.checked_sub(1).and_then(|k| self.over.get(k)).map_or(&self.seat, |over| &over.part)
    }

    /// The seat leg from the root `r` along `toward`, and the part it lies on: the higher of the
    /// seat and the parts it may lie over, at its toe.
    fn seat_leg(&self, t: f64, r: Vec3, tan: Vec3, toward: Vec3, z: f64) -> Result<(usize, Leg), Flaw> {
        let mut best: Option<(usize, Leg, Surf)> = None;
        // (the leg on the part the root lies on, cut off at that part's edge with nothing past it)
        let mut cut_off: Option<(usize, Leg)> = None;
        if !self.over.is_empty() {
            let seats =
                std::iter::once((&self.seat, self.seat_face, &self.on_seat)).chain(self.over.iter().map(|over| (&over.part, over.face, &over.on)));
            for (k, (part, face, on)) in seats.enumerate() {
                let lies = on.iter().any(|[from, to]| t >= *from && t <= *to);
                let Some(leg) = self.leg_from_beside(part, face, lies, r, tan, toward, z) else { continue };
                // (over another part only where the leg is whole there)
                if k > 0 && leg.short() {
                    if lies {
                        cut_off = Some((k, leg));
                    }
                    continue;
                }
                let Some(surf) = leg.faces.last().and_then(|&f| part.face(f).surf) else { continue };
                // (as high on both where they are flush: the first keeps it. Rounding chose between them section
                // by section beside a girth joint, and that stretch of the bead was not built, W360)
                if best.as_ref().is_none_or(|(_, _, held)| held.off(leg.toe()) > FLUSH) {
                    best = Some((k, leg, surf));
                }
            }
        }
        match best.map(|(k, leg, _)| (k, leg)).or(cut_off) {
            Some(found) => Ok(found),
            None => Ok((0, self.leg(&self.seat, self.seat_face, None, "seat", r, tan, toward, z)?)),
        }
    }

    /// The seat leg over `face` of `part` from a root point that may lie beside the face, on
    /// another part flush with it: from where the leg comes onto the face. `None` where it does not.
    fn leg_from_beside(&self, part: &Part<'_>, face: usize, lies: bool, r: Vec3, tan: Vec3, toward: Vec3, z: f64) -> Option<Leg> {
        let data = part.face(face);
        let surf = data.surf?;
        let cut = surf.cut(r, r, tan, toward)?;
        let tiny = cut.step(ON_RIM);
        let mut hits = Vec::new();
        let mut first: Option<(f64, &Rim)> = None;
        for rim in data.rims.iter().filter(|rim| !rim.far(r, 1.01 * z + 0.01)) {
            hits.clear();
            rim.crossings(r, tan, &mut hits);
            for s in hits.iter().filter_map(|&x| cut.travel_to(x)) {
                if s >= -tiny && s <= cut.reach() && first.is_none_or(|(best, _)| s < best) {
                    first = Some((s, rim));
                }
            }
        }
        let entry = first.filter(|(s, rim)| self.leads_onto(part, &data, face, rim, cut.at(*s), cut.rate(*s))).map(|(_, rim)| rim.edge);
        if entry.is_none() && !lies {
            return None;
        }
        self.leg(part, face, entry, "seat", r, tan, toward, z).ok()
    }

    /// Whether a leg that crosses `rim` of `face` at `p` the way `heading` comes onto the face
    /// there. The kernel says once for an edge on which side of it the face lies.
    fn leads_onto(&self, part: &Part<'_>, data: &Face, face: usize, rim: &Rim, p: Vec3, heading: Vec3) -> bool {
        let left = |p: Vec3| data.surf?.left_of(p, rim.along(p)?);
        let Some(side) = left(p).map(|left| lean(heading, left) / heading.len().max(1e-12)).filter(|side| side.abs() > 1e-3) else { return false };
        let known = data.left.borrow().get(&rim.edge).copied();
        let lies_left = known.unwrap_or_else(|| {
            let beside = rim.middle().and_then(|m| Some(m + left(m)? * PROBE));
            let lies = beside.is_some_and(|q| part.body.point_lies_on_face(face, q, ON_FACE).ok().flatten().is_some());
            data.left.borrow_mut().insert(rim.edge, lies);
            lies
        });
        (side > 0.0) == lies_left
    }

    /// Ends the bead as `ends` say, and gives the stretch of the root it then runs along.
    ///
    /// Where the joint runs out to flush, a bead with whole legs swells as the joint opens and is
    /// a film at its end. A welder's bead keeps its width to the stop: so does this one, from
    /// where the weld's other beads end on this root, or else from the root's other end.
    pub(crate) fn end_as(&mut self, ends: &Ends) -> [f64; 2] {
        let [a, b] = self.span;
        let flush = [(a, b), (b, a)].map(|(from, to)| self.opening(from + (to - from) * 0.01).is_some_and(|open| open > ALL_BUT_FLUSH));
        let half = self.halfway();
        let met: Vec<f64> = ends.meets.iter().filter_map(|&p| self.nearest(p)).collect();
        let shared = ends.shapes.iter().flatten().filter(|end| **end != End::Square).count() == 2;
        // How far in each end may reach.
        let mut limits = if shared { [half; 2] } else { [b, a] };
        for (which, (limit, out)) in limits.iter_mut().zip(flush).enumerate() {
            if out {
                let near = |t: &f64| if which == 0 { *t - a } else { b - *t };
                let other = if flush == [true; 2] || shared {
                    half
                } else if which == 0 {
                    b
                } else {
                    a
                };
                *limit = met.iter().copied().min_by(|s, t| near(s).total_cmp(&near(t))).filter(|t| near(t) < near(&other)).unwrap_or(other);
            }
        }
        // (a bead that goes on from a flush end, or a joint all but flat the whole way, narrows as
        // it opens)
        let whole = |which: usize| ends.shapes.get(which).copied().flatten().and(limits.get(which)).and_then(|&t| self.opening(t));
        let opens: Vec<Option<f64>> = (0..2).filter(|&k| flush.get(k) == Some(&true)).map(whole).collect();
        if !opens.is_empty() && opens.iter().all(|open| open.is_some_and(|open| open <= NARROWS)) {
            let widest = opens.into_iter().flatten().fold(std::f64::consts::FRAC_PI_2, f64::max);
            self.widest = Some((0.5 * widest).det_sin());
        }
        let mut stretch = [a, b];
        for (which, (out, limit)) in flush.into_iter().zip(limits).enumerate() {
            let Some(end) = ends.shapes.get(which).copied().flatten() else { continue };
            if out && self.widest.is_none() {
                continue;
            }
            if end == End::Square {
                if out && let (Some(stop), Some(slot)) = (self.stop(which, limit), stretch.get_mut(which)) {
                    *slot = stop;
                }
                continue;
            }
            let root_end = if which == 0 { a } else { b };
            let tip = if out { self.short_of(root_end, limit, FLUSH_STOP) } else { root_end };
            let shape = self.end_shape(tip, end, limit, out);
            if shape.is_some()
                && let Some(slot) = stretch.get_mut(which)
            {
                *slot = tip;
            }
            if let Some(slot) = self.shapes.get_mut(which) {
                *slot = shape;
            }
        }
        stretch
    }

    /// Turns the bead's sections into the upright edges its ends stand at, as `corners` give them
    /// (after [`Tracer::end_as`]). An end with no room to turn in stays square to its root: the
    /// corner is then not made, and the weld says so.
    pub(crate) fn stand_upright(&mut self, corners: &[Option<Corner>; 2]) {
        let middle = self.curve.point(self.halfway());
        for (which, corner) in corners.iter().enumerate() {
            let (Some(corner), Some(&t), Some(middle)) = (corner, self.span.get(which), middle) else { continue };
            let (Some(at), Some(tan)) = (self.curve.point(t), self.curve.tangent(t)) else { continue };
            let lean = lean(tan, corner.along).abs();
            let level2 = 1.0 - lean * lean;
            if (lean < 1e-9 && corner.lift < 1.0 + 1e-9) || level2 < 1e-3 {
                continue;
            }
            // Near the corner a leg that leans towards the edge must not reach it below its toe: the
            // lean at `d` from the corner is at most 2 d / reach of the root's own.
            let tall = self.legs[0] * corner.lift;
            let least = 2.0 * tall * lean / level2;
            let room = TURN_ROOM * (middle - at).len();
            if room < 1.15 * least {
                continue;
            }
            let reach = (TURN_EASE * least).max(TURN_LEGS * tall).min(room);
            if let Some(slot) = self.upright.get_mut(which) {
                *slot = Some(Upright { at, along: corner.along, reach, lift: corner.lift });
            }
        }
    }

    /// Keeps the bead, which would run along `stretch` of the root, to one length of it (after
    /// [`Tracer::end_as`] and [`Tracer::stand_upright`]): the same sections as the whole bead's there but
    /// for the length's own ends. Refused where such an end lies in the turn into an upright edge, where
    /// the bead has its whole legs.
    pub(crate) fn keep_to(&mut self, length: &Length, stretch: [f64; 2]) -> Result<[f64; 2], Refusal> {
        let on = [stretch[0].max(length.on[0]), stretch[1].min(length.on[1])];
        if !(on[1] > on[0]) {
            return Err(Refusal::Short(0.0));
        }
        let turns = |t: f64| self.curve.point(t).is_some_and(|p| self.turning(p).is_some());
        if length.shapes.iter().zip(on).any(|(shape, near)| shape.is_some_and(|shape| turns(near) || turns(shape.until))) {
            return Err(Refusal::Nowhere("a tapered or rounded end does not fit beside a corner".to_string()));
        }
        self.shapes = length.shapes;
        Ok(on)
    }

    /// Adds to `read`, the places along a length of the root `whole` with [`crate::whole_legs`] at each, those past its two
    /// ends, `step` apart, where a leg is cut short there: on to where both have their size, the root ends or has no
    /// section. So an opening the length starts, ends or lies in is found as on the whole root.
    pub(crate) fn read_past(&mut self, whole: &crate::WholeRoot, read: &mut Vec<(f64, Option<[bool; 2]>)>, step: f64) {
        let own = std::mem::replace(&mut self.shapes, whole.shapes);
        // (what is met past the length is none of its own)
        let (bulged, notes) = (self.bulged.get(), self.notes.borrow().len());
        let [a, b] = whole.on;
        for (end, way) in [(read.first().copied(), -step), (read.last().copied(), step)] {
            let Some((from, mut is)) = end else { continue };
            let mut past = Vec::new();
            let mut t = from;
            while is.is_some_and(|is| is != [true; 2]) && (t - from).abs() < b - a {
                // (up to the very end of an open root)
                let next = if whole.closed { t + way } else { (t + way).clamp(a, b) };
                if next == t {
                    break;
                }
                t = next;
                let on = a + (t - a).rem_euclid(b - a);
                let on = if whole.closed { on } else { t };
                let bare = self.open_under([on - 0.5 * step, on + 0.5 * step].map(|t| t.clamp(a, b)), 1);
                let open = bare.iter().any(|[from, to]| on >= *from && on <= *to);
                is = if open { None } else { crate::whole_legs(&self.section(on)) };
                past.push((t, is));
            }
            if way > 0.0 {
                read.extend(past);
            } else {
                past.reverse();
                past.append(read);
                *read = past;
            }
        }
        self.shapes = own;
        self.bulged.set(bulged);
        self.notes.borrow_mut().truncate(notes);
    }

    /// Whether the wall leg, whole at the root's parameter `whole` and cut short at `cut`, loses its length all at once
    /// between the two, at the side of an opening in the wall, and not by and by, at an edge at a slant.
    pub(crate) fn steps(&self, mut whole: f64, mut cut: f64) -> bool {
        let leg = |t: f64| self.section(t).ok().map(|s| ((s.wall.toe() - s.r).len(), s.wall.short()));
        for _ in 0..32 {
            let mid = 0.5 * (whole + cut);
            match leg(mid) {
                Some((_, true)) => cut = mid,
                Some((_, false)) => whole = mid,
                None => return false,
            }
        }
        leg(whole).zip(leg(cut)).is_some_and(|((long, _), (left, _))| left < long - THIN)
    }

    /// The end at an upright edge whose turn the section at `p` is in, which end, and how much of
    /// the turn it has made.
    fn turning(&self, p: Vec3) -> Option<(usize, Upright, f64)> {
        // (the end it is turned furthest into: round a shaft with a flat both are near)
        let turns = self.upright.iter().enumerate().filter_map(|(which, up)| up.map(|up| (which, up, up.share(p))));
        turns.filter(|(.., share)| *share > 0.0).max_by(|a, b| a.2.total_cmp(&b.2))
    }

    /// The share of its legs the bead keeps where the joint opens to `open`, its ends aside.
    fn whole_share(&self, open: f64) -> f64 {
        self.widest.map_or_else(|| open_share(open), |widest| (widest / (0.5 * open).det_sin().max(1e-9)).min(1.0))
    }

    /// The root's parameter halfway along its length.
    fn halfway(&self) -> f64 {
        let [a, b] = self.span;
        let at = |k: u32| a + (b - a) * f64::from(k) / 64.0;
        let points: Vec<Vec3> = (0..=64).filter_map(|k| self.curve.point(at(k))).collect();
        let steps: Vec<f64> = points.windows(2).map(|w| (w[1] - w[0]).len()).collect();
        let (whole, mut gone) = (steps.iter().sum::<f64>(), 0.0);
        for (k, step) in (1..).zip(steps) {
            gone += step;
            if gone >= 0.5 * whole {
                return at(k);
            }
        }
        0.5 * (a + b)
    }

    /// The root's parameter nearest the point `p`.
    fn nearest(&self, p: Vec3) -> Option<f64> {
        let [a, b] = self.span;
        let off = |t: f64| self.curve.point(t).map_or(f64::INFINITY, |q| (q - p).len());
        let step = (b - a) / 256.0;
        let at = (0..=256).map(|k| a + step * f64::from(k)).min_by(|s, t| off(*s).total_cmp(&off(*t)))?;
        let (mut lo, mut hi) = ((at - step).max(a), (at + step).min(b));
        for _ in 0..60 {
            let third = (hi - lo) / 3.0;
            if off(lo + third) < off(hi - third) { hi -= third } else { lo += third }
        }
        Some(0.5 * (lo + hi))
    }

    /// Between the parameters `from` and `to`, the first place `done` holds (it holds from there
    /// on); `to` where it never does.
    fn first(from: f64, to: f64, done: impl Fn(f64) -> bool) -> f64 {
        const STEPS: u32 = 64;
        let at = |k: f64| from + (to - from) * k;
        let Some(k) = (1..=STEPS).find(|&k| done(at(f64::from(k) / f64::from(STEPS)))) else { return to };
        let (mut lo, mut hi) = (f64::from(k - 1) / f64::from(STEPS), f64::from(k) / f64::from(STEPS));
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if done(at(mid)) { hi = mid } else { lo = mid }
        }
        at(hi)
    }

    /// Where a square end stops on the way out from `whole` to the flush end `which`.
    fn stop(&self, which: usize, whole: f64) -> Option<f64> {
        let end = *self.span.get(which)?;
        let start = self.curve.point(whole)?;
        let far = (self.curve.point(end)? - start).len();
        Some(Self::first(whole, end, |t| self.curve.point(t).is_some_and(|p| (p - start).len() >= SQUARE_OUT * far)))
    }

    /// The root's parameter `by` mm in from its end at `from`, towards `limit`.
    fn short_of(&self, from: f64, limit: f64, by: f64) -> f64 {
        let Some(start) = self.curve.point(from) else { return from };
        Self::first(from, limit, |t| self.curve.point(t).is_some_and(|p| (p - start).len() >= by))
    }

    /// The end with its tip at the parameter `from` tapered or rounded, no further in than `limit`.
    fn end_shape(&self, from: f64, end: End, limit: f64, flush: bool) -> Option<EndShape> {
        let long = end_long(end, self.legs);
        let tip = self.curve.point(from)?;
        let far = |t: f64| self.curve.point(t).map(|p| (p - tip).len());
        let until = Self::first(from, limit, |t| far(t).is_some_and(|d| d >= long));
        let reach = far(until).filter(|d| *d > THIN)?;
        // (a hair in: right at a flush end the two sides cannot be told)
        let open = self.opening(from + (limit - from) * 0.01)?;
        let leg = self.legs[0].min(self.legs[1]) * self.whole_share(open);
        Some(EndShape { end, tip, until, reach, floor: tip_share(open, leg, flush) })
    }

    /// The angle (radians) the two faces open to at the root's parameter `t`.
    fn opening(&self, t: f64) -> Option<f64> {
        let (r, tan, _) = self.guide(t)?;
        let (_, _, dw, ds) = sides(&self.wall.face(self.wall_face).surf?, &self.seat.face(self.seat_face).surf?, r, tan)?;
        Some(clamped_acos(lean(dw, ds)))
    }

    /// The root's parameters at `n` steps from `t0` to `t1`, a stretch in the shaped end `shaped` or
    /// in none: even steps, but round a rounded end's ellipse even steps of its angle. Nearly all of
    /// that ellipse's turn is in its first hundredth of a millimetre: in even steps along the root a
    /// concave bead's toe was still 4e-5 mm off its cylinder in 512 pieces and the bead was refused,
    /// where 20 do round the ellipse.
    pub(crate) fn stations(&self, shaped: Option<usize>, t0: f64, t1: f64, n: usize) -> Vec<f64> {
        let round = shaped.and_then(|which| self.shapes.get(which).copied().flatten()).filter(|shape| shape.end == End::Round);
        let angle = |t: f64| {
            let shape = round?;
            let nose = 1.0 - (1.0 - shape.floor * shape.floor).max(0.0).sqrt();
            let u = ((self.curve.point(t)? - shape.tip).len() / shape.reach).min(1.0);
            Some((1.0 - nose - (1.0 - nose) * u).clamp(-1.0, 1.0).det_acos())
        };
        let turn = angle(t0).zip(angle(t1));
        (0..=n)
            .map(|j| {
                let k = j as f64 / n as f64;
                let even = t0 + (t1 - t0) * k;
                let Some((from, to)) = turn.filter(|(from, to)| from != to && j > 0 && j < n) else { return even };
                let want = from + (to - from) * k;
                let (mut lo, mut hi) = (t0, t1);
                for _ in 0..50 {
                    let mid = 0.5 * (lo + hi);
                    if angle(mid).is_some_and(|a| (a < want) == (from < to)) { lo = mid } else { hi = mid }
                }
                0.5 * (lo + hi)
            })
            .collect()
    }

    /// The share of its legs the bead keeps at the root's parameter `t`, where its point is `at`
    /// and the joint opens to `open`; how many times as proud its face stands there; and the
    /// shaped end `t` is in.
    fn share(&self, t: f64, at: Vec3, open: f64) -> (f64, f64, Option<usize>) {
        let whole = self.whole_share(open);
        for (which, shape) in self.shapes.iter().enumerate() {
            let Some(shape) = shape else { continue };
            let within = if which == 0 { t <= shape.until } else { t >= shape.until };
            if within {
                let u = ((at - shape.tip).len() / shape.reach).min(1.0);
                let dome = if shape.end == End::Round {
                    1.0 + DOME * {
                        let c = (u * std::f64::consts::FRAC_PI_2).det_cos();
                        c * c
                    }
                } else {
                    1.0
                };
                return (whole * end_share(shape.end, u, shape.floor), dome, Some(which));
            }
        }
        (whole, 1.0, None)
    }

    /// The root's point and direction at the parameter `t`, and whether `t` lies past an end the
    /// bead runs on from. Past such an end the sections stand parallel to the last one of the
    /// root, as far along the root's last direction as `t` lies past the end: the bead goes
    /// straight on into the part that ends the root, to be cut off at that part's skin. (A bead
    /// that stopped square to its root there left a wedge open against that part: the slit
    /// between the brace's two beads in runs 4 to 6.) Near an upright edge the weld goes on round,
    /// the direction is turned until the section square to it stands in that edge ([`Upright`]).
    pub(crate) fn guide(&self, t: f64) -> Option<(Vec3, Vec3, bool)> {
        let ([a, b], [start, end]) = (self.span, self.ends);
        if t < a
            && let Some((p, tan)) = start
        {
            return Some((p + tan * ((t - a) * self.pace), tan, true));
        }
        if t > b
            && let Some((p, tan)) = end
        {
            return Some((p + tan * ((t - b) * self.pace), tan, true));
        }
        let (at, mut tan) = (self.curve.point(t)?, self.curve.tangent(t)?);
        // (at its ends square to the faces' own line, which the root is fitted to: the bead that goes on from there reads the same
        // faces, and so ends on the same plane)
        if t == a || t == b {
            let faces = self.wall.face(self.wall_face).surf.zip(self.seat.face(self.seat_face).surf);
            tan = faces.and_then(|(wall, seat)| along_crossing(&wall, &seat, at, tan)).unwrap_or(tan);
        }
        let turned = self.turning(at).and_then(|(_, up, share)| less_along(tan, up.along, share));
        Some((at, turned.unwrap_or(tan), false))
    }

    /// A leg past an end of the root: over its face's own surface to its size, whatever edges
    /// the face has (the part itself ends at the root's end).
    fn open_leg(&self, part: &Part<'_>, face: usize, which: &'static str, r: Vec3, tan: Vec3, toward: Vec3, z: f64) -> Result<Leg, Flaw> {
        let surf = part.face(face).surf.ok_or(Flaw::Surface(which))?;
        let cut = surf.cut(r, r, tan, toward).ok_or(Flaw::NoLeg(which))?;
        let toe = cut.chord(r, z, f64::INFINITY).ok_or(Flaw::NoLeg(which))?;
        Ok(Leg { pts: vec![r, cut.at(toe)], faces: vec![face], exits: vec![None] })
    }

    /// The section at the root's parameter `t`.
    pub(crate) fn section(&self, t: f64) -> Result<Section, Flaw> {
        self.count.set(self.count.get() + 1);
        let over = |which: usize| self.openings.borrow().iter().any(|&([from, to], leg)| leg == which && t > from && t < to);
        self.running.set([over(0), over(1)]);
        let Some((at, tan, beyond)) = self.guide(t) else { return Err(Flaw::NoPoint) };
        if !beyond && self.bare.iter().any(|[from, to]| t >= *from && t <= *to) {
            return Err(Flaw::NoSeat);
        }
        let wall_surf = self.wall.face(self.wall_face).surf.ok_or(Flaw::Surface("wall"))?;
        let seat_surf = self.seat.face(self.seat_face).surf.ok_or(Flaw::Surface("seat"))?;
        let gap = seat_surf.off(at).abs();
        // (Past an end of the root the point is on the root's last direction, off both faces:
        // `meet` below puts it on them.)
        if !beyond && gap > OFF_SEAT {
            return Err(Flaw::OffSeat(gap));
        }
        let sides = |r: Vec3| sides(&wall_surf, &seat_surf, r, tan);
        let (nw, ns, dw, ds) = sides(at).ok_or(Flaw::NoPoint)?;
        let open = clamped_acos(lean(dw, ds));
        if lean(dw, ns) < SIDE || lean(ds, nw) < SIDE {
            return Err(Flaw::Flat(open.to_degrees()));
        }
        let r = meet(&wall_surf, &seat_surf, at, tan).ok_or(Flaw::Flat(open.to_degrees()))?;
        // Past an end of the root the start is millimetres off the faces: a second go from
        // where the first got to.
        let r = if beyond { meet(&wall_surf, &seat_surf, r, tan).ok_or(Flaw::Flat(open.to_degrees()))? } else { r };
        let (_, _, dw, ds) = sides(r).ok_or(Flaw::NoPoint)?;
        let (share, dome, shaped) = self.share(t, at, open);
        // (at a corner the weld goes on round both beads have their whole legs, the wall legs of one
        // height up the edge they share)
        let turning = self.turning(at);
        let (share, lift) = turning.map_or((share, 1.0), |(_, up, u)| (share + (1.0 - share) * u, 1.0 + (up.lift - 1.0) * u));
        let shaped = shaped.or(turning.map(|(which, ..)| which));
        let [on_wall, on_seat] = [self.legs[0] * share * lift, self.legs[1] * share];
        if on_wall.min(on_seat) < THIN {
            return Err(Flaw::Flat(open.to_degrees()));
        }
        let (wall, (on, seat)) = if beyond {
            (
                self.open_leg(&self.wall, self.wall_face, "wall", r, tan, dw, on_wall)?,
                (0, self.open_leg(&self.seat, self.seat_face, "seat", r, tan, ds, on_seat)?),
            )
        } else {
            (self.leg(&self.wall, self.wall_face, Some(self.edge), "wall", r, tan, dw, on_wall)?, self.seat_leg(t, r, tan, ds, on_seat)?)
        };
        let evened = self
            .prouder
            .borrow()
            .as_ref()
            .map_or(0.0, |([from, to], values)| through(values, (t - from) / (to - from) * values.len().saturating_sub(1) as f64));
        let (face, [prouder, sag]) = self.face(r, tan, &wall, (self.seat_of(on), &seat), [share, share * dome], evened)?;
        let root = match self.deep {
            // (from the face, a dipped one's lowest point, and as small as the bead is in its shaped ends)
            Some(deep) => less_along(nw + ns, tan, 1.0)
                .and_then(|out| arc_under(wall.toe(), seat.toe(), r, out, deep * share + (-sag).max(0.0), ROOT_STRIPS))
                .ok_or(Flaw::NoPoint)?,
            None => Vec::new(),
        };
        Ok(Section { t, r, tan, wall, seat, face, root, open, beyond, shaped, on, prouder, sag })
    }

    /// One leg from the root `r` along `toward`, of size `z`, on the faces of `part` from `first`.
    /// `root_edge` is the root's own edge on the wall's part (it is no rim to cross); the seat's
    /// leg has none, and may start on its face's rim.
    fn leg(
        &self,
        part: &Part<'_>,
        first: usize,
        root_edge: Option<usize>,
        which: &'static str,
        r: Vec3,
        tan: Vec3,
        toward: Vec3,
        z: f64,
    ) -> Result<Leg, Flaw> {
        let mut leg = Leg { pts: vec![r], faces: Vec::new(), exits: Vec::new() };
        let (mut face, mut from, mut heading, mut skip) = (first, r, toward, root_edge);
        let mut hits = Vec::new();
        for piece in 0..MAX_PIECES {
            let data = part.face(face);
            let surf = data.surf.ok_or(Flaw::Surface(which))?;
            let cut = surf.cut(from, r, tan, heading).ok_or(Flaw::NoLeg(which))?;
            let tiny = cut.step(ON_RIM);
            // The leg over this face to the travel `to`, where it is at `end`: in one piece, or in
            // rows, as many in every section.
            let rows = if surf.round() { self.rows[usize::from(which == "seat")] } else { 1 };
            let lay = |leg: &mut Leg, to: f64, end: Vec3, exit: Option<usize>| {
                for k in 1..rows {
                    leg.pts.push(cut.at(to * k as f64 / rows as f64));
                    leg.faces.push(face);
                    leg.exits.push(None);
                }
                leg.pts.push(end);
                leg.faces.push(face);
                leg.exits.push(exit);
            };
            // The first rim the leg crosses on this face, and whether it starts on one.
            let mut exit: Option<(f64, usize, Vec3)> = None;
            let mut on_rim: Option<usize> = None;
            for (i, rim) in data.rims.iter().enumerate() {
                if Some(rim.edge) == skip || rim.far(r, 1.01 * z + 0.01) {
                    continue;
                }
                hits.clear();
                rim.crossings(r, tan, &mut hits);
                for &x in &hits {
                    let Some(s) = cut.travel_to(x) else { continue };
                    if s.abs() <= tiny {
                        on_rim = Some(i);
                    } else if s > tiny && s <= cut.reach() && exit.is_none_or(|(best, ..)| s < best) {
                        exit = Some((s, i, x));
                    }
                }
            }
            // A leg that starts on its face's rim may leave the face at once: a seat leg at the
            // end of a root that runs on to the seat's next face, a wall leg where the next edge
            // of the wall's own cope cuts the wall off. The kernel says which, a little way on.
            if piece == 0
                && let Some(i) = on_rim
                && let Some(rim) = data.rims.get(i)
            {
                // The side of the rim the leg sets off to. The kernel is asked once to a rim
                // edge (its answer costs a quarter of a millisecond, and a root that runs along
                // a rim asks at every section); after that the side says it.
                let set_off = cut.rate(0.0);
                let side = surf.normal(from).zip(rim.along(from)).map(|(n, along)| leftward(set_off, n, along)).filter(|side| side.abs() > 1e-3);
                let known = side
                    .and_then(|side| data.starts.borrow().get(&rim.edge).map(|&(was, stayed)| if (side > 0.0) == was { stayed } else { !stayed }));
                let stays = known.unwrap_or_else(|| {
                    let stays = part.body.point_lies_on_face(face, cut.at(cut.step(PROBE)), ON_FACE).ok().flatten().is_some();
                    if let Some(side) = side {
                        data.starts.borrow_mut().insert(rim.edge, (side > 0.0, stays));
                    }
                    stays
                });
                if !stays {
                    exit = Some((0.0, i, from));
                }
            }
            if let Some(s) = cut.chord(r, z, exit.map_or(f64::INFINITY, |(s, ..)| s)) {
                lay(&mut leg, s, cut.at(s), None);
                return Ok(leg);
            }
            let Some((s, i, x)) = exit else { return Err(Flaw::NoLeg(which)) };
            let Some(rim) = data.rims.get(i) else { return Err(Flaw::NoLeg(which)) };
            // Across the rim the leg goes on where the next face carries on smoothly; at a sharp
            // edge of the part (or a face with none of `Surf`'s forms) it ends there. (From a flat
            // or round face it does not go on over a ball or a ring, as before those were read.)
            let x = surf.onto(x);
            let next = rim.other.and_then(|f| {
                let beyond = part.face(f).surf?;
                ((surf.round() || !beyond.round()) && surf.carries_on(&beyond, x, SMOOTH)).then_some((f, beyond))
            });
            // A sharp edge with another part beyond it does not end the leg: the next cope of a
            // tube that sits on two parts, or a seat that ends flush against the next rail. The
            // leg carries on over its face's own surface to its size. What then lies in the
            // other part is cut off at that part's skin; on a flush part the leg lies on it.
            // (Run 3's beads thinned to nothing at every such corner and left it open.)
            if next.is_none()
                && let Some(toe) = cut.chord(r, z, f64::INFINITY)
                && let Some(n) = surf.normal(x)
            {
                let on = cut.at(s + cut.step(BEYOND));
                // (or an opening the bead runs on over: nothing of the part itself past the edge, a hair past it where the
                // leg only clips a corner of the opening)
                let opening = || {
                    self.running.get()[usize::from(which == "seat")]
                        && [BEYOND, CLIPPED]
                            .iter()
                            .any(|&past| matches!(part.body.classify_point(cut.at(s + cut.step(past)) - n * INTO), Ok(PointClass::Outside)))
                };
                if self.lies_beyond(&data, rim.edge, on, on - n * INTO) || opening() {
                    lay(&mut leg, toe, cut.at(toe), None);
                    return Ok(leg);
                }
            }
            let Some((next, beyond)) = next else {
                lay(&mut leg, s, x, Some(rim.edge));
                return Ok(leg);
            };
            let x = beyond.onto(x);
            lay(&mut leg, s, x, Some(rim.edge));
            (face, from, heading, skip) = (next, x, cut.rate(s), Some(rim.edge));
        }
        Err(Flaw::NoLeg(which))
    }

    /// Whether another part lies just past the sharp edge `edge` of `face`: at `on`, or at
    /// `into`, a hair under the face's own surface. The kernel is asked where no part was found
    /// past this edge before; where one was, its place by formula is enough while the points
    /// stay under every face the whole of it lies under. (Run 11 asked the kernel at every
    /// section of such an edge: more than half of the reading, at 0.9 ms a question.)
    // shortcut: a part found past an edge is taken to lie past it wherever the formula allows,
    // though a cut-out in that part could leave a stretch of the edge free; ask the kernel every
    // time if a bead ever runs on over such a cut-out.
    fn lies_beyond(&self, face: &Face, edge: usize, on: Vec3, into: Vec3) -> bool {
        let known = face.beyond.borrow().get(&edge).copied();
        if let Some(k) = known
            && self.others.get(k).is_some_and(|other| other.near(on) || other.near(into))
        {
            return true;
        }
        let found = self.others.iter().position(|other| other.holds_any(&[on, into]));
        if let Some(k) = found {
            face.beyond.borrow_mut().insert(edge, k);
        }
        found.is_some()
    }

    /// The bead's face between the two toes, in the section through `r` square to `tan`: as
    /// asked and `evened` (mm) prouder, or as near it as stays out of the parts; and how much
    /// prouder than asked that is, and how far its middle then stands off the line between the toes.
    /// `dips`, `stands`: what
    /// the face keeps here of the depth it dips by or the height it stands proud.
    fn face(
        &self,
        r: Vec3,
        tan: Vec3,
        wall: &Leg,
        (seat_part, seat): (&Part<'_>, &Leg),
        [dips, stands]: [f64; 2],
        evened: f64,
    ) -> Result<(Vec<Vec3>, [f64; 2]), Flaw> {
        let (w, s) = (wall.toe(), seat.toe());
        for (leg, which, toe) in [(wall, "wall", w), (seat, "seat", s)] {
            let long = (toe - r).len();
            if long < THIN {
                return Err(if leg.short() { Flaw::Cut(which, long) } else { Flaw::NoLeg(which) });
            }
        }
        let chord = s - w;
        let long = chord.len();
        if long < THIN {
            return Err(Flaw::Thin(long));
        }
        let c = chord / long;
        let surfs = |part: &Part<'_>, leg: &Leg| -> Option<Vec<Surf>> { leg.faces.iter().map(|&f| part.face(f).surf).collect() };
        let (Some(wall_surfs), Some(seat_surfs)) = (surfs(&self.wall, wall), surfs(seat_part, seat)) else { return Err(Flaw::NoPoint) };
        let middle = (w + s) * 0.5;
        let rise = off_line(middle, r, c);
        // The way out of the joint, square to the line between the toes: between the two faces'
        // own ways out at the root. Not the way from the root to that line: where a leg runs
        // round a corner its toe drops behind the root, the line between the toes passes under
        // the root, and that way points into the parts.
        let out =
            wall_surfs.first().and_then(|x| x.normal(r)).zip(seat_surfs.first().and_then(|x| x.normal(r))).and_then(|(a, b)| way_out(a + b, tan, c));
        let Some(m) = out.or_else(|| less_along(middle - r, c, 1.0)) else { return Err(Flaw::Thin(0.0)) };
        // How far the line between the toes stands out of the root: nothing, or less, where
        // the toes have dropped behind it. There no flat or concave face is to be had, and the
        // face stands proud, as it does over any round that comes through it. (Up to round 8
        // such a place got no bead at all, "the bead would be thin": 5 mm of tube 16's concave
        // bead over rail 10's corner, the gap AlexanderMech marked in every round's pictures, and
        // 13 mm of tube 18's.)
        let throat = lean(rise, m);
        let low = throat < THIN;
        let asked = match self.finish {
            Finish::Flat => 0.0,
            // A concave face stays the weld tolerance above the root, a convex one under half
            // a turn.
            Finish::Concave { depth } => -(depth * dips).max(0.0).min(0.9 * throat.max(0.0)).min((throat - THIN).max(0.0)).min(0.45 * long),
            Finish::Convex { height } => (height * stands).max(0.0).min(0.45 * long),
            // (what a sag adds to its halves, below)
            Finish::Halves(_) => 0.0,
        };
        let (Some(nw), Some(ns)) = (wall_surfs.last().and_then(|x| x.normal(w)), seat_surfs.last().and_then(|x| x.normal(s))) else {
            return Err(Flaw::NoPoint);
        };
        // Whether `p` lies in a leg's part, or less than `need` over it: by the surface of the
        // leg's piece nearest it. (A part's other faces say nothing here: beside a tube's
        // rounded corner a point is below the level of the flat and still in the air.)
        let under = |leg: &Leg, surfs: &[Surf], p: Vec3, need: f64| -> bool {
            let nearest =
                leg.pts.windows(2).zip(surfs).min_by(|(a, _), (b, _)| p.dist_to_segment(a[0], a[1]).total_cmp(&p.dist_to_segment(b[0], b[1])));
            nearest.is_some_and(|(_, surf)| surf.off(p) < need)
        };
        // (between two straight legs of which an edge of the part cuts one short the line between the toes leaves the other
        // part as flat as that leg is short: the thin end of the bead, no film round a bend. Made to stand prouder it hung
        // out over the edge, 0.05 mm past a plate's side: W740)
        let straight = |leg: &Leg, surfs: &[Surf]| matches!(surfs, [one] if one.off((r + leg.toe()) * 0.5).abs() <= FLUSH);
        let runs_out =
            (wall.short() || seat.short()) && straight(wall, &wall_surfs) && straight(seat, &seat_surfs) && !matches!(self.finish, Finish::Halves(_));
        // The face must leave each part at its toe, and stand the weld tolerance off both parts
        // two millimetres and more from its toes, tapering to them: a face that only just
        // clears a part is a film on it there.
        let clear = |sag: f64| -> Option<Vec<Vec3>> {
            let pts = match self.finish {
                Finish::Halves(sags) => halves(w, s, m, sags, [dips, stands], sag, self.strips.get()),
                _ => profile(w, s, m, sag, self.strips.get()),
            };
            let (from_w, from_s) = (*pts.get(1)? - w, *pts.get(pts.len().checked_sub(2)?)? - s);
            let share = if runs_out && sag >= 0.0 { 0.0 } else { 1.0 };
            if lean(from_w, nw) < share * TURN_OUT * from_w.len() || lean(from_s, ns) < share * TURN_OUT * from_s.len() {
                return None;
            }
            let inside = pts.iter().skip(1).take(pts.len().saturating_sub(2)).any(|&p| {
                let need = share * THIN * (0.5 * (p - w).len().min((p - s).len())).min(1.0);
                under(wall, &wall_surfs, p, need) || under(seat, &seat_surfs, p, need)
            });
            (!inside).then_some(pts)
        };
        let want = (asked + evened.max(0.0)).min(0.45 * long);
        if (!low || evened > 0.0)
            && let Some(pts) = clear(want)
        {
            return Ok((pts, [want - asked, want]));
        }
        // The face as asked would cut into a part: a concave face dipping below the base
        // material, or any face across a round that bulges through it (a leg down a tube's
        // corner). The weld still builds: the face stands as little prouder as stays clear. Only
        // where the proudest face cuts in too is there no bead.
        self.bulged.set(true);
        if self.strips.get() < 2 {
            // One strip is flat whatever is asked: the root is read again in more strips.
            return Err(Flaw::FaceInStock);
        }
        let most = 0.45 * long;
        let mut best = clear(most).ok_or(Flaw::FaceInStock)?;
        let (mut cuts, mut stays) = (want, most);
        for _ in 0..24 {
            let mid = 0.5 * (cuts + stays);
            match clear(mid) {
                Some(pts) => {
                    best = pts;
                    stays = mid;
                }
                None => cuts = mid,
            }
        }
        Ok((best, [stays - asked, stays]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_concave_face_dips_towards_the_root_by_its_depth() {
        let (w, s) = (Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0));
        let m = Vec3::new(1.0, 1.0, 0.0) / 2.0_f64.sqrt();
        let flat = profile(w, s, m, 0.0, 4);
        assert_eq!((flat.len(), flat[0], flat[4]), (5, w, s));
        assert!((flat[2] - Vec3::new(2.0, 2.0, 0.0)).len() < 1e-12);
        for sag in [-0.5, 0.5] {
            let p = profile(w, s, m, sag, 8);
            assert_eq!((p.len(), p[0], p[8]), (9, w, s));
            // the middle stands the sag off the chord, and every point is on one circle
            assert!(((p[4] - Vec3::new(2.0, 2.0, 0.0)).dot(m) - sag).abs() < 1e-12, "{:?}", p[4]);
            let rho = (8.0 + sag * sag) / (2.0 * sag.abs());
            let centre = Vec3::new(2.0, 2.0, 0.0) + m * (sag - sag.signum() * rho);
            assert!(p.iter().all(|q| ((*q - centre).len() - rho).abs() < 1e-9));
        }
    }

    /// Halves over a line between the toes of 4 root 2: the middles of the two half-lines are (3, 1)
    /// and (1, 3), and each arc's middle stands its own sagitta off its own; a flat half is one strip.
    #[test]
    fn each_half_of_a_face_stands_its_own_sagitta_off_its_half_w363() {
        let (w, s) = (Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0));
        let m = Vec3::new(1.0, 1.0, 0.0) / 2.0_f64.sqrt();
        let off = |p: Vec3, q: [f64; 2]| (p - Vec3::new(q[0], q[1], 0.0)).dot(m);
        let p = halves(w, s, m, [0.5, -0.3], [1.0; 2], 0.0, 8);
        assert_eq!((p.len(), p[0], p[8]), (9, w, s));
        assert!((p[4] - Vec3::new(2.0, 2.0, 0.0)).len() < 1e-12, "{:?}", p[4]);
        assert!((off(p[2], [3.0, 1.0]) - 0.5).abs() < 1e-12 && (off(p[6], [1.0, 3.0]) + 0.3).abs() < 1e-12, "{p:?}");
        let p = halves(w, s, m, [0.5, 0.0], [1.0; 2], 0.0, 5);
        assert_eq!((p.len(), p[5]), (6, s));
        assert!((p[4] - Vec3::new(2.0, 2.0, 0.0)).len() < 1e-12 && (off(p[2], [3.0, 1.0]) - 0.5).abs() < 1e-12, "{p:?}");
        let p = halves(w, s, m, [0.0, 0.5], [1.0; 2], 0.0, 5);
        assert!((p[1] - Vec3::new(2.0, 2.0, 0.0)).len() < 1e-12 && (off(p[3], [1.0, 3.0]) - 0.5).abs() < 1e-12, "{p:?}");
    }

    /// Where a face has to stand prouder it does so everywhere it must, evenly along the root, and
    /// at the root's ends by no more than it must.
    #[test]
    fn a_face_stands_prouder_evenly_along_the_root() {
        let need: Vec<f64> = (0..40).map(|i| if i < 12 { 0.0 } else { (0.1 * f64::from(i - 12)).min(0.6) }).collect();
        let made = evened(&need);
        assert_eq!((made[0], made[39]), (0.0, 0.6));
        let at = |x: f64| need[x as usize] + (need[(x as usize + 1).min(39)] - need[x as usize]) * x.fract();
        let mut steps = Vec::new();
        for k in 0..390 {
            let x = f64::from(k) * 0.1;
            // (a hair under beside the pinned end: such a section is raised to what it needs)
            assert!(through(&made, x) >= at(x) - 2e-3, "{x}: {} under {}", through(&made, x), at(x));
            steps.push(through(&made, x + 0.1) - through(&made, x));
        }
        // a kink turns the rate by 0.01 a step at once
        let sharpest = steps.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        assert!(sharpest < 0.001, "{sharpest}");
    }

    /// What a face turns is read the same however many strips it is in: four times the angle its
    /// sag makes at a toe.
    #[test]
    fn a_face_turns_the_same_in_any_number_of_strips() {
        let (w, s) = (Vec3::new(-3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        let whole = 4.0 * (0.4_f64 / 3.0).det_atan();
        for strips in [2, 6, 16] {
            let got = turn(&profile(w, s, Vec3::Y, 0.4, strips));
            assert!((got - whole).abs() < 1e-9, "{strips}: {got} {whole}");
        }
        assert_eq!(turn(&profile(w, s, Vec3::Y, 0.4, 1)), 0.0);
        assert!(turn(&profile(w, s, Vec3::Y, 0.0, 16)) < 1e-7);
        // 30.4 degrees in joins under 5: 7 strips, where every proud face had 16.
        assert_eq!(crate::strips_for(whole), 7);
    }

    /// Normals that lean out of the section by micro-radians, as an edge fitted to the root
    /// gives them: the way out stays in the section's plane, and with it every point of a face
    /// that stands proud.
    #[test]
    fn the_way_out_keeps_a_proud_face_in_the_sections_plane() {
        let (tan, c) = (Vec3::Z, Vec3::X);
        let m = way_out(Vec3::new(0.3, 1.8, 8.8e-6), tan, c).unwrap();
        assert!((m - Vec3::Y).len() < 1e-15, "{m:?}");
        let face = profile(Vec3::new(-5.5, 0.0, 0.0), Vec3::new(5.5, 0.0, 0.0), m, 1.2, 12);
        assert!(face.iter().all(|p| p.z.abs() < 1e-15), "{face:?}");
        // Normals that add up along the line between the toes give no way out.
        assert_eq!(way_out(Vec3::X, tan, c), None);
    }

    #[test]
    fn a_bead_narrows_to_flush_and_to_its_shaped_ends() {
        let deg = f64::to_radians;
        assert_eq!(open_share(deg(90.0)), 1.0);
        assert!((open_share(deg(135.0)) - 1.0).abs() < 1e-12 && open_share(deg(136.0)) > 0.999);
        assert!(open_share(deg(179.0)) < 0.04 && open_share(deg(180.0)) < 1e-12);
        for end in [End::Taper, End::Round] {
            assert!((end_share(end, 0.0, 0.07) - 0.07).abs() < 1e-12 && (end_share(end, 1.0, 0.07) - 1.0).abs() < 1e-12);
        }
        assert!((end_share(End::Taper, 0.5, 0.0) - 0.5_f64.sqrt()).abs() < 1e-12);
        assert!((end_share(End::Round, 0.5, 0.0) - 0.75_f64.sqrt()).abs() < 1e-12);
        assert_eq!(end_share(End::Square, 0.0, 0.07), 1.0);
    }

    /// W108: a part clear of a point is not read for it; one near it answers as it did.
    #[test]
    fn a_part_clear_of_a_point_is_not_read() {
        let rod = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 50.0).unwrap();
        let cover = Cover::new(&rod);
        // 90 mm off the rod's skin
        let far = Vec3::new(100.0, 0.0, 25.0);
        assert!(!cover.may_hold(far) && !cover.near(far) && !cover.holds(far));
        assert!(cover.place.get().is_none(), "read for a point clear of it");
        // 5 mm under the skin; then 0.2 mm off it, inside the box's spare room
        let (under, off) = (Vec3::new(5.0, 0.0, 25.0), Vec3::new(10.2, 0.0, 25.0));
        assert!(cover.may_hold(under) && cover.holds(under));
        assert!(!cover.may_hold(off) && !cover.holds(off));
        assert!(cover.holds_any(&[off, under]) && !cover.holds_any(&[far, off]) && !cover.holds_any(&[]));
        assert!(cover.place.get().is_some());
    }

    #[test]
    fn the_root_is_moved_onto_both_faces() {
        let plane = Surf::Plane { point: Vec3::ZERO, normal: Vec3::Z };
        let post = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let r = meet(&post, &plane, Vec3::new(19.000_01, 0.0, -0.000_02), Vec3::Y).unwrap();
        assert!((r - Vec3::new(19.0, 0.0, 0.0)).len() < 1e-12, "{r:?}");
    }
}
