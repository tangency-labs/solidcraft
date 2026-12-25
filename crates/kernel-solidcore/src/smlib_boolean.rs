//! Booleans through SMLib: each operand's schema 4 record built in SMLib and tagged as operand 0
//! or 1, `SmBrep` boolean, the result exported to schema 4 and decoded as a kernel body. The result's history is SMLib's own (its tags carried through the
//! operation), renumbered from SMLib's face and edge order into the operands' and the result's
//! ([`crate::history::History`]'s contract). A result SMLib's own check or the record's geometry
//! check refuses is an error, never a body. Solids an operand's record keeps apart where they
//! touch each other along an edge go into SMLib sharing it, as SMLib made them
//! (`crate::native::smlib_shared_operand_ordered`); where that fails, the operation is done again
//! with the operands as the record keeps them, as before.

#[cfg(test)]
pub(crate) use smlib::tries;
pub(crate) use smlib::{boolean as smlib_boolean, stopped, union_all as smlib_union_all};

mod smlib {
    use solidcore_record::Vec3;
    use solidcraft_geom::prelude::*;
    use solidcraft_smlib::{BooleanOp, CheckLevel};

    use crate::body::{Body, PointClass};
    use crate::history::History;
    use crate::native::{
        body_from_smlib_ordered, smlib_operand_ordered, smlib_operand_to_consume, smlib_screw_cut_operand, smlib_shared_operand_ordered,
    };
    use crate::ops::BoolOp;
    use crate::validation::Step;
    use crate::{KernelError, Result, record};

    #[cfg(test)]
    thread_local! {
        /// For tests: how often this thread ran a boolean of two bodies, further tries counted.
        static TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// For tests: the count of [`TRIES`].
    #[cfg(test)]
    pub(crate) fn tries() -> usize {
        TRIES.get()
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
    /// that reading ([`solidcore_ops::session::settling_contacts`], #36480), and where a body with
    /// a spherical face still fails, up to three times more with its sphere read another way
    /// ([`settled`]). A union of a body with a spherical face that holds less than one of its
    /// pieces is tried again too, and refused where no try holds them ([`lost_a_piece`]).
    pub(crate) fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
        let guarded = op == BoolOp::Union && [a, b].into_iter().any(has_ball_face);
        let lost = |r: &Result<Option<Body>>| guarded && r.as_ref().is_ok_and(|made| made.as_ref().is_some_and(|m| lost_a_piece(m, &[a, b])));
        let contacts = || {
            solidcore_ops::session::settling_splits_held(
                || boolean_as_read(a, b, op),
                |r| stands(r.as_ref().map(Option::as_ref)) && !lost(r),
                |r| whole(r.as_ref().ok().and_then(Option::as_ref), a),
                |r, dips| refuted(a, b, op, r.as_ref().ok()?.as_ref(), dips).map(Err),
            )
        };
        let made = settled(&[a, b], contacts, |r| passes(r.as_ref().map(Option::as_ref), &[a, b]) && !lost(r));
        if lost(&made) {
            return Err(lost_material());
        }
        let made = made.map_err(|e| naming_a_fold(e, &[a, b]))?;
        ends_in_a_gap(&[a, b])?;
        Ok(made)
    }

    /// Whether `body` is a B-rep with a spherical face.
    fn has_ball_face(body: &Body) -> bool {
        !body.is_mesh() && body.kernel_record().faces.iter().any(|f| matches!(f.surface, solidcore_record::brep::Surface::Sphere { .. }))
    }

    /// How much smaller than its largest piece, as a share of it, a union may measure and still
    /// hold it: far above what the volumes are integrated to (1e-8) and what an edge moved within
    /// the bodies' tolerances takes away, far below a face or a piece gone missing.
    const LOST: f64 = 1e-4;

    /// Whether `body`, the union of `pieces`, holds less than the largest of them, which no union
    /// can: its faces were put together wrongly, however valid each is (#38360). A piece or a
    /// union that cannot be measured says nothing here, nor do sheets, which have no volume.
    fn lost_a_piece(body: &Body, pieces: &[&Body]) -> bool {
        let Ok(volume) = body.measured_volume() else { return false };
        let largest = pieces.iter().filter_map(|p| p.measured_volume().ok()).fold(0.0, f64::max);
        volume < largest * (1.0 - LOST)
    }

    /// The refusal of a union that [`lost_a_piece`].
    fn lost_material() -> KernelError {
        KernelError::Failed(
            "SMLib boolean: the joined body would hold less than its largest piece, so material was lost. Move or turn one of the pieces a little and join again".into(),
        )
    }

    /// The refusal of an answer made of `operands` where one of them ends between an edge of another
    /// and a face that edge bounds, at points that should be one and lie further apart than the
    /// kernel takes for one ([`solidcore_ops::record_check::uncovered`]). The edge is then on one
    /// side of that operand and the face on the other: the answer follows the edge, and where the
    /// loose edges are cut away with it, no check of the answer can tell. Only a body's loosest edges
    /// are measured, where they are looser than the body itself or have the most tolerance a body
    /// may have: an edge stated with more is read back at that
    /// ([`crate::native::within_tolerance_limit`]), which may not cover its gap, and a copy of the
    /// part scaled down has the tolerance and the gap scaled alike, so it is covered no better. A
    /// gap or a point that cannot be measured says nothing here.
    fn ends_in_a_gap(operands: &[&Body]) -> Result<()> {
        let most = solidcraft_smlib::flat::MAX_TOLERANCE;
        for (i, body) in operands.iter().enumerate() {
            if body.is_mesh() {
                continue;
            }
            let record = body.kernel_record();
            let loosest = record.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max).min(most);
            if loosest < most && loosest <= record.tolerance {
                continue;
            }
            let Ok(gaps) = solidcore_ops::record_check::uncovered(record, loosest) else { continue };
            if gaps.is_empty() {
                continue;
            }
            let points: Vec<Vec3> = gaps.iter().flatten().map(|p| Vec3::from(*p)).collect();
            for (_, other) in operands.iter().enumerate().filter(|(k, _)| *k != i) {
                let classes = match other.classify_points(&points) {
                    Ok(classes) => classes,
                    Err(e) if stopped(&e) => return Err(e),
                    Err(_) => continue,
                };
                let parted = |c: &[PointClass]| matches!(c, [PointClass::Inside, PointClass::Outside] | [PointClass::Outside, PointClass::Inside]);
                if let Some([p, q]) = classes.chunks_exact(2).position(parted).and_then(|k| gaps.get(k)) {
                    let gap = Vec3::from(*p).dist(Vec3::from(*q));
                    let [x, y, z] = p;
                    return Err(KernelError::Failed(format!(
                        "SMLib boolean: near ({x:.2}, {y:.2}, {z:.2}) an edge of one body lies {gap:.3} mm off its face, and the other body ends between the two, so the result would be wrong there. Make the other body end further from that edge"
                    )));
                }
            }
        }
        Ok(())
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
    fn refuted(a: &Body, b: &Body, op: BoolOp, result: Option<&Body>, dips: &[[f64; 3]]) -> Option<KernelError> {
        if dips.is_empty() {
            return None;
        }
        let at = || -> Result<Option<[f64; 3]>> {
            let (sa, sb, whole) = (a.smlib()?, b.smlib()?, result.map(Body::smlib).transpose()?);
            sa.refuting_point(&sb, kind(op), whole.as_deref(), dips).map_err(|e| failed("operation", e))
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
    /// ([`solidcore_ops::session::settling_latitudes`]).
    fn settled<T>(operands: &[&Body], attempt: impl FnMut() -> T, passes: impl Fn(&T) -> bool) -> T {
        let mut attempt = attempt;
        if operands.iter().any(|b| has_ball_face(b)) { solidcore_ops::session::settling_latitudes(attempt, passes) } else { attempt() }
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
        crate::blend::clearly_encloses_volume(body) || body.measured_volume().map_or_else(|e| stopped(&e), |_| true)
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

    /// [`boolean`] with the contacts read as this thread's calls read them.
    fn boolean_as_read(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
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
            match combine(a, b, sa, sb, op) {
                Ok(r) => return Ok(r),
                Err(e) => log::debug!(target: "smlib", "boolean with touching solids shared: {e}"),
            }
        }
        let sa = match shaft {
            Some(sa) => sa,
            None => smlib_operand_to_consume(a)?,
        };
        combine(a, b, sa, smlib_operand_to_consume(b)?, op)
    }

    /// [`boolean`] of `a` and `b` as SMLib's `sa` and `sb`, each with its numbering.
    fn combine(a: &Body, b: &Body, (sa, oa): Operand, (sb, ob): Operand, op: BoolOp) -> Result<Option<Body>> {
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
                        None => smlib_operand_ordered(a).map(|(s, _)| s),
                    };
                    let retry_b = match kb {
                        Some(s) => Ok(s),
                        None => smlib_operand_ordered(b).map(|(s, _)| s),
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
        let lost = |r: &Result<Body>| guarded && r.as_ref().is_ok_and(|made| lost_a_piece(made, bodies));
        let contacts = || {
            let whole = |r: &Result<Body>| bodies.first().is_none_or(|first| whole(r.as_ref().ok(), first));
            solidcore_ops::session::settling_splits(|| union_all_as_read(bodies), |r| stands(r.as_ref().map(Some)) && !lost(r), whole)
        };
        let made = settled(bodies, contacts, |r| passes(r.as_ref().map(Some), bodies) && !lost(r));
        if lost(&made) {
            return Err(lost_material());
        }
        let made = made.map_err(|e| naming_a_fold(e, bodies))?;
        ends_in_a_gap(bodies)?;
        Ok(made)
    }

    /// [`union_all`] with the contacts read as this thread's calls read them.
    fn union_all_as_read(bodies: &[&Body]) -> Result<Body> {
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
            match unite(bodies, operands) {
                Ok(r) => return Ok(r),
                Err(e) => log::debug!(target: "smlib", "union with touching solids shared: {e}"),
            }
        }
        let operands = bodies.iter().map(|&body| smlib_operand_ordered(body)).collect::<Result<Vec<_>>>()?;
        unite(bodies, operands)
    }

    /// [`union_all`] of `bodies` as SMLib's `given`, in order, each with its numbering.
    fn unite(bodies: &[&Body], given: Vec<Operand>) -> Result<Body> {
        let mut operands = Vec::with_capacity(given.len());
        let mut orders = Some(Vec::with_capacity(given.len()));
        for (s, order) in given {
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
        // Each operand is checked as a copy: a check edits the body it is given, and an operand may
        // be its body's own form, shared (`crate::native::smlib_operand_ordered`).
        let checks: Vec<_> = operands.iter().map(|s| s.try_clone().and_then(|c| c.check_owned(CheckLevel::All))).collect();
        if crate::validation::accepts_inherited(Some(body), &detail, &checks, bodies) {
            return Ok(());
        }
        let face = cut.and_then(|(a, b)| {
            crate::validation::grazing_cut_face(body, &detail, &checks, a.face_count(), b.face_count()).map(|face| (a.solid_id(), face))
        });
        let detail = crate::validation::with_fold_note(&detail, &checks);
        let why = crate::validation::refuses(checks.into_iter());
        Err(crate::validation::cut_refusal(format!("SMLib boolean: {why}: {detail}"), face))
    }

    /// `body` with `history` where it describes `body` made from `a` and `b`.
    fn with_history(body: Body, history: Option<History>, a: &Body, b: &Body) -> Body {
        body.with_checked_history(history, &record::counts(&[a, b]))
    }
}
