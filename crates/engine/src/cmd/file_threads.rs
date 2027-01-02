//! Threads modelled in the file only (#24613): the cosmetic threads a command names are modelled in
//! a scratch copy of the session and the file is written from that copy, so the design keeps them
//! cosmetic. One place for every command that writes or sends the model: `file.export`,
//! `file.save_mesh`, `file.send_to_slicer`, `file.send_to_app` and `file.open_in_easyprint`.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_doc::{Feature, FeatureKind};

use crate::cmd::{newly_failing_features, working_features};
use crate::params::bad;
use crate::schema::file::{ModelThreads, ThreadsInFile};
use crate::{Result, Session};

/// What a warning says after the name of a thread written without the clearance asked for.
const OWN_SIZE: &str = " is written at its own size, without the clearance: ";
/// What a warning says after the name of a thread that is not modelled in the file.
const STAYS_COSMETIC: &str = " stays a cosmetic thread in the file: ";
/// How the warning that names the tapped holes starts when a clearance was asked for.
const TAPPED_HOLES: &str = "a tapped hole takes no clearance, so its thread is written at its own size: ";
/// What stands before and after the error that modelling a thread gave.
const FAILED: [&str; 2] = ["modeling it failed (", ")"];
/// What stands before and after the names of the features that fail once a thread is modelled.
const BREAKS: [&str; 2] = ["modeling it made ", " fail"];

/// One of the [`thread_warnings`] taken apart, for a window to say in its own language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadNote<'a> {
    /// This thread is written without the clearance asked for.
    OwnSize(&'a str, ThreadReason<'a>),
    /// This thread is not modelled in the file.
    Cosmetic(&'a str, ThreadReason<'a>),
    /// These tapped holes take no clearance.
    TappedHoles(&'a str),
}

/// Why a thread is not in the file as asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadReason<'a> {
    /// Modelling it gave this error.
    Failed(&'a str),
    /// Modelling it makes these features fail.
    Breaks(&'a str),
    /// What its feature says of it.
    Says(&'a str),
}

impl<'a> ThreadReason<'a> {
    fn of(why: &'a str) -> Self {
        let between = |[before, after]: [&str; 2]| why.strip_prefix(before)?.strip_suffix(after);
        between(FAILED).map(Self::Failed).or_else(|| between(BREAKS).map(Self::Breaks)).unwrap_or(Self::Says(why))
    }
}

/// `warning` taken apart, `None` when it is not about a thread modelled in the file.
pub fn thread_note(warning: &str) -> Option<ThreadNote<'_>> {
    if let Some(holes) = warning.strip_prefix(TAPPED_HOLES) {
        return Some(ThreadNote::TappedHoles(holes));
    }
    if let Some((name, why)) = warning.split_once(STAYS_COSMETIC) {
        return Some(ThreadNote::Cosmetic(name, ThreadReason::of(why)));
    }
    let (name, why) = warning.split_once(OWN_SIZE)?;
    Some(ThreadNote::OwnSize(name, ThreadReason::of(why)))
}

/// The warnings of a reply that are about the threads modelled in its file, apart from the export's
/// own, such as the line a mesh gets for each narrow face, of which a modelled thread has many.
pub fn thread_warnings(reply: &Value) -> impl Iterator<Item = &str> {
    let warnings = reply.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    warnings.filter(|w| thread_note(w).is_some())
}

/// The session a file with modelled threads is written from, and what the reply says of them.
pub(super) struct Modelled {
    /// A scratch copy of the design with the threads modelled, at the poses the design is shown at.
    pub copy: Session,
    pub report: Report,
}

/// What a command's reply says of the threads it modelled in the file.
pub(super) struct Report {
    /// How many thread features the copy holds modelled.
    count: usize,
    /// Each thread that went in otherwise than asked for, and why.
    warnings: Vec<String>,
}

impl Report {
    /// Add it to a command's reply, after what the export itself reported.
    pub(super) fn add_to(self, out: &mut Value) {
        let Some(out) = out.as_object_mut() else { return };
        out.insert("modelled_threads".into(), json!(self.count));
        if self.warnings.is_empty() {
            return;
        }
        let lines = self.warnings.into_iter().map(Value::String);
        match out.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(list) => list.extend(lines),
            None => {
                out.insert("warnings".into(), lines.collect());
            }
        }
    }
}

/// How a chosen thread goes into the file, the most that was asked first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// Modelled, moved away from the material by the clearance asked for.
    WithClearance,
    /// Modelled at its own size.
    OwnSize,
    /// As in the design.
    Cosmetic,
}

/// The reason a thread is not modelled when that gave the error `e`.
fn failed(e: impl std::fmt::Display) -> String {
    format!("{}{e}{}", FAILED[0], FAILED[1])
}

/// A cosmetic thread or tapped hole the call chose.
struct Chosen {
    id: u64,
    name: String,
    /// A Thread feature, which takes a clearance; a tapped hole takes none.
    takes_clearance: bool,
    shown: Shown,
    /// Why it is not in the file as it was asked for.
    note: Option<String>,
}

impl Chosen {
    /// The edit that shows the thread as `shown` says. Without a clearance asked for, only
    /// `modeled` is written.
    fn edit(&self, clearance: f64) -> Value {
        let mut set = json!({"modeled": self.shown != Shown::Cosmetic});
        if clearance > 0.0
            && self.takes_clearance
            && let Some(set) = set.as_object_mut()
        {
            let given = (self.shown == Shown::WithClearance).then(|| format!("{clearance} mm"));
            set.insert("clearance".into(), json!(given));
        }
        json!({"feature": self.id, "set": set})
    }

    /// Ask for less, because of `why`: the thread at its own size, then cosmetic as in the design.
    fn step_down(&mut self, why: &str) {
        let name = &self.name;
        (self.shown, self.note) = match self.shown {
            Shown::WithClearance => (Shown::OwnSize, Some(format!("{name}{OWN_SIZE}{why}"))),
            Shown::OwnSize | Shown::Cosmetic => (Shown::Cosmetic, Some(format!("{name}{STAYS_COSMETIC}{why}"))),
        };
    }

    /// Why the evaluated copy does not hold this thread modelled: its feature fails, or it only
    /// warned and cut nothing (a tapped hole moved off the material has no wall to thread). A
    /// feature that warns and still cut its thread, such as one deeper than its wall, holds it. That
    /// is read right after the feature: a later one may drop the record of a thread it scales,
    /// while its grooves stay in the body.
    fn missing_in(&self, copy: &Session) -> Option<String> {
        let result = copy.model.result(self.id)?;
        if let Some(e) = &result.error {
            return Some(failed(e));
        }
        let cut = result.state.modelled_threads.get(&self.id).is_some_and(|made| !made.is_empty());
        result.warning.clone().filter(|_| !cut)
    }
}

/// A scratch copy of `s` with the threads `ask` names modelled, each with the clearance asked for,
/// and the design left as it is. All of them are set in one evaluation of the copy: each
/// evaluation makes every feature after the first changed one again, so setting n threads one by
/// one would cut the later ones up to n times. A thread that cannot be modelled as asked for is
/// tried at its own size, then left cosmetic, and the report says which and why. When modelling
/// them makes another feature fail, they are set one at a time instead, to find the one that does.
pub(super) fn modelled(s: &Session, cmd: &str, ask: &ThreadsInFile) -> Result<Modelled> {
    let mut threads = chosen(s, cmd, ask)?;
    let worked = working_features(s);
    let mut copy = s.scratch();
    let mut changed: Vec<usize> = (0..threads.len()).collect();
    while !changed.is_empty() {
        set(&mut copy, cmd, &mut threads, &changed, ask.clearance)?;
        changed.clear();
        for (i, t) in threads.iter_mut().enumerate().filter(|(_, t)| t.shown != Shown::Cosmetic) {
            if let Some(why) = t.missing_in(&copy) {
                t.step_down(&why);
                changed.push(i);
            }
        }
    }
    if broken_by_modelling(&copy, &worked).is_some() {
        copy = one_at_a_time(s, cmd, &mut threads, ask.clearance, &worked)?;
    }
    // The file shows the poses a previewed motion shows, as a plain export does (`scratch` drops them).
    copy.pending_poses = s.pending_poses.clone();
    // So does the frame a previewed study shows for ordinary joints (`drag_preview`, which `scratch`
    // drops too): its moves go over the copy's own, as `world_state` lays them. The frame itself is
    // not copied: it stands only for the design it was worked out for, and modelling changed the copy.
    copy.pending_moves.extend(s.drag_moves().iter().map(|(o, m)| (*o, *m)));
    let report = Report { count: threads.iter().filter(|t| t.shown != Shown::Cosmetic).count(), warnings: notes(&threads, ask.clearance) };
    Ok(Modelled { copy, report })
}

/// Whether a feature is a thread or a tapped hole, and if so whether it is modelled.
fn modeled(kind: &FeatureKind) -> Option<bool> {
    match kind {
        FeatureKind::Thread { modeled, .. } | FeatureKind::Hole { thread: Some(_), modeled, .. } => Some(*modeled),
        _ => None,
    }
}

/// The cosmetic threads and tapped holes an export builds, in timeline order: not suppressed and
/// before the history marker.
fn built_cosmetic(s: &Session) -> impl Iterator<Item = &Feature> {
    let end = s.doc.marker.unwrap_or(s.doc.features.len());
    s.doc.features.iter().take(end).filter(|f| !f.suppressed && modeled(&f.kind) == Some(false))
}

/// How many cosmetic threads and tapped holes `model_threads: all` would model in a file. A window
/// asks about them only when there are some.
pub fn cosmetic_thread_count(s: &Session) -> usize {
    built_cosmetic(s).count()
}

/// The cosmetic threads and tapped holes `ask` names, in timeline order: every one for `all`. A
/// named feature that is not a thread or a tapped hole is refused, as is a name no feature has;
/// one already modelled is left as it is.
fn chosen(s: &Session, cmd: &str, ask: &ThreadsInFile) -> Result<Vec<Chosen>> {
    if let ModelThreads::Named(names) = &ask.which {
        // A name is looked up in the whole timeline: a thread after the history marker or
        // suppressed exists but is not built, so it is left out below, not unknown.
        for name in names {
            let mut named = s.doc.features.iter().filter(|f| f.name == *name).peekable();
            if named.peek().is_none() {
                return Err(bad(cmd, format!("`model_threads`: no feature is named {name}")));
            }
            if named.any(|f| modeled(&f.kind).is_none()) {
                return Err(bad(cmd, format!("`model_threads`: {name} is not a thread or a tapped hole")));
            }
        }
    }
    // Every feature of a given name, so same-named threads in two components both count.
    let wanted = |name: &str| match &ask.which {
        ModelThreads::All => true,
        ModelThreads::Named(names) => names.iter().any(|n| n == name),
    };
    Ok(built_cosmetic(s)
        .filter(|f| wanted(&f.name))
        .map(|f| {
            let takes_clearance = matches!(f.kind, FeatureKind::Thread { .. });
            let shown = if takes_clearance && ask.clearance > 0.0 { Shown::WithClearance } else { Shown::OwnSize };
            Chosen { id: f.id, name: f.name.clone(), takes_clearance, shown, note: None }
        })
        .collect())
}

/// Write how the threads at `changed` are to be shown into the copy, then evaluate it once for all
/// of them. A thread whose edit is refused steps down until one is taken; one that cannot even be
/// put back as the design has it stops the export before anything is written, rather than write a
/// file the warnings would misdescribe.
fn set(copy: &mut Session, cmd: &str, threads: &mut [Chosen], changed: &[usize], clearance: f64) -> Result<()> {
    copy.set_defer_edit_refreshes(true);
    for &i in changed {
        let Some(t) = threads.get_mut(i) else { continue };
        while let Err(e) = copy.execute("timeline.edit", &t.edit(clearance)) {
            if t.shown == Shown::Cosmetic {
                let why = t.note.take().unwrap_or_default();
                return Err(bad(cmd, format!("{} could not be put back as a cosmetic thread ({e}); no file was written. {why}", t.name)));
            }
            t.step_down(&failed(e));
        }
    }
    copy.set_defer_edit_refreshes(false);
    copy.flush_deferred_edits();
    copy.settle_pattern_names();
    // Each thread's own result is read by the caller, not only the first that fails.
    let _ = copy.take_deferred_edit_error();
    #[cfg(test)]
    tests::EVALUATED.with(|n| n.set(n.get() + copy.model.last_recomputed));
    Ok(())
}

/// The features that worked in the design and fail in the copy, as a reason, `None` when there are none.
fn broken_by_modelling(copy: &Session, worked: &BTreeSet<u64>) -> Option<String> {
    let broken: Vec<String> = newly_failing_features(copy, worked).into_iter().map(|f| f.feature).collect();
    (!broken.is_empty()).then(|| [BREAKS[0], &broken.join(", "), BREAKS[1]].concat())
}

/// The threads set one at a time in a fresh copy, each stepped down when it, or a feature that
/// worked before it, fails with it.
fn one_at_a_time(s: &Session, cmd: &str, threads: &mut [Chosen], clearance: f64, worked: &BTreeSet<u64>) -> Result<Session> {
    let mut copy = s.scratch();
    for i in 0..threads.len() {
        // One found missing already is cosmetic, as it is in the fresh copy.
        while threads.get(i).is_some_and(|t| t.shown != Shown::Cosmetic) {
            set(&mut copy, cmd, threads, &[i], clearance)?;
            let Some(t) = threads.get_mut(i).filter(|t| t.shown != Shown::Cosmetic) else { break };
            let Some(why) = t.missing_in(&copy).or_else(|| broken_by_modelling(&copy, worked)) else { break };
            t.step_down(&why);
            if t.shown == Shown::Cosmetic {
                set(&mut copy, cmd, threads, &[i], clearance)?;
            }
        }
    }
    Ok(copy)
}

/// What the reply says of the threads that are not in the file as asked for.
fn notes(threads: &[Chosen], clearance: f64) -> Vec<String> {
    let mut notes: Vec<String> = threads.iter().filter_map(|t| t.note.clone()).collect();
    let own_size: Vec<&str> =
        threads.iter().filter(|t| clearance > 0.0 && !t.takes_clearance && t.shown != Shown::Cosmetic).map(|t| t.name.as_str()).collect();
    if !own_size.is_empty() {
        notes.push(format!("{TAPPED_HOLES}{}", own_size.join(", ")));
    }
    notes
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::Path;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::*;

    thread_local! {
        /// How many features the copies of this test's thread evaluated.
        pub(super) static EVALUATED: Cell<usize> = const { Cell::new(0) };
    }

    fn run(s: &mut Session, command: &str, p: Value) -> Value {
        s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
    }

    /// An M6 stud, threaded over its lower 10 mm: `set` as `solid.thread` takes it.
    fn stud(s: &mut Session, set: &Value) {
        run(s, "solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud", "operation": "new"}));
        let mut p = json!({"face": [3, 0, 8], "designation": "M6", "length": 10, "from": [3, 0, 0], "name": "Thread"});
        if let (Some(p), Some(set)) = (p.as_object_mut(), set.as_object()) {
            p.extend(set.clone());
        }
        run(s, "solid.thread", p);
    }

    /// A block with `n` tapped M4 holes, 6 mm of thread in 8 mm holes; the last is asked for 10 mm.
    fn tapped_block(n: usize, modeled: bool) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 12, "corner": [10, 0, 0], "body_name": "Block"}));
        for i in 0..n {
            let (x, y, depth) = (18 + 15 * (i % 3), 8 + 14 * (i / 3), if i + 1 == n { 10 } else { 6 });
            run(
                &mut s,
                "solid.hole",
                json!({"position": [x, y, 12], "direction": [0, 0, -1], "diameter": 3.3, "depth": 8, "thread": "M4", "thread_depth": depth, "modeled": modeled, "name": format!("Tap{}", i + 1)}),
            );
        }
        s
    }

    /// The triangles of a binary STL: its 80-byte header differs between any two files.
    fn triangles(bytes: &[u8]) -> Vec<u8> {
        bytes.get(80..).unwrap_or_default().to_vec()
    }

    /// Run `command` with `p`, the file in `dir`, and give its reply and the triangles of the STL
    /// it wrote, sent or uploaded.
    fn mesh_of(s: &mut Session, dir: &Path, command: &str, p: &Value) -> (Value, Vec<u8>) {
        let uploaded: Arc<Mutex<Vec<u8>>> = Arc::default();
        let sink = uploaded.clone();
        s.easyprint_upload = Some(Arc::new(move |_, bytes| {
            *sink.lock().unwrap() = bytes;
            Ok(())
        }));
        let reply = run(s, command, p.clone());
        let bytes = match reply["path"].as_str() {
            Some(path) => {
                assert!(Path::new(path).starts_with(dir), "{command} writes where it was told: {reply}");
                std::fs::read(path).unwrap()
            }
            None => std::mem::take(&mut *uploaded.lock().unwrap()),
        };
        (reply, triangles(&bytes))
    }

    /// #24613: the five commands that write or send the model take the same choice, and each file
    /// is, triangle for triangle, the one a design whose threads were modelled with that clearance
    /// gives: an M6 stud with 0.15 mm of clearance per side and two tapped M4 holes, which take
    /// none. The bodies are the selected ones where the command sends the selection, the design
    /// keeps its threads cosmetic, and the file kept in a folder is named after the design as
    /// without the choice. Before, only `file.export` read `model_threads`, with no clearance.
    #[test]
    fn every_command_that_writes_the_model_takes_the_choice_of_threads() {
        let _apps = crate::apps::TEST_TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let _slicers = crate::tests::mesh_convert::CHOSEN_PROGRAMS.lock().unwrap_or_else(PoisonError::into_inner);
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // A target that is never started: the file is saved whether or not the program starts.
        let program = dir.join("not-a-program");
        std::fs::write(&program, b"").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let program = program.to_string_lossy().into_owned();
        crate::slicers::set_chosen_programs(std::slice::from_ref(&program));
        crate::apps::set_targets(&[crate::apps::AppTarget {
            id: "fake".into(),
            name: "Fake".into(),
            program: program.clone(),
            args: vec!["{file}".into()],
            formats: vec!["stl".into(), "sc".into()],
            default_format: "stl".into(),
        }]);
        let clearance = 0.15;
        let mut cosmetic = tapped_block(2, false);
        stud(&mut cosmetic, &json!({}));
        let mut modelled = tapped_block(2, true);
        stud(&mut modelled, &json!({"modeled": true, "clearance": clearance}));
        for s in [&mut cosmetic, &mut modelled] {
            run(s, "select.set", json!({"items": [{"type": "body", "name": "Block"}, {"type": "body", "name": "Stud"}]}));
        }
        let before = serde_json::to_value(&*cosmetic.doc).unwrap();
        for (command, p) in [
            ("file.export", json!({"path": dir.join("export.stl")})),
            ("file.save_mesh", json!({"path": dir.join("save.stl")})),
            ("file.save_mesh", json!({"path": dir.join("slicer.stl"), "slicer": program})),
            ("file.send_to_slicer", json!({"slicer": program, "format": "stl", "wait": "no", "copy_to": dir.join("slicer")})),
            ("file.send_to_app", json!({"target": "fake", "copy_to": dir.join("app")})),
            ("file.open_in_easyprint", json!({"consent": true, "format": "stl"})),
        ] {
            let (plain_reply, plain) = mesh_of(&mut cosmetic, dir, command, &p);
            let (_, wanted) = mesh_of(&mut modelled, dir, command, &p);
            let mut asked = p.clone();
            asked["model_threads"] = json!("all");
            asked["thread_clearance"] = json!(clearance);
            let (reply, got) = mesh_of(&mut cosmetic, dir, command, &asked);
            assert!(plain.len() > 4 && plain != wanted, "{command}: the threads show in the file");
            assert!(got == wanted, "{command}: the file of a design with its threads modelled, {} against {} bytes", got.len(), wanted.len());
            assert_eq!((&reply["modelled_threads"], &plain_reply["modelled_threads"]), (&json!(3), &Value::Null), "{command}: {reply}");
            let own_size = "a tapped hole takes no clearance, so its thread is written at its own size: Tap1, Tap2";
            assert_eq!(thread_warnings(&reply).collect::<Vec<_>>(), [own_size], "{command}: {reply}");
            let name = |r: &Value| r["path"].as_str().and_then(|p| Path::new(p).file_name()?.to_str().map(|n| n.replace(['1', '2', '3'], "")));
            assert_eq!(name(&reply), name(&plain_reply), "{command}: the file is named as without the choice");
            assert_eq!(serde_json::to_value(&*cosmetic.doc).unwrap(), before, "{command}: the design is not touched");
        }
        // A copy of the design file keeps the design as it is.
        let refused = cosmetic.execute("file.send_to_app", &json!({"target": "fake", "format": "sc", "model_threads": "all"}));
        crate::slicers::set_chosen_programs(&[]);
        crate::apps::set_targets(&[]);
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("keeps the design as it is"), "{refused}");
    }

    /// All the chosen threads are set in one evaluation of the copy: six tapped holes evaluate the
    /// six holes once. Set one at a time, as before, each hole evaluated every hole after it again:
    /// 6 + 5 + 4 + 3 + 2 + 1 = 21. The last hole's thread is deeper than its wall, so it warns
    /// whether or not it is modelled; it is cut along the whole wall and counted, where before it
    /// was put back as cosmetic for that warning.
    #[test]
    fn the_threads_are_modelled_in_one_evaluation() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("block.stl");
        let mut s = tapped_block(6, false);
        EVALUATED.with(|n| n.set(0));
        let reply = run(&mut s, "file.export", json!({"path": path, "model_threads": "all"}));
        assert_eq!(EVALUATED.with(Cell::get), 6, "each hole is cut once: {reply}");
        assert_eq!((&reply["modelled_threads"], thread_warnings(&reply).count()), (&json!(6), 0), "{reply}");
        let got = triangles(&std::fs::read(&path).unwrap());
        run(&mut tapped_block(6, true), "file.export", json!({"path": path}));
        assert!(got == triangles(&std::fs::read(&path).unwrap()), "the file holds the six threads as a modelled design writes them");
    }

    /// A thread that cannot take the clearance is written modelled at its own size, and the reply
    /// says which and why: a taper pipe thread, which seals along its taper, and an M2 thread whose
    /// teeth are 0.22 mm deep, asked for 0.3 mm. The M6 stud beside them takes it: its whole face,
    /// thread and plain end, is 0.3 mm further in per side than at its own size.
    #[test]
    fn a_thread_the_clearance_does_not_fit_is_written_at_its_own_size() {
        let mut s = Session::default();
        stud(&mut s, &json!({}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 0, 0], "radius": 10.6, "height": 30, "body_name": "Pipe", "operation": "new"}));
        run(&mut s, "solid.thread", json!({"face": [40.6, 0, 10], "designation": "1/2-14 NPT", "length": 12, "from": [40.6, 0, 0], "name": "Taper"}));
        run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 1, "height": 8, "body_name": "Pin", "operation": "new"}));
        run(&mut s, "solid.thread", json!({"face": [51, 0, 4], "designation": "M2", "length": 5, "from": [51, 0, 0], "name": "Fine"}));
        let ask = |clearance| ThreadsInFile { which: ModelThreads::All, clearance };
        let mut own = modelled(&s, "file.export", &ask(0.0)).unwrap_or_else(|e| panic!("{e}"));
        let mut made = modelled(&s, "file.export", &ask(0.3)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((own.report.count, own.report.warnings.len(), made.report.count), (3, 0, 3), "{:?}", made.report.warnings);
        let [taper, fine] = made.report.warnings.as_slice() else { panic!("one line for each: {:?}", made.report.warnings) };
        assert!(taper.starts_with("Taper is written at its own size, without the clearance") && taper.contains("seals along its taper"), "{taper}");
        assert!(
            fine.starts_with("Fine is written at its own size, without the clearance") && fine.contains("as deep as this thread's teeth"),
            "{fine}"
        );
        let volume =
            |m: &mut Modelled, name: &str| run(&mut m.copy, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
        for name in ["Pipe", "Pin"] {
            assert_eq!(volume(&mut made, name), volume(&mut own, name), "{name} is as at its own size");
        }
        // Worked out by hand: 0.3 mm off a 6 mm bar takes pi (3^2 - 2.7^2) = 5.37 mm3 from each mm of
        // it, and off one of 4.8 mm, the thread's root, pi (2.4^2 - 2.1^2) = 4.24 mm3. The 6 mm
        // without a thread lose 32.2 mm3, the 10 mm of thread between 42.4 and 53.7 mm3.
        let thinner = volume(&mut own, "Stud") - volume(&mut made, "Stud");
        assert!((74.6..86.0).contains(&thinner), "the stud's thread is 0.3 mm in per side: {thinner} mm3 less");
    }

    /// A round on the threaded end's rim cannot be made once the groove runs through that rim.
    /// That thread stays cosmetic, with the feature named, so the file holds what the design
    /// builds; the other stud's thread and the tapped holes are still modelled, and what is
    /// evaluated one at a time ends as the design with only those modelled.
    #[test]
    fn a_thread_that_breaks_a_later_feature_stays_cosmetic_alone() {
        let build = |modeled: bool| {
            let mut s = tapped_block(2, modeled);
            stud(&mut s, &json!({}));
            run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 0]], "radius": 0.4, "name": "Round"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 20, 0], "radius": 3, "height": 16, "body_name": "Free", "operation": "new"}));
            let free = json!({"face": [3, 20, 8], "designation": "M6", "length": 10, "from": [3, 20, 0], "modeled": modeled, "name": "Other"});
            run(&mut s, "solid.thread", free);
            s
        };
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("studs.stl");
        let reply = run(&mut build(false), "file.export", json!({"path": path, "model_threads": "all"}));
        assert_eq!(reply["modelled_threads"], json!(3), "{reply}");
        let kept = "Thread stays a cosmetic thread in the file: modeling it made Round fail";
        assert_eq!(thread_warnings(&reply).collect::<Vec<_>>(), [kept], "{reply}");
        let got = triangles(&std::fs::read(&path).unwrap());
        run(&mut build(true), "file.export", json!({"path": path}));
        assert!(got == triangles(&std::fs::read(&path).unwrap()), "the design with every thread but that one modelled");
    }

    /// `thread_clearance` alone would do nothing, so it is refused, as is a value that is no
    /// distance from 0 up; `0` and `null` are left out. Nothing is written by a refused call.
    #[test]
    fn a_clearance_needs_threads_to_model_and_a_distance() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("part.stl");
        let mut s = tapped_block(1, false);
        for command in ["file.export", "file.save_mesh"] {
            for (p, why) in [
                (json!({"thread_clearance": 0.2}), "say which in `model_threads`"),
                (json!({"thread_clearance": 0.2, "model_threads": "none"}), "say which in `model_threads`"),
                (json!({"thread_clearance": -0.2, "model_threads": "all"}), "0 or more"),
                (json!({"thread_clearance": "0.2", "model_threads": "all"}), "0 or more"),
            ] {
                let mut p = p;
                p["path"] = json!(path);
                let refused = s.execute(command, &p).expect_err("refused").to_string();
                assert!(refused.contains(why), "{command} {p}: {refused}");
                assert!(!path.exists(), "{command} {p} writes nothing");
            }
            for left_out in [json!(0), Value::Null] {
                let reply = run(&mut s, command, json!({"path": path, "thread_clearance": left_out}));
                assert!(reply.get("modelled_threads").is_none(), "{reply}");
                std::fs::remove_file(&path).unwrap();
            }
        }
    }

    /// Saving a cosmetic tapped hole with `model_threads: "all"` and `require_watertight: true`
    /// evaluates watertightness on the written `threads::modelled` copy (leaving the design
    /// cosmetic) and reports both `mesh_topology` and `modelled_threads` in the reply.
    #[test]
    fn save_mesh_require_watertight_checks_the_modelled_threads_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let build = |modeled: bool| {
            let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 12, "body_name": "Block"}));
            run(
                &mut s,
                "solid.hole",
                json!({"position": [15, 15, 12], "direction": [0, 0, -1], "diameter": 3.3, "depth": 8, "thread": "M4", "thread_depth": 6, "modeled": modeled, "name": "Tap1"}),
            );
            s
        };
        let mut cosmetic = build(false);
        let before = serde_json::to_value(&*cosmetic.doc).unwrap();
        let plain_path = tmp.path().join("plain.stl");
        let plain = triangles(&std::fs::read(run(&mut cosmetic, "file.save_mesh", json!({"path": plain_path}))["path"].as_str().unwrap()).unwrap());

        let wanted_path = tmp.path().join("wanted.stl");
        let wanted =
            triangles(&std::fs::read(run(&mut build(true), "file.save_mesh", json!({"path": wanted_path}))["path"].as_str().unwrap()).unwrap());
        assert_ne!(plain, wanted, "modelled tapped hole changes the written mesh");

        let saved_path = tmp.path().join("threaded_watertight.stl");
        let reply = run(&mut cosmetic, "file.save_mesh", json!({"path": saved_path, "model_threads": "all", "require_watertight": true}));
        assert!(saved_path.exists(), "{reply}");
        assert!(reply.get("param_warnings").is_none(), "{reply}");
        assert_eq!(reply["modelled_threads"], json!(1), "{reply}");
        assert_eq!(
            reply["mesh_topology"],
            json!([{"body": "Block", "watertight": true, "open_edges": 0, "non_manifold_edges": 0, "inverted_edges": 0}]),
            "{reply}"
        );
        let schema = crate::schema::output_schema_for::<crate::schema::save_mesh::SaveMeshResult>();
        let schema = schema.as_value();
        assert!(crate::schema::tests::conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
        let got = triangles(&std::fs::read(&saved_path).unwrap());
        assert_eq!(got, wanted, "watertight check and written STL came from the modelled-threads copy");
        assert_eq!(serde_json::to_value(&*cosmetic.doc).unwrap(), before, "the design keeps its thread cosmetic");
    }
}
