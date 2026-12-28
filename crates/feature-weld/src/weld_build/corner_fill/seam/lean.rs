//! The one weld of a corner and the seam up from it where [`super::over`] has no closed form: walls that lean, bends of two radii or two
//! turns, a gap that grows up the walls (W112 step 4, w856's formula). Both sheets are carried on flush over the corner and up to the walls'
//! rims, and what lies over the face ([`LeanSeam`]) is cut off in one cut.
//!
//! With blended toes, a height typed on a Convex face or an edge weld's width the face stands over the sheets beside it: the metal for that, a
//! band over both outsides from toe to toe, is laid on first. The inside is laid flat between the walls' inner edges where those stand
//! apart. Partial penetration is the same weld in the sheets' inner layer, as in [`super::Seam`].

use cad_geom::det::DetMath;
use cad_geom::lean_seam::{LeanRoom, LeanSeam, LeanSurface, LeanWall};
use cad_geom::seam_bead::{Plan, SeamBead, SeamFace, deepest, highest_crown, highest_rise, width};
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_kernel::profiles::{self, ProfileCurve};
use solidcraft_kernel::{Body, BoolOp};

use super::super::super::lengths;
use super::super::{Arm, ended, joined, laid_in, missing_of, within};
use super::{
    ALIKE, BuiltWeld, Carried, EdgeEnd, EdgeNotice, End, FACE_HEIGHT, FLUSH_MARK, P3, ROUNDED, SAME, SHARP, SHARP_TOES, Seam, TOES, TOUCH, Turned,
    WeldNotice, WeldSettings, arr, base_of, bowed, cross, dot, edge_end_of, end_shapes, ends_told, in_lengths, in_one, op, points_of, relief, shaped,
    vadd, vscale, vsub,
};
use crate::weld_edge::{end_tool, proposed_height};

/// Two bends and the walls' ends at the open seam over them.
pub(super) struct Lean<'a> {
    pub(super) bends: [Carried<'a>; 2],
    pub(super) ends: [End; 2],
    /// Whether a wall's end is picked: the weld runs on up the seam.
    pub(super) up: bool,
    /// Whether the corner is filled too; without it the seam alone is.
    pub(super) corner: bool,
    /// How far under the sheets' outsides those of the bends here lie: over 0 for a layer of their insides.
    pub(super) under: f64,
}

/// The face lies so much under the walls' outsides at its toes (mm), for the kernel to find where it leaves them. Not to be seen or felt.
const SUNK: f64 = 0.003;

/// The weld is cut off level so far up from the point where the bends start (mm): there its face has no width left.
const FOOT: f64 = 0.005;

/// A Convex face leaves both sheets by an arc of half their thickness that turns so far away from them (4 degrees): a raised one so much sunk,
/// one level with the sheets so much over them. Round the bends these run on past its toes, and there it must neither end in them nor touch them.
const LEAVES: f64 = std::f64::consts::PI / 45.0;
const LEAVES_SUNK: f64 = 0.0015;
const LEAVES_OVER: f64 = 0.006;

/// From the root a crown is at most so much of [`highest_crown`]: it leaves the walls' ends at 8 degrees, not at 2, or its spline, which runs on
/// past them, turns back into the sheets and ends in them round the bends.
const LOW_CROWN: f64 = 0.85;

/// Nearer than this the walls' inner edges meet: from here on a flat that grows wider up the walls starts.
const MEET: f64 = 0.05;

/// Nearer than this to the inside corner no flat is laid between the inner edges round the bends: it would be too thin to sew. One that
/// grows wider up the walls is laid between those alone ([`Lean::wedge`]). From here on the inside is told where it is drawn sharp.
const OPEN: f64 = 0.2;

/// Under this share of the bends' turn the flat inside runs on straight, into the base ([`cad_geom::seam_bead::FlatInside`]).
const STRAIGHT: f64 = 1.0 / 6.0;

/// Told where a tapered or rounded end is not cut.
const SQUARE_ENDS: &str = "The ends of this weld are drawn square: the seam between these walls is too short for them, or they could not be cut.";

/// The height typed for a raised face: a butt weld is saved with one where none was.
fn typed(s: &WeldSettings) -> Option<f64> {
    let own = s.size.get("h").copied().filter(|h| s.weld_type != "butt" || *h != FACE_HEIGHT);
    own.or_else(|| s.size.get("c").copied().filter(|_| s.weld_type == "edge"))
}

/// Whether `s` asks for a weld this lays, `up` the seam too or in the corner alone.
pub(super) fn takes(s: &WeldSettings, up: bool) -> bool {
    in_one(s) && !in_lengths(s) && (!shaped(s) || (up && s.weld_type != "butt"))
}

/// How the walls' ends stand off the seam.
struct Gap {
    /// Where the higher bend ends, and how much more a millimetre higher, as a share.
    joins: f64,
    wider: f64,
    /// The widest.
    most: f64,
    /// How high the lower rim lies.
    top: f64,
    /// Whether both walls' ends start where their bends end.
    whole: bool,
    /// Whether it stays open from the foot to the rim.
    open: bool,
}

/// A face, the place of its section's sharp corner, and how far over the sheets metal is laid on for it.
struct Face {
    bead: SeamBead,
    corner: f64,
    over: f64,
}

/// The surface body of a spline face.
fn sheet_of(face: LeanSurface) -> Option<Body> {
    solidcraft_kernel::nurbs_sheet(&NurbsSurface::from_homogeneous(face.degree, face.knots, face.net).ok()?).ok()
}

/// The solid between the faces of `room`, its two flat ends sewn on.
fn solid(room: LeanRoom) -> Option<Body> {
    sewn(room.sides.into_iter().map(sheet_of).collect::<Option<_>>()?, &room.ends)
}

/// The solid between `sheets` and the flat faces in `outlines`.
fn sewn(mut sheets: Vec<Body>, outlines: &[Vec<P3>]) -> Option<Body> {
    for outline in outlines {
        let next = outline.iter().cycle().skip(1);
        let lines: Vec<ProfileCurve> = outline.iter().zip(next).map(|(&start, &end)| ProfileCurve::Line { start, end }).collect();
        sheets.push(profiles::planar_faces(&lines).ok()?);
    }
    let made = solidcraft_kernel::stitch(&sheets.iter().collect::<Vec<_>>(), 0.0).ok()?;
    (made.open_edge_count().ok() == Some(0)).then_some(made)
}

/// `body` where it is one closed body.
fn sound(body: Body) -> Option<Body> {
    (body.open_edge_count().ok() == Some(0) && body.lumps().is_ok_and(|l| l.len() == 1)).then_some(body)
}

impl Lean<'_> {
    fn seam(&self) -> Option<LeanSeam> {
        let [p, q] = &self.bends;
        let foot = vadd(bowed::crossing_of(p), vscale(p.down, p.arm.radii[1]));
        let wall = |c: &Carried| LeanWall { out: vscale(c.along, -1.0), along: c.arm.w, radius: c.arm.radii[1], turn: c.turn };
        LeanSeam::new(foot, vscale(p.down, -1.0), [wall(p), wall(q)])
    }

    /// How the walls stand to each other square to the seam.
    pub(super) fn plan(&self) -> Option<Plan> {
        self.seam().map(|seam| seam.plan())
    }

    /// This corner between only the layer of its sheets that `arms`, its bends', are thinned to.
    fn thinned<'b>(&self, arms: &'b [Arm; 2]) -> Lean<'b> {
        let carried = |k: usize| {
            let c = &self.bends[k];
            Carried { arm: &arms[k], down: c.down, along: c.along, turn: c.turn, start: c.start, crossing: c.crossing, base: c.base, wall: c.wall }
        };
        let end = |k: usize| End { face: self.ends[k].face, stands: self.ends[k].stands, top: self.ends[k].top, square: self.ends[k].square };
        Lean {
            bends: [carried(0), carried(1)],
            ends: [end(0), end(1)],
            up: self.up,
            corner: self.corner,
            under: self.under + self.bends[0].arm.radii[1] - arms[0].radii[1],
        }
    }

    /// How thick the sheets, or that layer of them, are.
    fn sheet(&self) -> f64 {
        let [r, big] = self.bends[0].arm.radii;
        big - r
    }

    /// Read off the outer edges of both walls' ends. The nearer end counts, from end to end of the seam: the other wall is made up flush.
    fn gap(&self, body: &Body, seam: &LeanSeam) -> Option<Gap> {
        let sides = base_of(self.bends[0].arm, self.bends[1].arm)?;
        let edges = body.edge_faces_and_points();
        let line = |k: usize| {
            let (arm, face) = (self.bends[k].arm, self.ends[k].face);
            let out = arm.sides[1 - sides[k]].out;
            let on = |at: &P3| (dot(vsub(*at, arm.origin), out) - arm.radii[1] - self.under).abs() < SAME;
            // (the ends are square to the sheet: under its outside they stand as far along the wall)
            let place = |at: P3| seam.stands(k, vsub(at, vscale(out, self.under)));
            let mut on: Vec<[f64; 2]> = points_of(&edges, &[face]).into_iter().filter(on).map(place).collect();
            on.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let ([low, near], [top, far]) = (*on.first()?, *on.last()?);
            let whole = seam.up_the_wall(k, low) < TOUCH;
            (top - low > SAME).then_some((move |z: f64| near + (far - near) * (z - low) / (top - low), top, whole))
        };
        let ((one, rim_p, whole_p), (two, rim_q, whole_q)) = (line(0)?, line(1)?);
        let (joins, top) = (seam.joins(), rim_p.min(rim_q));
        let [foot, at_joins, rim] = [0.0, joins, top].map(|z| one(z).min(two(z)));
        let open = [foot, at_joins, rim].iter().all(|gap| *gap > 0.1 * at_joins.max(rim));
        let wider = (rim / at_joins - 1.0) / (top - joins);
        (top > joins + SAME).then(|| Gap { joins: at_joins, wider, most: at_joins.max(rim), top, whole: whole_p && whole_q, open })
    }

    /// Longer than all of it, the walls carried on as far as `rims`.
    fn far(&self, rims: [f64; 2]) -> f64 {
        let [p, q] = &self.bends;
        let size = |c: &Carried, rim: f64| 4.0 * c.arm.radii[1] + c.base + c.wall.max(rim) + (c.crossing - c.start).abs();
        2.0 * (size(p, rims[0]) + size(q, rims[1])) / Plan::between(p.arm.w, q.arm.w).sin.max(SAME)
    }

    /// Both sheets carried on flush over the corner, each wall as far up as `rims`, less the part. The rims of walls that lean out run on
    /// till they meet: neither sheet lies over the other wall's.
    fn flush(&self, body: &Body, rims: [f64; 2]) -> Option<Body> {
        let edges = body.edge_faces_and_points();
        let tall = |k: usize| {
            let (c, face) = (&self.bends[k], self.ends[k].face);
            // (a wall can end farther back than its bend)
            let back = points_of(&edges, &[face]).iter().map(|&at| dot(at, c.arm.w)).fold(c.start, f64::min) - self.sheet();
            Carried { arm: c.arm, down: c.down, along: c.along, turn: c.turn, start: back, crossing: c.crossing, base: c.base, wall: rims[k] }
        };
        let bends = [tall(0), tall(1)];
        let [p, q] = &bends;
        let far = self.far(rims);
        let limit = |c: &Carried| within(c, c.arm.radii[1], far, ended(&bends, c, Turned::In));
        let limits = [limit(p)?, limit(q)?];
        missing_of(&joined(&bends, Turned::In, far, &limits)?, body, &[p.arm, q.arm])
    }

    /// The way up the wall `k`, and the point `up` along it from its bend's axis at the corner.
    fn stop(&self, k: usize, up: f64) -> (P3, P3) {
        let c = &self.bends[k];
        let way = vsub(vscale(c.down, -c.turn.det_sin()), vscale(c.along, c.turn.det_cos()));
        (way, vadd(bowed::crossing_of(c), vscale(way, up)))
    }

    /// What of `body` lies under the planes across both walls `up` from where their bends end, or `past` them. Walls that lean out meet
    /// under both, walls that lean in under either one.
    fn clip(&self, body: &Body, (up, far): ([f64; 2], f64), past: bool) -> Option<Body> {
        let square = [[-far, -far], [far, -far], [far, far], [-far, far]];
        let deep = if past { [-far, 0.0] } else { [0.0, far] };
        let room = |k: usize| {
            let (way, at) = self.stop(k, up[k]);
            let w = self.bends[k].arm.w;
            bowed::prism(at, [w, cross(w, way), way], &square, deep)
        };
        let ((one, at), (other, to)) = (self.stop(0, up[0]), self.stop(1, up[1]));
        let first = room(0)?;
        if dot(one, other) > 1.0 - ALIKE && dot(vsub(at, to), one).abs() < SAME {
            return op(body, &first, BoolOp::Cut);
        }
        let lean_in = self.bends[0].turn + self.bends[1].turn > std::f64::consts::PI + ALIKE;
        if past == lean_in {
            return op(&op(body, &first, BoolOp::Cut)?, &room(1)?, BoolOp::Cut);
        }
        op(body, &op(&first, &room(1)?, BoolOp::Intersect)?, BoolOp::Cut)
    }

    /// `room` as far as this weld goes, clear of the part.
    fn fitted(&self, room: &Body, body: &Body, (feet, rims): ([f64; 2], [f64; 2])) -> Option<Body> {
        let far = self.far(rims);
        let room = self.clip(room, (if self.up { rims } else { feet }, far), false)?;
        let room = if self.corner { room } else { self.clip(&room, (feet, far), true)? };
        op(&room, body, BoolOp::Cut)
    }

    /// The metal that lays the inside flat between the walls' inner edges, straight on into the base at its foot. `None` where they
    /// (nearly) meet, or the bends are sharp inside. It starts `sunk` under those edges.
    fn flat_inside(&self, body: &Body, to: ([f64; 2], [f64; 2]), sunk: f64) -> Option<Body> {
        if self.bends.iter().any(|c| c.arm.radii[0] < SAME) {
            return None;
        }
        let arms = [0, 1].map(|k| self.bends[k].arm.thinned(relief::Layer::Inner(0.0)));
        let on = self.thinned(&arms);
        let seam = on.seam()?;
        let gap = on.gap(body, &seam)?;
        if gap.joins <= OPEN || !(gap.open || gap.wider < 0.0) {
            return self.fitted(&Self::wedge(&seam, &gap, self.sheet())?, body, to);
        }
        let (sheet, grows) = (self.sheet(), (gap.most / gap.joins).max(1.0));
        // (a little into the walls past their edges and into the metal of the corner, for clean cuts)
        let (past, deep) = ((0.5 * sheet).min(0.5 * gap.joins) / grows, 0.5 * sheet / grows);
        let corner = 2.0 * gap.most + sheet;
        let toe = corner - gap.joins;
        let outline = [[toe - past + sunk, corner + past], [corner + deep; 2], [corner + past, toe - past + sunk]];
        let mut above = gap.top + 2.0 * sheet + gap.most;
        if gap.wider < 0.0 {
            // (no farther than to where the edges meet)
            above = above.min(seam.joins() + (1.0 - MEET / gap.joins) / -gap.wider);
        }
        let room = seam.room(&outline, corner, gap.wider, [0.0, STRAIGHT], above);
        self.fitted(&solid(room)?, body, to)
    }

    /// The metal that lays the inside flat where the inner edges run apart up the walls from (nearly) nothing, `gap` between them along
    /// `seam`: with flat sides, from where they stand [`MEET`] apart, straight on down into the metal round the bends. `None` where they stay
    /// nearer than a flat is laid.
    fn wedge(seam: &LeanSeam, gap: &Gap, sheet: f64) -> Option<Body> {
        let (up, grows) = (gap.top - seam.joins(), gap.most - gap.joins);
        if gap.most <= OPEN || grows < SAME {
            return None;
        }
        let wide = |over: f64| gap.joins + grows / up * over;
        let (low, high) = (((MEET - gap.joins) * up / grows).max(-seam.joins()), up + 2.0 * sheet + gap.most);
        // (a little into the walls and into the metal of the corner, as round the bends)
        let deep = 0.5 * sheet / wide(high);
        let past = deep.min(0.5);
        let outline = [[-1.0 - past, past], [deep; 2], [past, -1.0 - past]];
        let [[a, b, c], [d, e, f]] = [low, high].map(|over| seam.slice(outline, over, wide(over)));
        sewn(Vec::new(), &[vec![a, b, c], vec![d, e, f], vec![a, b, e, d], vec![b, c, f, e], vec![c, a, d, f]])
    }

    /// The section's face that `s` asks for between walls' ends `gap` off the seam, over an inside laid `flat` or sharp; `low`: in the sheets'
    /// inner layer alone.
    fn face(&self, s: &WeldSettings, plan: Plan, gap: &Gap, [flat, low]: [bool; 2], told: &mut Vec<WeldNotice>) -> Option<Face> {
        let (sheet, [middle, across], ends) = (self.sheet(), plan.stretch(), gap.joins);
        let (edge, butt) = (s.weld_type == "edge", s.weld_type == "butt");
        let hollow = !s.blend_toes && s.face == "concave";
        let raised = s.blend_toes || s.face == "convex";
        // how far back from the sharp corner the toes lie: where the walls end, or on the sheets, no farther than round the bends the face
        // still looks out of the corner
        let farthest = 1.5 * self.bends.iter().map(|c| c.arm.radii[1]).fold(f64::INFINITY, f64::min) / plan.sin;
        let wide = s.size.get("w").copied().filter(|_| edge);
        let reach = match wide {
            Some(asked) if raised => asked / across / std::f64::consts::SQRT_2,
            _ if s.blend_toes && !low => ends + s.overlap.unwrap_or(TOES[0] * sheet).max(0.0),
            _ => ends,
        };
        let reach = reach.min(farthest).max(ends);
        let corner = gap.most * (1.0 + reach / ends) + sheet / plan.sin;
        let toe = corner - reach;
        if let Some(asked) = wide {
            let spans = width(corner, toe) * across;
            if asked > spans + SAME {
                told.push(WeldNotice::Edge(EdgeNotice::Wider { asked, spans }));
            } else if asked < spans - SAME {
                told.push(WeldNotice::Curved(format!(
                    "The weld is asked {asked:.2} mm wide, but the walls' ends stand {spans:.2} mm apart round the corner: it is as wide as that."
                )));
            }
        }
        // what a dip may take where the gap is as at the bends, and where it is widest: over a sharp inside none is left there when even a flat
        // face runs into the inside corner
        let deep = |gap: f64| {
            let along = deepest(corner, corner - gap, f64::NEG_INFINITY, 0.0) * middle;
            let over = if flat {
                sheet * across / std::f64::consts::SQRT_2 - FLUSH_MARK
            } else {
                deepest(corner, corner - gap, corner - sheet / plan.sin, FLUSH_MARK / middle) * middle
            };
            along.min(over)
        };
        let most = deep(gap.joins).min(deep(gap.most) * gap.joins / gap.most).min(sheet - FLUSH_MARK);
        if most <= 0.0 {
            return None;
        }
        let plain = |face: SeamFace| Some(Face { bead: SeamBead { skin: corner - SUNK, toe, face }, corner, over: 0.0 });
        if low && raised {
            if s.blend_toes {
                told.push(WeldNotice::Curved(SHARP_TOES.to_owned()));
            }
            let (asked, most) = (s.size.get("h").copied().unwrap_or(FACE_HEIGHT), LOW_CROWN * middle * highest_crown(corner, toe));
            if asked > most + SAME {
                told.push(WeldNotice::FaceHeightReduced { asked, height: most });
            }
            return plain(SeamFace::Crown(asked.min(most) / middle));
        }
        if hollow {
            let own = if edge { proposed_height(width(corner, toe) * across).min(most) } else { FACE_HEIGHT };
            // (from the root a height is a height, the one every butt weld starts with too)
            let asked = if low { s.size.get("h").copied() } else { typed(s) }.unwrap_or(own);
            if asked > most + SAME {
                told.push(WeldNotice::FaceDepthReduced { asked, depth: most });
            }
            return plain(SeamFace::Hollow(asked.min(most) / middle));
        }
        if !raised {
            return plain(SeamFace::Hollow(0.0));
        }
        if butt && s.size.contains_key("h") && typed(s).is_none() {
            told.push(WeldNotice::Curved(ROUNDED.to_owned()));
        }
        let high = typed(s).map(|high| {
            let mut asked = s.clone();
            asked.size.insert("h".to_owned(), high);
            let (face, notices) = relief::fitted_to(&asked, sheet, highest_rise(corner, corner - ends) * across);
            told.extend(notices);
            face.map_or(0.0, |face| bowed::rise_of(face).0.abs()) / middle
        });
        // (over the sheets a face has a blended one's toes)
        if s.blend_toes || reach > ends + SAME {
            let bead = SeamBead::toed([corner, toe], corner - ends, [TOES[1] * sheet, TOES[2], TOES[3] * sheet], high);
            return Some(Face { bead, corner, over: reach });
        }
        let round = sheet / 2.0;
        let toe = toe - LEAVES * round;
        let toes = [round, LEAVES, LEAVES_SUNK * round];
        Some(match high {
            Some(_) => Face { bead: SeamBead::toed([corner, toe], corner - ends, toes, high), corner, over: corner - toe },
            None => {
                let face = SeamFace::Toed { hollow: round, turn: LEAVES, sunk: -LEAVES_OVER * round };
                Face { bead: SeamBead { skin: corner, toe, face }, corner, over: 0.0 }
            }
        })
    }

    /// The weld `s` in this corner, and on up the seam where that is picked; `fill` fills the corner alone, flush. `None` where it is not one
    /// this lays, or the kernel does not cut it.
    pub(super) fn laid(&self, s: &WeldSettings, on: (&[(&str, &Body)], usize), fill: impl Fn() -> Option<BuiltWeld>) -> Option<BuiltWeld> {
        if !takes(s, self.up) {
            return None;
        }
        let (sheet, plan, mut told) = (self.sheet(), self.plan()?, Vec::new());
        let depth = relief::depth_asked(s).map(|deep| [deep, plan.from_root(deep)]);
        if let Some(from_root) = depth.filter(|_| self.up) {
            // (what of it lies on which side; the corner's own fill tells it, clicked alone)
            told = relief::from_root(&WeldSettings { face: "flat".into(), blend_toes: false, ..s.clone() }, sheet, from_root).1;
        }
        let layer = depth.map(|[_, thick]| thick).filter(|thick| *thick < sheet - 1e-3);
        let arms = [0, 1].map(|k| self.bends[k].arm.thinned(layer.map_or(relief::Layer::Whole, relief::Layer::Inner)));
        self.thinned(&arms).cut(s, on, (fill, layer.is_some()), told)
    }

    /// [`Self::laid`] between the outsides of these bends, all of the sheets or their inner layer (`low`).
    fn cut(
        &self,
        s: &WeldSettings,
        (parts, part): (&[(&str, &Body)], usize),
        (fill, low): (impl Fn() -> Option<BuiltWeld>, bool),
        mut told: Vec<WeldNotice>,
    ) -> Option<BuiltWeld> {
        let body = parts.get(part)?.1;
        let seam = self.seam()?;
        // (a gap that closes before the rim or the foot is no one seam)
        let gap = self.gap(body, &seam).filter(|gap| gap.open)?;
        // (a wall cut away over its bend: the seam starts farther up)
        if !self.corner && !gap.whole {
            return None;
        }
        let (plan, sheet) = (seam.plan(), self.sheet());
        let feet = [0, 1].map(|k| self.bends[k].wall);
        let rims = [0, 1].map(|k| seam.up_the_wall(k, gap.top));
        let mut flush = if self.up {
            self.flush(body, rims)?
        } else {
            let fill = fill()?;
            told.extend(fill.notices);
            let [one] = <[Body; 1]>::try_from(fill.bodies).ok()?;
            one
        };
        if self.corner {
            // cut off level a hair up from where the bends start, between them, so that the face runs out of it below
            let [p, q] = &self.bends;
            let level = Plan::between(p.arm.w, q.arm.w);
            let wide = p.arm.radii[1].min(q.arm.radii[1]);
            let foot = vadd(bowed::crossing_of(p), vscale(p.down, p.arm.radii[1]));
            let square = [[0.0, 0.0], [wide, 0.0], [wide, wide], [0.0, wide]].map(|at| level.on(at));
            let axes = [p.arm.w, vscale(p.along, -1.0), vscale(p.down, -1.0)];
            flush = op(&flush, &bowed::prism(foot, axes, &square, [-wide, FOOT])?, BoolOp::Cut)?;
        } else {
            flush = self.clip(&flush, (feet, self.far(rims)), true)?;
        }
        // (off the seam both ways, the walls' inner edges)
        let inside = gap.most - sheet * (1.0 + plan.cos) / plan.sin;
        let flat = |sunk: f64| self.flat_inside(body, (feet, rims), sunk).and_then(|flat| sound(op(&flush, &flat, BoolOp::Union)?));
        // (it can start in the very edge of a bend's end, all the way round: where the kernel does not cut that, a hair into the end)
        let flat = flat(0.0).or_else(|| flat(SUNK));
        if flat.is_none() && inside > OPEN {
            told.push(WeldNotice::Curved(SHARP.to_owned()));
        }
        let Face { bead, corner, over } = self.face(s, plan, &gap, [flat.is_some(), low], &mut told)?;
        let mut stock = flat.unwrap_or(flush);
        let above = gap.top + 2.0 * sheet + gap.most;
        if over > 0.0 {
            // from a little inside both sheets' outsides as far out as the face can go, its sides at the toes
            let deep = 0.5 * sheet.min(gap.joins) / (gap.most / gap.joins).max(1.0);
            let ([toe, under], out) = ([bead.toe, corner - deep], corner + over);
            let band = [[toe, under], [toe, out], [out; 2], [out, toe], [under, toe], [under; 2]];
            let band = solid(seam.room(&band, corner, gap.wider, [FOOT, 0.0], above))?;
            stock = sound(op(&stock, &self.fitted(&band, body, (feet, rims))?, BoolOp::Union)?)?;
        }

        let sheet_face = sheet_of(seam.surface(&bead, corner, gap.wider, above))?;
        // (the metal ends square to the sheets where the bends do: low round them a point just over the face is well inside)
        let high = if self.corner { 0.3 * seam.joins() } else { f64::midpoint(seam.joins(), gap.top) };
        let off_it = seam.over(&bead, corner, gap.wider, [high, over]);
        let pieces = solidcraft_kernel::split_body_by_sheet_where_it_cuts(&stock, &sheet_face, 0).ok()??;
        let (off, mut kept): (Vec<Body>, Vec<Body>) = pieces.into_iter().partition(|piece| piece.contains(off_it.into()));
        let whole = if off.len() == 1 && kept.len() == 1 { sound(kept.pop()?)? } else { return None };
        let whole = if shaped(s) { self.ended(s, parts, (&seam, gap.top), [feet, rims], whole, &mut told) } else { whole };

        if self.up {
            told.extend(Seam::gap_over(s, inside * plan.sin, sheet + self.under));
            // (From/To and lengths run down the seam and on round the bends)
            let points = if self.corner {
                seam.course(&bead, corner, gap.wider, gap.top)
            } else {
                seam.straight_course(&bead, corner, gap.wider, gap.top)
            };
            told.push(WeldNotice::PathLength { length: points.last().map_or(0.0, |last| last.0) });
            told.push(WeldNotice::PathCourse { points });
        }
        Some(laid_in(s, parts, part, whole, told))
    }

    /// `whole` with the ends that `s` asks for, at the walls' rims and, without the corner, where the seam starts: tapered or rounded over all of
    /// its depth from the point of the end where the seam is shortest. `levels`: how far up the walls it starts and stops.
    fn ended(
        &self,
        s: &WeldSettings,
        parts: &[(&str, &Body)],
        (seam, top): (&LeanSeam, f64),
        levels: [[f64; 2]; 2],
        whole: Body,
        told: &mut Vec<WeldNotice>,
    ) -> Body {
        if let Some(made) = self.ends_cut(s, parts, (seam, top), levels, &whole) {
            if self.corner {
                told.push(ends_told(&whole, &made));
            }
            return made;
        }
        told.push(WeldNotice::Curved(SQUARE_ENDS.to_owned()));
        whole
    }

    fn ends_cut(
        &self,
        s: &WeldSettings,
        parts: &[(&str, &Body)],
        (seam, top): (&LeanSeam, f64),
        levels: [[f64; 2]; 2],
        whole: &Body,
    ) -> Option<Body> {
        let [way, out] = seam.ways()?;
        let points: Vec<P3> = whole.edge_faces_and_points().iter().flat_map(|(_, ps)| ps.iter().map(|&p| arr(p))).collect();
        let range = |on: &[P3], way: P3| {
            let ts = on.iter().map(|p| dot(*p, way));
            [ts.clone().fold(f64::INFINITY, f64::min), ts.fold(f64::NEG_INFINITY, f64::max)]
        };
        // each end: its innermost point where the seam is shortest, and how deep the weld is there
        let end = |up: [f64; 2], last: bool| {
            let stops = [self.stop(0, up[0]), self.stop(1, up[1])];
            let on: Vec<P3> = points.iter().copied().filter(|p| stops.iter().any(|&(way, at)| dot(vsub(*p, at), way).abs() < 10.0 * SAME)).collect();
            let first = *on.first()?;
            let ([low, high], [near, far]) = (range(&on, out), range(&on, way));
            let along = if last { near } else { far };
            Some((vadd(vadd(first, vscale(out, low - dot(first, out))), vscale(way, along - dot(first, way))), high - low))
        };
        let long = seam.up_the_seam(top);
        let (rim, deep) = end(levels[1], true)?;
        let foot = if self.corner { (vsub(rim, vscale(way, long)), 0.0) } else { end(levels[0], false)? };
        let at = [foot.0, rim];
        let shapes = end_shapes(s).map(edge_end_of);
        // (which end is the start matters only where the two differ)
        let from_rim = shapes[0] != shapes[1]
            && lengths::starts_at(s, parts, at).is_some_and(|p| {
                let off = at.map(|end| dot(vsub(p, end), vsub(p, end)));
                off[1] < off[0]
            });
        let [low, high] = if from_rim { [shapes[1], shapes[0]] } else { shapes };
        let cuts = [(if self.corner { EdgeEnd::Square } else { low }, foot, vscale(way, -1.0)), (high, (rim, deep), way)];
        let cuts = cuts.into_iter().filter(|(shape, ..)| *shape != EdgeEnd::Square);
        if cuts.clone().map(|(_, (_, deep), _)| deep).sum::<f64>() > dot(vsub(rim, foot.0), way) {
            return None;
        }
        let mut made = whole.clone();
        for (shape, (at, deep), to) in cuts {
            let across = cross(out, to);
            let [from, until] = range(&points, across).map(|t| t - dot(at, across));
            let tool = end_tool(shape, [deep, deep], [at, to, across, out], [from, until], deep + long).ok()?;
            made = op(&made, &tool, BoolOp::Cut)?;
        }
        sound(made)
    }
}
