//! Relief grooves (ISO 18388): the section of the small groove a shaft is turned with where it
//! meets a shoulder, so a grinding wheel or a turning tool runs out and both the shaft's round face
//! and the shoulder's face are finished up to the corner. On plain numbers, in a plane through the
//! shaft's axis.
//!
//! A point of the section is `[x, y]`: `x` is the distance from the shaft's axis, `y` the distance
//! along the axis from the shoulder's face, positive along the shaft's round face and negative into
//! the shoulder. The round face lies at `x = R` for `y > 0`, the shoulder's face at `y = 0`.
//!
//! The four forms ([`Form`]):
//! - E: a runout at 15° to the axis, from the round face down to a flat floor `t1` under it, and a
//!   round of radius `r` tangent to the floor and to the shoulder's face;
//! - F: as E, but the round is tangent to a flank that leans 8° off the shoulder's face, its
//!   deepest point `t2` into the shoulder; the flank runs back up to the shoulder's face;
//! - G and H: the shape of a turning insert: a runout (17.5° for G, 15° for H) and a flank as far
//!   off the shoulder's face, joined by the round, its lowest point `t1` under the round face and
//!   its deepest point `t2` into the shoulder. They have no floor.
//!
//! The groove is cut with a sharp corner first ([`Section::tool`]), and that corner
//! ([`Section::corner`]) is then rounded with the radius `r`: the round lies exactly where the
//! standard draws it, tangent to both faces at the depths it gives. In form E, at some sizes of F
//! and in form H the round rises above the round face before it meets the shoulder's face
//! ([`Section::rise`]). That is material the shaft did not have there; the rounding adds it of
//! itself, and the hub that sits against the shoulder clears it with a chamfer.
//!
//! The section also gives the numbers it comes to: the width `f` along the axis, the face height
//! `g` and the rise. It computes nothing about a body: the caller reads the shaft off its body
//! and places the section on it.

use crate::det::DetMath;
use cad_values::{Loop2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_PI_2, PI};

/// The forms of relief groove ISO 18388 gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A runout, a flat floor and a round that meets the shoulder's face square.
    E,
    /// A runout, a flat floor and a round that meets a flank 8° off the shoulder's face.
    F,
    /// A turning insert's shape with a 55° included angle: 17.5° each side.
    G,
    /// A turning insert's shape with a 60° included angle: 15° each side.
    H,
}

impl Form {
    /// The runout's angle to the shaft's axis (radians): 15° for E, F and H, 17.5° for G.
    #[must_use]
    pub fn runout_angle(self) -> f64 {
        match self {
            Form::G => 17.5_f64.to_radians(),
            Form::E | Form::F | Form::H => 15.0_f64.to_radians(),
        }
    }

    /// The flank's angle to the shoulder's face (radians): none for E, 8° for F, 17.5° for G and
    /// 15° for H.
    #[must_use]
    pub fn face_angle(self) -> f64 {
        match self {
            Form::E => 0.0,
            Form::F => 8.0_f64.to_radians(),
            Form::G => 17.5_f64.to_radians(),
            Form::H => 15.0_f64.to_radians(),
        }
    }

    /// Whether the form has a flat floor, and so a width `f` the standard gives (E and F).
    #[must_use]
    pub fn has_floor(self) -> bool {
        matches!(self, Form::E | Form::F)
    }

    /// Whether the form cuts into the shoulder's face, `t2` deep (F, G and H).
    #[must_use]
    pub fn has_face_depth(self) -> bool {
        !matches!(self, Form::E)
    }
}

/// The numbers a groove's section is made from (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    /// The form.
    pub form: Form,
    /// The shaft's radius `R`: half the diameter `d` the groove is turned into.
    pub shaft_radius: f64,
    /// The radius `r` of the groove's round.
    pub radius: f64,
    /// The depth `t1` of the groove under the shaft's round face.
    pub depth: f64,
    /// The width `f` along the axis, from the shoulder's face to where the runout leaves the round
    /// face (E and F; G and H take theirs from their shape, and this is not read).
    pub width: f64,
    /// The depth `t2` the groove cuts into the shoulder's face (F, G and H; not read for E).
    pub face_depth: f64,
    /// How far the shaft's round face runs along the axis from the shoulder's face: the groove
    /// and the tool that cuts it stay on it.
    pub room: f64,
    /// How far out from the axis the shoulder's face reaches: half the shoulder's diameter `D`.
    pub shoulder_radius: f64,
}

/// A number of [`Numbers`], as a refusal names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    /// [`Numbers::shaft_radius`].
    ShaftRadius,
    /// [`Numbers::radius`].
    Radius,
    /// [`Numbers::depth`].
    Depth,
    /// [`Numbers::width`].
    Width,
    /// [`Numbers::face_depth`].
    FaceDepth,
    /// [`Numbers::room`].
    Room,
    /// [`Numbers::shoulder_radius`].
    ShoulderRadius,
}

/// Why the numbers make no groove.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// A number that is not finite or not above zero; the shoulder's radius not above the
    /// shaft's.
    Number(Quantity),
    /// The groove reaches the shaft's axis: its depth is not less than the shaft's radius.
    TooDeep,
    /// E and F: the width is too short for the runout to reach the floor before the round:
    /// `least` is the shortest width that leaves it room.
    WidthTooShort {
        /// The shortest width (mm).
        least: f64,
    },
    /// F, G and H: the face depth is too small for the round to meet the flank inside the
    /// shoulder: the face depth must be more than `least`.
    FaceDepthTooSmall {
        /// The face depth it must be more than (mm).
        least: f64,
    },
    /// G and H: the face depth is too large to leave any positive groove width along the shaft:
    /// the face depth must be less than `most`.
    FaceDepthTooLarge {
        /// The face depth it must be less than (mm).
        most: f64,
    },
    /// G and H: the depth is too small for the round to meet the runout under the shaft's round
    /// face: the depth must be more than `least`.
    DepthTooSmall {
        /// The depth it must be more than (mm).
        least: f64,
    },
    /// The groove runs `width` along the shaft, more than its round face, `room`.
    WiderThanFace {
        /// The groove's width along the axis (mm).
        width: f64,
        /// The round face's length (mm).
        room: f64,
    },
    /// The groove reaches `needs` above the shaft's round face on the shoulder's face, and the
    /// shoulder stands only `has` above it.
    ShoulderTooLow {
        /// How high the groove reaches on the shoulder's face above the round face (mm).
        needs: f64,
        /// How high the shoulder stands above the round face (mm).
        has: f64,
    },
}

/// What a segment of [`Section::tool`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The runout from the shaft's round face down into the groove.
    Runout,
    /// The flat floor (E and F).
    Floor,
    /// The flank on the shoulder's side: the shoulder's face itself for E.
    Flank,
    /// The line that closes the tool through the air over the round face: it leaves no face.
    Outside,
}

/// A groove's section: the tool cut first, the corner rounded after, and the numbers it comes to.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// The groove with a sharp corner, closed through the air over the shaft's round face, counter
    /// clockwise: the outline of the tool that is turned once about the axis and cut.
    pub tool: Loop2,
    /// What each segment of `tool` is, in its order.
    pub roles: Vec<Role>,
    /// The tool's sharp corner, which the round of radius `r` takes: the floor's and the flank's
    /// (E and F), or the runout's and the flank's (G and H).
    pub corner: Vec2,
    /// The round's centre.
    pub centre: Vec2,
    /// The finished outline, from where the runout leaves the round face to where the groove meets
    /// the shoulder's face: the runout, the floor (E and F), the round and the flank (F, G and H).
    pub outline: Vec<Seg2>,
    /// The width `f` along the axis: given for E and F, what the shape comes to for G and H.
    pub width: f64,
    /// The depth `t2` into the shoulder's face (F, G and H); none for E.
    pub face_depth: Option<f64>,
    /// The face height `g`: from the floor's depth up to where the flank meets the shoulder's face
    /// (F, G and H); none for E.
    pub face_height: Option<f64>,
    /// How far above the shaft's round face the finished outline crosses the shoulder's face: the
    /// material the round adds where the shaft had none. Zero where it crosses below.
    pub rise: f64,
    /// How far above the shaft's round face the groove reaches on the shoulder's face (the top of
    /// the flank, or for E the top of the round): the least height the shoulder must have.
    pub reach: f64,
}

/// A point `[x, y]`.
type P = (f64, f64);

/// Whether `v` is a length: finite and above zero.
fn length(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The shoelace area of the polygon `points`, positive when counter-clockwise.
fn signed_area(points: &[P]) -> f64 {
    let next = points.iter().cycle().skip(1);
    let twice: f64 = points
        .iter()
        .zip(next)
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    twice / 2.0
}

/// The section of the groove `n` describes.
///
/// # Errors
///
/// [`Refusal`]: a number that is not a length (or a shoulder no larger than the shaft); a groove
/// that reaches the axis; for E and F a width too short for the runout and the round; for F, G
/// and H a face depth too small for the round to meet the flank inside the shoulder; for G and H a
/// depth too small for the round to meet the runout under the round face; a groove wider than the
/// round face; a shoulder too low for the groove.
pub fn section(n: &Numbers) -> Result<Section, Refusal> {
    let form = n.form;
    let checks = [
        (Quantity::ShaftRadius, n.shaft_radius, true),
        (Quantity::Radius, n.radius, true),
        (Quantity::Depth, n.depth, true),
        (Quantity::Width, n.width, form.has_floor()),
        (Quantity::FaceDepth, n.face_depth, form.has_face_depth()),
        (Quantity::Room, n.room, true),
    ];
    if let Some((q, _, _)) = checks.iter().find(|(_, v, read)| *read && !length(*v)) {
        return Err(Refusal::Number(*q));
    }
    if !(n.shoulder_radius.is_finite() && n.shoulder_radius > n.shaft_radius) {
        return Err(Refusal::Number(Quantity::ShoulderRadius));
    }
    let (big, r, t1) = (n.shaft_radius, n.radius, n.depth);
    let t2 = if form.has_face_depth() {
        n.face_depth
    } else {
        0.0
    };
    let tol = 1e-9 * (1.0 + n.shoulder_radius.max(n.room));
    if t1 >= big - tol {
        return Err(Refusal::TooDeep);
    }
    let floor = big - t1;
    let (sa, ca) = form.runout_angle().det_sin_cos();
    let beta = form.face_angle();
    let (sb, cb) = beta.det_sin_cos();
    // The round's centre, its lowest point on the floor's depth and its deepest `t2` into the
    // shoulder, and where it is tangent to the flank.
    let centre = (floor + r, r - t2);
    let flank_touch = (centre.0 + r * sb, centre.1 - r * cb);
    if form.has_face_depth() && flank_touch.1 > -tol {
        return Err(Refusal::FaceDepthTooSmall {
            least: r * (1.0 - cb),
        });
    }
    // Where the flank meets the shoulder's face; E's round meets it at the top of the round.
    let top = if form.has_face_depth() {
        (flank_touch.0 + (-flank_touch.1 / sb) * cb, 0.0)
    } else {
        flank_touch
    };
    // Where the round starts: on the floor (E and F), or tangent to the runout (G and H).
    let (round_start, start_angle) = if form.has_floor() {
        ((floor, centre.1), PI)
    } else {
        (
            (centre.0 - r * ca, centre.1 + r * sa),
            PI - form.runout_angle(),
        )
    };
    let (width, corner, inner) = if form.has_floor() {
        let f = n.width;
        let low = (floor, f - t1 * ca / sa);
        if low.1 < round_start.1 - tol {
            return Err(Refusal::WidthTooShort {
                least: round_start.1 + t1 * ca / sa,
            });
        }
        // The flank (E: the shoulder's face) down to the floor's depth.
        let down = (flank_touch.0 - floor) / cb;
        let corner = (floor, flank_touch.1 - down * sb);
        (f, corner, vec![low, corner])
    } else {
        if round_start.0 >= big - tol {
            return Err(Refusal::DepthTooSmall {
                least: r * (1.0 - ca),
            });
        }
        // Back up the runout to the round face, and down it to where it meets the flank.
        let up = (big - round_start.0) / sa;
        let f = round_start.1 + up * ca;
        if f <= tol {
            return Err(Refusal::FaceDepthTooLarge {
                most: r * (1.0 + sa) + up * ca,
            });
        }
        let dx = flank_touch.0 - round_start.0;
        let dy = flank_touch.1 - round_start.1;
        let turn = ca * cb - sa * sb;
        let s = (dx * sb - cb * dy) / turn;
        let corner = (round_start.0 - s * sa, round_start.1 - s * ca);
        (f, corner, vec![corner])
    };
    if corner.0 <= tol || floor <= tol {
        return Err(Refusal::TooDeep);
    }
    if width > n.room + tol {
        return Err(Refusal::WiderThanFace {
            width,
            room: n.room,
        });
    }
    let reach = (top.0 - big).max(0.0);
    let has = n.shoulder_radius - big;
    if reach > has + tol {
        return Err(Refusal::ShoulderTooLow { needs: reach, has });
    }
    // The tool starts on the runout, up to `t1` above the round face where the face is long enough
    // for it, so it meets the face across and never along it.
    let lift = t1.min(((n.room - width) * sa / ca).max(0.0));
    let start = (big + lift, width + lift * ca / sa);
    // E's tool closes at the shaft's corner on the shoulder's face; the flank of F, G and H meets
    // the shoulder's face at its top. When custom numbers put `top` inside the shaft (`g < t1`),
    // step out along `y = 0` to `(big, 0.0)` first so the closing line stays in the air.
    let step_out = form.has_face_depth() && top.0 < big - tol;
    let mut points = vec![start];
    points.extend(inner);
    let mut roles = if form.has_floor() {
        vec![Role::Runout, Role::Floor, Role::Flank]
    } else {
        vec![Role::Runout, Role::Flank]
    };
    if form.has_face_depth() {
        points.push(top);
        if step_out {
            points.push((big, 0.0));
            roles.push(Role::Flank);
        }
    } else {
        points.push((big, 0.0));
    }
    roles.push(Role::Outside);
    if signed_area(&points) <= 0.0 {
        return Err(Refusal::TooDeep);
    }
    let vec2 = |p: P| Vec2::new(p.0, p.1);
    let tool = Loop2::polygon(&points.iter().map(|p| vec2(*p)).collect::<Vec<_>>());
    // The finished outline: the runout from the round face, the floor, the round, the flank (and
    // the step out along the shoulder's face when the flank emerges inside the shaft).
    let leaves = (big, width);
    let mut outline = Vec::new();
    if form.has_floor() {
        let low = (floor, width - t1 * ca / sa);
        outline.push(Seg2::Line {
            a: vec2(leaves),
            b: vec2(low),
        });
        if low.1 > round_start.1 + tol {
            outline.push(Seg2::Line {
                a: vec2(low),
                b: vec2(round_start),
            });
        }
    } else {
        outline.push(Seg2::Line {
            a: vec2(leaves),
            b: vec2(round_start),
        });
    }
    outline.push(Seg2::Arc {
        center: vec2(centre),
        radius: r,
        start: start_angle,
        sweep: (PI - start_angle) + FRAC_PI_2 + beta,
    });
    if form.has_face_depth() {
        outline.push(Seg2::Line {
            a: vec2(flank_touch),
            b: vec2(top),
        });
        if step_out {
            outline.push(Seg2::Line {
                a: vec2(top),
                b: vec2((big, 0.0)),
            });
        }
    }
    // Where the outline crosses the shoulder's face going up: on the round, where the round starts
    // on the shaft's side of the face; below the round face otherwise.
    let crossing = if round_start.1 > 0.0 {
        centre.0 - (r * r - centre.1 * centre.1).max(0.0).sqrt()
    } else {
        floor
    };
    let rise = (crossing - big).max(0.0);
    let (face_depth, face_height) = if form.has_face_depth() {
        (Some(t2), Some(top.0 - floor))
    } else {
        (None, None)
    };
    Ok(Section {
        tool,
        roles,
        corner: vec2(corner),
        centre: vec2(centre),
        outline,
        width,
        face_depth,
        face_height,
        rise,
        reach,
    })
}

/// Whether a flat face with the normal `normal` stands square to the axis `axis`: the two run
/// along each other to within a millionth of a radian. Neither needs to be of unit length; a zero
/// or non-finite one is square to nothing.
#[must_use]
pub fn square_to_axis(normal: Vec3, axis: Vec3) -> bool {
    let dot = normal.x * axis.x + normal.y * axis.y + normal.z * axis.z;
    let nn = normal.x * normal.x + normal.y * normal.y + normal.z * normal.z;
    let aa = axis.x * axis.x + axis.y * axis.y + axis.z * axis.z;
    let product = nn * aa;
    product.is_finite() && product > 0.0 && dot * dot >= product * (1.0 - 1e-12)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One size of forms E and F in the standard's table 1 (r, t1, f, g, t2), with table 3's least
    /// chamfer of the mating hub for E and for F. Typed from ISO 18388:2016 as
    /// `crates/doc/src/relief_groove_sizes.rs` in SolidCraft holds them.
    #[derive(Clone, Copy)]
    struct Ef {
        r: f64,
        t1: f64,
        f: f64,
        g: f64,
        t2: f64,
        a_e: f64,
        a_f: f64,
    }

    const fn ef(r: f64, t1: f64, f: f64, g: f64, t2: f64, a_e: f64, a_f: f64) -> Ef {
        Ef {
            r,
            t1,
            f,
            g,
            t2,
            a_e,
            a_f,
        }
    }

    const EF: [Ef; 12] = [
        ef(0.2, 0.1, 1.0, 0.9, 0.1, 0.2, 0.0),
        ef(0.4, 0.2, 2.0, 1.1, 0.1, 0.3, 0.0),
        ef(0.6, 0.2, 2.0, 1.4, 0.1, 0.5, 0.15),
        ef(0.6, 0.3, 2.5, 2.1, 0.2, 0.4, 0.0),
        ef(0.8, 0.3, 2.5, 2.3, 0.2, 0.6, 0.05),
        ef(1.0, 0.4, 4.0, 3.2, 0.3, 0.7, 0.0),
        ef(1.2, 0.4, 4.0, 3.4, 0.3, 0.9, 0.1),
        ef(1.0, 0.2, 2.5, 1.8, 0.1, 0.9, 0.45),
        ef(1.2, 0.2, 2.5, 2.0, 0.1, 1.1, 0.6),
        ef(1.6, 0.3, 4.0, 3.1, 0.2, 1.4, 0.6),
        ef(2.5, 0.4, 5.0, 4.8, 0.3, 2.2, 1.0),
        ef(4.0, 0.5, 7.0, 6.4, 0.3, 3.6, 2.1),
    ];

    /// One size of forms G and H (r, t1, t2, f, g), with table 3's least chamfer of the hub.
    #[derive(Clone, Copy)]
    struct Gh {
        form: Form,
        r: f64,
        t1: f64,
        t2: f64,
        f: f64,
        g: f64,
        a: f64,
    }

    const GH: [Gh; 3] = [
        Gh {
            form: Form::G,
            r: 0.4,
            t1: 0.2,
            t2: 0.2,
            f: 0.9,
            g: 1.1,
            a: 0.0,
        },
        Gh {
            form: Form::H,
            r: 0.8,
            t1: 0.3,
            t2: 0.05,
            f: 2.0,
            g: 1.1,
            a: 0.35,
        },
        Gh {
            form: Form::H,
            r: 1.2,
            t1: 0.3,
            t2: 0.05,
            f: 2.4,
            g: 1.5,
            a: 0.65,
        },
    ];

    /// A groove on a 100 mm shaft at a 140 mm shoulder, with a long round face.
    fn numbers(form: Form, r: f64, t1: f64, f: f64, t2: f64) -> Numbers {
        Numbers {
            form,
            shaft_radius: 50.0,
            radius: r,
            depth: t1,
            width: f,
            face_depth: t2,
            room: 60.0,
            shoulder_radius: 70.0,
        }
    }

    fn made(n: &Numbers) -> Section {
        section(n).unwrap_or_else(|why| panic!("{n:?}: {why:?}"))
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// A segment's two ends and its unit direction at each, as it runs.
    struct Ends {
        from: P,
        to: P,
        leaving: P,
        arriving: P,
    }

    fn ends(s: &Seg2) -> Ends {
        match *s {
            Seg2::Line { a, b } => {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let l = (dx * dx + dy * dy).sqrt();
                Ends {
                    from: (a.x, a.y),
                    to: (b.x, b.y),
                    leaving: (dx / l, dy / l),
                    arriving: (dx / l, dy / l),
                }
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let at = |t: f64| {
                    let (s, c) = t.det_sin_cos();
                    (center.x + radius * c, center.y + radius * s)
                };
                let along = |t: f64| {
                    let (s, c) = t.det_sin_cos();
                    (-s * sweep.signum(), c * sweep.signum())
                };
                Ends {
                    from: at(start),
                    to: at(start + sweep),
                    leaving: along(start),
                    arriving: along(start + sweep),
                }
            }
            _ => panic!("the outline has only lines and arcs"),
        }
    }

    fn same(a: P, b: P) -> bool {
        close(a.0, b.0, 1e-9) && close(a.1, b.1, 1e-9)
    }

    /// F: the face height `g` the shape comes to from r, t2, the 8° flank and the tangent round is
    /// the table's to 0.05 mm on every row: two columns of the table that confirm each other.
    #[test]
    fn form_f_face_height_matches_the_table() {
        for s in EF {
            let cut = made(&numbers(Form::F, s.r, s.t1, s.f, s.t2));
            let got = cut.face_height.unwrap();
            let (r, t1, g) = (s.r, s.t1, s.g);
            assert!(close(got, g, 0.05), "F {r} x {t1}: g {got}, table {g}");
            assert_eq!(cut.face_depth, Some(s.t2));
        }
    }

    /// E: with r at its upper tolerance (+0.1), the round meets the shoulder's face exactly table
    /// 3's least chamfer of the hub above the shaft: the round rises r - t1 above it.
    #[test]
    fn form_e_rise_is_the_hubs_chamfer_less_the_tolerance() {
        for s in EF {
            let cut = made(&numbers(Form::E, s.r, s.t1, s.f, s.t2));
            let (r, t1, a) = (s.r, s.t1, s.a_e);
            assert!(close(cut.rise, r - t1, 1e-9), "E {r} x {t1}: rise");
            assert!(close(cut.reach, r - t1, 1e-9), "E {r} x {t1}: reach");
            assert_eq!((cut.face_depth, cut.face_height), (None, None));
            let wide = made(&numbers(Form::E, r + 0.1, t1, s.f, s.t2));
            assert!(close(wide.rise, a, 1e-9), "E {r} x {t1}: a {a}");
        }
    }

    /// F, G and H: the rise with r at its upper tolerance is table 3's chamfer rounded up to the
    /// next 0.05 mm (0 where the round stays under the shaft's surface).
    #[test]
    fn forms_f_g_h_rise_rounds_up_to_the_hubs_chamfer() {
        let check = |n: Numbers, a: f64| {
            let rise = made(&n).rise;
            let gap = a - rise;
            assert!((-1e-9..0.05).contains(&gap), "{n:?}: {rise} against {a}");
        };
        for s in EF {
            check(numbers(Form::F, s.r + 0.1, s.t1, s.f, s.t2), s.a_f);
        }
        for s in GH {
            check(numbers(s.form, s.r + 0.1, s.t1, 0.0, s.t2), s.a);
        }
    }

    /// G and H: the width `f` and the face height `g` the insert's shape comes to are the table's
    /// to 0.05 mm.
    #[test]
    fn forms_g_h_width_and_face_height_match_the_table() {
        for s in GH {
            let cut = made(&numbers(s.form, s.r, s.t1, 0.0, s.t2));
            let (form, r, t1) = (s.form, s.r, s.t1);
            let f = cut.width;
            assert!(close(f, s.f, 0.05), "{form:?} {r} x {t1}: f {f}");
            let got = cut.face_height.unwrap();
            assert!(close(got, s.g, 0.05), "{form:?} {r} x {t1}: g {got}");
        }
    }

    /// The ten cases the reference parts were checked with: f, g and the rise, as the reference's
    /// own construction of the finished part gives them.
    #[test]
    fn the_reference_cases_come_to_their_numbers() {
        // The form and R, r, t1, f, t2; then f, g (none for E) and the rise the part has.
        let given = [
            (Form::E, [15.0, 0.8, 0.3, 2.5, 0.2]),
            (Form::E, [8.0, 0.4, 0.2, 2.0, 0.1]),
            (Form::F, [15.0, 0.8, 0.3, 2.5, 0.2]),
            (Form::F, [15.0, 0.6, 0.3, 2.5, 0.2]),
            (Form::E, [15.0, 1.2, 0.2, 2.5, 0.1]),
            (Form::F, [15.0, 1.2, 0.2, 2.5, 0.1]),
            (Form::G, [6.0, 0.4, 0.2, 0.0, 0.2]),
            (Form::H, [15.0, 0.8, 0.3, 0.0, 0.05]),
            (Form::F, [50.0, 1.2, 0.4, 4.0, 0.3]),
            (Form::F, [50.0, 2.5, 0.4, 5.0, 0.3]),
        ];
        let part = [
            [2.5, f64::NAN, 0.5],
            [2.0, f64::NAN, 0.2],
            [2.5, 2.279_015, 0.0],
            [2.5, 2.065_03, 0.0],
            [2.5, f64::NAN, 1.0],
            [2.5, 1.995_449, 0.520_417],
            [0.895_885, 1.095_885, 0.0],
            [1.974_937, 1.091_925, 0.221_612],
            [4.0, 3.418_523, 0.006_275],
            [5.0, 4.809_428, 0.912_566],
        ];
        for ((form, [big, r, t1, f, t2]), [width, g, rise]) in given.into_iter().zip(part) {
            let n = Numbers {
                shaft_radius: big,
                room: 40.0,
                shoulder_radius: big + 10.0,
                ..numbers(form, r, t1, f, t2)
            };
            let s = made(&n);
            let what = format!("{form:?} {r} x {t1}");
            assert!(close(s.width, width, 1e-6), "{what}: f {}", s.width);
            match s.face_height {
                Some(got) => assert!(close(got, g, 1e-6), "{what}: g {got}"),
                None => assert!(g.is_nan(), "{what}: no g"),
            }
            assert!(close(s.rise, rise, 1e-6), "{what}: rise {}", s.rise);
        }
    }

    /// The finished outline runs on without a gap from the round face to the shoulder's face, and
    /// the round leaves the side before it and meets the one after it along their own directions
    /// (G1). The runout meets the floor at the corner the standard draws.
    #[test]
    fn the_finished_outline_is_tangent_continuous_at_the_round() {
        let mut all = Vec::new();
        for s in EF {
            all.push(numbers(Form::E, s.r, s.t1, s.f, s.t2));
            all.push(numbers(Form::F, s.r, s.t1, s.f, s.t2));
        }
        for s in GH {
            all.push(numbers(s.form, s.r, s.t1, 0.0, s.t2));
        }
        for n in all {
            let s = made(&n);
            let first = ends(&s.outline[0]);
            assert!(same(first.from, (50.0, s.width)), "{n:?}: start");
            for pair in s.outline.windows(2) {
                let (a, b) = (ends(&pair[0]), ends(&pair[1]));
                assert!(same(a.to, b.from), "{n:?}: gap");
                let round = |seg: &Seg2| matches!(seg, Seg2::Arc { .. });
                if round(&pair[0]) || round(&pair[1]) {
                    assert!(same(a.arriving, b.leaving), "{n:?}: kink at the round");
                }
            }
            let last = ends(s.outline.last().unwrap());
            assert!(close(last.to.1, 0.0, 1e-9), "{n:?}: end");
        }
    }

    /// The tool is one closed counter-clockwise loop with a segment for each role, and a round of
    /// radius r about the centre given is tangent to both sides of its corner: the round the
    /// corner takes is the outline's.
    #[test]
    fn the_tools_corner_takes_the_outlines_round() {
        for (form, r, t1, f, t2) in [
            (Form::E, 0.8, 0.3, 2.5, 0.0),
            (Form::F, 1.2, 0.2, 2.5, 0.1),
            (Form::G, 0.4, 0.2, 0.0, 0.2),
            (Form::H, 1.2, 0.3, 0.0, 0.05),
        ] {
            let s = made(&numbers(form, r, t1, f, t2));
            assert_eq!(s.tool.segs.len(), s.roles.len(), "{form:?}");
            let pts: Vec<P> = s
                .tool
                .segs
                .iter()
                .map(|seg| match seg {
                    Seg2::Line { a, .. } => (a.x, a.y),
                    _ => panic!("the tool has only lines"),
                })
                .collect();
            assert!(signed_area(&pts) > 0.0, "{form:?}: not counter-clockwise");
            let k = pts
                .iter()
                .position(|p| same(*p, (s.corner.x, s.corner.y)))
                .unwrap();
            let (before, after) = (pts[k - 1], pts[(k + 1) % pts.len()]);
            let off = |a: P, b: P| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = (dx * dx + dy * dy).sqrt();
                ((s.centre.x - a.0) * dy - (s.centre.y - a.1) * dx).abs() / l
            };
            let (side, flank) = (off(before, pts[k]), off(pts[k], after));
            assert!(close(side, r, 1e-9), "{form:?}: off the side");
            assert!(close(flank, r, 1e-9), "{form:?}: off the flank");
        }
    }

    /// A shoulder exactly as high as the groove reaches is enough; a hair lower is refused, naming
    /// both heights. A groove wider than the round face is refused; one as wide is made, its tool
    /// starting on the round face.
    #[test]
    fn a_shoulder_too_low_or_a_face_too_short_is_refused() {
        let just = Numbers {
            shaft_radius: 15.0,
            shoulder_radius: 15.5,
            ..numbers(Form::E, 0.8, 0.3, 2.5, 0.0)
        };
        assert!(section(&just).is_ok());
        let under = Numbers {
            shoulder_radius: 15.499,
            ..just
        };
        match section(&under) {
            Err(Refusal::ShoulderTooLow { needs, has }) => {
                assert!(close(needs, 0.5, 1e-9) && close(has, 0.499, 1e-9));
            }
            other => panic!("{other:?}"),
        }
        let short = Numbers { room: 2.0, ..just };
        assert_eq!(
            section(&short),
            Err(Refusal::WiderThanFace {
                width: 2.5,
                room: 2.0
            })
        );
        let exact = made(&Numbers { room: 2.5, ..just });
        let Seg2::Line { a, .. } = exact.tool.segs[0] else {
            panic!("{:?}", exact.tool)
        };
        assert!(close(a.x, 15.0, 1e-12) && close(a.y, 2.5, 1e-12), "{a:?}");
    }

    /// Numbers that make no groove are refused by what is wrong, never made.
    #[test]
    fn numbers_that_make_no_groove_are_refused_by_name() {
        let n = numbers(Form::F, 0.8, 0.3, 2.5, 0.2);
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            let why = |m: Numbers| match section(&m) {
                Err(Refusal::Number(q)) => Some(q),
                _ => None,
            };
            assert_eq!(why(Numbers { radius: bad, ..n }), Some(Quantity::Radius));
            assert_eq!(why(Numbers { depth: bad, ..n }), Some(Quantity::Depth));
            assert_eq!(why(Numbers { width: bad, ..n }), Some(Quantity::Width));
            let face = Numbers {
                face_depth: bad,
                ..n
            };
            assert_eq!(why(face), Some(Quantity::FaceDepth));
            assert_eq!(why(Numbers { room: bad, ..n }), Some(Quantity::Room));
        }
        // E reads no face depth, G and H no width.
        let e = Numbers {
            form: Form::E,
            face_depth: f64::NAN,
            ..n
        };
        assert!(section(&e).is_ok());
        let g = Numbers {
            form: Form::G,
            width: f64::NAN,
            ..n
        };
        assert!(section(&g).is_ok());
        let low = Numbers {
            shoulder_radius: 50.0,
            ..n
        };
        let shoulder = Err(Refusal::Number(Quantity::ShoulderRadius));
        assert_eq!(section(&low), shoulder);
        let deep = Numbers { depth: 50.0, ..n };
        assert_eq!(section(&deep), Err(Refusal::TooDeep));
        match section(&Numbers { width: 1.0, ..n }) {
            Err(Refusal::WidthTooShort { least }) => {
                // The round's foot on the floor, 0.6 in, and the runout down 0.3 at 15°.
                let want = 0.6 + 0.3 / 15.0_f64.to_radians().det_tan();
                assert!(close(least, want, 1e-9), "{least}");
            }
            other => panic!("{other:?}"),
        }
        let shallow = Numbers {
            face_depth: 0.005,
            ..n
        };
        match section(&shallow) {
            Err(Refusal::FaceDepthTooSmall { least }) => {
                let want = 0.8 * (1.0 - 8.0_f64.to_radians().det_cos());
                assert!(close(least, want, 1e-12), "{least}");
            }
            other => panic!("{other:?}"),
        }
        match section(&numbers(Form::G, 4.0, 0.1, 0.0, 2.0)) {
            Err(Refusal::DepthTooSmall { least }) => {
                let want = 4.0 * (1.0 - 17.5_f64.to_radians().det_cos());
                assert!(close(least, want, 1e-12), "{least}");
            }
            other => panic!("{other:?}"),
        }
        // G and H: a face depth that leaves no positive groove width is refused with its bound,
        // while a nearby smaller face depth builds a valid positive-width section.
        for form in [Form::G, Form::H] {
            let too_deep = Numbers {
                form,
                shaft_radius: 15.0,
                radius: 0.4,
                depth: 0.2,
                width: 0.0,
                face_depth: 2.0,
                room: 40.0,
                shoulder_radius: 25.0,
            };
            let most = match section(&too_deep) {
                Err(Refusal::FaceDepthTooLarge { most }) => most,
                other => panic!("{form:?}: expected FaceDepthTooLarge, got {other:?}"),
            };
            assert!(most > 0.0 && most < 2.0, "{form:?}: {most}");
            let nearby = Numbers {
                face_depth: most - 0.1,
                ..too_deep
            };
            let ok = made(&nearby);
            assert!(close(ok.width, 0.1, 1e-9), "{form:?}: {}", ok.width);
        }
    }

    /// Custom F, G and H grooves whose flank meets the shoulder's face inside the shaft (`g < t1`)
    /// step out along `y = 0` to `(shaft_radius, 0.0)` so the closing `Role::Outside` segment
    /// stays in the air (`x >= shaft_radius` at both ends) and the finished outline closes to
    /// `(shaft_radius, 0.0)`.
    #[test]
    fn custom_low_flank_closes_through_shaft_corner_in_the_air() {
        let low_cases = [
            (Form::F, 15.0, 0.5, 2.0, 10.0, 0.05),
            (Form::G, 15.0, 0.4, 1.2, 0.0, 0.2),
            (Form::H, 15.0, 0.8, 2.0, 0.0, 0.05),
        ];
        for (form, big, r, t1, f, t2) in low_cases {
            let n = Numbers {
                shaft_radius: big,
                room: 40.0,
                shoulder_radius: big + 5.0,
                ..numbers(form, r, t1, f, t2)
            };
            let s = made(&n);
            let g = s.face_height.unwrap();
            assert!(g < t1, "{form:?}: expected g < t1, got g={g}, t1={t1}");
            assert_eq!(s.roles.len(), s.tool.segs.len(), "{form:?}");
            let expected_roles = if form.has_floor() {
                vec![
                    Role::Runout,
                    Role::Floor,
                    Role::Flank,
                    Role::Flank,
                    Role::Outside,
                ]
            } else {
                vec![Role::Runout, Role::Flank, Role::Flank, Role::Outside]
            };
            assert_eq!(s.roles, expected_roles, "{form:?}");
            assert!(close(s.rise, 0.0, 1e-12), "{form:?}: rise");
            assert!(close(s.reach, 0.0, 1e-12), "{form:?}: reach");
            let pts: Vec<P> = s
                .tool
                .segs
                .iter()
                .map(|seg| match seg {
                    Seg2::Line { a, .. } => (a.x, a.y),
                    _ => panic!("the tool has only lines"),
                })
                .collect();
            assert!(signed_area(&pts) > 0.0, "{form:?}: not counter-clockwise");
            for (seg, &role) in s.tool.segs.iter().zip(&s.roles) {
                if role == Role::Outside {
                    let Seg2::Line { a, b } = *seg else {
                        panic!("Outside must be a line");
                    };
                    assert!(a.x >= big && b.x >= big, "{form:?}: {a:?}->{b:?}");
                    assert!(
                        close(a.x, big, 1e-12) && close(a.y, 0.0, 1e-12),
                        "{form:?}: {a:?}"
                    );
                }
            }
            let first = ends(&s.outline[0]);
            assert!(same(first.from, (big, s.width)), "{form:?}: start");
            for pair in s.outline.windows(2) {
                let (a, b) = (ends(&pair[0]), ends(&pair[1]));
                assert!(same(a.to, b.from), "{form:?}: gap");
            }
            let last = ends(s.outline.last().unwrap());
            assert!(same(last.to, (big, 0.0)), "{form:?}: end {:?}", last.to);
        }
    }

    #[test]
    fn a_flat_face_is_square_to_an_axis_along_its_normal() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        assert!(square_to_axis(Vec3::new(0.0, 0.0, -2.0), z));
        assert!(!square_to_axis(Vec3::new(0.0, 0.01, 1.0), z));
        assert!(!square_to_axis(Vec3::new(1.0, 0.0, 0.0), z));
        assert!(!square_to_axis(Vec3::ZERO, z));
        assert!(!square_to_axis(Vec3::new(f64::NAN, 0.0, 1.0), z));
    }
}
