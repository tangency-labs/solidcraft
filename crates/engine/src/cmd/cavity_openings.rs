//! `inspect.cavity_openings`: the cavities of a part and whether each has a way out as wide as
//! asked, before it is printed in powder (#45016). The kernel finds them on the finished body's
//! exact faces ([`kernel::Body::cavities`]), so an import is checked as a modelled part is. The app
//! runs the same check beside the window ([`CavityJob`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::{ModelBody, progress::Progress};

use super::CommandSpec;
use super::surface_analysis::length_mm;
use crate::params::bad;
use crate::schema::cavity_openings::{CavityOpeningsParams, CavityOpeningsReport, CavityReport, CavityStatus, OpeningReport, UncheckedBody};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, kernel};
use kernel::api::cavities::{Cavity, CavityVerdict};

const CMD: &str = "inspect.cavity_openings";
const CONTRACT: TypedContract<CavityOpeningsParams> = TypedContract::new();
/// The clear width asked for when none is given, in mm.
pub const DEFAULT_MIN_OPENING: f64 = 4.0;
/// A clear width asked for is under this, in mm.
pub const MAX_MIN_OPENING: f64 = 1.0e6;
/// Most bodies one call checks.
const MAX_BODIES: usize = 64;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Cavity Openings", crate::checked!("inspect.cavity_openings", run))
    .contract(&CONTRACT)
    .output(output_schema_for::<CavityOpeningsReport>)
    .icon("overhang_analysis")
    .noundo()
    .read_only()
    .params(
        "body?: a placed body name (default visible bodies, 64 at most); min_opening?: the clear width a way out must have, a length (default 4 mm). \
         Finds the cavities of the finished bodies on their exact faces, for powder printing: each with its status (sealed: no way out; \
         too_small: open, but every way out is narrower than min_opening; wide_enough: a ball of that width gets out; unchecked: not known), the largest \
         ball in it, and the narrowest place on its widest way out (center_mm, direction, clear_width_mm). Check complete and unchecked: when complete \
         is false, cavities may be missing. A size check only: wide_enough does not show that powder flows or that the part can be cleaned.",
    )];

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CavityOpeningsParams = crate::schema::read(CMD, p)?;
    let min_opening = match request.min_opening {
        None => DEFAULT_MIN_OPENING,
        Some(_) => length_mm(s, p, "min_opening", CMD)?,
    };
    if !(min_opening > 0.0 && min_opening < MAX_MIN_OPENING) {
        return Err(bad(CMD, format!("`min_opening` must be more than 0 and less than {MAX_MIN_OPENING} mm")));
    }
    let world = s.world_state()?;
    let bodies: Vec<&ModelBody> = match request.body.as_deref() {
        Some(name) => vec![world.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?],
        None => s.cavity_bodies(&world).take(MAX_BODIES + 1).collect(),
    };
    if bodies.len() > MAX_BODIES {
        return Err(bad(CMD, format!("at most {MAX_BODIES} visible bodies (pass `body`)")));
    }
    let found = check(&bodies, min_opening, &AtomicUsize::new(0)).ok_or_else(|| EngineError::Cancelled(CMD.into()))?;
    serde_json::to_value(found.report).map_err(|e| bad(CMD, e.to_string()))
}

/// What a check found, with lines to show it in the view.
#[derive(Clone, Debug, PartialEq)]
pub struct CavityCheck {
    pub report: CavityOpeningsReport,
    /// For each cavity of the report, in its order.
    pub marks: Vec<CavityMark>,
}

/// The lines that show a cavity in the view, in world mm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CavityMark {
    /// Circles of the largest ball in the cavity.
    pub ball: Vec<Vec<Vec3>>,
    /// The circle of the narrowest place on its widest way out; empty when none is known.
    pub opening: Vec<Vec3>,
    /// From the ball's middle to that place: which cavity it is the way out of.
    pub link: Option<[Vec3; 2]>,
}

/// Check `bodies` for a clear width of `min_opening` mm, counting those done in `done`. `None` when
/// the work over this thread is stopped.
fn check(bodies: &[&ModelBody], min_opening: f64, done: &AtomicUsize) -> Option<CavityCheck> {
    let (mut cavities, mut unchecked, mut marks) = (Vec::new(), Vec::new(), Vec::new());
    let mut smallest = None;
    // (a mesh or a sheet is passed over without a kernel call to stop at)
    let stopped = || kernel::stop_token().is_some_and(|stop| stop.is_cancelled());
    for (i, b) in bodies.iter().enumerate() {
        if stopped() {
            return None;
        }
        let mut leave = |reason: String| unchecked.push(UncheckedBody { body: b.name.clone(), reason });
        if i >= MAX_BODIES {
            leave(format!("only the first {MAX_BODIES} bodies are checked"));
        } else if b.body.is_mesh() {
            leave("a mesh body has no exact faces to check".into());
        } else if !b.is_closed() {
            leave("a surface body has no material round a cavity".into());
        } else {
            match b.body.cavities(min_opening) {
                Ok(found) => {
                    smallest = Some(found.smallest);
                    if !found.complete {
                        leave("too large or too detailed to check whole at this width: cavities may be missing".into());
                    }
                    for c in found.list {
                        cavities.push(report(&b.name, &c));
                        marks.push(mark(c));
                    }
                }
                Err(kernel::KernelError::Stopped(_)) => return None,
                Err(e) => leave(e.to_string()),
            }
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
    if stopped() {
        return None;
    }
    let complete = unchecked.is_empty();
    let passes = complete && cavities.iter().all(|c| c.status == CavityStatus::WideEnough);
    let report = CavityOpeningsReport {
        min_opening_mm: min_opening,
        smallest_cavity_mm: smallest,
        passes,
        cavities,
        unchecked,
        complete,
        param_warnings: Vec::new(),
    };
    Some(CavityCheck { report, marks })
}

fn report(body: &str, c: &Cavity) -> CavityReport {
    CavityReport {
        body: body.into(),
        status: match c.verdict {
            CavityVerdict::Sealed => CavityStatus::Sealed,
            CavityVerdict::TooNarrow => CavityStatus::TooSmall,
            CavityVerdict::WideEnough => CavityStatus::WideEnough,
            CavityVerdict::Unknown => CavityStatus::Unchecked,
        },
        center_mm: c.ball.map(|(at, _)| at.into()),
        ball_diameter_mm: c.ball.map(|(_, width)| width),
        opening: c.opening.as_ref().map(|o| OpeningReport {
            center_mm: o.at.into(),
            direction: o.along.into(),
            clear_width_mm: o.width,
            at_least_mm: o.at_least,
        }),
        at_most_mm: c.at_most,
        faces: c.faces.clone(),
    }
}

fn mark(c: Cavity) -> CavityMark {
    let link = c.ball.zip(c.opening.as_ref()).map(|((from, _), o)| [from, o.at]);
    CavityMark { ball: c.outline, opening: c.opening.map(|o| o.rim).unwrap_or_default(), link }
}

impl Session {
    /// The bodies a check of the visible ones looks at.
    fn cavity_bodies<'a>(&'a self, world: &'a solidcraft_doc::ModelState) -> impl Iterator<Item = &'a ModelBody> {
        world.bodies.iter().filter(|b| self.body_visible(&b.name) && (b.body.is_mesh() || b.body.face_count() > 0))
    }

    /// Check the visible bodies' cavities for a clear width of `min_opening` mm on a thread of its
    /// own; `None` when nothing is there to check, or the width is none.
    #[must_use]
    pub fn start_cavity_job(&self, min_opening: f64) -> Option<CavityJob> {
        if !(min_opening > 0.0 && min_opening < MAX_MIN_OPENING) {
            return None;
        }
        let world = self.world_state().ok()?;
        let bodies: Vec<ModelBody> = self.cavity_bodies(&world).cloned().collect();
        (!bodies.is_empty()).then(|| CavityJob::start(bodies, min_opening, || {}))
    }

    /// Whether the visible bodies are still those `job` checks or checked, where they were.
    #[must_use]
    pub fn cavity_job_current(&self, job: &CavityJob) -> bool {
        let Ok(world) = self.world_state() else { return false };
        let mut now = self.cavity_bodies(&world);
        let same = job.bodies.iter().all(|b| now.next().is_some_and(|n| n.name == b.name && n.body.same_shape(&b.body)));
        same && now.next().is_none()
    }
}

/// A check of cavities on a thread of its own ([`Session::start_cavity_job`]).
#[derive(Debug)]
pub struct CavityJob {
    /// Watches the work: its cancel stops it at the next check.
    pub progress: Arc<Progress>,
    bodies: Arc<Vec<ModelBody>>,
    done: Arc<AtomicUsize>,
    /// `None` inside: stopped, or failed.
    found: Arc<std::sync::OnceLock<Option<CavityCheck>>>,
}

impl CavityJob {
    /// `begin` runs on the thread before the first body.
    fn start(bodies: Vec<ModelBody>, min_opening: f64, begin: impl FnOnce() + Send + 'static) -> CavityJob {
        let job = CavityJob { progress: Arc::default(), bodies: Arc::new(bodies), done: Arc::default(), found: Arc::default() };
        let (progress, bodies, done, found) = (job.progress.clone(), job.bodies.clone(), job.done.clone(), job.found.clone());
        let work = move || {
            let run = std::panic::AssertUnwindSafe(move || {
                begin();
                let bodies: Vec<&ModelBody> = bodies.iter().collect();
                solidcraft_doc::progress::watch_nested(Some(progress.clone()), || check(&bodies, min_opening, &done))
            });
            let _ = found.set(std::panic::catch_unwind(run).unwrap_or_default());
        };
        // The browser has no thread for it: there it is checked at once.
        #[cfg(target_arch = "wasm32")]
        work();
        #[cfg(not(target_arch = "wasm32"))]
        if std::thread::Builder::new().name("cavities".into()).spawn(solidcraft_kernel::held_kernel::carrying(work)).is_err() {
            let _ = job.found.set(None);
        }
        job
    }

    /// Bodies done of how many.
    #[must_use]
    pub fn steps(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed).min(self.bodies.len()), self.bodies.len())
    }

    /// Whether the thread is done.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.found.get().is_some()
    }

    /// What it found; `None` while it runs, and when it was stopped.
    #[must_use]
    pub fn found(&self) -> Option<&CavityCheck> {
        self.found.get()?.as_ref()
    }

    /// Stop at the next check: nothing is found then.
    pub fn cancel(&self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use solidcraft_doc::ModelBody;

    use super::CavityJob;
    use crate::Session;

    /// A job cancelled before it is done finds nothing, also where no body of it is the kernel's to
    /// check, as a mesh: its thread is held until it is cancelled.
    #[test]
    fn a_cancelled_job_finds_nothing() {
        let dir = std::env::temp_dir().join(format!("solidcraft-cavity-job-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("block.stl");
        let (mut solid, mut mesh) = (Session::default(), Session::default());
        solid.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        solid.execute("file.export", &json!({"path": stl.to_string_lossy()})).unwrap();
        mesh.execute("file.insert_mesh", &json!({"path": stl.to_string_lossy()})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        for (s, cancelled) in [(&solid, true), (&mesh, true), (&mesh, false)] {
            let world = s.world_state().unwrap();
            let bodies: Vec<ModelBody> = s.cavity_bodies(&world).cloned().collect();
            assert_eq!(bodies.len(), 1);
            let (go, held) = std::sync::mpsc::channel::<()>();
            let job = CavityJob::start(bodies, 4.0, move || held.recv().unwrap());
            if cancelled {
                job.cancel();
            }
            assert!(!job.finished() && job.found().is_none());
            go.send(()).unwrap();
            while !job.finished() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(job.found().is_none(), cancelled);
        }
    }
}
