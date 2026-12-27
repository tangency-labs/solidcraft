//! Booleans: solidcore-ops' ([`solidcore_ops::boolean`]), on copies of the operands.
//!
//! solidcore-ops' booleans take their operands by value, as the kernel does: it edits the first
//! and consumes the second. A SolidCraft body never changes, so every operation here copies its
//! operands first ([`Body::copy`], `SmApiBrepCopy`).

use solidcore_ops::boolean as ops;

use super::Body;
use super::call;
use crate::{BooleanOp, Error, Result};

fn operation(op: BooleanOp) -> ops::BooleanOp {
    match op {
        BooleanOp::Union => ops::BooleanOp::Union,
        BooleanOp::Subtract => ops::BooleanOp::Subtract,
        BooleanOp::Intersect => ops::BooleanOp::Intersect,
    }
}

/// What a failure's dump calls the first operands.
const OPERANDS: [&str; 4] = ["a", "b", "c", "d"];

fn operands<'a>(bodies: &[&'a Body]) -> Vec<(&'static str, &'a Body)> {
    bodies.iter().enumerate().map(|(n, &b)| (OPERANDS.get(n).copied().unwrap_or("operand"), b)).collect()
}

/// Fails when a panic left an operand half-edited: it is never used again.
fn usable(call: &'static str, bodies: &[&Body]) -> Result<()> {
    if bodies.iter().any(|b| b.kernel_left_unfinished()) {
        return Err(Error::Internal(format!("{call}: the body was left unfinished by an earlier panic")));
    }
    Ok(())
}

/// A copy of each operand, for the operation to consume.
fn copies(bodies: &[&Body]) -> Result<Vec<Body>> {
    bodies.iter().map(|b| call::ops("SmApiBrepCopy", || b.copy())).collect()
}

/// `a` op `b`: `None` when the result is empty, [`Error::NotSolid`] when solid operands give a
/// body that is not closed (solids touching along an edge or at a vertex are closed).
pub(crate) fn boolean(a: &Body, b: &Body, op: BooleanOp) -> Result<Option<Body>> {
    usable("SmApiBoolean", &[a, b])?;
    if op == BooleanOp::Union {
        return call::ops_on("SmApiBoolean", &operands(&[a, b]), || ops::union_copies(a, b));
    }
    if op == BooleanOp::Intersect {
        return call::ops_on("SmApiBoolean", &operands(&[a, b]), || ops::intersect_copies(a, b));
    }
    let mut c = copies(&[a, b])?.into_iter();
    let (Some(ca), Some(cb)) = (c.next(), c.next()) else { return Err(Error::Argument) };
    call::ops_on("SmApiBoolean", &operands(&[a, b]), || ops::boolean(ca, cb, operation(op)))
}

/// The first of `points` that shows `result` is not `a` op `b`, whose walls may lie `reach` off
/// ([`ops::refuting_point`]).
pub(crate) fn refuting_point(a: &Body, b: &Body, op: BooleanOp, result: Option<&Body>, points: &[[f64; 3]], reach: f64) -> Result<Option<[f64; 3]>> {
    call::ops_on("classify_points", &operands(&[a, b]), || ops::refuting_point(a, b, operation(op), result, points, reach))
}

/// [`ops::union_copies`] of `a` and `b` within [`crate::stop::SECOND_TRY_EVALUATIONS`], for a join that has left
/// the solid open once: `None` past them.
fn repeated(a: &Body, b: &Body) -> Option<solidcore_ops::Result<Option<Body>>> {
    let (made, spent) = crate::stop::within_evaluations(crate::stop::SECOND_TRY_EVALUATIONS, || match crate::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, || ops::union_copies(a, b)),
        None => ops::union_copies(a, b),
    });
    (!spent).then_some(made)
}

/// The union of `a` and `b` after [`ops::boolean`] refused it with `refused`: after a leak only the
/// other way round where [`ops::union_copies`] would first repeat the union just tried (#41550),
/// else [`ops::union_copies`]. Its first union can hold where [`ops::boolean`] placed a face by
/// its own rule (#42255), and can fail another way than by a leak, after which it does not try
/// the other way round: after a leak that is tried then too.
fn union_again(a: &Body, b: &Body, refused: &Error) -> solidcore_ops::Result<Option<Body>> {
    use solidcore_ops::Error as Ops;
    match refused {
        Error::SolidLeaks { by_rule: false, .. } => ops::union_after_leak(a, b),
        Error::SolidLeaks { by_rule: true, .. } => match repeated(a, b) {
            // built, stopped, or refused after the other way round
            Some(answer @ (Ok(Some(_)) | Err(Ops::Cancelled | Ops::OutOfFuel { .. } | Ops::SolidLeaks { .. } | Ops::NotSolid))) => answer,
            _ => ops::union_after_leak(a, b),
        },
        _ => ops::union_copies(a, b),
    }
}

/// [`boolean`] of `a` and `b` tagged as operands 0 and 1 ([`super::history::tag`]): the tagged
/// copies are the operation's to consume, so they are not copied again. A boolean of tagged
/// copies made them and then copied them both, the larger operand's copy as dear as the
/// boolean on a body of many faces (solidcore#3359). On a union or intersection radial-sector
/// failure, retries via [`ops::union_copies`] / [`ops::intersect_copies`] on fresh tagged copies
/// so tagged operations keep the same recovery as [`boolean`] (#21114) without copying on the
/// fast path. A union that is [`Error::NotSolid`] is tried again the same way (#38420); one that
/// leaves a solid open to the outside ([`Error::is_solid_leak`]) only the other way round
/// ([`union_again`]). A failure's dump gets `a` and `b`.
pub(crate) fn boolean_tagged(a: &Body, b: &Body, op: BooleanOp) -> Result<Option<Body>> {
    usable("SmApiBoolean", &[a, b])?;
    let ta = super::history::tag(a, 0)?;
    let tb = super::history::tag(b, 1)?;
    let first = call::ops_on("SmApiBoolean", &operands(&[a, b]), || ops::boolean(ta, tb, operation(op)));
    if !matches!(op, BooleanOp::Union | BooleanOp::Intersect) {
        return first;
    }
    let Err(ref err) = first else {
        return first;
    };
    if !(err.is_radial_sector_failure() || op == BooleanOp::Union && (matches!(err, Error::NotSolid) || err.is_solid_leak())) {
        return first;
    }
    let ta = super::history::tag(a, 0)?;
    let tb = super::history::tag(b, 1)?;
    let retry = match op {
        BooleanOp::Union => call::ops_on("SmApiBoolean", &operands(&[a, b]), || union_again(&ta, &tb, err)),
        BooleanOp::Intersect => call::ops_on("SmApiBoolean", &operands(&[a, b]), || ops::intersect_copies(&ta, &tb)),
        BooleanOp::Subtract => return first,
    };
    match retry {
        ok @ Ok(Some(_)) => ok,
        ok @ Ok(None) if op == BooleanOp::Intersect => ok,
        Err(e @ Error::Cancelled(_)) => Err(e),
        _ => first,
    }
}

/// [`boolean_tagged`] of operands each either read (`Ok`) or handed over by the caller, who never
/// reads it again (`Err`): a handed-over operand is tagged itself instead of a copy of it
/// ([`super::history::tag_owned`]), the copy [`boolean_tagged`] would make of it skipped. The
/// tagged bodies are the same either way, so the result is. Bodies are handed over only while no
/// failure dump folder is set ([`super::dump::dumping`]); a failure's dump gets the read operands.
/// When both operands are read (`Ok`), a union radial-sector failure, [`Error::NotSolid`] or solid leak retries via
/// [`union_again`] on fresh tagged copies, matching [`boolean_tagged`].
pub(crate) fn boolean_tagged_owned(a: std::result::Result<&Body, Body>, b: std::result::Result<&Body, Body>, op: BooleanOp) -> Result<Option<Body>> {
    let read: Vec<&Body> = [&a, &b].into_iter().filter_map(|x| x.as_ref().ok().copied()).collect();
    let owned: Vec<&Body> = [&a, &b].into_iter().filter_map(|x| x.as_ref().err()).collect();
    usable("SmApiBoolean", &read)?;
    usable("SmApiBoolean", &owned)?;
    let shared_pair = match (&a, &b) {
        (Ok(sa), Ok(sb)) => Some((*sa, *sb)),
        _ => None,
    };
    let tag = |x: &std::result::Result<&Body, Body>, n: usize| -> Option<Result<Body>> { x.as_ref().ok().map(|x| super::history::tag(x, n)) };
    let (ta, tb) = (tag(&a, 0), tag(&b, 1));
    let inputs: Vec<(&'static str, &Body)> = [(OPERANDS.first(), &a), (OPERANDS.get(1), &b)]
        .into_iter()
        .filter_map(|(name, x)| x.as_ref().ok().map(|x| (name.copied().unwrap_or("operand"), *x)))
        .collect();
    let ta = match (ta, a) {
        (Some(t), _) => t?,
        (None, Err(owned)) => super::history::tag_owned(owned, 0)?,
        (None, Ok(_)) => return Err(Error::Argument),
    };
    let tb = match (tb, b) {
        (Some(t), _) => t?,
        (None, Err(owned)) => super::history::tag_owned(owned, 1)?,
        (None, Ok(_)) => return Err(Error::Argument),
    };
    let first = call::ops_on("SmApiBoolean", &inputs, || ops::boolean(ta, tb, operation(op)));
    if op != BooleanOp::Union {
        return first;
    }
    let Err(ref err) = first else {
        return first;
    };
    let Some((sa, sb)) = shared_pair else {
        return first;
    };
    if !(err.is_radial_sector_failure() || matches!(err, Error::NotSolid) || err.is_solid_leak()) {
        return first;
    }
    let ta = super::history::tag(sa, 0)?;
    let tb = super::history::tag(sb, 1)?;
    match call::ops_on("SmApiBoolean", &operands(&[sa, sb]), || union_again(&ta, &tb, err)) {
        ok @ Ok(Some(_)) => ok,
        Err(e @ Error::Cancelled(_)) => Err(e),
        _ => first,
    }
}

/// The union of copies of `bodies`, pairwise, level by level (an odd one carried to the next
/// level as it is): at least one body and at most [`crate::MAX_UNION_BREPS`].
///
/// Not upstream: when the level-by-level union fails with the classification's own typed
/// refusal ([`Error::NotOneFoot`], `compute_point_parameters` finding no single nearest point
/// on a face's surface) or a shared-edge radial-sector failure in `make_faceuse`, the same
/// bodies are united once more on fresh copies, one at a time against the result so far
/// ([`union_one_by_one`]). The union of solids is the same set whichever pairing computes it,
/// and a pair the level scheme cannot classify may classify fine against the accumulated body,
/// or recover via [`ops::union_copies`], so a join of many bodies that fails one pairing is
/// built instead of refused (SolidCraft issue #16552). Any other failure — a deliberate refusal
/// such as the solid leak, an unported step, a cancellation — keeps its own error; so does a
/// failure of the retry.
pub(crate) fn union_all(bodies: &[&Body]) -> Result<Body> {
    if bodies.is_empty() || bodies.len() > crate::MAX_UNION_BREPS {
        return Err(Error::Argument);
    }
    usable("smlib_boolean_union_all", bodies)?;
    let c = copies(bodies)?;
    match call::ops_on("smlib_boolean_union_all", &operands(bodies), || ops::union_all(c)) {
        Ok(b) => Ok(b),
        Err(first @ Error::NotOneFoot { .. }) => {
            let fresh = copies(bodies)?;
            match union_one_by_one(fresh) {
                Ok(b) => Ok(b),
                // the retry's own classification refusal keeps the level scheme's; any other
                // failure of the retry - a deliberate refusal, an unported step, a cancellation -
                // is the answer, not masked by the level scheme's refusal
                Err(Error::NotOneFoot { .. }) => Err(first),
                Err(e) => Err(e),
            }
        }
        Err(first) if first.is_radial_sector_failure() => {
            let fresh = copies(bodies)?;
            match union_one_by_one(fresh) {
                Ok(b) => Ok(b),
                Err(e @ Error::Cancelled(_)) => Err(e),
                Err(_) => Err(first),
            }
        }
        Err(first) => Err(first),
    }
}

/// Not upstream: the same bodies united one at a time, each into the result so far. A pair that
/// fails the classification's typed refusal ([`Error::NotOneFoot`]) is put aside until the
/// others are in (a later union may classify the pair that failed now); one that still fails
/// then fails the retry. Any other failure — a deliberate refusal, an unported step — fails the
/// retry with its own error at once, so it is neither deferred nor masked by the level scheme's
/// refusal. Each union works on a copy of the result so far and a copy of the body, so a failed
/// union leaves both ready to try again.
fn union_one_by_one(bodies: Vec<Body>) -> Result<Body> {
    let mut bodies = bodies.into_iter();
    let Some(mut acc) = bodies.next() else { return Err(Error::Argument) };
    let mut deferred = Vec::new();
    for b in bodies {
        match boolean_pair(&acc, &b) {
            Ok(Some(u)) => acc = u,
            Ok(None) => return Err(Error::Empty),
            Err(Error::NotOneFoot { .. }) => deferred.push(b),
            Err(e) => return Err(e),
        }
    }
    for b in deferred {
        acc = boolean_pair(&acc, &b)?.ok_or(Error::Empty)?;
    }
    Ok(acc)
}

/// A union of two bodies on copies, using [`ops::union_copies`] so pairwise retries keep
/// radial-sector recovery (the result is `None` only where a union of nonempty solids never
/// lands: an empty body).
fn boolean_pair(a: &Body, b: &Body) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    call::ops_on("smlib_boolean_union_all", &inputs, || ops::union_copies(a, b))
}

/// [`union_all`] of `bodies` tagged each as its own operand, in order
/// ([`super::history::tag`]): the tagged copies are the union's to consume, so they are not
/// copied again, as in [`boolean_tagged`]. Keeps [`union_all`]'s `NotOneFoot` and
/// radial-sector one-by-one retries (#16552) on fresh tagged copies. A failure's dump gets
/// `bodies`.
pub(crate) fn union_all_tagged(bodies: &[&Body]) -> Result<Body> {
    if bodies.is_empty() || bodies.len() > crate::MAX_UNION_BREPS {
        return Err(Error::Argument);
    }
    usable("smlib_boolean_union_all", bodies)?;
    let tag_all = || bodies.iter().enumerate().map(|(i, b)| super::history::tag(b, i)).collect::<Result<Vec<_>>>();
    let tagged = tag_all()?;
    match call::ops_on("smlib_boolean_union_all", &operands(bodies), || ops::union_all(tagged)) {
        Ok(b) => Ok(b),
        Err(first @ Error::NotOneFoot { .. }) => {
            let fresh = tag_all()?;
            match union_one_by_one(fresh) {
                Ok(b) => Ok(b),
                Err(Error::NotOneFoot { .. }) => Err(first),
                Err(e) => Err(e),
            }
        }
        Err(first) if first.is_radial_sector_failure() => {
            let fresh = tag_all()?;
            match union_one_by_one(fresh) {
                Ok(b) => Ok(b),
                Err(e @ Error::Cancelled(_)) => Err(e),
                Err(_) => Err(first),
            }
        }
        Err(first) => Err(first),
    }
}

/// `a` op `b` for sheets of planar faces on one plane, on copies: `None` when either has no
/// face or the result is empty.
pub(crate) fn boolean2d(a: &Body, b: &Body, op: BooleanOp) -> Result<Option<Body>> {
    usable("SmApiBoolean2d", &[a, b])?;
    let mut c = copies(&[a, b])?.into_iter();
    let (Some(ca), Some(cb)) = (c.next(), c.next()) else { return Err(Error::Argument) };
    call::ops_on("SmApiBoolean2d", &operands(&[a, b]), || ops::boolean2d(ca, cb, operation(op)))
}

/// `tool`'s edges imprinted on a copy of `body`: `None` when the imprint cut no face of it.
pub(crate) fn imprint(body: &Body, tool: &Body) -> Result<Option<Body>> {
    imprint_by(body, tool, ops::imprint)
}

/// [`imprint`], `None` only when the imprint placed nothing on `body`: an edge placed inside a
/// face without cutting it (an intersection curve that ends inside the face) counts, as does an
/// edge split where the tool touches it.
pub(crate) fn imprint_edges(body: &Body, tool: &Body) -> Result<Option<Body>> {
    imprint_by(body, tool, ops::imprint_edges)
}

/// The imprint `op` gives of copies of `body` and `tool`, `None` where its flag is false.
fn imprint_by(body: &Body, tool: &Body, op: fn(Body, Body) -> solidcore_ops::Result<(Body, bool)>) -> Result<Option<Body>> {
    if std::ptr::eq(body, tool) {
        return Err(Error::Argument);
    }
    usable("SmApiBooleanWithOptions", &[body, tool])?;
    let (imprinted, changed) = call::ops_as("SmApiBooleanWithOptions", &operands(&[body, tool]), call::error, || op(body.copy()?, tool.copy()?))?;
    Ok(changed.then_some(imprinted))
}
