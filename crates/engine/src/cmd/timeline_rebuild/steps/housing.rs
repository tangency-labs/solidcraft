//! Drafts, shells and ribs of a body read as features (#46294): how a draft is undone and a cavity
//! closed, each only where the same feature makes the body's faces again, and how the steps are
//! written.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::blank;
use cad_geom::hollow::Hollow;
use cad_geom::leaning::Leaning;
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::ribs::{Gusset, Ribs, Room, Runs, Wall};
use cad_geom::shell::Shell;
use cad_geom::turned::{Shape, Tolerance};
use cad_geom::vec_geom::Vec3Geom;
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::{Body, BoolOp};

use super::super::play::gauge;
use super::super::{EXACT, shell_of, xyz};
use super::{Level, Peel, Piece, Sheet, Taken, Writer, create, plain, rounding};
use crate::schema::timeline_rebuild::{DimensionKind, NeutralFace, PlanMeasure, PlanPlace, PlanStep, StepKind};

/// Walls that lean, and the end they are turned upright at.
#[derive(Clone)]
pub(super) struct Drafted {
    pub walls: Leaning,
    /// Which of its ends.
    end: usize,
    /// Its flat face.
    neutral: usize,
    /// The faces it could be, this one among them, and how far from where the walls start.
    neutrals: Vec<(usize, f64)>,
    /// A point of each wall once it is upright.
    at: Vec<Vec3>,
}

/// A cavity with walls of one thickness.
pub(super) struct Hollowed {
    pub hollow: Hollow,
    /// A point of each face it is open at once it is closed.
    pub at: Vec<Vec3>,
}

fn stays_same(a: &Shell, b: &Shell, tol: &Tolerance) -> bool {
    a.unlike(b, tol).iter().all(Vec::is_empty)
}

/// `shell` of `body` after a feature that keeps every face: for each the one it was.
fn kept_faces(body: &Body, count: usize) -> Option<Vec<usize>> {
    let history = body.history()?;
    let from = |origins: &[FaceOrigin]| {
        origins.iter().find_map(|o| match o {
            FaceOrigin::Face { face, .. } => Some(*face),
            _ => None,
        })
    };
    let of: Vec<usize> = history.faces.iter().map(|f| from(&f.origins)).collect::<Option<_>>()?;
    (of.iter().collect::<BTreeSet<_>>().len() == count).then_some(of)
}

impl Peel<'_> {
    /// `walls` with the end that was chosen for them, or that they were meant at.
    pub(super) fn drafted(&self, walls: Leaning) -> Option<Drafted> {
        let own = self.all(&walls.faces);
        let chosen = self.asked.choices.neutral.iter().flatten().find(|c| own.contains(&c.face)).and_then(|c| {
            let is = |e: &Option<usize>| e.and_then(|e| self.of.get(e)).is_some_and(|of| of.contains(&c.at));
            walls.ends.iter().position(is)
        });
        let end = chosen.or_else(|| walls.meant(&self.shell, rounding(&self.tol), &self.tol))?;
        let neutral = walls.ends.get(end).copied().flatten()?;
        let high = |at: f64| at - walls.at[0];
        let neutrals = walls.ends.iter().zip(walls.at).filter_map(|(f, at)| Some(((*f)?, high(at)))).collect();
        Some(Drafted { walls, end, neutral, neutrals, at: Vec::new() })
    }

    /// Turns the walls of `d`, the shell's `own` and the source's `faces`, upright.
    pub(super) fn upright(&mut self, d: &Drafted, own: &[usize], faces: &[usize]) -> Result<(), String> {
        let (pull, angle) = (d.walls.pull, d.walls.angle);
        let plane = d.walls.plane(d.end).ok_or("it has no such end")?;
        let lean =
            |body: &Body, faces: &[usize], angle: f64| solidcraft_kernel::draft_faces(body, faces, &plane, pull, angle).map_err(|e| e.to_string());
        let count = self.shell.faces.len();
        // For each face of the upright one those it was: several where a wall was in pieces.
        let (straight, mut shell, was) = match lean(&self.body, own, -angle) {
            Ok(straight) => {
                let shell = shell_of(&straight, self.cmd)?;
                if shell.faces.len() != count {
                    return Err("the faces beside them do not go on to upright ones".into());
                }
                let was = kept_faces(&straight, count).unwrap_or_else(|| (0..count).collect());
                (straight, shell, was.into_iter().map(|f| vec![f]).collect::<Vec<_>>())
            }
            // Of a blank with nothing else to it, what its outline is the end of.
            Err(why) => {
                let (on, region) = d.walls.outline(&self.shell, d.end, &self.tol).ok_or_else(|| why.clone())?;
                let high = d.walls.at[1] - d.walls.at[0];
                let (from, to) = if d.end == 0 { (0.0, high) } else { (-high, 0.0) };
                let made = solidcraft_kernel::extrude(&on, &[region], from, to).map_err(|e| e.to_string())?;
                let straight = made.into_iter().next().ok_or_else(|| why.clone())?;
                let shell = shell_of(&straight, self.cmd)?;
                let was = d.walls.came_from(&self.shell, d.end, &shell, &self.tol).ok_or(why)?;
                (straight, shell, was)
            }
        };
        let walls: Vec<usize> = (0..shell.faces.len()).filter(|g| was.get(*g).is_some_and(|of| of.iter().any(|f| own.contains(f)))).collect();
        shell.straighten(&walls, pull, &self.tol);
        // The same draft leads back to what is there.
        let again = lean(&straight, &walls, angle).and_then(|b| shell_of(&b, self.cmd))?;
        if !stays_same(&again, &self.shell, &self.tol) {
            return Err("one draft does not make these walls again".into());
        }
        let at = walls.iter().map(|g| shell.inside(*g)).collect::<Option<_>>();
        let of: Vec<Vec<usize>> = was.iter().map(|of| self.all(of)).collect();
        let first = |f: usize| self.first(f);
        let mut leaning = d.walls.clone();
        // A piece that closing something else left is none of the body's.
        leaning.faces.retain(|f| first(*f).is_some());
        let leaning = leaning.renumbered(&first).zip(first(d.neutral)).zip(at);
        let ((walls, neutral), at) = leaning.ok_or("a face beside it is none of the body's")?;
        let d = Drafted { walls, end: d.end, neutral, neutrals: d.neutrals.iter().filter_map(|(f, at)| Some((first(*f)?, *at))).collect(), at };
        let mut stage = self.now().clone();
        for (g, own) in of.iter().enumerate() {
            let Some((face, mut loops)) = shell.faces.get(g).cloned().zip(shell.loops.get(g).cloned()) else { continue };
            for s in loops.iter_mut().flatten() {
                s.beside = s.beside.and_then(|n| of.get(n)?.first().copied());
            }
            for &f in own {
                if let (Some(to), Some(edges)) = (stage.faces.get_mut(f), stage.loops.get_mut(f)) {
                    (*to, *edges) = (face.clone(), loops.clone());
                }
            }
        }
        self.taken.push(Taken { piece: Piece::Draft(Box::new(d)), faces: faces.to_vec(), stage: self.stages.len() - 1 });
        self.stages.push(stage);
        (self.body, self.shell, self.of) = (straight, shell, of);
        self.refused.clear();
        Ok(())
    }

    /// The body without what fills `rooms`.
    pub(super) fn without_rooms(&self, rooms: &[Room]) -> Result<Body, String> {
        let nothing = || "nothing would be left of it".to_string();
        let mut body = self.body.clone();
        for room in rooms {
            let solid = |on: &Plane, outline: &Loop2, [from, to]: [f64; 2]| -> Result<Body, String> {
                let region = Region2 { outer: outline.clone(), holes: Vec::new() };
                let made = solidcraft_kernel::extrude(on, &[region], from, to).map_err(|e| e.to_string())?;
                made.into_iter().next().ok_or_else(nothing)
            };
            let mut wall = solid(&room.plane, &room.outline, [-room.half, room.half])?;
            if let Some((on, outline, long)) = &room.along {
                let leaning = solid(on, outline, [0.0, *long])?;
                wall = solidcraft_kernel::boolean(&wall, &leaning, BoolOp::Intersect).map_err(|e| e.to_string())?.ok_or_else(nothing)?;
            }
            for (foot, up, radius) in &room.without {
                let round = solidcraft_kernel::cylinder(*foot, *up, *radius, up.len()).map_err(|e| e.to_string())?;
                wall = solidcraft_kernel::boolean(&wall, &round, BoolOp::Cut).map_err(|e| e.to_string())?.ok_or_else(nothing)?;
            }
            body = solidcraft_kernel::boolean(&body, &wall, BoolOp::Cut).map_err(|e| e.to_string())?.ok_or_else(nothing)?;
        }
        Ok(body)
    }

    /// The body without the walls `r`, whose faces are its `own` and the source's `faces`: without
    /// what is in their `rooms` where they go on into something else, or cross and nothing else of it
    /// changes with that, and otherwise with the faces beside them closed.
    pub(super) fn without_ribs(&self, r: &Ribs, rooms: Option<&[Room]>, own: &[usize], faces: &[usize]) -> Result<Body, String> {
        let cut = || self.without_rooms(rooms.ok_or("its foot or its ends are not simple enough")?);
        if r.flush {
            return cut();
        }
        // What was fitted to a mesh is not as near to its neighbours as a cut wants.
        let exact = self.tol.angle <= EXACT.angle;
        let clean = || cut().ok().filter(|b| shell_of(b, self.cmd).is_ok_and(|s| self.holds(&s, faces).is_some()));
        if let Some(body) = (exact && r.walls.len() > 1).then(clean).flatten() {
            return Ok(body);
        }
        solidcraft_kernel::delete_faces(&self.body, own)
            .or_else(|e| (exact && r.walls.len() < 2).then(clean).flatten().ok_or(e))
            .map_err(|e| e.to_string())
    }

    /// Whether hollowing `closed`, with the faces `shell`, makes the cavity `h` again; a point on
    /// each face it is open at.
    pub(super) fn hollowed(&self, closed: &Body, shell: &Shell, h: &Hollow) -> Result<Vec<Vec3>, String> {
        let point = |f: &usize| shell.holder(&self.shell, *f, &self.tol).and_then(|g| shell.inside(g));
        let at: Vec<Vec3> = h.open.iter().map(point).collect::<Option<_>>().ok_or("a face it is open at is not whole without it")?;
        let again = solidcraft_kernel::shell(closed, &at, h.thickness).map_err(|e| e.to_string())?;
        let again = shell_of(&again, self.cmd)?;
        if !stays_same(&again, &self.shell, &self.tol) {
            return Err("walls of one thickness do not make this cavity again".into());
        }
        Ok(at)
    }
}

/// What a dimension of walls that lean in the body measures there: as they are where they cross
/// the face that keeps their sizes.
pub(super) fn held_upright(source: &Shell, taken: &[Taken], measures: &mut BTreeMap<String, PlanMeasure>, tol: &Tolerance) {
    let mut at: BTreeMap<usize, usize> = BTreeMap::new();
    for t in taken {
        match &t.piece {
            Piece::Draft(d) => at.extend(t.faces.iter().map(|f| (*f, d.neutral))),
            Piece::Ribs(r) => at.extend(r.walls.iter().flat_map(|w| w.sides).map(|f| (f, r.top))),
            _ => {}
        }
    }
    for m in measures.values_mut() {
        let own = gauge(m);
        if source.measure(&own, tol).is_some() {
            continue;
        }
        let mut faces = own.faces();
        faces.sort_unstable();
        faces.dedup();
        let at: Vec<[usize; 2]> = faces.into_iter().filter_map(|f| Some([f, *at.get(&f)?])).collect();
        let upright = PlanMeasure::Upright { of: Box::new(m.clone()), at };
        if source.measure(&gauge(&upright), tol).is_some() {
            *m = upright;
        }
    }
}

/// `at` and then `more`, as one length.
fn sum(at: f64, says: Option<&str>, sign: char, more: &str) -> String {
    match says {
        Some(s) => format!("{s} {sign} {more}"),
        None if at == 0.0 && sign == '+' => more.to_owned(),
        None => format!("{} mm {sign} {more}", plain(at)),
    }
}

impl Writer<'_> {
    /// How far `to` on `faces`, square to `way`, is from the blank's origin; where nothing
    /// says so, by a dimension of its own.
    fn level_at(&mut self, id: &str, way: Vec3, at: f64, to: PlanPlace, faces: &[usize]) -> Level {
        let says = self.away(id, &format!("{id}_level"), DimensionKind::RibLevel, at, way, to, faces);
        let face = faces.first().copied().unwrap_or_default();
        Level { face, way: if at < 0.0 { way * -1.0 } else { way }, at: at.abs(), says }
    }

    /// How far `high` is from `low` along `way`, as the dimensions say it.
    fn height(&self, high: &Level, low: &Level, way: Vec3) -> String {
        let mut terms: Vec<(bool, String)> = Vec::new();
        for (l, adds) in [(high, true), (low, false)] {
            if l.at.abs() <= self.tol.length {
                continue;
            }
            let says = l.says.as_ref().map_or_else(|| format!("{} mm", plain(l.at)), |s| if s.contains(' ') { format!("({s})") } else { s.clone() });
            terms.push((adds == (blank::sense(l.way, way) > 0.0), says));
        }
        terms.sort_by_key(|(plus, _)| !plus);
        let mut text = String::new();
        for (plus, says) in terms {
            text = match (text.is_empty(), plus) {
                (true, true) => says,
                (true, false) => format!("0 mm - {says}"),
                (false, _) => format!("{text} {} {says}", if plus { '+' } else { '-' }),
            };
        }
        text
    }

    /// Walls made to lean again; `straight` is the body before.
    pub(super) fn draft(&mut self, d: &Drafted, straight: &Shell, faces: &[usize]) {
        let (id, n) = self.next("draft");
        let label = format!("Draft {n}");
        let pull = d.walls.pull;
        let level = self.level(d.neutral).unwrap_or_else(|| {
            let at = d.walls.at.get(d.end).copied().unwrap_or_default();
            Level { face: d.neutral, way: pull, at: at - self.frame.zero(pull), says: None }
        });
        let sheet = self.sheet(pull, level.way, level.at, level.says.as_deref());
        let wall = d.walls.faces.iter().copied().find(|f| matches!(straight.shape(*f), Shape::Plane { .. })).or(d.walls.faces.first().copied());
        let measure = wall.map(|face| PlanMeasure::Lean { face, on: d.neutral });
        let angle = self.dimension(&id, &id, DimensionKind::DraftAngle, d.walls.angle.to_degrees(), faces.to_vec(), measure);
        let points: Vec<[f64; 3]> = d.at.iter().map(|p| xyz(*p).map(plain)).collect();
        let params = json!({"name": label, "faces": points, "angle": angle, "neutral": sheet.plane, "pull": xyz(pull).map(plain), "body": self.body});
        let on: Vec<usize> = faces.iter().copied().chain([d.neutral]).collect();
        let step = self.step(id, label, StepKind::Draft, vec![("solid.draft".into(), params)], faces.to_vec(), &on);
        let mut neutrals: Vec<NeutralFace> = d.neutrals.iter().map(|(face, at)| NeutralFace { face: *face, at_mm: plain(*at) }).collect();
        let neutral = neutrals.iter().find(|n| n.face == d.neutral).cloned();
        if neutrals.len() < 2 {
            neutrals.clear();
        }
        self.out.steps.push(PlanStep { out: Some(xyz(pull).map(plain)), neutral, neutrals, ..step });
        self.leans.extend(faces);
    }

    /// A cavity hollowed out again.
    pub(super) fn shell(&mut self, h: &Hollowed, faces: &[usize]) {
        let (id, n) = self.next("shell");
        let label = format!("Shell {n}");
        let walls = &h.hollow.walls;
        // One that does not lean keeps its direction when a draft changes.
        let upright = walls.iter().find(|[_, outer]| !self.leans.contains(outer)).or(walls.first());
        let measure = upright.and_then(|&[inner, outer]| {
            let along = self.source.shape(outer).normal_at(Vec3::ZERO)?;
            Some(PlanMeasure::Between { from: PlanPlace::Face(inner), to: PlanPlace::Face(outer), along: xyz(along) })
        });
        let own = self.dimension(&id, &id, DimensionKind::ShellThickness, h.hollow.thickness, faces.to_vec(), measure);
        for &[inner, outer] in walls {
            let (Some(l), Some(out)) = (self.level(outer), self.source.shape(outer).normal_at(Vec3::ZERO)) else { continue };
            let back = -blank::sense(out, l.way);
            let says = sum(l.at, l.says.as_deref(), if back > 0.0 { '+' } else { '-' }, &own);
            self.levels.push(Level { face: inner, way: l.way, at: l.at + back * h.hollow.thickness, says: Some(says) });
        }
        self.shells.push((own.clone(), h.hollow.thickness, faces.to_vec()));
        let points: Vec<[f64; 3]> = h.at.iter().map(|p| xyz(*p).map(plain)).collect();
        let params = json!({"name": label, "faces": points, "thickness": own, "body": self.body});
        let on: Vec<usize> = h.hollow.outside.iter().chain(&h.hollow.open).copied().collect();
        let step = self.step(id, label, StepKind::Shell, vec![("solid.shell".into(), params)], faces.to_vec(), &on);
        self.out.steps.push(PlanStep { open: h.hollow.open.clone(), ..step });
    }

    /// How far along `way` a wall's line ends that is drawn on into what it runs to: with the
    /// blank's far side and the thickness of a shell's wall, where it ends in that.
    fn hidden(&self, at: f64, way: Vec3, sides: &[usize]) -> String {
        let far = self.across(way).filter(|l| at > 0.5 * l.at);
        let (from, into) = far.as_ref().map_or((None, at), |l| (l.says.as_deref(), l.at - at));
        let beside = self.source.beside(sides);
        let shell = self.shells.iter().find(|(_, t, faces)| into < 2.0 * t && beside.iter().any(|f| faces.contains(f)));
        let text = match shell {
            None => format!("{} mm", plain(into)),
            Some((id, t, _)) if (into - 0.5 * t).abs() <= self.tol.length => format!("{id} / 2"),
            Some((id, t, _)) => format!("{} mm + {id} / 2", plain(into - 0.5 * t)),
        };
        match (from, &far) {
            (Some(says), _) => format!("{says} - ({text})"),
            (None, Some(l)) => format!("{} mm - ({text})", plain(l.at)),
            (None, None) => text,
        }
    }

    /// Holds `entity` at `at` from the sketch's axis `axis` by `says`; on it where that is none.
    fn hold(line: bool, entity: &str, axis: &str, says: Option<String>) -> (String, Value) {
        match (says, line) {
            (Some(value), _) => ("sketch.dimension".into(), json!({"entities": [axis, entity], "value": value})),
            (None, true) => ("sketch.constraint.collinear".into(), json!({"a": entity, "b": axis})),
            (None, false) => ("sketch.constraint.coincident".into(), json!({"a": entity, "b": axis})),
        }
    }

    /// What holds the line `name` of one of `all` the walls.
    fn wall(&mut self, id: &str, name: &str, w: &Wall, all: &[(String, &Wall)], sheet: &Sheet) -> Vec<(String, Value)> {
        let [a, b] = w.line.map(|p| sheet.at.to_local(p));
        let mut out = Vec::new();
        // One that ends at another goes where that does.
        let met = [0, 1].map(|k| all.iter().find(|(n, o)| n != name && w.ends_at(k, o, self.tol.length)).map(|(n, _)| n.clone()));
        let runs = w.runs(&sheet.at, self.tol.length);
        let [at_a, at_b] = met;
        let ends = [(format!("{name}.start"), a, w.free[0], at_a), (format!("{name}.end"), b, w.free[1], at_b)];
        if runs == Runs::Askew {
            for (end, p, ..) in ends {
                for (axis, at) in [("y", p.x), ("x", p.y)] {
                    let says = (at.abs() > self.tol.length).then(|| format!("{} mm", plain(at.abs())));
                    out.push(Self::hold(false, &end, axis, says));
                }
            }
            return out;
        }
        let along_y = runs == Runs::AlongY;
        // The axis it runs along, how far it is from that, and the way to there.
        let (rule, beside, at, across, other, way) =
            if along_y { ("vertical", "y", a.x, sheet.at.x, "x", sheet.at.y) } else { ("horizontal", "x", a.y, sheet.at.y, "y", sheet.at.x) };
        let (own, kind) = if along_y { ("x", DimensionKind::RibX) } else { ("y", DimensionKind::RibY) };
        let says = self.away(id, &format!("{id}_{own}"), kind, at, across, PlanPlace::Midway(w.sides), &w.sides);
        if says.is_some() {
            out.push((format!("sketch.constraint.{rule}"), json!({"line": name})));
        }
        out.push(Self::hold(true, name, beside, says));
        for (end, p, free, met) in ends {
            if let Some(other) = met {
                out.push(Self::hold(false, &end, &other, None));
                continue;
            }
            let at = if along_y { p.y } else { p.x };
            let says = match free {
                Some(f) => self.away(id, &format!("{id}_end"), DimensionKind::RibEnd, at, way, PlanPlace::Face(f), &[f]),
                None if at > self.tol.length => Some(self.hidden(at, way, &w.sides)),
                None if at < -self.tol.length => Some(format!("{} mm", plain(-at))),
                None => None,
            };
            out.push(Self::hold(false, &end, other, says));
        }
        out
    }

    /// Thin walls with their tops at one height.
    pub(super) fn ribs(&mut self, r: &Ribs, faces: &[usize]) {
        let web = r.walls.len() > 1;
        let (sort, title, kind) = if web { ("web", "Web", StepKind::Web) } else { ("rib", "Rib", StepKind::Rib) };
        let (id, n) = self.next(sort);
        let label = format!("{title} {n}");
        let Some(first) = r.walls.first() else { return };
        let [a, b] = first.sides.map(PlanPlace::Face);
        let measure = PlanMeasure::Between { from: b, to: a, along: xyz(first.across) };
        let thickness = self.dimension(&id, &id, DimensionKind::RibThickness, r.thickness, first.sides.to_vec(), Some(measure));
        let top = match self.level(r.top).filter(|_| r.flush) {
            Some(l) => l,
            None => self.level_at(&id, r.up, r.level - self.frame.zero(r.up), PlanPlace::Face(r.top), &[r.top]),
        };
        let sheet = self.sheet(r.up, top.way, top.at, top.says.as_deref());
        let names: Vec<String> = (1..=r.walls.len()).map(|k| format!("wall_{k}")).collect();
        let mut commands = vec![create(&format!("{label} sketch"), &sheet.plane)];
        let all: Vec<(String, &Wall)> = names.iter().cloned().zip(&r.walls).collect();
        for (name, w) in &all {
            let points = w.line.map(|p| sheet.at.to_local(p)).map(|p| [plain(p.x), plain(p.y)]);
            commands.push(("sketch.line".into(), json!({"points": points, "ids": [name], "infer": false, "connect": false})));
        }
        for (name, w) in &all {
            commands.extend(self.wall(&id, name, w, &all, &sheet));
        }
        commands.push(("sketch.finish".into(), json!({})));
        let mut params = json!({"name": label, "sketch": format!("{label} sketch"), "curves": names, "thickness": thickness, "direction": "normal"});
        // With as much of the body on the other side it would grow there.
        if r.covered(self.source, &self.tol) {
            params["flip"] = json!(true);
        }
        // Left to run to the next face it would end at another body's, were that in the same place.
        let floor = r.floor(self.source, &self.tol).and_then(|at| {
            let on = |l: &&Level| (l.at * blank::sense(l.way, r.up) - at + self.frame.zero(r.up)).abs() <= 2.0 * self.tol.length;
            let stays = |l: &&Level| blank::parallel(l.way, r.up, self.tol.angle) && !self.leans.contains(&l.face);
            self.levels.iter().filter(stays).find(on).cloned()
        });
        if let Some(floor) = floor {
            params["depth"] = json!(self.height(&top, &floor, r.up));
        }
        if r.lean > 10.0 * self.tol.angle {
            let lean = PlanMeasure::Lean { face: first.sides[0], on: r.top };
            params["draft"] =
                json!(self.dimension(&id, &format!("{id}_draft"), DimensionKind::RibDraft, r.lean.to_degrees(), first.sides.to_vec(), Some(lean)));
        }
        let command = if web { "solid.web" } else { "solid.rib" };
        commands.push((command.into(), params));
        let step = self.step(id, label, kind, commands, faces.to_vec(), &self.source.beside(faces));
        self.out.steps.push(PlanStep { out: Some(xyz(r.up).map(plain)), ..step });
    }

    /// A thin wall with an edge that runs down from one face to another.
    pub(super) fn gusset(&mut self, g: &Gusset, faces: &[usize]) {
        let (id, n) = self.next("rib");
        let label = format!("Rib {n}");
        let [a, b] = g.sides.map(PlanPlace::Face);
        let measure = PlanMeasure::Between { from: b, to: a, along: xyz(g.across) };
        let thickness = self.dimension(&id, &id, DimensionKind::RibThickness, g.thickness, g.sides.to_vec(), Some(measure));
        let Some(start) = g.line.first().copied() else { return };
        let at = self.frame.along(start, g.across);
        let middle = self.level_at(&id, g.across, at, PlanPlace::Midway(g.sides), &g.sides);
        let sheet = self.sheet(g.across, middle.way, middle.at, middle.says.as_deref());
        let points: Vec<Vec2> = g.line.iter().map(|p| sheet.at.to_local(*p)).collect();
        let flat: Vec<[f64; 2]> = points.iter().map(|p| [plain(p.x), plain(p.y)]).collect();
        let names: Vec<String> = (1..points.len()).map(|k| format!("edge_{k}")).collect();
        let mut commands =
            vec![create(&format!("{label} sketch"), &sheet.plane), ("sketch.line".into(), json!({"points": flat, "ids": names, "infer": false}))];
        for (k, p) in points.iter().enumerate() {
            // The corner is where one piece ends, and the first where it starts.
            let Some(name) = names.get(k.saturating_sub(1)) else { continue };
            let corner = format!("{name}.{}", if k == 0 { "start" } else { "end" });
            for (axis, at, way, own, kind) in [("y", p.x, sheet.at.x, "x", DimensionKind::RibX), ("x", p.y, sheet.at.y, "y", DimensionKind::RibY)] {
                let there = |l: &&Level| g.held.contains(&l.face) && !self.leans.contains(&l.face) && blank::parallel(l.way, way, self.tol.angle);
                let on = |l: &&Level| (l.at * blank::sense(l.way, way) - at).abs() <= 2.0 * self.tol.length;
                let known = self.levels.iter().find(|l| there(l) && on(l)).and_then(|l| l.says.clone());
                let says = if at.abs() <= self.tol.length {
                    None
                } else {
                    known.or_else(|| Some(self.dimension(&id, &format!("{id}_{own}"), kind, at.abs(), g.over.clone(), None)))
                };
                commands.push(Self::hold(false, &corner, axis, says));
            }
        }
        commands.push(("sketch.finish".into(), json!({})));
        // To the side its faces look away from.
        let params = json!({
            "name": label, "sketch": format!("{label} sketch"), "curves": names, "thickness": thickness, "flip": g.looks_left(&sheet.at), "extend": true
        });
        commands.push(("solid.rib".into(), params));
        let step = self.step(id, label, StepKind::Rib, commands, faces.to_vec(), &self.source.beside(faces));
        self.out.steps.push(PlanStep { out: Some(xyz(g.out).map(plain)), ..step });
    }
}
