//! Booleans through SMLib: each operand's schema 4 record built in SMLib and tagged as operand 0
//! or 1, `SmBrep` boolean, the result exported to schema 4 and decoded as a kernel body. The result's history is SMLib's own (its tags carried through the
//! operation), renumbered from SMLib's face and edge order into the operands' and the result's
//! ([`crate::history::History`]'s contract). A result SMLib's own check or the record's geometry
//! check refuses is an error, never a body. Solids an operand's record keeps apart where they
//! touch each other along an edge go into SMLib sharing it, as SMLib made them
//! (`crate::native::smlib_shared_operand_ordered`); where that fails, the operation is done again
//! with the operands as the record keeps them, as before.

pub(crate) use smlib::{boolean as smlib_boolean, cut_in_turn, stopped, union_all as smlib_union_all};
#[cfg(test)]
pub(crate) use smlib::{boolean_as_read, holds_a_ball_twice, refuse_ahead, tries};

mod smlib {
    use solidcore_ops::session::BallTurn;
    use solidcraft_smlib::{BooleanOp, CheckLevel};

    use crate::body::{Body, PointClass};
    use crate::history::History;
    use crate::native::{
        body_from_smlib_ordered, smlib_operand_ordered, smlib_operand_to_consume, smlib_screw_cut_operand, smlib_shared_operand_ordered,
    };
    use crate::ops::BoolOp;
    use crate::validation::Step;
    use crate::{KernelError, Result, record};
    use cad_geom::vec_geom::Vec3Geom;
    use solidcore_record::Vec3;

    #[cfg(test)]
    thread_local! {
        /// For tests: how often this thread ran a boolean of two bodies, further tries counted.
        static TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// For tests: the answer the next cuts run ahead are to find refused.
        static REFUSE_AHEAD: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    /// For tests: the next [`cut_in_turn`] on this thread finds its answer `n` refused.
    #[cfg(test)]
    pub(crate) fn refuse_ahead(n: usize) {
        REFUSE_AHEAD.set(Some(n));
    }

    /// For tests: the count of [`TRIES`].
    #[cfg(test)]
    pub(crate) fn tries() -> usize {
        TRIES.get()
    }

    /// A cut whose answer is still to be judged ([`cut_in_turn`]): its operands and what it made.
    struct Unjudged {
        operands: [Body; 2],
        made: Body,
    }

    thread_local! {
        /// Where this thread's cuts leave the judging of their answers, while [`cut_in_turn`]
        /// runs ahead; `None` otherwise.
        static AHEAD: std::cell::RefCell<Option<Vec<Unjudged>>> = const { std::cell::RefCell::new(None) };
    }

    /// The most cuts made before their answers are judged: what is thrown away at most where the
    /// first of them is refused.
    const RUN_AHEAD: usize = 32;

    /// How many answers are judged at once.
    const JUDGED_AT_ONCE: usize = 16;

    /// `f`, with the cuts of parts with a ball face in it left unjudged, and those cuts.
    fn running_ahead<R>(f: impl FnOnce() -> R) -> (R, Vec<Unjudged>) {
        struct Restore(Option<Vec<Unjudged>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                AHEAD.with(|a| a.replace(self.0.take()));
            }
        }
        let _restore = Restore(AHEAD.with(|a| a.replace(Some(Vec::new()))));
        let r = f();
        (r, AHEAD.with(|a| a.borrow_mut().as_mut().map(std::mem::take)).unwrap_or_default())
    }

    /// `body` cut by `tools` one after the other, each cut made by `cut` (a [`boolean`], however
    /// it is reached): what each left, up to the first that left nothing.
    ///
    /// The answers are those of the cuts made one by one. A cut of a part with a ball face is
    /// judged as it is made, to be tried a second way where the feature would refuse it
    /// ([`settled`]), and that check takes the time of the whole part, not of the cut (#38693).
    /// So up to [`RUN_AHEAD`] cuts are made first and then judged beside each other. From the
    /// first that is refused on, the cuts are made again one by one.
    pub(crate) fn cut_in_turn(body: &Body, tools: &[&Body], cut: &dyn Fn(&Body, &Body) -> Result<Option<Body>>) -> Result<Vec<Option<Body>>> {
        let mut ahead = tools.len() > 2
            && crate::validation::step() == Step::Defer
            && !solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls())
            && std::iter::once(&body).chain(tools).any(|b| has_ball_face(b));
        let mut left: Vec<Option<Body>> = Vec::new();
        while let Some(tool) = tools.get(left.len()) {
            let from = match left.last() {
                Some(Some(last)) => last.clone(),
                Some(None) => break,
                None => body.clone(),
            };
            if !ahead {
                left.push(cut(&from, tool)?);
                continue;
            }
            // each with how many cuts were unjudged before it
            let mut made: Vec<(usize, Option<Body>)> = Vec::new();
            let (ran, unjudged) = running_ahead(|| -> Result<()> {
                let mut from = from;
                for tool in tools.iter().skip(left.len()).take(RUN_AHEAD) {
                    let before = AHEAD.with(|a| a.borrow().as_ref().map_or(0, Vec::len));
                    let next = cut(&from, tool)?;
                    made.push((before, next.clone()));
                    let Some(next) = next else { break };
                    from = next;
                }
                Ok(())
            });
            let stands = crate::par::map_on_threads(&unjudged, JUDGED_AT_ONCE, |u| {
                let [a, b] = &u.operands;
                passes(Ok(Some(&u.made)), &[a, b]) && !([a, b].into_iter().any(is_whole_ball) && out_of_bounds(BoolOp::Cut, Some(&u.made), a, b))
            });
            let refused = stands.iter().position(|s| *s != Some(true));
            #[cfg(test)]
            let refused = refused.or(REFUSE_AHEAD.take());
            match refused {
                // the cuts made on a refused one are not the ones to keep, nor is their error
                Some(refused) => {
                    ahead = false;
                    // (a cut's own answer is noted after `before` others: it is kept where that
                    // answer and all before it stand)
                    let kept = made
                        .iter()
                        .zip(made.iter().skip(1).map(|(n, _)| *n).chain([unjudged.len()]))
                        .take_while(|(_, noted)| *noted <= refused)
                        .count();
                    left.extend(made.into_iter().take(kept).map(|(_, m)| m));
                }
                None => {
                    ran?;
                    left.extend(made.into_iter().map(|(_, m)| m));
                }
            }
        }
        Ok(left)
    }

    fn failed(what: &str, e: impl crate::Cause) -> KernelError {
        crate::smlib_error(format!("SMLib boolean: {what}"), e)
    }

    /// An operand in SMLib, with where each of its faces and edges is in the body's order: the
    /// body's own form, shared, or one made for the operation. The operations only read it.
    type Operand = (std::sync::Arc<solidcraft_smlib::Brep>, Option<solidcraft_smlib::history::Order>);

    /// A form made for the operation as an [`Operand`].
    fn made((brep, order): (solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)) -> Operand {
        (std::sync::Arc::new(brep), order)
    }

    /// `a` and `b` combined by `op` in SMLib, with the history SMLib's tags give (none where a
    /// body's face and edge order cannot be matched to SMLib's). `None`: the result is empty.
    /// Where it fails and a contact of the two could be read otherwise, it is tried again with
    /// that reading ([`solidcore_ops::session::settling_contacts`], #36480), where a curve ends
    /// beside a pole with its end put on it ([`solidcore_ops::session::settling_poles`],
    /// #29854), and where a body with a spherical face still fails, up to three times more with its
    /// sphere read another way ([`settled`]). A union of a body with a spherical face that holds
    /// less than one of its pieces is tried again too, and refused where no try holds them
    /// ([`lost_a_piece`]). Where an edge that grazes a face crossed it twice close together, the
    /// answer is held against points of the two bodies ([`disproved`]): where all that fails or a
    /// point proves it wrong, it is tried again with one vertex for both
    /// ([`solidcore_ops::session::settling_grazes`], #37299), and that answer is to pass the same
    /// ([`agrees`]).
    pub(crate) fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
        let guarded = op == BoolOp::Union && [a, b].into_iter().any(has_ball_face);
        let whole_ball = [a, b].into_iter().any(is_whole_ball);
        let beyond = |r: &Result<Option<Body>>| {
            whole_ball
                && r.as_ref().is_ok_and(|made| match (op, made) {
                    (BoolOp::Union, Some(made)) => holds_a_ball_twice(made, a, b),
                    (BoolOp::Union, None) => false,
                    (_, made) => out_of_bounds(op, made.as_ref(), a, b),
                })
        };
        let lost =
            |r: &Result<Option<Body>>| beyond(r) || (guarded && r.as_ref().is_ok_and(|made| made.as_ref().is_some_and(|m| lost_a_piece(m, &[a, b]))));
        let contacts = |turn| {
            solidcore_ops::session::settling_splits_held(
                || boolean_as_read(a, b, op, turn),
                |r| stands(r.as_ref().map(Option::as_ref)) && !lost(r),
                |r| whole(r.as_ref().ok().and_then(Option::as_ref), a),
                |r, dips| refuted(a, b, op, r.as_ref().ok()?.as_ref(), dips, 0.0).map(Err),
                |r, dips| r.as_ref().is_ok_and(|made| shown_right(a, b, op, made.as_ref(), dips)),
            )
        };
        let passes = |r: &Result<Option<Body>>| passes(r.as_ref().map(Option::as_ref), &[a, b]) && !lost(r);
        let integrates = |r: &Result<Option<Body>>| passes(r) && r.as_ref().map_or(true, |made| made.as_ref().is_none_or(integrates));
        // whether the first way was refused for giving `a` back whole though a point of `b` lies in it
        let swallowed = std::cell::Cell::new(false);
        // the pole's second try is part of the first way the operation is made; a later one, a turned ball's
        // too, reads the pole so from the start
        let attempt = |turn: Option<BallTurn>| {
            let made = solidcore_ops::session::settling_poles(|| contacts(turn), integrates);
            match (turn, &made) {
                (None, Err(e)) if e.to_string().contains("the result is the first body unchanged") => swallowed.set(true),
                (Some(_), Ok(body))
                    if passes(&made) && ((swallowed.get() && took_nothing(body.as_ref(), a, b)) || wrong_at_its_ball(op, body.as_ref(), &[a, b])) =>
                {
                    return Err(wrong_beside_a_ball());
                }
                _ => {}
            }
            made
        };
        let mut refused = None;
        if op == BoolOp::Cut && [a, b].into_iter().any(has_ball_face) && AHEAD.with(|h| h.borrow().is_some()) {
            // judged later, beside the cuts after it ([`cut_in_turn`]); a cut that fails is tried
            // the other ways now, and so is one that may be wrong however it is judged, for two
            // crossings kept apart
            let (made, apart) = solidcore_ops::session::noting_grazes(|| attempt(None));
            match &made {
                Ok(_) if apart => {}
                Ok(Some(body)) => {
                    let unjudged = Unjudged { operands: [a.clone(), b.clone()], made: body.clone() };
                    AHEAD.with(|h| {
                        if let Some(h) = h.borrow_mut().as_mut() {
                            h.push(unjudged);
                        }
                    });
                    return made;
                }
                Ok(None) => return made,
                Err(e) if stopped(e) => return made,
                // the first of the ways below, already made; made again where two crossings were
                // kept apart, which only the run below notes
                Err(_) if apart => {}
                Err(_) => refused = Some(made),
            }
        }
        let made = solidcore_ops::session::settling_grazes(
            || settled(&[a, b], |turn| refused.take().unwrap_or_else(|| attempt(turn)), passes),
            |r| leaving_no_form(r.as_ref().ok().and_then(Option::as_ref), || passes(r)),
            |r| leaving_no_form(r.as_ref().ok().and_then(Option::as_ref), || disproved(a, b, op, r.as_ref().map(Option::as_ref)).map(Err)),
            |r| leaving_no_form(r.as_ref().ok().and_then(Option::as_ref), || agrees(a, b, op, r.as_ref().map(Option::as_ref))),
        );
        if beyond(&made) {
            Err(wrong_beside_a_ball())
        } else if lost(&made) {
            Err(lost_material())
        } else {
            made.map_err(|e| naming_a_fold(e, &[a, b]))
        }
    }

    /// Whether `body` is a B-rep with a spherical face.
    fn has_ball_face(body: &Body) -> bool {
        !body.is_mesh() && body.kernel_record().faces.iter().any(|f| matches!(f.surface, solidcore_record::brep::Surface::Sphere { .. }))
    }

    /// How much smaller than its largest piece, as a share of it, a union may measure and still
    /// hold it: far above what the volumes are integrated to (1e-8) and what an edge moved within
    /// the bodies' tolerances takes away, far below a face or a piece gone missing.
    const LOST: f64 = 1e-4;

    /// How far (as a share of its volume) a union must stand clear of every piece by the rough
    /// volumes to hold it without a closer look: ten times what those are measured to.
    const CLEAR: f64 = 10.0 * crate::body::ROUGH;

    /// Whether `body`, the union of `pieces`, holds less than the largest of them, which no union
    /// can: its faces were put together wrongly, however valid each is (#38360). A piece or a
    /// union that cannot be measured says nothing here, nor do sheets, which have no volume.
    ///
    /// Most unions stand well clear, and a rough volume shows it: a piece holds at most its box,
    /// so only the pieces whose box is larger than the union are measured, roughly too. Where
    /// that leaves a doubt, every volume is measured in full.
    fn lost_a_piece(body: &Body, pieces: &[&Body]) -> bool {
        if clear_of(body, pieces) {
            return false;
        }
        let Ok(volume) = body.measured_volume() else { return false };
        let largest = pieces.iter().filter_map(|p| p.measured_volume().ok()).fold(0.0, f64::max);
        volume < largest * (1.0 - LOST)
    }

    /// Whether rough volumes already show that `body` holds more than each of `pieces`.
    fn clear_of(body: &Body, pieces: &[&Body]) -> bool {
        let Some(volume) = body.rough_volume() else { return false };
        let reach = volume * (1.0 - CLEAR);
        pieces.iter().all(|p| {
            let boxed = p.exact_bounds().ok().map(|b| b.volume());
            boxed.is_some_and(|v| v < reach) || p.rough_volume().is_some_and(|v| v < reach)
        })
    }

    /// The refusal of a union that [`lost_a_piece`].
    fn lost_material() -> KernelError {
        KernelError::Failed(
            "SMLib boolean: the joined body would hold less than its largest piece, so material was lost. Move or turn one of the pieces a little and join again".into(),
        )
    }

    /// Whether `made` (`None`: nothing is left), the cut or the intersection of `a` and `b`, measures
    /// what neither can: a cut takes away no more than `b` and adds nothing, an intersection holds no
    /// more than the smaller of the two. A ball that touches the wall of a slanted tube all round can leave half
    /// of the tube too little or too much, however valid the body is (#42940). Rough volumes settle
    /// most; what cannot be measured, or is a sheet, says nothing here.
    fn out_of_bounds(op: BoolOp, made: Option<&Body>, a: &Body, b: &Body) -> bool {
        let beyond = |volume: fn(&Body) -> Option<f64>, slack: f64| -> Option<bool> {
            let (va, vb) = (volume(a)?, volume(b)?);
            let v = made.map_or(Some(0.0), volume)?;
            let solids = va > 0.0 && vb > 0.0 && (made.is_none() || v > 0.0);
            Some(solids && if op == BoolOp::Cut { v < va - vb - slack * va || v > va * (1.0 + slack) } else { v > va.min(vb) * (1.0 + slack) })
        };
        // (within the rough volumes' own error of the limit it is asked again in full)
        beyond(Body::rough_volume, -CLEAR) != Some(false) && beyond(|b| b.measured_volume().ok(), LOST) == Some(true)
    }

    /// Whether `made`, the union of `a` and `b`, one of them a whole ball, holds all of both though most
    /// of the ball lies in the other: what they share is in it twice (#42940). Asked of the points
    /// halfway out from the ball's centre in 26 directions, and only where nearly nothing is missing from
    /// the sum of the two volumes. "Nearly nothing" is a hundredth of the ball: a right union lacks more,
    /// even where the other body is a small one round the ball's centre and all that is lacking. Beside a
    /// body so large that its own volume is not known to a hundredth of the ball, the volumes say nothing,
    /// and the union is wrong only where the whole ball is still a shell of its own in it.
    pub(crate) fn holds_a_ball_twice(made: &Body, a: &Body, b: &Body) -> bool {
        // (ten times what the volumes are integrated to)
        const KNOWN: f64 = 1e-7;
        [(a, b), (b, a)].into_iter().any(|(ball, other)| {
            let Some((center, radius)) = ball_center(ball) else { return false };
            let little = 0.04 / 3.0 * std::f64::consts::PI * radius * radius * radius;
            let both = |volume: fn(&Body) -> Option<f64>| Some(volume(a)? + volume(b)?);
            let lacks = |volume: fn(&Body) -> Option<f64>| Some(both(volume)? - volume(made)?);
            let twice = if both(Body::rough_volume).is_some_and(|both| little < KNOWN * both) {
                holds_a_whole_ball(made, center, radius)
            } else {
                let clearly_right =
                    lacks(Body::rough_volume).zip(both(Body::rough_volume)).is_some_and(|(lacks, both)| lacks > little + CLEAR * both);
                !clearly_right && lacks(|b| b.measured_volume().ok()).is_some_and(|lacks| lacks < little)
            };
            let inside = |found: Vec<PointClass>| 2 * found.iter().filter(|f| **f == PointClass::Inside).count() > found.len();
            twice && {
                let points: Vec<Vec3> = directions().map(|along| center + along * (0.5 * radius)).collect();
                other.classify_points(&points).is_ok_and(inside)
            }
        })
    }

    /// Whether a shell of `made` is the whole ball of `radius` about `center`, one spherical face.
    fn holds_a_whole_ball(made: &Body, center: Vec3, radius: f64) -> bool {
        use solidcore_record::brep::{Shell, Surface};
        let record = made.kernel_record();
        record.shells.iter().any(|shell| {
            let Shell::Faces { faces, .. } = shell else { return false };
            let [only] = faces.as_slice() else { return false };
            let face = usize::try_from(only.face).ok().and_then(|face| record.faces.get(face));
            face.is_some_and(|face| match &face.surface {
                Surface::Sphere { frame, radius: own, .. } => {
                    (Vec3::from(frame.origin) - center).len() < 1e-3 * radius && (own - radius).abs() < 1e-3 * radius
                }
                _ => false,
            })
        })
    }

    /// The centre and radius of `body` where it is one whole ball.
    fn ball_center(body: &Body) -> Option<(Vec3, f64)> {
        if !is_whole_ball(body) {
            return None;
        }
        body.kernel_record().faces.iter().find_map(|face| match &face.surface {
            solidcore_record::brep::Surface::Sphere { frame, radius, .. } => Some((Vec3::from(frame.origin), *radius)),
            _ => None,
        })
    }

    /// 26 unit vectors: to the corners, edge middles and face middles of a cube about its centre.
    fn directions() -> impl Iterator<Item = Vec3> {
        (0..27).filter(|n| *n != 13).map(|n| {
            let step = |d: i32| f64::from(n / d % 3 - 1);
            let along = Vec3::new(step(1), step(3), step(9));
            along * (1.0 / along.len())
        })
    }

    /// The refusal of a body that is [`out_of_bounds`] or [wrong at its ball](wrong_at_its_ball).
    /// Its advice is measured: in a tube that leans half a degree, the ball 0.001, 0.01 and 0.1 mm across the
    /// tube always built; along the tube, or with the tube turned by one degree, mostly not.
    fn wrong_beside_a_ball() -> KernelError {
        KernelError::Failed(
            "SMLib boolean: the result would be wrong where the sphere meets the other body. Move the sphere 0.001 mm to one side and try again"
                .into(),
        )
    }

    /// Whether `made`, `a` cut by `b`, is `a` as it was, to a thousandth of `b`. Asked with the ball
    /// turned where the first way was refused because a point of `b` lies in `a`: turned, the ball
    /// has its pole elsewhere, and where that one is misread the same body would pass (a ball in the
    /// sheet beside a torn bend, #42329).
    fn took_nothing(made: Option<&Body>, a: &Body, b: &Body) -> bool {
        let volume = |body: &Body| body.measured_volume().ok();
        let taken = made.and_then(volume).zip(volume(a)).map(|(left, whole)| whole - left);
        taken.zip(volume(b)).is_some_and(|(taken, ball)| ball > 0.0 && taken <= 1e-3 * ball)
    }

    /// Whether `made`, the answer of `op` of `operands` with their whole balls turned, has or lacks
    /// material where a ball alone settles it (#42940): a union holds all of the ball, what a ball
    /// is cut out of holds none of it, and what is left of a ball lies in it. Asked in 26 directions
    /// from its centre, each at two points near its surface. Only `made` is read there, and a single
    /// misread point (#42329) does not count: both of a direction have to be wrong.
    fn wrong_at_its_ball(op: BoolOp, made: Option<&Body>, operands: &[&Body]) -> bool {
        let mut points = Vec::new();
        // whether each point is to be in `made`
        let mut held = Vec::new();
        for (i, ball) in operands.iter().enumerate().filter(|(_, b)| is_whole_ball(b)) {
            let (reaches, holds) = match op {
                BoolOp::Union => ([0.98, 0.96], true),
                BoolOp::Cut if i > 0 => ([0.98, 0.96], false),
                BoolOp::Cut | BoolOp::Intersect => ([1.02, 1.04], false),
            };
            let Some((center, radius)) = ball_center(ball) else { continue };
            for along in directions() {
                points.extend(reaches.map(|reach| center + along * (reach * radius)));
                held.push(holds);
            }
        }
        let wrong = if points.is_empty() { None } else { made.and_then(|made| made.classify_points(&points).ok()) };
        wrong.is_some_and(|found| {
            found.chunks(2).zip(held).any(|(found, holds)| found.iter().all(|f| *f == if holds { PointClass::Outside } else { PointClass::Inside }))
        })
    }

    /// `e`, with what to change where the kernel refused a union for lost material
    /// ([`solidcore_ops::Error::UnionLostMaterial`]) and one of `operands` folds through itself:
    /// the union is refused before its result is checked, where the fold is named otherwise.
    fn naming_a_fold(e: KernelError, operands: &[&Body]) -> KernelError {
        match e {
            KernelError::Wrapper { call, error, note } if error.to_string().contains("the union lost material") => {
                let folds = |b: &&Body| {
                    let check = smlib_operand_ordered(b).ok().map(|(s, _)| s.try_clone().and_then(|c| c.check_owned(CheckLevel::All)));
                    check.is_some_and(|c| crate::validation::folds(&c))
                };
                let note = if operands.iter().any(folds) { format!("{note}\n{}", crate::validation::FOLD_NOTE) } else { note };
                KernelError::Wrapper { call, error, note }
            }
            e => e,
        }
    }

    /// The refusal of `result`, the answer of `a` op `b`, where one of `dips` shows it is wrong
    /// ([`solidcraft_smlib::Brep::refuting_point`], #36862), or the stop where the work was stopped.
    /// `None` where none does, or where that cannot be told.
    fn refuted(a: &Body, b: &Body, op: BoolOp, result: Option<&Body>, dips: &[[f64; 3]], reach: f64) -> Option<KernelError> {
        if dips.is_empty() {
            return None;
        }
        let at = || -> Result<Option<[f64; 3]>> {
            let (sa, sb, whole) = (a.smlib()?, b.smlib()?, result.map(Body::smlib).transpose()?);
            sa.refuting_point(&sb, kind(op), whole.as_deref(), dips, reach).map_err(|e| failed("operation", e))
        };
        match at() {
            Ok(at) => at.map(|[x, y, z]| {
                KernelError::Failed(format!(
                    "SMLib boolean: operation: the result is wrong at ({x}, {y}, {z}), where a side of one body dips through a face of the other and runs flush with it nearby: an intersection was missed"
                ))
            }),
            Err(e) => stopped(&e).then_some(e),
        }
    }

    /// Whether every one of `dips` shows that `result` is `a` op `b` there
    /// ([`solidcraft_smlib::Brep::right_at_every_point`], #41551): not where one cannot be told.
    fn shown_right(a: &Body, b: &Body, op: BoolOp, result: Option<&Body>, dips: &[[f64; 3]]) -> bool {
        let shown = || -> Result<bool> {
            let (sa, sb, whole) = (a.smlib()?, b.smlib()?, result.map(Body::smlib).transpose()?);
            sa.right_at_every_point(&sb, kind(op), whole.as_deref(), dips).map_err(|e| failed("operation", e))
        };
        shown().unwrap_or(false)
    }

    /// How many points of each operand's faces [`held_against`] takes, at most.
    const HELD_AGAINST: usize = 512;

    /// Which of `points` lie within `reach` of a face of `body`.
    fn within(body: &Body, points: &[[f64; 3]], reach: f64) -> Result<Vec<bool>> {
        let form = body.ops_body_result("distance to faces", || KernelError::Invalid("distance to faces: a mesh body".into()))?;
        let (ops, order) = &*form;
        let faces = ops.face_distances_within(order, points, reach).map_err(|e| crate::body::ops_failure("distance to faces", e))?;
        Ok((0..points.len()).map(|i| faces.iter().any(|f| f.get(i).copied().flatten().is_some_and(|d| d <= reach))).collect())
    }

    /// How far one vertex for two crossings can move the result's walls, in mm, at most: the crossings
    /// it holds are up to 0.01 mm apart.
    const MOVED: f64 = 0.02;

    /// The refusal of `made`, `a` op `b` where an edge crossed a face twice close together, if a
    /// point of those spread over the faces of `a` and `b` proves it wrong ([`refuted`]): with a
    /// vertex for each crossing or with one for both, edges there can close a wrong piece that passes
    /// the check. A point within [`MOVED`] of both bodies' faces says nothing: the result's own wall
    /// can run past it on either side there. Where an edge of `a` or `b` is looser than that, as an
    /// imported one can be, its tolerance is what the result's walls can be off by (#39348). Nor does
    /// a point that belongs on the result's own wall and has that wall within as much: on a tube of a
    /// quarter of a millimetre the wall can lie further off than the result's tolerance, and the
    /// result still be right.
    ///
    /// # Errors
    /// Where the points cannot be had, or the work was stopped.
    fn held_against(a: &Body, b: &Body, op: BoolOp, made: Option<&Body>) -> Result<Option<KernelError>> {
        let mut points: Vec<[f64; 3]> = Vec::new();
        for body in [a, b] {
            // (a spacing this small is coarsened to give the most points allowed)
            points.extend(body.area_samples(1e-3, HELD_AGAINST)?.points.into_iter().map(|p| p.point));
        }
        let loosest = |body: &Body| (0..body.edge_count()).filter_map(|e| body.edge_tolerance(e)).fold(0.0, f64::max);
        let moved = MOVED.max(loosest(a)).max(loosest(b));
        let (by_a, by_b) = (within(a, &points, moved)?, within(b, &points, moved)?);
        let points: Vec<_> = points.into_iter().zip(by_a.into_iter().zip(by_b)).filter(|(_, (a, b))| !(*a && *b)).map(|(p, _)| p).collect();
        Ok(refuted(a, b, op, made, &points, moved))
    }

    /// Whether `made` is an answer no point proves wrong ([`held_against`]). `false` where that
    /// cannot be told, `true` for stopped work.
    fn agrees(a: &Body, b: &Body, op: BoolOp, made: std::result::Result<Option<&Body>, &KernelError>) -> bool {
        match made.map(|made| held_against(a, b, op, made)) {
            Ok(Ok(wrong)) => wrong.is_none_or(|e| stopped(&e)),
            Ok(Err(e)) => stopped(&e),
            Err(e) => stopped(e),
        }
    }

    /// The refusal of `made` where a point proves it wrong ([`held_against`]), or the stop where the
    /// work was stopped. `None` where none does, or where that cannot be told.
    fn disproved(a: &Body, b: &Body, op: BoolOp, made: std::result::Result<Option<&Body>, &KernelError>) -> Option<KernelError> {
        held_against(a, b, op, made.ok()?).unwrap_or_else(|e| stopped(&e).then_some(e))
    }

    /// `look` at the answer `made`, without the kernel forms it leaves on the body. A look can fill in
    /// what its form lacks and widen tolerances there, and what follows the boolean reads that form: the
    /// two pieces of a plane split along a graze were then no longer joined to one face
    /// ([`Body::regularize_certified_planar_faces`], #39348).
    fn leaving_no_form<T>(made: Option<&Body>, look: impl FnOnce() -> T) -> T {
        let before = made.map(Body::kernel_forms_snapshot);
        let seen = look();
        if let (Some(body), Some(before)) = (made, before) {
            body.release_kernel_forms_since(before);
        }
        seen
    }

    /// `op` as SMLib names it.
    fn kind(op: BoolOp) -> BooleanOp {
        match op {
            BoolOp::Union => BooleanOp::Union,
            BoolOp::Cut => BooleanOp::Subtract,
            BoolOp::Intersect => BooleanOp::Intersect,
        }
    }

    /// `attempt`, tried again with the spheres read the other ways where one of `operands` has a
    /// spherical face and the first answer fails `passes`: every latitude taken from the distance
    /// to the axis (#37283), then faces grown over each other up to a pole too, with either latitude (#35230)
    /// ([`solidcore_ops::session::settling_latitudes`]). Where one of them is one whole ball and none
    /// of those passes, it is tried last with the ball turned about its centre, its poles and seam
    /// elsewhere ([`solidcore_ops::session::settling_turned_balls`], #32271).
    ///
    /// `attempt` makes the operation, with its whole balls turned as it is told ([`turned`]).
    fn settled<T>(operands: &[&Body], mut attempt: impl FnMut(Option<BallTurn>) -> T, passes: impl Fn(&T) -> bool) -> T {
        if !operands.iter().any(|b| has_ball_face(b)) {
            return attempt(None);
        }
        let made = solidcore_ops::session::settling_latitudes(|| attempt(None), &passes);
        if operands.iter().any(|b| is_whole_ball(b)) {
            solidcore_ops::session::settling_turned_balls(made, |turn| attempt(Some(turn)), passes)
        } else {
            made
        }
    }

    /// `operand`, turned about its centre by `turn` where it is one whole ball. A turned copy keeps
    /// its face and edges in their order, so the operand's numbering stays its own.
    fn turned((brep, order): Operand, turn: Option<BallTurn>) -> Result<Operand> {
        let Some(turn) = turn else { return Ok((brep, order)) };
        let ball = brep.turned_ball(turn).map_err(|e| failed("operand", e))?;
        Ok((ball.map_or(brep, std::sync::Arc::new), order))
    }

    /// Whether the only face of `body` is spherical: one whole ball, or a sheet cut from one, which is not turned.
    fn is_whole_ball(body: &Body) -> bool {
        has_ball_face(body) && body.kernel_record().faces.len() == 1
    }

    /// Whether the feature takes the answer of a boolean of `operands`: a body the full check
    /// accepts or that fails only what `operands` already fail
    /// ([`would_keep`](crate::validation::would_keep)), an empty result, or stopped work. The
    /// check of a step that leaves it to the end of the feature is made here and kept with the
    /// body, so the feature's end does not check the body again. A solid turned inside out can
    /// pass the check, so the body is to measure as well ([`measures`]).
    fn passes(r: std::result::Result<Option<&Body>, &KernelError>, operands: &[&Body]) -> bool {
        match r {
            Ok(Some(body)) => {
                let kept = crate::validation::step() != Step::Defer
                    || crate::validation::would_keep("SMLib boolean", body, operands).unwrap_or_else(|e| stopped(&e));
                kept && measures(body)
            }
            Ok(None) => true,
            Err(e) => stopped(e),
        }
    }

    /// Whether `body` has a measure: a solid of positive volume, or a sheet, which has none and
    /// measures 0. Its volume is integrated, and kept with the body, only where the cheap answer
    /// does not settle it. `true` for stopped work, which is not to be tried again.
    fn measures(body: &Body) -> bool {
        crate::blend::clearly_encloses_volume(body) || integrates(body)
    }

    /// Whether the volume of `body` integrates. Beside a pole a trim within its tolerance can
    /// still sweep far round it, and a body that passes the check then has no measure (#29854).
    /// `true` for stopped work, which is not to be tried again.
    fn integrates(body: &Body) -> bool {
        body.measured_volume().map_or_else(|e| stopped(&e), |_| true)
    }

    /// Whether `made` is in no more pieces than `of`, the body it was made from (or is no body).
    /// Split at a corner exactly the tolerance off an edge, a wall that thin can come off its
    /// block as a solid of its own, two faces that meet all round: the full check accepts the
    /// two together, and refuses that sheet once a design keeps each piece as a body. Such a
    /// boolean is tried again without the split
    /// ([`solidcore_ops::session::settling_splits`], #27209).
    fn whole(made: Option<&Body>, of: &Body) -> bool {
        made.is_none_or(|made| made.material_region_count() <= of.material_region_count().max(1))
    }

    /// Whether the answer of a boolean stands, asked where a contact in it was in doubt: a body
    /// the full check accepts, an empty result, or stopped work. A step that leaves its check to
    /// the end of the feature is checked here, while the operation can still be done another way.
    fn stands(r: std::result::Result<Option<&Body>, &KernelError>) -> bool {
        match r {
            // (at [`Step::Check`] the operation has checked its result already)
            Ok(Some(body)) if crate::validation::step() == Step::Defer => match crate::validation::check_decoded("SMLib boolean", body.record()) {
                Ok(check) => matches!(check, crate::validation::DecodedCheck::Valid),
                Err(e) => stopped(&e),
            },
            Ok(_) => true,
            Err(e) => stopped(e),
        }
    }

    /// Whether `e` is work that was stopped, not an answer about the bodies.
    pub(crate) fn stopped(e: &KernelError) -> bool {
        matches!(e, KernelError::Stopped(_)) || crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
    }

    /// [`boolean`] with the contacts read as this thread's calls read them, tried again where two
    /// edges that cross by a hair may need it
    /// ([`solidcore_ops::session::settling_short_lines`], #29806), or once with whole balls
    /// [`turned`] by `turn`: a turned ball's try starts no other.
    pub(crate) fn boolean_as_read(a: &Body, b: &Body, op: BoolOp, turn: Option<BallTurn>) -> Result<Option<Body>> {
        if turn.is_some() {
            return boolean_once(a, b, op, turn);
        }
        solidcore_ops::session::settling_short_lines(|| boolean_once(a, b, op, None), |r| stands(r.as_ref().map(Option::as_ref)))
    }

    /// One try of [`boolean_as_read`].
    fn boolean_once(a: &Body, b: &Body, op: BoolOp, turn: Option<BallTurn>) -> Result<Option<Body>> {
        #[cfg(test)]
        TRIES.set(TRIES.get() + 1);
        a.require_brep("a boolean")?;
        b.require_brep("a boolean")?;
        let shaft = if op == BoolOp::Cut
            && b.kernel_record().faces.iter().any(|face| matches!(face.surface, solidcore_record::brep::Surface::Sweep { .. }))
        {
            smlib_screw_cut_operand(a)?
        } else {
            None
        };
        // Solids an operand keeps apart where they touch along an edge go in sharing it (#14419);
        // where that fails, the operands go in as the record keeps them, as before.
        let (shared_a, shared_b) = (smlib_shared_operand_ordered(a)?.map(made), smlib_shared_operand_ordered(b)?.map(made));
        if shared_a.is_some() || shared_b.is_some() {
            let sa = match shared_a.or_else(|| shaft.clone()) {
                Some(s) => s,
                None => smlib_operand_ordered(a)?,
            };
            let sb = match shared_b {
                Some(s) => s,
                None => smlib_operand_ordered(b)?,
            };
            match combine(a, b, turned(sa, turn)?, turned(sb, turn)?, op, turn) {
                Ok(r) => return Ok(r),
                Err(e) => log::debug!(target: "smlib", "boolean with touching solids shared: {e}"),
            }
        }
        let sa = match shaft {
            Some(sa) => sa,
            None => smlib_operand_to_consume(a)?,
        };
        combine(a, b, turned(sa, turn)?, turned(smlib_operand_to_consume(b)?, turn)?, op, turn)
    }

    /// [`boolean`] of `a` and `b` as SMLib's `sa` and `sb`, each with its numbering and [`turned`]
    /// by `turn` already.
    fn combine(a: &Body, b: &Body, (sa, oa): Operand, (sb, ob): Operand, op: BoolOp, turn: Option<BallTurn>) -> Result<Option<Body>> {
        let kind = kind(op);
        // The operands tagged and combined, the tagged copies consumed (solidcore#3359). Where the
        // step is not checked now, an operand made for this operation alone (not a body's kept
        // form) is handed over and tagged itself, not copied first: nothing reads it after.
        let step = crate::validation::step();
        let (r, check_operands) = if step == Step::Check {
            let Some(r) = sa.boolean_tagged(&sb, kind).map_err(|e| failed("operation", e))? else { return Ok(None) };
            (r, Some((sa, sb)))
        } else {
            let taken = |s: &mut Option<std::sync::Arc<solidcraft_smlib::Brep>>| match s.take().map(std::sync::Arc::try_unwrap) {
                Some(Ok(owned)) => Some(Err(owned)),
                Some(Err(shared)) => {
                    *s = Some(shared);
                    None
                }
                None => None,
            };
            let (mut ka, mut kb) = (Some(sa), Some(sb));
            let (oa, ob) = (taken(&mut ka), taken(&mut kb));
            let a_in = match (oa, ka.as_deref()) {
                (Some(owned), _) => owned,
                (None, Some(shared)) => Ok(shared),
                (None, None) => return Err(KernelError::Internal("SMLib boolean: an operand went missing".into())),
            };
            let b_in = match (ob, kb.as_deref()) {
                (Some(owned), _) => owned,
                (None, Some(shared)) => Ok(shared),
                (None, None) => return Err(KernelError::Internal("SMLib boolean: an operand went missing".into())),
            };
            let first = solidcraft_smlib::Brep::boolean_tagged_owned(a_in, b_in, kind);
            let outcome = match first {
                Ok(r) => Ok(r),
                Err(ref err)
                    if op == BoolOp::Union
                        && (ka.is_none() || kb.is_none())
                        && (matches!(err, solidcraft_smlib::Error::NotSolid)
                            || matches!(
                                err,
                                solidcraft_smlib::Error::Solidcore(msg)
                                    if msg.contains("boolean::merge::p2::make_faceuse") && msg.contains("no radial edge use")
                            )) =>
                {
                    let retry_a = match ka {
                        Some(s) => Ok(s),
                        None => smlib_operand_ordered(a).and_then(|s| turned(s, turn)).map(|(s, _)| s),
                    };
                    let retry_b = match kb {
                        Some(s) => Ok(s),
                        None => smlib_operand_ordered(b).and_then(|s| turned(s, turn)).map(|(s, _)| s),
                    };
                    match (retry_a, retry_b) {
                        (Ok(ra), Ok(rb)) => match ra.boolean_tagged(&rb, kind) {
                            ok @ Ok(Some(_)) => ok,
                            Err(e @ solidcraft_smlib::Error::Cancelled(_)) => Err(e),
                            _ => first,
                        },
                        _ => first,
                    }
                }
                err => err,
            };
            let Some(r) = outcome.map_err(|e| failed("operation", e))? else {
                return Ok(None);
            };
            (r, None)
        };
        let (body, or) = body_from_smlib_ordered(&r)?;
        let body = body.sharing_geometry_with(&[a, b]);
        let history = match (oa, ob, or) {
            (Some(oa), Some(ob), Some(or)) => r.history().map_err(|e| failed("history", e))?.history(&[oa, ob], &or).map(Some).unwrap_or_else(|e| {
                log::debug!(target: "smlib", "boolean history: {e}");
                None
            }),
            _ => None,
        };
        let body = with_history(body, history, a, b);
        if let Some((sa, sb)) = check_operands {
            checked_decoded(&body, &[&sa, &sb], &[a, b], (op == BoolOp::Cut).then_some((a, b)))?;
        }
        if step == Step::Defer && op == BoolOp::Cut {
            return Ok(Some(body.left_cut_unchecked("SMLib boolean", &[a, b], a.solid_id())));
        }
        Ok(Some(left(body, step, &[a, b])))
    }

    /// The union of `bodies` in one SMLib call, each tagged as its own operand, checked once:
    /// the result's history is over `bodies` in order. At least one body. Tried again as
    /// [`boolean`] is.
    pub(crate) fn union_all(bodies: &[&Body]) -> Result<Body> {
        let guarded = bodies.iter().any(|b| has_ball_face(b));
        let beyond = |r: &Result<Body>| match (r, bodies) {
            (Ok(made), [a, b]) => [*a, *b].into_iter().any(is_whole_ball) && holds_a_ball_twice(made, a, b),
            _ => false,
        };
        let lost = |r: &Result<Body>| beyond(r) || (guarded && r.as_ref().is_ok_and(|made| lost_a_piece(made, bodies)));
        let contacts = |turn| {
            let whole = |r: &Result<Body>| bodies.first().is_none_or(|first| whole(r.as_ref().ok(), first));
            solidcore_ops::session::settling_splits(|| union_all_as_read(bodies, turn), |r| stands(r.as_ref().map(Some)) && !lost(r), whole)
        };
        let passes = |r: &Result<Body>| passes(r.as_ref().map(Some), bodies) && !lost(r);
        let integrates = |r: &Result<Body>| passes(r) && r.as_ref().map_or(true, integrates);
        let once = |turn: Option<BallTurn>| {
            let made = solidcore_ops::session::settling_poles(|| contacts(turn), integrates);
            let wrong = turn.is_some() && passes(&made) && made.as_ref().is_ok_and(|body| wrong_at_its_ball(BoolOp::Union, Some(body), bodies));
            if wrong { Err(wrong_beside_a_ball()) } else { made }
        };
        let attempt = || settled(bodies, once, passes);
        // (only the union of two can be held against points of its pieces)
        let made = match bodies {
            [a, b] => solidcore_ops::session::settling_grazes(
                attempt,
                |r| leaving_no_form(r.as_ref().ok(), || passes(r)),
                |r| leaving_no_form(r.as_ref().ok(), || disproved(a, b, BoolOp::Union, r.as_ref().map(Some)).map(Err)),
                |r| leaving_no_form(r.as_ref().ok(), || agrees(a, b, BoolOp::Union, r.as_ref().map(Some))),
            ),
            _ => attempt(),
        };
        if beyond(&made) {
            Err(wrong_beside_a_ball())
        } else if lost(&made) {
            Err(lost_material())
        } else {
            made.map_err(|e| naming_a_fold(e, bodies))
        }
    }

    /// [`union_all`] with the contacts read as this thread's calls read them, tried again, or with
    /// whole balls [`turned`] by `turn` once, as [`boolean_as_read`] is.
    fn union_all_as_read(bodies: &[&Body], turn: Option<BallTurn>) -> Result<Body> {
        if turn.is_some() {
            return union_all_once(bodies, turn);
        }
        solidcore_ops::session::settling_short_lines(|| union_all_once(bodies, None), |r| stands(r.as_ref().map(Some)))
    }

    /// One try of [`union_all_as_read`].
    fn union_all_once(bodies: &[&Body], turn: Option<BallTurn>) -> Result<Body> {
        if bodies.len() > solidcraft_smlib::MAX_UNION_BREPS {
            return Err(KernelError::Invalid(format!("a union takes at most {} bodies", solidcraft_smlib::MAX_UNION_BREPS)));
        }
        let mut shared = Vec::with_capacity(bodies.len());
        for body in bodies {
            body.require_brep("a union")?;
            shared.push(smlib_shared_operand_ordered(body)?.map(made));
        }
        // As in [`boolean`]: shared where an operand has touching solids, else as before.
        if shared.iter().any(Option::is_some) {
            let mut operands = Vec::with_capacity(bodies.len());
            for (body, s) in bodies.iter().zip(shared) {
                operands.push(match s {
                    Some(s) => s,
                    None => smlib_operand_ordered(body)?,
                });
            }
            match unite(bodies, operands, turn) {
                Ok(r) => return Ok(r),
                Err(e) => log::debug!(target: "smlib", "union with touching solids shared: {e}"),
            }
        }
        let operands = bodies.iter().map(|&body| smlib_operand_ordered(body)).collect::<Result<Vec<_>>>()?;
        unite(bodies, operands, turn)
    }

    /// [`union_all`] of `bodies` as SMLib's `given`, in order, each with its numbering and
    /// [`turned`] by `turn` first.
    fn unite(bodies: &[&Body], given: Vec<Operand>, turn: Option<BallTurn>) -> Result<Body> {
        let mut operands = Vec::with_capacity(given.len());
        let mut orders = Some(Vec::with_capacity(given.len()));
        for given in given {
            let (s, order) = turned(given, turn)?;
            operands.push(s);
            orders = orders.zip(order).map(|(mut v, o)| {
                v.push(o);
                v
            });
        }
        let operand_refs: Vec<&solidcraft_smlib::Brep> = operands.iter().map(|s| &**s).collect();
        // The operands tagged each as its own and united, the tagged copies consumed (solidcore#3359).
        let r = solidcraft_smlib::Brep::union_all_tagged(&operand_refs).map_err(|e| failed("operation", e))?;
        let step = crate::validation::step();
        let (body, or) = body_from_smlib_ordered(&r)?;
        let body = body.sharing_geometry_with(bodies);
        let history = match (orders, or) {
            (Some(orders), Some(or)) => r.history().map_err(|e| failed("history", e))?.history(&orders, &or).map(Some).unwrap_or_else(|e| {
                log::debug!(target: "smlib", "union history: {e}");
                None
            }),
            _ => None,
        };
        let body = body.with_checked_history(history, &record::counts(bodies));
        if step == Step::Check {
            checked_decoded(&body, &operand_refs, bodies, None)?;
        }
        Ok(left(body, step, bodies))
    }

    /// `body`, the result of combining `operands`, marking its check for the end of its feature
    /// when the step left it there.
    fn left(body: Body, step: Step, operands: &[&Body]) -> Body {
        if step == Step::Defer { body.left_unchecked("SMLib boolean", operands) } else { body }
    }

    /// An error when SMLib's check refuses `body` as [`Body::smlib`] imports it (for a
    /// non-manifold result, already the separate solids export split it into; #22138).
    fn checked_decoded(body: &Body, operands: &[&solidcraft_smlib::Brep], bodies: &[&Body], cut: Option<(&Body, &Body)>) -> Result<()> {
        let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded("SMLib boolean", body.record())? else {
            return Ok(());
        };
        // Each operand may be its body's own form, shared (`crate::native::smlib_operand_ordered`).
        let checks: Vec<_> = operands.iter().map(|s| crate::validation::operand_check(crate::validation::Judged::Open(s), &detail)).collect();
        if crate::validation::accepts_inherited(Some(body), &detail, &checks, bodies)
            || cut.is_some() && crate::validation::cut_keeps_untouched_fold(body, &detail, &checks)
        {
            return Ok(());
        }
        let face = cut.and_then(|(a, b)| {
            crate::validation::grazing_cut_face(body, &detail, &checks, a.face_count(), b.face_count()).map(|face| (a.solid_id(), face))
        });
        let detail = crate::validation::with_fold_note(&detail, &checks);
        let detail = crate::validation::with_boolean_note(&detail, &checks);
        let why = crate::validation::refuses(checks.into_iter());
        Err(crate::validation::cut_refusal(format!("SMLib boolean: {why}: {detail}"), face))
    }

    /// `body` with `history` where it describes `body` made from `a` and `b`.
    fn with_history(body: Body, history: Option<History>, a: &Body, b: &Body) -> Body {
        body.with_checked_history(history, &record::counts(&[a, b]))
    }
}
