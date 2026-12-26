//! Every hole the design's Hole features have in the model as it is now, one by one, each with the
//! faces it has there: what an export that writes holes as holes needs. A callout says it of one
//! hole and counts the others; this lists them all.
//!
//! - The feature's own holes are measured as a callout measures them ([`super::resolve`]): what the
//!   feature drills, and only where no later feature changed, covered or removed it.
//! - A hole of a Pattern or Mirror, or the piece of a hole in another body it goes through, is
//!   listed when its faces are those of an own hole again ([`super::is_alike`], what the callout
//!   counts by), nothing closes its ends and no later feature put material in it.
//! - Everything else is said in [`FeatureHoles::not_read`]: a tapped hole, a far seat, press-in
//!   hardware, a printing bridge or a head clearance (a diameter, a depth and one recess do not say
//!   all of such a hole), a hole in sheet metal (its faces are not named after the hole), a hole a
//!   later feature changed or removed, and a copy that reads otherwise.
//!
//! A suppressed feature and one after the end of the timeline drill nothing, so they have nothing
//! to list or to say.

use super::*;

/// One hole of a Hole feature in one body.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureHole {
    /// The Hole feature's id.
    pub feature: u64,
    /// Its name.
    pub name: String,
    /// How many holes the feature has in the model, listed or not.
    pub of: usize,
    /// The body, by its place in [`Model::state`]'s bodies.
    pub body: usize,
    /// Where its axis meets the face it starts on, in that body's frame.
    pub start: Vec3,
    /// The unit direction from there into the material.
    pub direction: Vec3,
    pub diameter: f64,
    /// Its depth is from `start` to its shoulder.
    pub extent: Extent,
    /// A recess is measured from `start`.
    pub form: Form,
    /// How a blind hole ends.
    pub bottom: Option<Bottom>,
    /// All its faces, by their place in the body's record.
    pub faces: Vec<usize>,
    /// Those of them that are the wall of its `diameter`.
    pub wall: Vec<usize>,
    /// Those of them that are a counterbore's wall or a countersink's cone.
    pub recess: Vec<usize>,
}

/// How a blind hole ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bottom {
    Flat,
    /// The drill point, with its included angle in radians.
    Conical {
        tip_angle: f64,
    },
}

/// The holes of a design's Hole features ([`feature_holes`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureHoles {
    pub holes: Vec<FeatureHole>,
    /// The features, or some of their holes, that are not in `holes`.
    pub not_read: Vec<NotRead>,
}

/// Holes of one feature that are not listed.
#[derive(Clone, Debug, PartialEq)]
pub struct NotRead {
    /// A sentence that names the feature, how many of its holes it is about, and why.
    pub why: String,
    /// The bodies that have a face of the feature's holes, by their place in [`Model::state`]'s
    /// bodies; none when no such face is left.
    pub bodies: Vec<usize>,
}

/// The sentence that `n` of the `all` holes of the feature `name` are left out, or not said in full,
/// because of `why`.
pub fn some_holes(name: &str, n: usize, all: usize, why: &str) -> String {
    if n >= all { format!("{name}: {why}") } else { format!("{name}: {n} of its {all} holes: {why}") }
}

/// The holes the Hole features of `doc` have in `model` as it is now, in the timeline's order.
pub fn feature_holes(doc: &Document, model: &Model) -> FeatureHoles {
    let mut out = FeatureHoles::default();
    for f in doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. }) && !f.suppressed) {
        let Some(result) = model.result(f.id).filter(|r| !r.skipped) else { continue };
        let there = holes_on(&model.state(), f.id);
        let found = match &result.error {
            Some(why) => Err(why.clone()),
            None => holes_of(&Drilled::new(doc, model, f, result.state.clone()), &there),
        };
        let (holes, left) = found.unwrap_or_else(|why| (Vec::new(), vec![(why, 1)]));
        let all = holes.len() + left.iter().map(|(_, n)| n).sum::<usize>();
        out.holes.extend(holes.into_iter().map(|h| FeatureHole { of: all, ..h }));
        let bodies: Vec<usize> = there.iter().map(|h| h.body).collect::<BTreeSet<_>>().into_iter().collect();
        out.not_read.extend(left.into_iter().map(|(why, n)| NotRead { why: some_holes(&f.name, n, all, &why), bodies: bodies.clone() }));
    }
    out
}

/// Why no hole of the feature is one its diameter, depth, bottom and recess say all of.
fn more_than_a_hole(vals: &BTreeMap<String, Value>, f: &Feature) -> Result<Option<String>> {
    let FeatureKind::Hole { hole, thread, hardware, far, .. } = &f.kind else {
        return Err(DocError::Invalid("not a hole".into()));
    };
    if let Some(thread) = thread {
        return Ok(Some(format!("a tapped hole ({thread}) is not supported yet")));
    }
    if hardware.is_some() {
        return Ok(Some("a mounting hole of press-in hardware is not supported yet".into()));
    }
    if far.is_some() {
        return Ok(Some("a hole with a seat on its far side is not supported yet".into()));
    }
    Ok(match hole {
        HoleKind::Counterbore { bridge: Some(_), .. } => Some("a counterbore with bridge layers is not supported yet".into()),
        HoleKind::Countersink { head_clearance: Some(clearance), .. } if crate::eval::val(vals, clearance, Kind::Length)? != 0.0 => {
            Some("a countersink with a head clearance is not supported yet".into())
        }
        _ => None,
    })
}

/// An own hole as its callout describes it, with its faces.
struct Lead<'h> {
    on: &'h HoleOn,
    callout: HoleCallout,
    read: &'h HoleRead,
    /// `1.0` where its direction is that of its wall's axis, `-1.0` where it is against it.
    sense: f64,
}

/// The holes of the feature, whose faces in the model are `there`, and why any others of it are not
/// among them, each reason with how many holes it is for. An error for all of them.
fn holes_of(drilled: &Drilled, there: &[HoleOn]) -> std::result::Result<(Vec<FeatureHole>, Vec<(String, usize)>), String> {
    let f = drilled.f;
    if let Some(why) = more_than_a_hole(&drilled.vals, f).map_err(|e| e.to_string())? {
        return Err(why);
    }
    let points = drilled.points().map_err(|e| e.to_string())?;
    let (mut holes, mut leads) = (Vec::new(), Vec::new());
    let mut left: Vec<(String, usize)> = Vec::new();
    let mut leave = |why: String| match left.iter_mut().find(|(known, _)| *known == why) {
        Some((_, n)) => *n += 1,
        None => left.push((why, 1)),
    };
    // The pieces an own hole is listed by, or said by.
    let mut said = vec![false; there.len()];
    for (index, point) in points.iter().enumerate() {
        let own: Vec<usize> = (0..there.len()).filter(|i| there.get(*i).is_some_and(|h| !h.copy && h.point == *point)).collect();
        let callout = match drilled.measure(index, false) {
            Ok(Resolution::Resolved { callout }) => Ok(callout),
            Ok(Resolution::Failed { reason } | Resolution::Lost { reason }) => Err(reason),
            Ok(Resolution::Suppressed) => continue,
            Err(e) => Err(e.to_string()),
        };
        let found = callout.and_then(|callout| {
            let mut why = None;
            for i in &own {
                let Some(h) = there.get(*i) else { continue };
                match h.read.as_ref().map_err(Clone::clone).and_then(|read| described(read, &callout).map(|()| read)) {
                    Ok(read) => return Ok((*i, h, read, callout)),
                    Err(e) => why = why.or(Some(e)),
                }
            }
            Err(why.unwrap_or_else(|| "no face of the hole is left".into()))
        });
        match found {
            Ok((i, h, read, callout)) => {
                if let Some(said) = said.get_mut(i) {
                    *said = true;
                }
                let (start, direction) = (Vec3::from(callout.start), Vec3::from(callout.direction));
                holes.push(listed(f, h.body, read, &callout, start, direction));
                let sense = if cosine(read.seen.dir, direction) < 0.0 { -1.0 } else { 1.0 };
                leads.push(Lead { on: h, callout, read, sense });
            }
            Err(why) => {
                for i in own {
                    if let Some(said) = said.get_mut(i) {
                        *said = true;
                    }
                }
                leave(why);
            }
        }
    }
    for (h, _) in there.iter().zip(&said).filter(|(_, said)| !**said) {
        let Some(b) = drilled.after.bodies.get(h.body) else { continue };
        // Its own point's hole first: a feature can drill one hole through and another blind.
        let lead = leads.iter().find(|l| l.on.point == h.point).or_else(|| leads.first());
        let placed = h.read.as_ref().map_err(Clone::clone).and_then(|read| {
            let what = if h.copy { "a copy of a pattern or mirror".to_owned() } else { format!("its piece in body `{}`", b.name) };
            let lead = lead.ok_or_else(|| format!("{what} has no hole of the feature itself to be compared with"))?;
            if !is_alike(&read.seen, &lead.read.seen) {
                return Err(format!("{what} reads otherwise than the feature's own hole"));
            }
            let (start, direction) = open_ends(b, h, read, lead).map_err(|e| format!("{what}: {e}"))?;
            match drilled.filled(h, read, lead, (start, direction)) {
                Some(filled) => Err(format!("{what}: {}", filled.reason())),
                None => Ok((read, lead, start, direction)),
            }
        });
        match placed {
            Ok((read, lead, start, direction)) => holes.push(listed(f, h.body, read, &lead.callout, start, direction)),
            Err(why) => leave(why),
        }
    }
    Ok((holes, left))
}

impl Drilled<'_> {
    /// For each hole the feature drills, in the order [`measure`] counts them, how its faces' names
    /// say its point ([`split_point`]); an error when it drills into sheet metal.
    fn points(&self) -> Result<Vec<String>> {
        let _frames = crate::eval::ToolFrames::install(self.doc, self.f, &self.before);
        let before = crate::eval::targets_as_shown(&self.before, self.f, &[])?;
        let (spots, dir, _) = crate::eval::hole_spots(self.doc, &self.vals, &before, self.f)?;
        if spots.iter().any(|spot| in_sheet(&before, spot.at, dir, 1.0)) {
            return Err(DocError::Invalid("a hole in sheet metal is not supported yet (the sheet keeps no faces named after the hole)".into()));
        }
        Ok(spots.iter().map(|spot| spot.point.map_or_else(String::new, |p| format!("{}:", crate::eval::hole_point_role(p)))).collect())
    }

    /// Material a later feature put in the hole `h`, alike the hole `lead`, which starts at `line`
    /// and goes along it: what [`filled_since`] is for an own hole. There is no model with the
    /// hole and without that material, so `lead`'s space, which has none, stands for it.
    fn filled(&self, h: &HoleOn, read: &HoleRead, lead: &Lead, line: (Vec3, Vec3)) -> Option<Filled> {
        let (r, form) = (lead.callout.diameter / 2.0, &lead.callout.form);
        let wide = match form {
            Form::Counterbore { diameter, .. } | Form::Countersink { diameter, .. } => diameter / 2.0,
            Form::Simple | Form::Drilled { .. } => 0.0,
        }
        .max(r);
        let hair = 1e-3 * (1.0 + wide);
        if !self.adds_near(line.0, line.1, wide + 2.0 * hair) {
            return None;
        }
        // How deep the hole goes, and its space: past the exit of a through hole by a hair.
        let space = |h: &HoleOn, read: &HoleRead, line: (Vec3, Vec3)| {
            let b = self.after.bodies.get(h.body)?;
            let (deep, past) = match &read.seen.reach {
                Reach::Blind(blind) => ((blind.start - blind.floor).len(), 0.0),
                _ => (exit_level(b, h, read, line)?, 2.0 * hair),
            };
            let lumps = self.after.bodies.iter().filter(|b| self.lumps.contains(&b.name));
            Some((deep, Space { bodies: std::iter::once(b).chain(lumps).collect(), line, run: deep + past }))
        };
        let own = (Vec3::from(lead.callout.start), Vec3::from(lead.callout.direction));
        let (Some((deep, now)), Some((_, was))) = (space(h, read, line), space(lead.on, lead.read, own)) else {
            return Some(Filled::Unread);
        };
        let exit = |_: f64| Some(deep);
        more_inside(&was, &now, r, form, false, matches!(read.seen.reach, Reach::Through).then_some(&exit))
    }
}

/// How deep the farthest point of the exit of the through hole `h` of the body `b` is below its
/// start, along `line`: where its axis leaves the body, or the end of its wall where that is
/// farther.
fn exit_level(b: &crate::ModelBody, h: &HoleOn, read: &HoleRead, (start, direction): (Vec3, Vec3)) -> Option<f64> {
    let seen = &read.seen;
    let wall = seen.walls.first()?;
    let [low, high] = wall.span?;
    let up = if cosine(seen.dir, direction) < 0.0 { 1.0 } else { -1.0 };
    let from = level(seen.on, seen.dir, start);
    let deep = |t: f64| (from - t) * up;
    let end = deep(if up > 0.0 { low } else { high });
    let beside = start_level(b, &read.faces, &h.bores, seen.on, seen.dir, wall.radius, (low + high) / 2.0, -up).map(deep);
    Some(beside.map_or(end, |t| t.max(end))).filter(|t| t.is_finite() && *t > 0.0)
}

/// `read` as a hole of the list.
fn listed(f: &Feature, body: usize, read: &HoleRead, callout: &HoleCallout, start: Vec3, direction: Vec3) -> FeatureHole {
    let of = |is: &dyn Fn(&HoleFace) -> bool| -> Vec<usize> {
        read.seen.faces.iter().zip(&read.faces).filter(|(face, _)| is(face)).map(|(_, i)| *i).collect()
    };
    FeatureHole {
        feature: f.id,
        name: f.name.clone(),
        of: 1,
        body,
        start,
        direction,
        diameter: callout.diameter,
        extent: callout.extent.clone(),
        form: callout.form.clone(),
        bottom: bottom(read),
        faces: read.faces.clone(),
        wall: of(&|face| face.part == Part::Bore && matches!(face.shape, Some(Shape::Cylinder { .. }))),
        recess: of(&|face| match face.part {
            Part::Bore => false,
            Part::Counterbore => matches!(face.shape, Some(Shape::Cylinder { .. })),
            Part::Countersink => matches!(face.shape, Some(Shape::Cone { .. })),
        }),
    }
}

/// How a blind hole ends, by the face of its bore across the axis that faces its start.
fn bottom(read: &HoleRead) -> Option<Bottom> {
    if !matches!(read.seen.reach, Reach::Blind(_)) {
        return None;
    }
    read.seen.faces.iter().filter(|face| face.part == Part::Bore).find_map(|face| match face.shape? {
        Shape::Plane { faces_up: true, .. } => Some(Bottom::Flat),
        Shape::Cone { half_angle, opens_up: true, .. } => Some(Bottom::Conical { tip_angle: 2.0 * half_angle }),
        _ => None,
    })
}

/// Whether the faces of an own hole say what its callout does: the diameter, how far it goes and
/// the recess. A hole through several bodies has a part of itself in each, which can say less.
fn described(read: &HoleRead, callout: &HoleCallout) -> std::result::Result<(), String> {
    // As near as [`bore_floor`] asks of a wall and a floor.
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-4 * (1.0 + b.abs());
    let seen = &read.seen;
    let bore = seen.walls.first().is_some_and(|w| near(w.radius, callout.diameter / 2.0));
    let reach = match (&seen.reach, &callout.extent) {
        (Reach::Unread(why), _) => return Err(why.clone()),
        (Reach::Through, Extent::Through) => true,
        (Reach::Blind(b), Extent::Blind { depth }) => near((b.start - b.floor).len(), *depth),
        _ => false,
    };
    let start = read.start.is_none_or(|(t, _)| near(t, level(seen.on, seen.dir, Vec3::from(callout.start))));
    let has = |part: Part, is: &dyn Fn(Shape) -> bool| seen.faces.iter().any(|face| face.part == part && face.shape.is_some_and(is));
    let recess = match &callout.form {
        Form::Simple | Form::Drilled { .. } => seen.faces.iter().all(|face| face.part == Part::Bore),
        Form::Counterbore { diameter, depth: deep } => {
            has(Part::Counterbore, &|s| matches!(s, Shape::Cylinder { radius } if near(radius, diameter / 2.0)))
                && has(Part::Counterbore, &|s| matches!(s, Shape::Plane { depth, faces_up: true } if near(depth, *deep)))
        }
        Form::Countersink { diameter, angle } => has(Part::Countersink, &|s| {
            let to_apex = diameter / 2.0 / (angle / 2.0).det_tan();
            matches!(s, Shape::Cone { half_angle, apex, opens_up: true } if near(half_angle, angle / 2.0) && near(apex, to_apex))
        }),
    };
    if bore && reach && start && recess {
        Ok(())
    } else {
        Err("its faces do not say what the feature does: it runs through several bodies, or a later feature changed it".into())
    }
}

/// Where the hole `h` of the body `b`, alike the hole `lead`, starts and which way it goes. Its
/// blind floor or its recess says it; a plain through hole starts at the end `lead` starts at, its
/// wall's axis pointing in the hole as `lead`'s does. Fails when material lies across an end.
fn open_ends(b: &crate::ModelBody, h: &HoleOn, read: &HoleRead, lead: &Lead) -> std::result::Result<(Vec3, Vec3), String> {
    let seen = &read.seen;
    let Some((wall, [low, high])) = seen.walls.first().and_then(|w| Some((w, w.span?))) else {
        return Err("the ends of its wall could not be read".into());
    };
    let up = read.start.map_or(-lead.sense, |(_, up)| up);
    // Where the axis meets the face beside an end of the wall, or that end where it meets none.
    let end = |up: f64| {
        let beside = start_level(b, &read.faces, &h.bores, seen.on, seen.dir, wall.radius, (low + high) / 2.0, up);
        beside.unwrap_or(if up > 0.0 { high } else { low })
    };
    let start = read.start.map_or_else(|| end(up), |(t, _)| t);
    let past = 1e-3 * (1.0 + wall.radius);
    let closed = |t: f64| {
        let at = b.body.classify_point(seen.on + seen.dir * t);
        at.map(|c| matches!(c, PointClass::Inside | PointClass::OnBoundary)).map_err(|e| format!("whether it is open could not be read: {e}"))
    };
    if closed(start + up * past)? {
        return Err(Filled::Start.reason().into());
    }
    if matches!(seen.reach, Reach::Through) && closed(end(-up) - up * past)? {
        return Err(Filled::Exit.reason().into());
    }
    Ok((seen.on + seen.dir * start, seen.dir * -up))
}
