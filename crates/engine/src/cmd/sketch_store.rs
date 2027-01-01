//! The one door the sketch commands go through to find and keep the sketch they work on (W38.0,
//! #5425). Today every sketch is a design feature; a drawing session (W38a/b) adds sheet and view
//! sketches behind these same calls, so the commands don't change again. A source scan
//! (`each_sketch_command_goes_through_the_store`) keeps every sketch read and write in the
//! commands here, apart from the design's own, each marked `// design-only:`.

use serde_json::Value;
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_sketch::Sketch;

use crate::params::bad;
use crate::{EngineError, Result, Session};

/// The sketch a command acts on: its `sketch` param, or the sketch being edited (also when
/// `sketch` is null, as callers send an optional value they don't have). A number is an exact id;
/// text is an id written out or a name, so a sketch named "7" is reached only as text.
pub(super) fn target(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    if let Some(v) = p.get("sketch").filter(|v| !v.is_null()) {
        let (key, found) = match v {
            Value::Number(n) => {
                let id = n.as_u64().ok_or_else(|| bad(cmd, "`sketch` must be an id or a name"))?;
                (id.to_string(), s.doc.feature(id))
            }
            Value::String(x) => (x.clone(), super::features::sketch_or_feature(s, x, cmd)?),
            _ => return Err(bad(cmd, "`sketch` must be an id or a name")),
        };
        // An annotation plane's sketch is a sketch to every sketch command (RFC 0025): its id
        // names it, or its name when no feature has that name.
        if found.is_none() {
            let plane = match v {
                Value::Number(n) => n.as_u64().and_then(|id| s.doc.annotations.plane(id)),
                _ => s.doc.annotations.planes.iter().find(|plane| plane.name == key || plane.id.to_string() == key),
            };
            if let Some(plane) = plane {
                return Ok(plane.id);
            }
        }
        let f = found.ok_or_else(|| bad(cmd, format!("no sketch `{key}`")))?;
        if !matches!(f.kind, FeatureKind::Sketch { .. }) {
            return Err(bad(cmd, format!("`{key}` is not a sketch")));
        }
        return Ok(f.id);
    }
    s.active_sketch.ok_or_else(|| EngineError::Other("no sketch is being edited".into()))
}

/// The sketch being edited, if any; each command keeps its own refusal when there is none.
pub fn active(s: &Session) -> Option<u64> {
    s.active_sketch
}

/// Whether sketch `id` is an annotation plane's (RFC 0025): it holds projected model geometry and
/// driven dimensions only.
pub(super) fn is_annotation(s: &Session, id: u64) -> bool {
    s.doc.feature(id).is_none() && s.doc.annotations.plane(id).is_some()
}

/// Sketch `id`, to read.
pub fn read(doc: &Document, id: u64) -> Result<&Sketch> {
    Ok(doc.sketch(id)?)
}

/// Read the selected sketch for a command that needs an owned preflight before editing.
/// Sheet identities are resolved against the open Drawing, never the model feature ids;
/// resolving paper expressions and solving here does not publish either document.
pub(super) fn read_for_command(s: &Session, p: &Value, cmd: &str) -> Result<Sketch> {
    if s.sheet_sketching() {
        let entry = sheet_target(s, p, cmd)?;
        return Ok(s.drawing(cmd)?.open_sheet_sketch(&s.doc, entry.sketch)?.sketch);
    }
    Ok(read(&s.doc, target(s, p, cmd)?)?.clone())
}

/// Keep `sk` as sketch `id`. The note on a curve or point the edit took away goes with it.
pub(super) fn write(doc: &mut Document, id: u64, mut sk: Sketch) -> Result<()> {
    sk.validate_spline_handles()?;
    let kept = doc.sketch_mut(id)?;
    if !sk.notes.is_empty() {
        let mut notes = std::mem::take(&mut sk.notes);
        notes.retain(|entity, _| super::sketch_note::kind(&sk, entity).is_some() || super::sketch_note::kind(kept, entity).is_none());
        sk.notes = notes;
    }
    *kept = sk;
    Ok(())
}

/// Store how the section link `link` of sketch `id` is read ([`super::old_sections`]): nothing the
/// sketch draws changes, so nothing of it is checked.
pub(super) fn settle_section(doc: &mut Document, id: u64, link: &str, section: solidcraft_sketch::SectionReading) {
    if let Ok(sketch) = doc.sketch_mut(id)
        && let Some(link) = sketch.links.iter_mut().find(|l| l.id == link)
    {
        link.section = section;
    }
}

/// Store exact face names learned for an `Intersect` link saved without `curve_edges`
/// ([`super::old_sections`], #43660): nothing the sketch draws changes, so nothing is checked.
pub(super) fn settle_curve_edges(doc: &mut Document, id: u64, link: &str, edges: Vec<String>) {
    if let Ok(sketch) = doc.sketch_mut(id)
        && let Some(link) = sketch.links.iter_mut().find(|l| l.id == link && l.curve_edges.is_empty())
    {
        link.curve_edges = edges;
    }
}

/// Change sketch `id` on a copy of the document, then keep both: the link and text commands'
/// edit. As those commands always have, it neither solves the sketch nor runs [`checked`],
/// but [`write`] still validates spline handles before keeping the edit. The copy is kept as it
/// is: the command's undo step holds the design before, so `doc_mut` would copy it again (#28870).
pub(super) fn update<T>(s: &mut Session, id: u64, f: impl FnOnce(&Session, &Document, &mut Sketch) -> Result<T>) -> Result<T> {
    let mut doc = (*s.doc).clone();
    let mut sk = read(&doc, id)?.clone();
    let out = f(s, &doc, &mut sk)?;
    write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok(out)
}

/// The checks an edited sketch passes before it is kept.
pub(super) fn checked(sk: &Sketch) -> Result<()> {
    sk.validate_periodic_splines()?;
    sk.validate_spline_handles()?;
    Ok(())
}

/// The exact active sheet target, checked before a shared tool reads or edits it.
/// A number/string can confirm that target; it never selects a model or another sheet.
pub(super) fn sheet_target(s: &Session, p: &Value, cmd: &str) -> Result<std::sync::Arc<crate::SheetSketchEdit>> {
    let entry = s.active_sheet_sketch.as_ref().ok_or_else(|| bad(cmd, "no sheet sketch is being edited"))?;
    s.checked_sheet_sketch_owner(&s.view_context, Some(entry), &s.doc)?;
    if s.open_drawing != Some(entry.drawing) {
        return Err(bad(cmd, "the edited sketch does not belong to the open drawing"));
    }
    let mut owners = s.doc.drawings.iter().filter(|drawing| drawing.id == entry.drawing);
    let owner = owners.next().ok_or_else(|| bad(cmd, "the edited drawing no longer exists"))?;
    if owners.next().is_some() {
        return Err(bad(cmd, "the edited drawing id is ambiguous"));
    }
    // Target selection checks identity, not every payload. Staging checks the
    // candidate before solving; edit_drawing validates the whole publication.
    if owner.sketches.iter().filter(|record| record.id == entry.sketch).count() != 1 {
        return Err(bad(cmd, "the edited sketch id is missing or ambiguous"));
    }
    let record = owner.sheet_sketch(entry.sketch).ok_or_else(|| bad(cmd, "the edited sheet sketch no longer exists"))?;
    if record.owner != entry.owner || owner.sketch_sheet(record).is_none() {
        return Err(bad(cmd, "the edited sketch's owner changed or is gone"));
    }
    if let Some(given) = p.get("sketch").filter(|value| !value.is_null()) {
        let target = match given {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => solidcraft_doc::ids::decode(text),
            _ => None,
        }
        .ok_or_else(|| bad(cmd, "a sheet sketch target must be its exact id"))?;
        if target != entry.sketch {
            return Err(bad(cmd, "finish or cancel before selecting a different sheet sketch"));
        }
    }
    Ok(entry.clone())
}

/// Apply an existing geometry tool through R2. The legacy callback may read its
/// Document, but any attempted source mutation is refused before publication.
/// This is the sheet receiver of this store, not a second store or solver.
pub(super) fn edit_sheet<T>(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    change: impl FnOnce(&mut Sketch, &mut Document) -> Result<T>,
) -> Result<(T, Option<crate::schema::frame::SketchSolve>)> {
    let entry = sheet_target(s, p, cmd)?;
    let design = s.doc.clone();
    let mut candidate = s.drawing(cmd)?.open_sheet_sketch(&design, entry.sketch)?.sketch;
    let mut source = (*design).clone();
    let guard = super::sketch_group::GroupGuard::new(&candidate);
    let out = change(&mut candidate, &mut source)?;
    if let Some(guard) = &guard {
        guard.check(&candidate, cmd)?;
    }
    if source != *design {
        return Err(bad(cmd, "a sheet sketch cannot change the source design or its parameters"));
    }
    checked(&candidate)?;
    let solved = s.edit_drawing(cmd, |drawing| {
        let (_, solved) = drawing.edit_sheet_sketch(&design, entry.sketch, |sketch| {
            *sketch = candidate;
            Ok(())
        })?;
        if drawing.sheet_sketch(entry.sketch).is_none_or(|record| record.owner != entry.owner) {
            return Err(bad(cmd, "the edited sketch's owner changed"));
        }
        Ok(solved)
    })?;
    Ok((out, Some(super::sketch::solve_info(&solved.report))))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    #[test]
    fn inconsistent_spline_guides_are_refused_by_every_store_write_path() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let id = s.active_sketch.unwrap();
        let out = s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0], [10, 8], [20, 0]]})).unwrap();
        let spline = out["curves"][0].as_str().unwrap();
        s.execute("sketch.spline.handles", &json!({"curve": spline})).unwrap();
        let mut malformed = super::read(&s.doc, id).unwrap().clone();
        let guide = malformed.curves.iter().position(|c| c.spline_handle_of.as_deref() == Some(spline)).unwrap();
        malformed.curves.remove(guide);
        assert!(matches!(&malformed.curves[malformed.curve_index(spline).unwrap()].kind,
            solidcraft_sketch::CurveKind::Spline { pts, handles, .. } if pts.len() == 3 && handles.len() == 3));
        assert_eq!(malformed.curves.iter().filter(|c| c.spline_handle_of.as_deref() == Some(spline)).count(), 2);
        let before = s.doc.to_json();
        assert!(super::checked(&malformed).is_err());
        let mut doc = (*s.doc).clone();
        assert!(super::write(&mut doc, id, malformed.clone()).is_err());
        assert_eq!(doc.to_json(), before);
        s.execute("sketch.finish", &json!({})).unwrap();
        let drawing = s.execute("drawing.create", &json!({})).unwrap();
        s.execute("drawing.sketch.create", &json!({"owner": drawing["sheets"][0]["id"]})).unwrap();
        // Prove the sheet target is valid before testing the malformed candidate.
        super::edit_sheet(&mut s, &json!({}), "test", |_, _| Ok(())).unwrap();
        let before = s.doc.to_json();
        assert!(
            super::edit_sheet(&mut s, &json!({}), "test", |sk, _| {
                *sk = malformed;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(s.doc.to_json(), before);
    }

    /// No `sketch`, or a null one, is the sketch being edited; anything else that isn't an id or
    /// a name is refused (#6336: sketch.inspect's callers send null for "none given").
    #[test]
    fn target_reads_a_null_sketch_as_none_given() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let active = s.active_sketch.unwrap();
        for p in [json!({}), json!({"sketch": null})] {
            assert_eq!(super::target(&s, &p, "test").unwrap(), active, "{p}");
        }
        assert!(super::target(&s, &json!({"sketch": true}), "test").is_err());
    }

    /// A number is an exact id, never a name (0xlillith on #6336): a sketch named "999999" isn't
    /// sketch 999999, so a command given that number refuses instead of picking it, and the name
    /// as text still finds it. Through the commands that read only ids before W38.0.
    #[test]
    fn target_reads_a_number_as_an_id_and_never_a_name() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "999999"})).unwrap();
        let named = s.active_sketch.unwrap();
        assert_ne!(named, 999999);
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 5})).unwrap()["curves"][0].clone();
        s.execute("sketch.finish", &json!({})).unwrap();
        // Glyphs and the curvature inspects need a sketch being edited; it's another one.
        s.execute("sketch.create", &json!({"plane": "XZ"})).unwrap();
        for (cmd, p) in [
            ("sketch.export_dxf", json!({})),
            ("sketch.glyphs", json!({})),
            ("inspect.curvature_comb", json!({"curves": [c]})),
            ("inspect.minimum_radius", json!({"curves": [c]})),
        ] {
            let with = |sketch: Value| {
                let mut p = p.clone();
                p["sketch"] = sketch;
                p
            };
            let e = s.execute(cmd, &with(json!(999999))).unwrap_err().to_string();
            assert!(e.contains("no sketch `999999`"), "{cmd}: {e}");
            s.execute(cmd, &with(json!("999999"))).unwrap_or_else(|e| panic!("{cmd} by name: {e}"));
            s.execute(cmd, &with(json!(named))).unwrap_or_else(|e| panic!("{cmd} by id: {e}"));
            for bad in [json!(-1), json!(1.5)] {
                let e = s.execute(cmd, &with(bad.clone())).unwrap_err().to_string();
                assert!(e.contains("must be an id or a name"), "{cmd} {bad}: {e}");
            }
        }
        assert_eq!(super::target(&s, &json!({"sketch": "999999"}), "test").unwrap(), named);
        assert_eq!(super::target(&s, &json!({"sketch": named.to_string()}), "test").unwrap(), named);
    }

    /// Each sketch command finds and keeps its sketch through this store (W38.0). Outside it, the
    /// command sources (non-test code) reach a sketch directly only on a line marked
    /// `// design-only:` in the files that work on the design's own sketches.
    #[test]
    fn each_sketch_command_goes_through_the_store() {
        // Sketches read or written, and the sketch being edited taken as a value (let-else, if let,
        // a match arm, `and_then`, `map`, `ok_or`); its state checks, assignments and snapshot copies
        // stay allowed.
        const PATTERNS: [&str; 8] = [
            ".sketch_mut(",
            "doc.sketch(",
            " d.sketch(",
            "active_sketch.ok_or",
            ") = s.active_sketch",
            "=> s.active_sketch",
            "s.active_sketch.and_then(",
            "s.active_sketch.map(",
        ];
        // A motion trace's wire, a joint's curve and Redefine Sketch Plane: the design's sketches.
        const DESIGN_ONLY: [&str; 3] = ["browser.rs", "joints_inspect.rs", "motion_trace.rs"];
        let mut stack = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cmd")];
        let (mut offenders, mut scanned) = (Vec::new(), 0);
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "sketch_store.rs" {
                    continue;
                }
                scanned += 1;
                // A Windows checkout's CRLF lines, read as written, so the split below finds the tests.
                let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                let lines: Vec<&str> = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default().lines().collect();
                for (n, line) in lines.iter().enumerate() {
                    let marked = n > 0 && lines[n - 1].trim_start().starts_with("// design-only:") && DESIGN_ONLY.contains(&name.as_str());
                    if !line.trim_start().starts_with("//") && !marked && PATTERNS.iter().any(|p| line.contains(p)) {
                        offenders.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(scanned > 50, "the command sources were scanned ({scanned} files)");
        assert!(offenders.is_empty(), "a sketch read or written outside cmd::sketch_store; go through it:\n{}", offenders.join("\n"));
    }

    /// Store edits keep their edited copy of the design (#28870) instead of copying it again.
    mod one_design_copy {
        use std::sync::Arc;

        use serde_json::json;
        use solidcraft_doc::Document;
        use solidcraft_sketch::Sketch;

        use crate::tests::doc_copies;
        use crate::{Result, Session};

        /// [`super::super::update`] before #28870, the reference: `*doc_mut() = doc` copied a
        /// design the undo step still held, only to overwrite the copy.
        fn update_before<T>(s: &mut Session, id: u64, f: impl FnOnce(&Session, &Document, &mut Sketch) -> Result<T>) -> Result<T> {
            let mut doc = (*s.doc).clone();
            let mut sk = super::super::read(&doc, id)?.clone();
            let out = f(s, &doc, &mut sk)?;
            super::super::write(&mut doc, id, sk)?;
            *s.doc_mut() = doc;
            Ok(out)
        }

        fn design() -> (Session, u64) {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
            let id = s.execute("sketch.create", &json!({"plane": "XY", "name": "Tag"})).unwrap()["sketch"].as_u64().unwrap();
            s.execute("sketch.circle.center", &json!({"center": [5, 5], "radius": 2})).unwrap();
            (s, id)
        }

        /// The same reply, design, revision step and refusal as the reference, one copy fewer,
        /// and the held design (an undo step's) untouched.
        #[test]
        fn update_keeps_what_the_reference_kept_with_one_copy_fewer() {
            let point =
                |_: &Session, _: &Document, sk: &mut Sketch| -> Result<bool> { Ok(sk.add_point(cad_values::Vec2::new(1.0, 2.0), None).is_ok()) };
            let refuse = |_: &Session, _: &Document, _: &mut Sketch| -> Result<bool> { Err(crate::EngineError::Other("refused".into())) };
            let (mut s, id) = design();
            // Held, as the command's undo step holds it.
            let held = s.doc.clone();
            let start = held.to_json();
            let mut runs = Vec::new();
            for reference in [true, false] {
                s.doc = held.clone();
                let revision = s.doc_revision();
                doc_copies::take();
                let out = if reference { update_before(&mut s, id, point) } else { super::super::update(&mut s, id, point) }.unwrap();
                runs.push((doc_copies::take(), out, s.doc.to_json(), s.doc_revision() - revision));
                assert!(!Arc::ptr_eq(&s.doc, &held) && held.to_json() == start, "the held design is untouched");
                let kept = s.doc.clone();
                let e = if reference { update_before(&mut s, id, refuse) } else { super::super::update(&mut s, id, refuse) }.unwrap_err();
                assert!(e.to_string().contains("refused"), "{e}");
                assert!(Arc::ptr_eq(&s.doc, &kept), "a refusal keeps the design");
            }
            let (new, old) = (runs.pop().unwrap(), runs.pop().unwrap());
            assert_eq!((old.0, new.0), (1, 0), "the reference copied the held design a second time");
            assert_eq!((old.1, &old.2, old.3), (new.1, &new.2, new.3), "same reply, design and revision step");
            assert_ne!(new.2, start);
        }

        /// Through the commands: Sketch Color copies nothing more, and undo and redo of each store
        /// edit go back to the design before and forward to the same design.
        #[test]
        fn store_commands_undo_to_the_design_before() {
            let (mut s, id) = design();
            let made = s.execute("sketch.project", &json!({"refs": [{"edge": [20, 0, 20]}]})).unwrap();
            let link = made["links"][0]["link"].clone();
            s.execute("sketch.freeze_link", &json!({"link": link})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            for (cmd, p) in [
                ("sketch.set_color", json!({"sketch": id, "color": "#ff0000"})),
                ("sketch.project", json!({"sketch": id, "refs": [{"edge": [40, 15, 20]}]})),
                ("sketch.resume_link", json!({"sketch": id, "link": link})),
            ] {
                let before = s.doc.clone();
                doc_copies::take();
                s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
                if cmd == "sketch.set_color" {
                    assert_eq!(doc_copies::take(), 0, "{cmd}: the edited copy is kept");
                }
                let after = s.doc.to_json();
                assert_ne!(after, before.to_json(), "{cmd} changed the design");
                s.execute("edit.undo", &json!({})).unwrap();
                assert!(Arc::ptr_eq(&s.doc, &before), "{cmd}: undo goes back to the design before");
                s.execute("edit.redo", &json!({})).unwrap();
                assert_eq!(s.doc.to_json(), after, "{cmd}: redo");
            }
        }
    }
}
