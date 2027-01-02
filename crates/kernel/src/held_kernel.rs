//! A kernel the composition root hands the router ([`register`], [`install`]): its bodies are held
//! in its own form ([`solidcraft_kernel_api::HeldBody`]) and read through the kernel interface
//! alone, so a kernel built outside this tree makes bodies with no type the router names
//! (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router asks the kernel first for each operation it routes this way; one the kernel does
//! not take, or answers with an error or a panic (logged), runs on solidcore as it would with no
//! kernel registered, and is counted ([`fallbacks`]). Builds we ship register none.
//!
//! The choice itself and the counts are kept in the kernel interface
//! ([`solidcraft_kernel_api::asked`]): solidcore's adapter asks the kernel from inside its own
//! operations, and it cannot depend on this crate.

use std::sync::Arc;

use solidcraft_kernel_api::HeldKernel;
pub use solidcraft_kernel_api::asked::{
    Counts, Fallback, ThreadKernels, WorkKernel, bypassed, carrying, counts, crossing, fallback, fallbacks, first, for_designs, held_to, instead,
    noted, noting, offered, on_the_programs, register, route, route_for_a_cache, set_for_designs, switch, switch_to_start, thread_kernels, with,
    with_fallback, with_for_designs, work,
};
/// What a composition root hears of each operation asked of a registered kernel, by feature.
pub use solidcraft_kernel_api::asked::{FeatureScope, OpEvent, OpSink, Outcome, feature_scope, set_op_sink};
use solidcraft_kernel_api::route::Route;

/// The environment variable that names the kernel a run asks first, as for the loopback and
/// Open CASCADE builds (`SOLIDCRAFT_KERNEL=probe`, say).
pub const KERNEL_ENV: &str = "SOLIDCRAFT_KERNEL";

/// The kernels the router itself handles by name, never registered: solidcore (the default),
/// and the loopback and Open CASCADE of builds with those features.
const BUILT_IN: &[&str] = &["solidcore", "loopback", "occt"];

/// Whether this binary has the kernel the router handles itself by `name` ([`BUILT_IN`]):
/// solidcore always, the loopback and Open CASCADE only in builds with their features. A run
/// that names one this build lacks runs on solidcore, so a measurement must check this first.
pub fn built_in(name: &str) -> bool {
    match name.trim() {
        "solidcore" => true,
        "loopback" => cfg!(feature = "backend-loopback"),
        "occt" => cfg!(feature = "backend-occt"),
        _ => false,
    }
}

/// Whether `name` is one the router handles itself ([`BUILT_IN`]), whether or not this build has
/// it: a kernel registered from outside the tree may not take it.
pub fn reserved(name: &str) -> bool {
    BUILT_IN.contains(&name.trim())
}

/// Of the kernels a binary is built with (`compiled`), the one `name` asks for; `None` for no
/// name, a kernel the router handles itself ([`BUILT_IN`]), or one this binary does not have.
pub fn choose(name: Option<&str>, compiled: &[Arc<dyn HeldKernel>]) -> Option<Arc<dyn HeldKernel>> {
    let name = name.map(str::trim).filter(|n| !n.is_empty() && !BUILT_IN.contains(n))?;
    compiled.iter().find(|k| k.backend().0 == name).cloned()
}

/// The environment variable that routes single operations to a kernel, winning over
/// [`KERNEL_ENV`]: `SOLIDCRAFT_KERNEL_ROUTE=fillet=probe,boolean=solidcore` (`*` for every other
/// operation; see [`solidcraft_kernel_api::route::Route`]).
pub const ROUTE_ENV: &str = "SOLIDCRAFT_KERNEL_ROUTE";

/// The environment variable that says what happens to an operation the route sends to a kernel
/// that does not make it: `solidcore` (the default: solidcore answers, counted) or `refuse` (a
/// measurement of what the kernel itself makes: the operation is refused, naming the kernel).
pub const FALLBACK_ENV: &str = "SOLIDCRAFT_KERNEL_FALLBACK";

/// The fallback `text` names ([`FALLBACK_ENV`]); `Err` with a line to log for anything else.
pub fn fallback_of(text: &str) -> Result<Fallback, String> {
    match text.trim() {
        "" | "solidcore" => Ok(Fallback::Solidcore),
        "refuse" => Ok(Fallback::Refuse),
        other => Err(format!("{FALLBACK_ENV}: `{other}` is not `solidcore` or `refuse`; solidcore answers what a kernel does not make")),
    }
}

/// The route `kernel` (what [`KERNEL_ENV`] names) and `route` (what [`ROUTE_ENV`] says) ask for,
/// over the shipped route (all solidcore), with the kernels of `compiled` it names, and a line
/// for each thing it left out: a part of the route it cannot read, a kernel this binary does not
/// have (its operations run on solidcore), a kernel the router handles itself ([`BUILT_IN`]).
pub fn route_of(kernel: Option<&str>, route: Option<&str>, compiled: &[Arc<dyn HeldKernel>]) -> (Route, Vec<Arc<dyn HeldKernel>>, Vec<String>) {
    let mut notes = Vec::new();
    // A kernel the router handles itself (`SOLIDCRAFT_KERNEL=loopback`) is not registered: it
    // asks no kernel first.
    let mut chosen = Route::first(kernel.filter(|k| !BUILT_IN.contains(&k.trim())));
    if let Some(text) = route {
        let (over, ignored) = Route::parse(text);
        notes.extend(ignored.into_iter().map(|i| format!("{ROUTE_ENV}: `{}` left out: {}", i.part, i.why)));
        chosen = chosen.with(over);
    }
    let mut kernels = Vec::new();
    for name in chosen.kernels() {
        if BUILT_IN.contains(&name) {
            continue;
        }
        match compiled.iter().find(|k| k.backend().0 == name) {
            Some(k) => kernels.push(k.clone()),
            None => {
                let have: Vec<&str> = compiled.iter().map(|k| k.backend().0).collect();
                notes.push(format!("this build has no kernel {name} (it has {have:?}); solidcore runs its operations"));
            }
        }
    }
    (chosen, kernels, notes)
}

/// The composition root's one call: of the kernels this binary is built with (`compiled`, none
/// in the builds we ship), registers the ones the route ([`KERNEL_ENV`], [`ROUTE_ENV`]) names
/// and asks each operation of its kernel, and says which kernel is asked first (else the first
/// it routes any operation to). What it cannot use is logged and solidcore runs it.
pub fn install(compiled: Vec<Arc<dyn HeldKernel>>) -> Option<&'static str> {
    install_with(compiled, None, None, None)
}

/// [`install`], with a kernel, a route and a fallback given on the command line (`solidcraft-cli
/// --kernel NAME --kernel-route SPEC --kernel-fallback refuse ...`): the kernel named there wins
/// over [`KERNEL_ENV`], the route given there goes over [`ROUTE_ENV`]'s, operation by operation,
/// and the fallback named there wins over [`FALLBACK_ENV`].
pub fn install_with(compiled: Vec<Arc<dyn HeldKernel>>, kernel: Option<&str>, route: Option<&str>, fallback: Option<&str>) -> Option<&'static str> {
    // Every kernel this binary has may be switched to while it runs (Preferences' Kernel), the
    // loopback too in a build with it, whichever the route below asks first.
    #[cfg_attr(not(feature = "backend-loopback"), expect(unused_mut))]
    let mut offered = compiled.clone();
    #[cfg(feature = "backend-loopback")]
    offered.push(Arc::new(solidcraft_kernel_solidcore::loopback::LoopbackKernel));
    solidcraft_kernel_api::asked::offer(offered);
    if let Some(text) = fallback.map(str::to_owned).or_else(|| std::env::var(FALLBACK_ENV).ok()) {
        match fallback_of(&text) {
            Ok(f) => {
                if f == Fallback::Refuse {
                    log::info!(
                        "{FALLBACK_ENV}=refuse: an operation the route sends to a kernel that does not make it is refused, never answered by solidcore"
                    );
                }
                solidcraft_kernel_api::asked::set_fallback(f);
            }
            Err(note) => log::warn!("{note}"),
        }
    }
    // The loopback's operations, asked first as a registered kernel's are, when a measurement
    // asks for them (`loopback::operations_on`).
    #[cfg(feature = "backend-loopback")]
    if solidcraft_kernel_solidcore::loopback::operations_on() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        log::info!("{KERNEL_ENV}={NAME} with its operations: the {NAME} kernel makes the bodies it takes; solidcore the rest");
        register(Arc::new(LoopbackKernel));
        return Some(NAME);
    }
    let kernel = kernel.map(str::to_owned).or_else(|| std::env::var(KERNEL_ENV).ok());
    if let Some(name) = kernel.as_deref().map(str::trim).filter(|k| BUILT_IN.contains(k) && !built_in(k)) {
        log::warn!("{KERNEL_ENV}={name}: this build has no {name} kernel (its feature is off); solidcore runs everything");
    }
    let route = [std::env::var(ROUTE_ENV).ok(), route.map(str::to_owned)].into_iter().flatten().collect::<Vec<_>>().join(",");
    #[cfg_attr(not(feature = "backend-loopback"), expect(unused_mut))]
    let (route, mut kernels, notes) = route_of(kernel.as_deref(), Some(&route), &compiled);
    // The loopback's operations routed one by one (`SOLIDCRAFT_KERNEL_ROUTE=fillet=loopback`):
    // a measurement that puts operations on a registered kernel's path one family at a time.
    // With `SOLIDCRAFT_KERNEL=loopback` too, every body is the loopback's already; without it,
    // solidcore makes the bodies and the loopback imports each one a routed operation takes,
    // from its record, as another kernel would.
    #[cfg(feature = "backend-loopback")]
    if route.kernels().contains(&solidcraft_kernel_solidcore::loopback::NAME) {
        kernels.push(Arc::new(solidcraft_kernel_solidcore::loopback::LoopbackKernel));
    }
    for note in &notes {
        log::warn!("{note}");
    }
    if kernels.is_empty() {
        return None;
    }
    let first = route.first.as_deref().and_then(|f| kernels.iter().find(|k| k.backend().0 == f)).or(kernels.first()).map(|k| k.backend().0);
    log::info!("kernel route: {}", route.words());
    // A kernel that cannot read or write the record itself takes and gives bodies as STEP,
    // through the shipped kernel's writer and reader (`solidcraft_kernel_api::step_crossing`).
    #[cfg(feature = "solidcore")]
    solidcraft_kernel_api::set_step_crossing(Arc::new(solidcraft_kernel_solidcore::SolidcoreStepCrossing));
    solidcraft_kernel_api::asked::install(kernels, route);
    first
}

/// The answer to `ask` of the kernel the route asks first for the modelling operation `what`
/// (its name). `None` when no kernel is asked, or when it does not take the operation, or fails or
/// panics (logged): solidcore runs it then, the fallback counted
/// ([`solidcraft_kernel_api::asked::fell_back`]). `Some(Err(..))` when the kernel did not make it
/// and solidcore's answer is not taken instead: in work that runs on one kernel
/// ([`WorkKernel::run`]) the kernel's own error, or [`crate::KernelError::Refused`] where it does
/// not take the operation; in a run that refuses the fallback ([`Fallback::Refuse`]) always the
/// latter. Work the user stopped is [`crate::KernelError::Stopped`] in every run.
#[cfg(feature = "solidcore")]
pub(crate) fn ask<T>(
    what: &str,
    ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, solidcraft_kernel_api::BackendError>>,
) -> Option<crate::Result<T>> {
    asked(what, ask, true)
}

/// [`ask`] for an operation whose fallback is the designed path rather than a stand-in for the
/// kernel's own work (a feature built from solidcore's form of the body, as the bodies assembled
/// face by face are): a kernel that does not take it, fails or panics is counted and logged as
/// for [`ask`], but the run's fallback policy never refuses the fallback.
#[cfg(feature = "solidcore")]
pub(crate) fn offer<T>(
    what: &str,
    ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, solidcraft_kernel_api::BackendError>>,
) -> Option<crate::Result<T>> {
    asked(what, ask, false)
}

/// The body the kernel registered as `kernel` stored as `stored`, held by it again: `None` when
/// no such kernel is asked, or it refuses the bytes or fails (logged, counted). Never refused for
/// the run's fallback policy: a miss is a cache miss, and the design replays.
#[cfg(feature = "solidcore")]
pub(crate) fn restore(kernel: &str, stored: &solidcraft_kernel_api::StoredBody) -> Option<Arc<dyn solidcraft_kernel_api::HeldBody>> {
    let ask = |k: &dyn HeldKernel| if k.backend().0 == kernel { k.restore(stored) } else { None };
    asked("restore a stored body", ask, false).and_then(crate::Result::ok)
}

/// [`ask`], refusing solidcore's answer under [`Fallback::Refuse`] only when `may_refuse`.
#[cfg(feature = "solidcore")]
fn asked<T>(
    what: &str,
    ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, solidcraft_kernel_api::BackendError>>,
    may_refuse: bool,
) -> Option<crate::Result<T>> {
    use solidcraft_kernel_api::asked::{Outcome, counted, counted_with, held_to};
    let kernel = solidcraft_kernel_api::asked::active_for(what)?;
    FAILED.with(|f| f.borrow_mut().take());
    let name = kernel.backend().0;
    // The kernel's own work is not routed again: a kernel built on solidcore's operations (the
    // loopback) runs them on its own forms of the bodies, which it does not hold as bodies.
    let (mut out_of_work, mut unsupported) = (false, None);
    let answer = || {
        bypassed(|| ask(&*kernel)).transpose().map_err(|e| {
            out_of_work = matches!(e.kind(), solidcraft_kernel_api::BackendError::OutOfWork { .. });
            if let solidcraft_kernel_api::BackendError::Unsupported(this) = e.kind() {
                unsupported = Some(crate::ErrorCode::unsupported(what, this));
            }
            for at in e.places() {
                log::info!("{what}: the kernel {name} failed at {at}");
            }
            crate::KernelError::from(e)
        })
    };
    let answer = crate::guard(what, answer);
    // A kernel out of work stopped by itself, unless the user stopped it too: it goes the way of any
    // other failure. A design on a kernel of its own reads it; solidcore runs only where it did before.
    let by_itself = out_of_work && !solidcraft_kernel_api::watch::cancelled();
    let why = match answer {
        Ok(Some(made)) => {
            counted(what, name, Outcome::Made);
            return Some(Ok(made));
        }
        Ok(None) => {
            counted_with(what, name, Outcome::Declined, Some("does not take it"));
            fell_back(&format!("{what}: {name} does not take it"));
            unsupported = Some(crate::ErrorCode::unsupported(what, what));
            "does not take it".to_owned()
        }
        // The user stopped the work: no kernel's answer, so nothing to count and nothing for
        // solidcore to run instead.
        Err(e) if stopped(&e) && !by_itself => return Some(Err(as_a_stop(e))),
        Err(e) if may_refuse && held_to().is_some() => {
            // The design's own kernel says why it did not make it: its error as it is, so a caller
            // reads its kind and the user its words.
            log::warn!("{what}: the kernel {name} failed ({e})");
            counted_with(what, name, Outcome::Failed, Some(&format!("failed ({e})")));
            return Some(Err(coded(e, unsupported)));
        }
        Err(e) => {
            log::warn!("{what}: the kernel {name} failed ({e}); solidcore runs it");
            counted_with(what, name, Outcome::Failed, Some(&format!("failed ({e})")));
            let fallback_kind = format!("{what}: {name} failed");
            fell_back(&fallback_kind);
            let refuse = may_refuse && fallback() == Fallback::Refuse;
            if !refuse && may_refuse {
                FAILED.with(|f| *f.borrow_mut() = Some((what.to_owned(), name, fallback_kind)));
            }
            format!("failed ({e})")
        }
    };
    (may_refuse && fallback() == Fallback::Refuse).then(|| {
        let refused = crate::KernelError::Refused { op: what.to_owned(), kernel: name.to_owned(), why };
        Err(coded(refused, unsupported))
    })
}

/// `error` with the code of what its kernel doesn't support, where that is why it failed.
#[cfg(feature = "solidcore")]
fn coded(error: crate::KernelError, unsupported: Option<crate::ErrorCode>) -> crate::KernelError {
    if unsupported.is_some() { crate::failure::with_code(error, unsupported) } else { error }
}

/// Whether a kernel's failure `e` is the user stopping the work: it says so, or it failed after the
/// watch over this thread's work asked it to stop. A caught panic is a bug either way.
#[cfg(feature = "solidcore")]
fn stopped(e: &crate::KernelError) -> bool {
    use crate::KernelError;
    matches!(e, KernelError::Stopped(_)) || (solidcraft_kernel_api::watch::cancelled() && !matches!(e, KernelError::Internal(_)))
}

/// `e` of stopped work ([`stopped`]) as the stop it is, which callers pass on rather than read as
/// an answer about the input.
#[cfg(feature = "solidcore")]
fn as_a_stop(e: crate::KernelError) -> crate::KernelError {
    match e {
        e @ crate::KernelError::Stopped(_) => e,
        // Its words alone: the stop says itself that the operation failed.
        e => crate::KernelError::Stopped(e.failed_words().unwrap_or_else(|| e.to_string())),
    }
}

/// The failure `e` of work on a kernel, as a stop where the user stopped it ([`stopped`]).
#[cfg(feature = "solidcore")]
pub(crate) fn or_a_stop(e: crate::KernelError) -> crate::KernelError {
    if stopped(&e) { as_a_stop(e) } else { e }
}

/// An operand of an operation the route sends to a kernel, as that kernel holds it: its own
/// body, or a body it imported for the operation, solidcore's or another kernel's ([`operand`]).
#[cfg(feature = "solidcore")]
pub(crate) enum Operand<'a> {
    Own(&'a dyn solidcraft_kernel_api::HeldBody),
    Imported(solidcraft_kernel_solidcore::adopt::Import),
}

#[cfg(feature = "solidcore")]
impl Operand<'_> {
    /// The body as the kernel holds it, to ask it for the operation.
    pub(crate) fn held(&self) -> &dyn solidcraft_kernel_api::HeldBody {
        match self {
            Operand::Own(held) => *held,
            Operand::Imported(imported) => imported.held(),
        }
    }
}

/// Who runs an operation on some bodies ([`runner`]).
#[cfg(feature = "solidcore")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Runner {
    /// The kernel asked for the operation, as the route or the work says.
    Asked,
    /// Solidcore, which holds the bodies.
    Solidcore,
}

/// Who runs operation `what` on `bodies`: the kernel that holds them. In work that runs on one
/// kernel ([`WorkKernel::run`]) the work's kernel is asked for what is made from nothing and for
/// its own bodies; solidcore's bodies (an older design's kept ones) stay with solidcore. Elsewhere the route decides, as it always did.
///
/// # Errors
/// [`crate::KernelError::Refused`] in such work: the bodies are of two kernels and this is no
/// [`crossing`], or of a kernel that is neither the work's nor solidcore.
#[cfg(feature = "solidcore")]
fn runner(bodies: &[&crate::Body], what: &str) -> crate::Result<Runner> {
    use solidcraft_kernel_api::asked::{Outcome, counted_with, held_to, may_cross};
    use solidcraft_kernel_api::route::SOLIDCORE;
    let Some(work) = held_to() else { return Ok(Runner::Asked) };
    let holder = |body: &crate::Body| body.held_body().map_or(SOLIDCORE, |held| held.backend().0);
    let Some(stranger) = bodies.iter().find(|b| holder(b) != work.name()) else { return Ok(Runner::Asked) };
    if bodies.iter().all(|b| holder(b) == SOLIDCORE) {
        return Ok(Runner::Solidcore);
    }
    if may_cross() {
        return Ok(Runner::Asked);
    }
    let why = format!("does not hold its operand (it is {})", whose(stranger));
    counted_with(what, work.name(), Outcome::NotHeld, Some(&why));
    Err(crate::KernelError::Refused { op: what.to_owned(), kernel: work.name().to_owned(), why })
}

/// Refuses operation `what` on bodies of two kernels in work that runs on one ([`runner`]), for an
/// operation that asks a kernel for one of `bodies` and reads the others beside it, or for a
/// question about them whose answer decides what a feature makes. A question that only measures
/// ([`crate::penetration_at`], a clearance) needs no such check: solidcore answers it from both
/// bodies' records.
///
/// # Errors
/// As [`runner`].
#[cfg(feature = "solidcore")]
pub fn one_kernel(bodies: &[&crate::Body], what: &str) -> crate::Result<()> {
    runner(bodies, what).map(drop)
}

/// As the solidcore build's: this build has no kernel, so no bodies of two.
///
/// # Errors
/// None.
#[cfg(not(feature = "solidcore"))]
pub fn one_kernel(_bodies: &[&crate::Body], _what: &str) -> crate::Result<()> {
    Ok(())
}

/// Whether operation `what` on `bodies` is work of a kernel other than solidcore, which holds them.
///
/// # Errors
/// As [`runner`].
#[cfg(feature = "solidcore")]
pub(crate) fn on_another(bodies: &[&crate::Body], what: &str) -> crate::Result<bool> {
    use solidcraft_kernel_api::{asked::held_to, route::SOLIDCORE};
    Ok(runner(bodies, what)? == Runner::Asked && held_to().is_some_and(|w| w.name() != SOLIDCORE))
}

/// Operation `what` on `bodies` (none: it makes a body from nothing) is about to run on solidcore,
/// which no kernel is asked for in its place: refused in work that runs on another kernel, unless
/// solidcore holds the bodies.
///
/// # Errors
/// [`crate::KernelError::Refused`], or as [`runner`].
#[cfg(feature = "solidcore")]
pub(crate) fn only_solidcore(bodies: &[&crate::Body], what: &str) -> crate::Result<()> {
    use solidcraft_kernel_api::asked::{Outcome, counted_with, held_to};
    if runner(bodies, what)? == Runner::Solidcore {
        return Ok(());
    }
    let Some(work) = held_to().filter(|w| w.name() != solidcraft_kernel_api::route::SOLIDCORE) else { return Ok(()) };
    let why = "does not take it";
    counted_with(what, work.name(), Outcome::Declined, Some(why));
    let refused = crate::KernelError::Refused { op: what.to_owned(), kernel: work.name().to_owned(), why: why.to_owned() };
    Err(coded(refused, Some(crate::ErrorCode::unsupported(what, what))))
}

/// Whether the kernel the route asks for operation `what` holds every body of `bodies`, or
/// imports the others among them ([`operand`]), so it is asked for the operation on them: `None`
/// when no kernel is asked for it (solidcore runs it, nothing to count); `Some(Ok(operands))`
/// with each body as the kernel holds it; and when one is not its body and it does not import it
/// (a kernel that imports nothing, or failed to), solidcore runs the operation counted as a
/// fallback ([`solidcraft_kernel_api::asked::Outcome::NotHeld`]): `Some(Err(..))` if the run
/// refuses solidcore's answer ([`Fallback::Refuse`], [`crate::KernelError::Refused`]), else `None`.
#[cfg(feature = "solidcore")]
pub(crate) fn holds_all<'a>(bodies: &[&'a crate::Body], what: &str) -> Option<crate::Result<Vec<Operand<'a>>>> {
    use solidcraft_kernel_api::asked::{Outcome, counted_with};
    match runner(bodies, what) {
        Ok(Runner::Asked) => {}
        Ok(Runner::Solidcore) => return None,
        Err(refused) => return Some(Err(refused)),
    }
    let kernel = solidcraft_kernel_api::asked::active_for(what)?;
    let name = kernel.backend();
    let mut operands = Vec::with_capacity(bodies.len());
    for body in bodies {
        let why = match operand(body, &*kernel, what) {
            Ok(Some(operand)) => {
                operands.push(operand);
                continue;
            }
            Ok(None) => whose(body),
            Err(e) => format!("{}, and importing it failed: {e}", whose(body)),
        };
        counted_with(what, name.0, Outcome::NotHeld, Some(&format!("does not hold its operand (it is {why})")));
        fell_back(&format!("{what}: {name} does not hold its operand ({})", why.split(',').next().unwrap_or_default()));
        return (fallback() == Fallback::Refuse).then(|| {
            Err(crate::KernelError::Refused {
                op: what.to_owned(),
                kernel: name.0.to_owned(),
                why: format!("does not hold its operand (it is {why})"),
            })
        });
    }
    Some(Ok(operands))
}

/// [`holds_all`] of one body, giving the body as the asked kernel holds it.
#[cfg(feature = "solidcore")]
pub(crate) fn holds<'a>(body: &'a crate::Body, what: &str) -> Option<crate::Result<Operand<'a>>> {
    match holds_all(&[body], what)? {
        Ok(mut operands) => operands.pop().map(Ok),
        Err(e) => Some(Err(e)),
    }
}

/// `body` as `kernel` holds it for operation `what`: its own body, or imported (`adopt::import`:
/// from its record, or from the neutral model where the kernel reads no record) the first time an
/// operation sends it there, counted ([`solidcraft_kernel_api::asked::Outcome::Imported`]) and
/// timed, with what did not cross whole logged. `Ok(None)` when it is not its own and the kernel
/// imports nothing; an error (logged) when the import failed.
#[cfg(feature = "solidcore")]
pub(crate) fn operand<'a>(body: &'a crate::Body, kernel: &dyn HeldKernel, what: &str) -> Result<Option<Operand<'a>>, String> {
    use solidcraft_kernel_api::asked::{Outcome, counted, import_took};
    if let Some(held) = body.held_body().filter(|h| h.backend() == kernel.backend()) {
        return Ok(Some(Operand::Own(held)));
    }
    let name = kernel.backend().0;
    let started = std::time::Instant::now();
    let (made, fresh) = solidcraft_kernel_solidcore::adopt::import(body, kernel);
    match &made {
        Ok(Some(imported)) if fresh => {
            counted(what, name, Outcome::Imported);
            import_took(what, name, started.elapsed());
            for lost in imported.not_kept() {
                log::info!("{what}: {} body did not cross whole to the kernel {name}: {lost}", whose(body));
            }
        }
        Err(e) if fresh => log::warn!("{what}: the kernel {name} did not import {} body ({e}); solidcore runs it", whose(body)),
        _ => {}
    }
    Ok(made?.map(Operand::Imported))
}

/// Whose body `body` is, for a fallback's reason: solidcore's or the kernel's holding it.
#[cfg(feature = "solidcore")]
fn whose(body: &crate::Body) -> String {
    body.held_body().map_or_else(|| "solidcore's".to_owned(), |held| format!("{}'s", held.backend()))
}

#[cfg(feature = "solidcore")]
thread_local! {
    /// The modelling operation the asked kernel failed last on this thread, with the kernel and
    /// the fallback counted for it, until solidcore's rerun settles it ([`reran`]).
    static FAILED: std::cell::RefCell<Option<(String, &'static str, String)>> = const { std::cell::RefCell::new(None) };
}

/// Solidcore's run of operation `what` (`run`). When the kernel the route asked failed it just
/// before ([`ask`]) and solidcore refuses it too, both refuse it: counted as that
/// ([`solidcraft_kernel_api::asked::refused_too`]), not as a fallback. When solidcore makes it,
/// the fallback stands; so does one whose rerun never comes here.
#[cfg(feature = "solidcore")]
pub(crate) fn reran<T>(what: &str, run: impl FnOnce() -> crate::Result<T>) -> crate::Result<T> {
    let failed = FAILED.with(|f| f.borrow_mut().take_if(|(op, ..)| op == what));
    let made = run();
    if let (Some((op, kernel, fallback)), Err(_)) = (failed, &made) {
        solidcraft_kernel_api::asked::refused_too(&op, kernel, &fallback);
    }
    made
}

/// Counts one fallback to solidcore; the first of each kind is logged.
#[cfg(feature = "solidcore")]
fn fell_back(what: &str) {
    if solidcraft_kernel_api::asked::fell_back(what) {
        log::info!("fell back to solidcore: {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::BackendId;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    /// The composition root picks the kernel the environment names from those it is built with;
    /// solidcore's own names and names it has no kernel for pick none.
    #[test]
    fn the_named_compiled_kernel_is_chosen() {
        let compiled: Vec<Arc<dyn HeldKernel>> = vec![Arc::new(Named("probe")), Arc::new(Named("other"))];
        let pick = |name: Option<&str>| choose(name, &compiled).map(|k| k.backend().0);
        assert_eq!(pick(Some("probe")), Some("probe"));
        assert_eq!(pick(Some(" other ")), Some("other"));
        for none in [None, Some(""), Some("solidcore"), Some("loopback"), Some("occt"), Some("missing")] {
            assert_eq!(pick(none), None, "{none:?}");
        }
        assert!(choose(Some("probe"), &[]).is_none(), "a build with no kernels compiled in picks none");
    }

    /// The route reads both variables, the per-operation one winning; it registers only the
    /// compiled kernels it names and says what it left out.
    #[test]
    fn the_route_registers_the_kernels_it_names_and_says_what_it_left_out() {
        let compiled: Vec<Arc<dyn HeldKernel>> = vec![Arc::new(Named("probe")), Arc::new(Named("other"))];
        let names = |k: &[Arc<dyn HeldKernel>]| k.iter().map(|k| k.backend().0).collect::<Vec<_>>();
        let (route, kernels, notes) = route_of(Some("probe"), Some("boolean=solidcore,fillet=other"), &compiled);
        assert_eq!((route.kernel_for("fillet"), route.kernel_for("boolean"), route.kernel_for("shell")), (Some("other"), None, Some("probe")));
        assert_eq!(names(&kernels), ["other", "probe"]);
        assert!(notes.is_empty(), "{notes:?}");
        let (route, kernels, notes) = route_of(None, Some("fillet=missing,filet=probe,shell=loopback"), &compiled);
        assert!(kernels.is_empty());
        assert_eq!(route.kernel_for("fillet"), Some("missing"), "the route says so; no kernel answers to it, so solidcore runs it");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("`filet=probe` left out: no such operation") && notes[1].contains("no kernel missing"), "{notes:?}");
        let (route, kernels, _) = route_of(None, None, &compiled);
        assert!(route.is_all_solidcore() && kernels.is_empty());
        let (route, kernels, notes) = route_of(Some("loopback"), None, &compiled);
        assert!(route.is_all_solidcore() && kernels.is_empty() && notes.is_empty(), "the loopback alone registers no kernel");
        let (route, kernels, notes) = route_of(Some("loopback"), Some("fillet=loopback"), &compiled);
        assert!(kernels.is_empty() && notes.is_empty(), "the router registers the loopback itself: {notes:?}");
        assert_eq!((route.kernel_for("fillet"), route.kernel_for("shell")), (Some("loopback"), None));
    }

    /// solidcore is always built in; the loopback and Open CASCADE only with their features; any
    /// other name is not the router's own.
    #[test]
    fn the_routers_own_kernels_are_built_in_only_with_their_features() {
        assert!(built_in("solidcore") && built_in(" solidcore "));
        assert_eq!(built_in("loopback"), cfg!(feature = "backend-loopback"));
        assert_eq!(built_in("occt"), cfg!(feature = "backend-occt"));
        for other in ["probe", "missing", ""] {
            assert!(!built_in(other), "{other:?}");
        }
    }

    /// The fallback reads `solidcore` (or nothing) and `refuse`, and says what else it left out.
    #[test]
    fn the_fallback_reads_solidcore_or_refuse() {
        assert_eq!(fallback_of(""), Ok(Fallback::Solidcore));
        assert_eq!(fallback_of(" solidcore "), Ok(Fallback::Solidcore));
        assert_eq!(fallback_of("refuse"), Ok(Fallback::Refuse));
        assert!(fallback_of("refused").is_err_and(|e| e.contains("`refused`")));
    }

    /// A kernel that answers every primitive with one error.
    #[cfg(feature = "solidcore")]
    #[derive(Debug)]
    struct Fails(solidcraft_kernel_api::BackendError);

    #[cfg(feature = "solidcore")]
    impl HeldKernel for Fails {
        fn backend(&self) -> BackendId {
            BackendId("fails")
        }
        fn primitive(
            &self,
            _: &solidcraft_kernel_api::Primitive,
        ) -> Option<Result<Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>> {
            Some(Err(self.0.clone()))
        }
    }

    #[cfg(feature = "solidcore")]
    fn a_ball() -> crate::Result<crate::Body> {
        crate::sphere(solidcraft_kernel_api::Vec3::new(0.0, 0.0, 0.0), 4.0)
    }

    /// In work on one kernel its failure comes back as it gave it, kind and words, so "too large"
    /// still names the size that fits. A run that refuses the fallback says which kernel failed,
    /// and elsewhere solidcore makes the body.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_designs_own_kernel_fails_in_its_own_words() {
        use crate::KernelError;
        use solidcraft_kernel_api::BackendError;
        let too_large = || BackendError::TooLarge { why: "the round leaves the face".into(), largest: Some(2.5) };
        for error in [too_large(), BackendError::Invalid("an open profile".into()), BackendError::Failed("no section".into())] {
            let kernel: Arc<dyn HeldKernel> = Arc::new(Fails(error.clone()));
            let own = WorkKernel::only(kernel.clone()).run(a_ball).unwrap_err();
            assert_eq!(own, KernelError::from(error), "the kernel's own error");
            let refused = with(kernel.clone(), || with_fallback(Fallback::Refuse, a_ball)).unwrap_err();
            assert!(matches!(&refused, KernelError::Refused { kernel, .. } if kernel == "fails"), "{refused:?}");
            assert!(with(kernel, || with_fallback(Fallback::Solidcore, a_ball)).unwrap().held_body().is_none(), "solidcore's ball");
        }
        let own = WorkKernel::only(Arc::new(Fails(too_large()))).run(a_ball).unwrap_err();
        assert_eq!(own.largest_fit(), Some(2.5));
    }

    /// Work the user stopped is a stop whichever run it is in, never a refusal, and solidcore does
    /// not start on it: when the kernel says it was cancelled, and when it fails in other words
    /// after the watch asked it to stop.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_cancelled_kernel_is_a_stop_and_solidcore_does_not_start() {
        use crate::KernelError;
        use solidcraft_kernel_api::BackendError;
        use solidcraft_kernel_api::watch::{Watch, watching};
        struct Stop;
        impl Watch for Stop {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let says_so: Arc<dyn HeldKernel> = Arc::new(Fails(BackendError::Cancelled("sphere".into())));
        let other_words: Arc<dyn HeldKernel> = Arc::new(Fails(BackendError::Failed("no section".into())));
        let in_every_run = |kernel: &Arc<dyn HeldKernel>| {
            [
                WorkKernel::only(kernel.clone()).run(a_ball),
                with(kernel.clone(), || with_fallback(Fallback::Refuse, a_ball)),
                with(kernel.clone(), || with_fallback(Fallback::Solidcore, a_ball)),
            ]
        };
        for made in in_every_run(&says_so).into_iter().chain(watching(Arc::new(Stop), || in_every_run(&other_words))) {
            assert!(matches!(&made, Err(KernelError::Stopped(_))), "{made:?}");
            assert_eq!(made.unwrap_err().to_string().matches("the operation failed").count(), 1);
        }
    }

    /// A kernel that ran out of the work it allows one call stopped by itself, not for the user: a
    /// design on that kernel reads its words, solidcore makes the body where it may, and a run that
    /// refuses the fallback names the kernel. Once the user stopped the work, solidcore does not start.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_kernel_out_of_work_is_no_cancel_and_solidcore_may_run() {
        use crate::KernelError;
        use solidcraft_kernel_api::watch::{Watch, watching};
        use solidcraft_kernel_api::{BackendError, OpKind};
        struct Stop;
        impl Watch for Stop {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let error = BackendError::OutOfWork { op: OpKind::Sphere, allowed: 5000 };
        let kernel: Arc<dyn HeldKernel> = Arc::new(Fails(error.clone()));
        let own = WorkKernel::only(kernel.clone()).run(a_ball).unwrap_err();
        assert_eq!(own, KernelError::from(error));
        assert!(own.to_string().contains("the limit is 5000 units"), "{own}");
        let refused = with(kernel.clone(), || with_fallback(Fallback::Refuse, a_ball)).unwrap_err();
        assert!(matches!(&refused, KernelError::Refused { kernel, why, .. } if kernel == "fails" && why.contains("5000 units")), "{refused:?}");
        let ball = || with(kernel.clone(), || with_fallback(Fallback::Solidcore, a_ball));
        assert!(ball().unwrap().held_body().is_none(), "solidcore's ball");
        let stopped = watching(Arc::new(Stop), ball);
        assert!(matches!(&stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
    }

    /// What a kernel says it doesn't support carries a code of the class `unsupported` that says what:
    /// its own words, or the operation where it takes none. Another failure of it carries no such code.
    #[cfg(feature = "solidcore")]
    #[test]
    fn what_a_kernel_does_not_support_is_classed_and_named() {
        use crate::ErrorCode;
        use solidcraft_kernel_api::BackendError;
        #[derive(Debug)]
        struct TakesNothing;
        impl HeldKernel for TakesNothing {
            fn backend(&self) -> BackendId {
                BackendId("takes nothing")
            }
        }
        let code = |kernel: Arc<dyn HeldKernel>, on_it: bool| {
            crate::failure::clear();
            let made = if on_it { WorkKernel::only(kernel).run(a_ball) } else { with(kernel, || with_fallback(Fallback::Refuse, a_ball)) };
            crate::failure::code_for(&made.unwrap_err())
        };
        for on_it in [true, false] {
            let says: Arc<dyn HeldKernel> = Arc::new(Fails(BackendError::Unsupported("a whole ball".into())));
            assert_eq!(code(says, on_it), Some(ErrorCode::unsupported("sphere", "a whole ball")), "{on_it}");
            assert_eq!(code(Arc::new(TakesNothing), on_it), Some(ErrorCode::unsupported("sphere", "sphere")), "{on_it}");
            for other in [BackendError::Fault("no section".into()), BackendError::Invalid("no".into())] {
                assert_eq!(code(Arc::new(Fails(other)), on_it), None, "{on_it}");
            }
        }
    }
}
