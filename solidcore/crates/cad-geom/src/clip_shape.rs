//! The solids a cable clip is made of: its cross-section outlines, the frames they stand in and
//! how far each runs, for the five plain clips of a harness (a P-clamp, a printed saddle, a
//! push-in fir tree, a panel grommet and a cable tie).
//!
//! [`ClipSpec::shape`] gives the pieces to join and the pieces to cut from them, each an outline
//! extruded along its plane's normal or turned a whole turn about its plane's y axis. The bore is
//! round at the bore's centre and runs `width` along the axis, half to each side. The panel the
//! clip stands on is square to the mount normal, `standoff` below the bore's centre.
//!
//! The proportions are plain ones for hand-sized hardware (an M4 screw, a strap 1.4 mm thick), not
//! any maker's. Every piece overlaps the one it is joined to in volume and every cut runs past the
//! faces it opens, so no boolean has two faces in one plane.
//!
//! Plain maths on numbers, with no kernel.
use crate::prelude::*;
use crate::{det, frame};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_PI_2, PI};

/// The largest bore, width and standoff, in mm.
pub const MAX_SIZE: f64 = 1000.0;
/// The smallest bore, in mm.
pub const MIN_BORE: f64 = 0.5;
/// Two points no further apart than this are one, in mm.
const JOIN: f64 = 1e-9;
/// How far a cut runs past the faces it opens, in mm.
const PAST: f64 = 1.0;

/// The thickness of a P-clamp's ear and band ends, in mm.
const EAR: f64 = 2.4;
/// The radius of a P-clamp's screw hole (an M4's clearance), in mm.
const SCREW_HOLE: f64 = 2.25;
/// The radius a P-clamp's ear keeps flat round its hole for the washer, in mm.
const WASHER: f64 = 4.5;
/// The thickness of a cable tie's strap and of a fir tree's loop, in mm.
const STRAP: f64 = 1.4;
const LOOP: f64 = 1.6;
/// The thickest panel a cable tie closes behind, in mm.
const TIED_PANEL: f64 = 2.0;
/// The tunnel for a cable tie under a saddle's cradle: its height, its width along the bore, the
/// floor kept above it and the base kept below it, in mm.
const TUNNEL: [f64; 4] = [2.0, 4.8, 1.2, 1.0];
/// The wall of a grommet in its panel, and how far its flanges reach past that, in mm.
const GROMMET: [f64; 2] = [1.6, 2.6];

/// Which clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    /// A cushioned band round the bore with one flat ear and a screw hole.
    PClamp,
    /// A block with an open cradle, and a tunnel for a cable tie where it is tall enough.
    PrintedSaddle,
    /// A closed loop on a barbed stem that pushes into a panel's hole.
    FirTree,
    /// A flanged ring seated in a panel's hole, round the bore's axis.
    Grommet,
    /// A strap with its locking head. It closes behind the panel where it is tied to one, else
    /// round the cable alone.
    CableTie,
}

/// A clip's sizes, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipSpec {
    /// Which clip.
    pub clip: Clip,
    /// The bore's diameter.
    pub bore: f64,
    /// How far the bore runs along the axis.
    pub width: f64,
    /// From the bore's centre to the panel. Not read for a grommet or a tie on no panel.
    pub standoff: f64,
    /// Whether a cable tie closes behind a panel.
    pub on_panel: bool,
}

/// Why no clip is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClipRefused {
    /// The bore is not a number from [`MIN_BORE`] to [`MAX_SIZE`].
    Bore,
    /// The width is not a number from this least one to [`MAX_SIZE`].
    Width {
        /// The least width.
        least: f64,
    },
    /// The standoff is not a number from this least one to [`MAX_SIZE`].
    Standoff {
        /// The least standoff.
        least: f64,
    },
    /// The axis has no direction, or the mount normal runs along it.
    Frame,
}

/// One piece of a clip.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPiece {
    /// `region` extruded along its plane's normal from one distance to another.
    Extruded {
        /// Where the outline is drawn.
        plane: Plane,
        /// The outline.
        region: Region2,
        /// The distance it starts at.
        from: f64,
        /// The distance it ends at.
        to: f64,
    },
    /// `region` turned a whole turn about its plane's y axis.
    Turned {
        /// Where the outline is drawn.
        plane: Plane,
        /// The outline, on the x side of the axis.
        region: Region2,
    },
}

/// The pieces of a clip: join the first ones, then cut the others from them.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipShape {
    /// The pieces to join.
    pub joined: Vec<ClipPiece>,
    /// The pieces to cut from them.
    pub cut: Vec<ClipPiece>,
}

/// An outline being drawn, joined end to end.
struct Pen {
    segs: Vec<Seg2>,
    at: Vec2,
}

impl Pen {
    fn at(x: f64, y: f64) -> Pen {
        Pen {
            segs: Vec::new(),
            at: Vec2::new(x, y),
        }
    }

    fn lines(mut self, to: &[(f64, f64)]) -> Pen {
        for &(x, y) in to {
            let b = Vec2::new(x, y);
            if (b - self.at).length() > JOIN {
                self.segs.push(Seg2::Line { a: self.at, b });
                self.at = b;
            }
        }
        self
    }

    /// An arc about `centre` that turns `sweep` from where the outline is, and ends at `end`.
    fn arc(mut self, centre: (f64, f64), sweep: f64, end: (f64, f64)) -> Pen {
        let center = Vec2::new(centre.0, centre.1);
        let from = self.at - center;
        let (radius, start) = (from.length(), det::atan2(from.y, from.x));
        self.segs.push(Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        });
        self.at = Vec2::new(end.0, end.1);
        self
    }

    fn close(self, start: (f64, f64)) -> Loop2 {
        Loop2 {
            segs: self.lines(&[start]).segs,
        }
    }
}

fn solid(outer: Loop2) -> Region2 {
    Region2 {
        outer,
        holes: Vec::new(),
    }
}

fn polygon(points: &[(f64, f64)]) -> Region2 {
    solid(Loop2::polygon(
        &points
            .iter()
            .map(|&(x, y)| Vec2::new(x, y))
            .collect::<Vec<_>>(),
    ))
}

/// How far across `y` a circle of `radius` about the origin reaches.
fn half_chord(radius: f64, y: f64) -> f64 {
    det::sqrt((radius * radius - y * y).max(0.0))
}

/// The angle from `(x0, y0)` round to `(x1, y1)`, counter-clockwise about the origin, over 0.
fn turn_to((x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> f64 {
    let turn = det::atan2(y1, x1) - det::atan2(y0, x0);
    if turn > 0.0 { turn } else { turn + 2.0 * PI }
}

/// The wall round a P-clamp's bore: its band and the cushion in it.
fn clamp_wall(r: f64) -> f64 {
    (0.12 * r + 0.85).clamp(0.9, 1.45) + STRAP
}

/// Whether `v` is a size from `least`.
fn sized(v: f64, least: f64) -> bool {
    v.is_finite() && v >= least && v <= MAX_SIZE
}

impl Clip {
    /// The narrowest this clip is made along its bore, in mm.
    pub fn least_width(self) -> f64 {
        match self {
            Clip::PClamp => 7.5,
            Clip::PrintedSaddle => 4.0,
            Clip::FirTree | Clip::CableTie => 2.0,
            Clip::Grommet => 3.0,
        }
    }

    /// How wide this clip is where its width is not given, in mm.
    pub fn usual_width(self) -> f64 {
        match self {
            Clip::PClamp => 11.5,
            Clip::PrintedSaddle => 10.0,
            Clip::FirTree => 5.0,
            Clip::Grommet => 7.0,
            Clip::CableTie => 4.6,
        }
    }

    /// The nearest the panel can be to the bore's centre, in mm.
    pub fn least_standoff(self, bore: f64) -> f64 {
        let r = bore / 2.0;
        match self {
            Clip::PClamp => r + 1.0,
            Clip::PrintedSaddle => r + 1.2,
            Clip::FirTree => r + LOOP + 1.6,
            Clip::Grommet => 0.0,
            Clip::CableTie => r,
        }
    }

    /// How far the panel is from the bore's centre where that is not given, in mm: a P-clamp's
    /// band and a tied cable lie on it, and a saddle has room for its tie.
    pub fn usual_standoff(self, bore: f64) -> f64 {
        let r = bore / 2.0;
        match self {
            Clip::PClamp => r + clamp_wall(r),
            Clip::PrintedSaddle => r + TUNNEL[0] + TUNNEL[2] + TUNNEL[3] + 0.2,
            Clip::FirTree => r + LOOP + 2.4,
            Clip::Grommet => 0.0,
            Clip::CableTie => r,
        }
    }
}

/// The clip's directions at its bore: across it (towards a P-clamp's ear), away from the panel,
/// and along the bore. Without a mount normal, or with one along the axis where that is allowed,
/// the panel lies under whichever of Z, Y and X is not along the axis.
fn directions(axis: Vec3, mount: Option<Vec3>) -> Option<[Vec3; 3]> {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let vec = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let axis = crate::vector::unit(arr(axis))?;
    // Square to the axis by more than 5 degrees: a panel along the bore holds no clip.
    let square = |n: [f64; 3]| {
        let n = crate::vector::unit(n)?;
        if crate::vector::dot(n, axis).abs() > 0.996 {
            None
        } else {
            frame::frame(axis, n)
        }
    };
    let [along, up, _] = match mount {
        Some(n) => square(arr(n))?,
        None => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
            .into_iter()
            .find_map(square)?,
    };
    Some([vec(crate::vector::cross(up, along)), vec(up), vec(along)])
}

/// The way out of the panel a clip stands on, square to its `axis`: `mount` turned square, or
/// without one the side [`ClipSpec::shape`] takes for itself. That is chosen by the axes `axis`
/// is given in, so a clip on a part that is turned asks in the part's own.
#[must_use]
pub fn mount_side(axis: Vec3, mount: Option<Vec3>) -> Option<Vec3> {
    directions(axis, mount).map(|[_, up, _]| up)
}

impl ClipSpec {
    /// This clip's pieces round a bore centred at `centre` along `axis`, the panel under it
    /// facing `mount`.
    ///
    /// # Errors
    /// [`ClipRefused`] where a size is out of range or the directions make no frame.
    pub fn shape(
        &self,
        centre: Vec3,
        axis: Vec3,
        mount: Option<Vec3>,
    ) -> Result<ClipShape, ClipRefused> {
        if !sized(self.bore, MIN_BORE) {
            return Err(ClipRefused::Bore);
        }
        let least = self.clip.least_width();
        if !sized(self.width, least) {
            return Err(ClipRefused::Width { least });
        }
        let least = self.clip.least_standoff(self.bore);
        if !sized(self.standoff, least - JOIN) {
            return Err(ClipRefused::Standoff { least });
        }
        if ![centre.x, centre.y, centre.z].iter().all(|v| v.is_finite()) {
            return Err(ClipRefused::Frame);
        }
        let [across, up, along] = directions(axis, mount).ok_or(ClipRefused::Frame)?;
        let planes = Planes {
            section: Plane {
                origin: centre,
                x: across,
                y: up,
            },
            from_above: Plane {
                origin: centre,
                x: across,
                y: along * -1.0,
            },
            sideways: Plane {
                origin: centre,
                x: up,
                y: along,
            },
            lengthwise: Plane {
                origin: centre,
                x: across,
                y: along,
            },
        };
        let (r, half, h) = (self.bore / 2.0, self.width / 2.0, self.standoff);
        Ok(match self.clip {
            Clip::PClamp => p_clamp(&planes, r, half, h),
            Clip::PrintedSaddle => saddle(&planes, r, half, h),
            Clip::FirTree => fir_tree(&planes, r, half, h),
            Clip::Grommet => grommet(&planes, r, half),
            Clip::CableTie => cable_tie(&planes, r, half, self.on_panel.then_some(h)),
        })
    }
}

/// The planes a clip's outlines are drawn in, all through the bore's centre.
struct Planes {
    /// Square to the bore: x across, y away from the panel, extruded along the bore.
    section: Plane,
    /// The panel seen from above: extruded away from the panel.
    from_above: Plane,
    /// x away from the panel, y along the bore: extruded across.
    sideways: Plane,
    /// x across, y along the bore: turned about the bore.
    lengthwise: Plane,
}

fn p_clamp(planes: &Planes, r: f64, half: f64, h: f64) -> ClipShape {
    let out = r + clamp_wall(r);
    let (foot, top) = (-h, EAR - h);
    let neck = out + 1.5;
    let screw = neck + WASHER;
    let end = screw + WASHER + 1.0;
    // Where the ear's top leaves the band: a little under the bore's middle, or level with the
    // ear where that is higher.
    let leave = (-0.18 * out).max(top);
    let from = (half_chord(out, leave), leave);
    // The band's underside: cut flat by a panel nearer than its radius, on a web to one further.
    let start = if h < out {
        (-half_chord(out, foot), foot)
    } else {
        (0.0, -out)
    };
    let outer = Pen::at(start.0, start.1)
        .lines(&[
            (start.0.min(0.0), foot),
            (end, foot),
            (end, top),
            (neck, top),
            from,
        ])
        .arc((0.0, 0.0), turn_to(from, start), start)
        .close(start);
    let band = Region2 {
        outer,
        holes: vec![Loop2::circle(Vec2::ZERO, r)],
    };
    let corner = 2.5_f64.min(half / 2.0);
    let ear = |region| ClipPiece::Extruded {
        plane: planes.from_above,
        region,
        from: foot - PAST,
        to: top + PAST,
    };
    let (far, side) = (end + PAST, half + PAST);
    ClipShape {
        joined: vec![ClipPiece::Extruded {
            plane: planes.section,
            region: band,
            from: -half,
            to: half,
        }],
        cut: vec![
            ear(solid(Loop2::circle(Vec2::new(screw, 0.0), SCREW_HOLE))),
            ear(polygon(&[
                (end - corner - PAST, side),
                (far, half - corner - PAST),
                (far, side),
            ])),
            ear(polygon(&[
                (end - corner - PAST, -side),
                (far, -side),
                (far, corner + PAST - half),
            ])),
        ],
    }
}

fn saddle(planes: &Planes, r: f64, half: f64, h: f64) -> ClipShape {
    let side = r + (3.8 + 0.1 * r).clamp(3.8, 5.4);
    let base = side + 1.0;
    let top = (0.2 * r).max(1.0);
    let (foot, chamfer) = (-h, 0.7);
    let outer = Pen::at(-base, foot)
        .lines(&[
            (base, foot),
            (side, foot + 1.1),
            (side, top - chamfer),
            (side - chamfer, top),
            (r, top),
            (r, 0.0),
        ])
        .arc((0.0, 0.0), -PI, (-r, 0.0))
        .lines(&[
            (-r, top),
            (chamfer - side, top),
            (-side, top - chamfer),
            (-side, foot + 1.1),
        ])
        .close((-base, foot));
    let [high, wide, floor, under] = TUNNEL;
    let roof = -r - floor;
    let tunnel = ClipPiece::Extruded {
        plane: planes.sideways,
        region: polygon(&[
            (roof - high, -wide / 2.0),
            (roof, -wide / 2.0),
            (roof, wide / 2.0),
            (roof - high, wide / 2.0),
        ]),
        from: -base - PAST,
        to: base + PAST,
    };
    let room = h - r >= floor + high + under && half >= wide / 2.0 + 1.5;
    ClipShape {
        joined: vec![ClipPiece::Extruded {
            plane: planes.section,
            region: solid(outer),
            from: -half,
            to: half,
        }],
        cut: if room { vec![tunnel] } else { Vec::new() },
    }
}

fn fir_tree(planes: &Planes, r: f64, half: f64, h: f64) -> ClipShape {
    let out = r + LOOP;
    let foot = -h;
    let post = 3.8_f64.min(0.9 * out);
    let right = (post, -half_chord(out, post));
    let left = (-post, right.1);
    // The post ends inside the disc that rests on the panel.
    let outer = Pen::at(right.0, right.1)
        .arc((0.0, 0.0), turn_to(right, left), left)
        .lines(&[(-post, foot + 0.8), (post, foot + 0.8)])
        .close(right);
    let core = 1.9;
    let mut stem = vec![(0.0, foot - 12.0), (1.2, foot - 12.0)];
    for (k, barb) in [2.9, 3.05, 3.2, 3.35].into_iter().enumerate() {
        let y = foot - 11.4 + 2.4 * k as f64;
        stem.extend([(core, y), (barb, y + 1.6), (core, y + 1.6)]);
    }
    stem.extend([
        (core, foot),
        (7.0, foot),
        (7.0, foot + 0.6),
        (4.8, foot + 1.6),
        (0.0, foot + 1.6),
    ]);
    ClipShape {
        joined: vec![
            ClipPiece::Extruded {
                plane: planes.section,
                region: Region2 {
                    outer,
                    holes: vec![Loop2::circle(Vec2::ZERO, r)],
                },
                from: -half,
                to: half,
            },
            ClipPiece::Turned {
                plane: planes.section,
                region: polygon(&stem),
            },
        ],
        cut: Vec::new(),
    }
}

fn grommet(planes: &Planes, r: f64, half: f64) -> ClipShape {
    let waist = r + GROMMET[0];
    let rim = waist + GROMMET[1];
    // Three tenths of the length to each flange, the rest to the panel.
    let flange = 0.6 * half;
    let round = 0.8_f64.min(0.4 * flange);
    let outer = Pen::at(r + round, -half)
        .lines(&[(rim - round, -half)])
        .arc((rim - round, round - half), FRAC_PI_2, (rim, round - half))
        .lines(&[
            (rim, flange - half),
            (waist, flange - half),
            (waist, half - flange),
            (rim, half - flange),
            (rim, half - round),
        ])
        .arc((rim - round, half - round), FRAC_PI_2, (rim - round, half))
        .lines(&[(r + round, half)])
        .arc((r + round, half - round), FRAC_PI_2, (r, half - round))
        .lines(&[(r, round - half)])
        .arc((r + round, round - half), FRAC_PI_2, (r + round, -half))
        .close((r + round, -half));
    ClipShape {
        joined: vec![ClipPiece::Turned {
            plane: planes.lengthwise,
            region: solid(outer),
        }],
        cut: Vec::new(),
    }
}

fn cable_tie(planes: &Planes, r: f64, half: f64, panel: Option<f64>) -> ClipShape {
    let out = r + STRAP;
    let strap = match panel {
        None => Region2 {
            outer: Loop2::circle(Vec2::ZERO, out),
            holes: vec![Loop2::circle(Vec2::ZERO, r)],
        },
        // Over the cable, down through a slot at each side and back behind the panel.
        Some(h) => {
            let round_to = |r: f64, y: f64| {
                Pen::at(r, 0.0)
                    .arc((0.0, 0.0), PI, (-r, 0.0))
                    .lines(&[(-r, y), (r, y)])
                    .close((r, 0.0))
            };
            let back = -h - TIED_PANEL;
            Region2 {
                outer: round_to(out, back - STRAP),
                holes: vec![round_to(r, back)],
            }
        }
    };
    let head = polygon(&[
        (-2.7, r + STRAP / 2.0),
        (2.7, r + STRAP / 2.0),
        (2.7, out + 3.4),
        (-2.7, out + 3.4),
    ]);
    ClipShape {
        joined: vec![
            ClipPiece::Extruded {
                plane: planes.section,
                region: strap,
                from: -half,
                to: half,
            },
            ClipPiece::Extruded {
                plane: planes.section,
                region: head,
                from: -half - 0.6,
                to: half + 0.6,
            },
        ],
        cut: Vec::new(),
    }
}

/// The box that holds the bore as a cable fills it: `width` along `axis` and the bore's radius
/// with `margin` to every side, as its lowest and highest corners. `None` where the axis has no
/// direction.
pub fn bore_box(centre: Vec3, axis: Vec3, bore: f64, width: f64, margin: f64) -> Option<[Vec3; 2]> {
    let a = crate::vector::unit([axis.x, axis.y, axis.z])?;
    let (r, half) = (bore / 2.0 + margin, width / 2.0 + margin);
    let reach = |k: f64| half * k.abs() + r * det::sqrt((1.0 - k * k).max(0.0));
    let reach = Vec3::new(reach(a[0]), reach(a[1]), reach(a[2]));
    Some([centre - reach, centre + reach])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Clip; 5] = [
        Clip::PClamp,
        Clip::PrintedSaddle,
        Clip::FirTree,
        Clip::Grommet,
        Clip::CableTie,
    ];

    fn spec(clip: Clip, bore: f64) -> ClipSpec {
        ClipSpec {
            clip,
            bore,
            width: clip.usual_width(),
            standoff: clip.usual_standoff(bore),
            on_panel: true,
        }
    }

    fn regions(shape: &ClipShape) -> Vec<&Region2> {
        shape
            .joined
            .iter()
            .chain(&shape.cut)
            .map(|p| match p {
                ClipPiece::Extruded { region, .. } | ClipPiece::Turned { region, .. } => region,
            })
            .collect()
    }

    /// Every outline closes, from the smallest bore to a large one and from the nearest panel to
    /// a far one, and a turned one stays on its axis's side.
    #[test]
    fn outlines_close_at_every_size() {
        for clip in ALL {
            for bore in [MIN_BORE, 2.0, 7.5, 40.0, 300.0] {
                for more in [0.0, 1e-3, 1.0, 9.0, 60.0] {
                    for on_panel in [false, true] {
                        let spec = ClipSpec {
                            standoff: clip.least_standoff(bore) + more,
                            on_panel,
                            ..spec(clip, bore)
                        };
                        let shape = spec.shape(Vec3::ZERO, Vec3::X, Some(Vec3::Z)).unwrap();
                        for l in regions(&shape).iter().flat_map(|r| r.loops()) {
                            for (k, s) in l.segs.iter().enumerate() {
                                let next = &l.segs[(k + 1) % l.segs.len()];
                                let gap = (crate::sketch::seg_end(s)
                                    - crate::sketch::seg_start(next))
                                .length();
                                assert!(
                                    gap < 1e-9 * bore.max(1.0),
                                    "{clip:?} {bore} {more}: {gap}"
                                );
                            }
                        }
                        for p in &shape.joined {
                            if let ClipPiece::Turned { region, .. } = p {
                                assert!(
                                    region
                                        .outer
                                        .segs
                                        .iter()
                                        .all(|s| crate::sketch::seg_start(s).x >= 0.0)
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// The section is extruded along the bore, and the panel is under it.
    #[test]
    fn the_section_faces_along_the_bore() {
        let axis = Vec3::new(1.0, 2.0, -0.5);
        let shape = spec(Clip::PClamp, 8.0)
            .shape(Vec3::ZERO, axis, Some(Vec3::new(0.2, 0.1, 1.0)))
            .unwrap();
        let ClipPiece::Extruded { plane, .. } = &shape.joined[0] else {
            panic!()
        };
        assert!(
            (crate::sketch::plane_normal(plane) - axis * (1.0 / axis.length())).length() < 1e-12
        );
        let ClipPiece::Extruded { plane: above, .. } = &shape.cut[0] else {
            panic!()
        };
        assert!((crate::sketch::plane_normal(above) - plane.y).length() < 1e-12);
        assert!(plane.y.z > 0.9);
    }

    #[test]
    fn sizes_and_directions_that_make_no_clip_are_refused() {
        let ok = spec(Clip::PClamp, 8.0);
        let made = |s: ClipSpec, axis, mount| s.shape(Vec3::ZERO, axis, mount).unwrap_err();
        assert_eq!(
            made(
                ClipSpec {
                    bore: f64::NAN,
                    ..ok
                },
                Vec3::X,
                None
            ),
            ClipRefused::Bore
        );
        assert_eq!(
            made(ClipSpec { width: 3.0, ..ok }, Vec3::X, None),
            ClipRefused::Width { least: 7.5 }
        );
        assert_eq!(
            made(
                ClipSpec {
                    standoff: 4.0,
                    ..ok
                },
                Vec3::X,
                None
            ),
            ClipRefused::Standoff { least: 5.0 }
        );
        assert_eq!(made(ok, Vec3::ZERO, None), ClipRefused::Frame);
        assert_eq!(made(ok, Vec3::X, Some(Vec3::X)), ClipRefused::Frame);
    }

    /// Along an axis the box is the bore itself; at 45 degrees it reaches as far as the cylinder.
    #[test]
    fn the_bore_box_holds_the_cylinder() {
        let [lo, hi] = bore_box(Vec3::new(1.0, 0.0, 0.0), Vec3::X, 6.0, 10.0, 0.0).unwrap();
        assert!(
            (lo - Vec3::new(-4.0, -3.0, -3.0)).length() < 1e-12
                && (hi - Vec3::new(6.0, 3.0, 3.0)).length() < 1e-12
        );
        let [_, hi] = bore_box(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0), 6.0, 10.0, 0.0).unwrap();
        assert!(
            (hi.x - 8.0 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12
                && (hi.z - 3.0).abs() < 1e-12
        );
    }
}
