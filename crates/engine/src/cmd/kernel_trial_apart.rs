//! The second build of [`super::kernel_trial`] runs in a process of its own: what it takes of memory
//! goes back to the system with it, and nothing it does can end the window's. The window's program starts
//! itself again for it ([`build_designs_apart`]), and the two talk over that process's input and output
//! alone: no file is written, and nothing of the design stands in the command line.
//!
//! Each message is a letter, a length and that many bytes. The window sends what is asked ([`ASKED`]) and
//! the design without its bodies ([`DESIGN`]). The answer is how far the build is ([`PROGRESS`], any number
//! of times), then one of [`BUILT`], [`CANT`] and [`NOTHING`]. The window keeps its end open until it has the
//! answer: once that closes, the window let the build go or is gone itself, and the process ends.

use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use solidcraft_doc::kernel_stamp::{Finding, RunsOn};
use solidcraft_doc::progress::{Progress, watch};
use solidcraft_doc::{Document, Model};
use solidcraft_io::limits::{self, FileLimits};
use solidcraft_io::vfs::NetworkPolicy;
use solidcraft_kernel::Validation;
use solidcraft_kernel::held_kernel::WorkKernel;

use super::open_on_kernel::failing;
use crate::Session;

const ASKED: u8 = b'A';
const DESIGN: u8 = b'D';
const PROGRESS: u8 = b'P';
/// Whether building the design changed what it stores, then the design with its bodies.
const BUILT: u8 = b'B';
/// The steps the kernel can't build.
const CANT: u8 = b'C';
/// Why there is no answer.
const NOTHING: u8 = b'N';

/// How often the process says how far it is.
const SAID_EVERY: Duration = Duration::from_millis(250);

/// A process under way.
pub struct Apart {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn Read + Send>,
    /// Ends it without waiting for that.
    pub end: Arc<dyn Fn() + Send + Sync>,
    /// Ends it and waits for that, once dropped.
    pub held: Box<dyn Send>,
}

/// Starts the process that answers [`answer`] for the kernel given.
pub type StartApart = dyn Fn(&WorkKernel) -> io::Result<Apart> + Send + Sync;

static START: RwLock<Option<Arc<StartApart>>> = RwLock::new(None);

/// For a program with a window, at its start: the process its second builds run in. A program that names
/// none makes no second build.
pub fn build_designs_apart(start: Arc<StartApart>) {
    *START.write().unwrap_or_else(PoisonError::into_inner) = Some(start);
}

pub(super) fn starter() -> Option<Arc<StartApart>> {
    let named = START.read().unwrap_or_else(PoisonError::into_inner).clone();
    #[cfg(test)]
    let named = named.or_else(|| Some(on_a_thread_for_tests()));
    named
}

/// What the build is to be told beside the design.
#[derive(Serialize, Deserialize)]
struct Ask {
    /// The program that asks ([`this_program`]).
    program: String,
    kernel: String,
    version: Option<String>,
    validation: Validation,
    settings: Settings,
    /// The steps that fail on solidcore too: no reason to leave the kernel.
    failing: Vec<u64>,
}

/// What the person set for the whole program that decides what a build gives: with another limit the process
/// could refuse a sketch or a file that the window builds, and that would be taken for the kernel's refusal.
#[derive(Serialize, Deserialize)]
struct Settings {
    heals: bool,
    files: FileLimits,
    /// `--max-file-size`.
    max_file_size: Option<u64>,
    sketch_points: usize,
    /// For a text whose font file is on a share.
    network: NetworkPolicy,
}

impl Settings {
    fn here() -> Settings {
        Settings {
            heals: solidcraft_kernel::heals_tolerance_defects(),
            files: limits::preferred(),
            max_file_size: limits::override_bytes(),
            sketch_points: solidcraft_sketch::limits::max_points(),
            network: solidcraft_io::vfs::network_policy(),
        }
    }

    fn apply(&self) -> Result<(), String> {
        if solidcraft_kernel::heals_tolerance_defects() != self.heals {
            solidcraft_kernel::set_heals_tolerance_defects(self.heals);
        }
        limits::set_preferred(self.files)?;
        limits::set_override(self.max_file_size)?;
        solidcraft_sketch::limits::set_max_points(self.sketch_points)?;
        solidcraft_io::vfs::set_network_policy(self.network.clone());
        Ok(())
    }
}

/// What came of it.
pub(super) enum Answer {
    /// Too little memory is free for it: no process was started.
    NoRoom,
    Built {
        doc: Option<Box<Document>>,
        model: Box<Model>,
    },
    Cant(Vec<Finding>),
}

/// The version of this program. An update may put another one in its place while the window still runs:
/// the process is then the new one, which builds otherwise.
fn this_program() -> String {
    [env!("CARGO_PKG_VERSION"), solidcraft_io::source_commit(), solidcraft_io::evaluation_source()].join(" ")
}

fn send(to: &mut impl Write, what: u8, parts: &[&[u8]]) -> io::Result<()> {
    let length: usize = parts.iter().map(|part| part.len()).sum();
    to.write_all(&[what])?;
    to.write_all(&(length as u64).to_le_bytes())?;
    for part in parts {
        to.write_all(part)?;
    }
    to.flush()
}

fn receive(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let (mut what, mut length) = ([0u8; 1], [0u8; 8]);
    from.read_exact(&mut what)?;
    from.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    // Memory is taken for what comes, not for what is said to come.
    let mut bytes = Vec::new();
    from.take(length).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok((what[0], bytes))
}

fn invalid(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Builds `design` on `kernel` in the process `start` starts, which ends with `watched` cancelled.
/// `here` is what solidcore builds of it. `room` says whether there is memory for a design of so many bytes
/// without its bodies.
///
/// # Errors
/// Why there is no answer: the process fell over or was ended, or the model can't be handed back.
pub(super) fn built(
    start: &StartApart,
    kernel: &WorkKernel,
    design: &Document,
    here: &Model,
    validation: Validation,
    room: impl FnOnce(usize) -> bool,
    watched: &Progress,
) -> io::Result<Answer> {
    let ask = Ask {
        program: this_program(),
        kernel: kernel.name().to_owned(),
        version: kernel.version(),
        validation,
        settings: Settings::here(),
        failing: failing(here).into_iter().map(|step| step.feature).collect(),
    };
    let given = limits::reading_back(|| solidcraft_io::write_design_container_as_is(design)).map_err(invalid)?;
    if !room(given.len()) {
        return Ok(Answer::NoRoom);
    }
    let ask = serde_json::to_vec(&ask)?;
    let Apart { mut input, mut output, end, held } = start(kernel)?;
    if let Some(watch) = solidcraft_kernel::watch::current() {
        watch.on_cancel(&end);
    }
    let answer = (|| -> io::Result<(u8, Vec<u8>)> {
        send(&mut input, ASKED, &[&ask])?;
        send(&mut input, DESIGN, &[&given])?;
        drop(given);
        loop {
            match receive(&mut output)? {
                (PROGRESS, said) => {
                    let (done, total) = serde_json::from_slice(&said)?;
                    watched.set_features(done, total);
                }
                answer => return Ok(answer),
            }
        }
    })();
    // Its memory goes back before the bodies are read here.
    drop((input, output, held));
    match answer? {
        (BUILT, said) => read_built(kernel, design, validation, &said),
        (CANT, said) => Ok(Answer::Cant(serde_json::from_slice(&said)?)),
        (NOTHING, why) => Err(io::Error::other(String::from_utf8_lossy(&why))),
        (what, _) => Err(invalid(format!("an unknown message {what}"))),
    }
}

fn read_built(kernel: &WorkKernel, design: &Document, validation: Validation, said: &[u8]) -> io::Result<Answer> {
    let (changed, container) = said.split_first().ok_or(io::ErrorKind::UnexpectedEof)?;
    let on = RunsOn::only(kernel.clone());
    on.clone().run(|| {
        let (doc, saved) = limits::reading_back(|| solidcraft_io::read_design_with_model(container)).map_err(invalid)?;
        let saved = saved.ok_or_else(|| invalid("the design came back without its bodies"))?;
        let doc = if *changed == 0 {
            Document { runs_on: on, ..design.clone() }
        } else {
            // The logs of names are not in a file: without them every rename would count as undone.
            let (body_name_log, param_name_log) = (design.body_name_log.clone(), design.param_name_log.clone());
            Document { runs_on: on, body_name_log, param_name_log, remade_log: design.remade_log.clone(), ..doc }
        };
        // Whole: a step left out would be built here, in the window's own process.
        let model = Model::adopt_whole(&doc, &saved).map_err(invalid)?;
        if model.validation() != validation || model.heals() != solidcraft_kernel::heals_tolerance_defects() {
            return Err(invalid("the design was built with other settings"));
        }
        Ok(Answer::Built { doc: (*changed != 0).then(|| Box::new(doc)), model: Box::new(model) })
    })
}

/// For the process: builds the design `input` gives on `kernel`, the designs' own, and says on `output`
/// what came of it. `asked` is given the input once the design is read, to find out that the window is gone.
///
/// # Errors
/// The window is gone, or asks what this program doesn't understand.
pub fn answer<R: Read>(
    mut input: R,
    output: impl Write + Send,
    kernel: Option<WorkKernel>,
    progress: Arc<Progress>,
    asked: impl FnOnce(R),
) -> io::Result<()> {
    let (ASKED, ask) = receive(&mut input)? else { return Err(invalid("nothing was asked")) };
    let (DESIGN, design) = receive(&mut input)? else { return Err(invalid("no design was given")) };
    asked(input);
    let ask: Ask = serde_json::from_slice(&ask)?;
    let output = Mutex::new(output);
    let say = |what: u8, parts: &[&[u8]]| send(&mut *output.lock().unwrap_or_else(PoisonError::into_inner), what, parts);
    if ask.program != this_program() {
        return say(NOTHING, &[b"the program was updated since the window was opened"]);
    }
    let Some(kernel) = kernel.filter(|kernel| kernel.name() == ask.kernel && kernel.version() == ask.version) else {
        return say(NOTHING, &[b"this program has another kernel for designs"]);
    };
    let (over, ended) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let (say, progress) = (&say, &progress);
        scope.spawn(move || {
            let mut last = (0, 0);
            while ended.recv_timeout(SAID_EVERY) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                let now = progress.features();
                if now != last {
                    last = now;
                    let _ = serde_json::to_vec(&now).map(|now| say(PROGRESS, &[&now]));
                }
            }
        });
        let build = || solidcraft_kernel::alone(|| watch(progress.clone(), || build(&kernel, &ask, &design)));
        let end = catch_unwind(AssertUnwindSafe(build)).unwrap_or_else(|_| Err("the build fell over".into()));
        drop(over);
        match end {
            Ok(Made::Built { changed, container }) => say(BUILT, &[&[u8::from(changed)], &container]),
            Ok(Made::Cant(steps)) => say(CANT, &[&serde_json::to_vec(&steps)?]),
            Err(why) => say(NOTHING, &[why.as_bytes()]),
        }
    })
}

enum Made {
    Built { changed: bool, container: Vec<u8> },
    Cant(Vec<Finding>),
}

fn build(kernel: &WorkKernel, ask: &Ask, design: &[u8]) -> Result<Made, String> {
    ask.settings.apply()?;
    let on = RunsOn::only(kernel.clone());
    on.clone().run(|| {
        let read = limits::reading_back(|| solidcraft_io::read_design(design)).map_err(|e| e.to_string())?;
        let design = Document { runs_on: on, ..read };
        let mut there = Session::opened_validating(design.clone(), None, ask.validation);
        let mut steps = failing(&there.model);
        steps.retain(|step| !ask.failing.contains(&step.feature));
        if !steps.is_empty() {
            return Ok(Made::Cant(steps));
        }
        // The first asking waits for the checks of its imports; one that healed a part changes the model.
        let saved = there.model.saved(&there.doc).or_else(|| there.settle_import_checks().then(|| there.model.saved(&there.doc)).flatten());
        let saved = saved.ok_or("the model can't be handed over")?;
        let compression = solidcraft_io::DesignCompression::Fast;
        let write = || solidcraft_io::write_design_container_with_cache(&there.doc, compression, None, Some(&saved));
        let container = limits::reading_back(write).map_err(|e| e.to_string())?;
        Ok(Made::Built { changed: *there.doc != design, container })
    })
}

/// For the tests of a window: the build on a thread of this process, over pipes, as the tests' kernels
/// are known in this process alone.
#[doc(hidden)]
pub fn on_a_thread_for_tests() -> Arc<StartApart> {
    Arc::new(|kernel| {
        let ((asked, input), (output, said)) = (io::pipe()?, io::pipe()?);
        let progress = Arc::new(Progress::default());
        let (kernel, watched) = (kernel.clone(), progress.clone());
        solidcraft_kernel::kernel_thread("kernel-trial-apart").spawn(move || answer(asked, said, Some(kernel), watched, drop))?;
        Ok(Apart { input: Box::new(input), output: Box::new(output), end: Arc::new(move || progress.cancel()), held: Box::new(()) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program put in this one's place by an update builds nothing for its window, nor does one with
    /// another kernel for designs.
    #[test]
    fn another_version_of_the_program_builds_nothing() {
        let kernel = || WorkKernel::only(Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let answered = |program: String, version: Option<String>| {
            let ask = Ask {
                program,
                kernel: kernel().name().to_owned(),
                version,
                validation: Validation::default(),
                settings: Settings::here(),
                failing: vec![],
            };
            let (mut asked, mut said) = (Vec::new(), Vec::new());
            send(&mut asked, ASKED, &[&serde_json::to_vec(&ask).unwrap()]).unwrap();
            let design = solidcraft_io::write_design_container_as_is(&Document::default()).unwrap();
            send(&mut asked, DESIGN, &[&design]).unwrap();
            answer(&asked[..], &mut said, Some(kernel()), Arc::default(), drop).unwrap();
            let (what, why) = receive(&mut &said[..]).unwrap();
            (what, String::from_utf8(why).unwrap())
        };
        let refused = |why: &str| (NOTHING, why.to_owned());
        assert_eq!(answered("0.1.0".into(), kernel().version()), refused("the program was updated since the window was opened"));
        assert_eq!(answered(this_program(), Some("another".into())), refused("this program has another kernel for designs"));
        assert_eq!(answered(this_program(), kernel().version()), refused("the model can't be handed over"), "a design with no steps");
    }

    /// A design that comes back changed still knows how its bodies were renamed, which no file holds.
    #[test]
    fn a_design_that_comes_back_changed_keeps_its_renames() {
        let kernel = WorkKernel::only(Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let on = RunsOn::only(kernel.clone());
        let mut s = Session::opened_validating(Document { runs_on: on, ..Document::default() }, None, Validation::default());
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 20, "height": 30, "body_name": "Plate"})).unwrap();
        let before = s.doc.clone();
        s.execute("body.rename", &serde_json::json!({"body": "Plate", "name": "Slab"})).unwrap();
        let renames = before.body_renames_to(&s.doc);
        assert_eq!(renames.get("Plate").map(String::as_str), Some("Slab"));
        let saved = s.model.saved(&s.doc).unwrap();
        let container = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let said = [&[1], &container[..]].concat();
        let Answer::Built { doc: Some(doc), .. } = read_built(&kernel, &s.doc, Validation::default(), &said).unwrap() else { panic!("built") };
        assert_eq!(before.body_renames_to(&doc), renames);
    }

    /// A length nothing was sent for is an error, however long.
    #[test]
    fn a_message_cut_short_is_an_error() {
        let mut sent = Vec::new();
        send(&mut sent, DESIGN, &[b"ab", b"c"]).unwrap();
        assert_eq!(receive(&mut &sent[..]).unwrap(), (DESIGN, b"abc".to_vec()));
        assert!(receive(&mut &sent[..sent.len() - 1]).is_err());
        sent[1..9].fill(0xff);
        assert!(receive(&mut &sent[..]).is_err());
    }
}
