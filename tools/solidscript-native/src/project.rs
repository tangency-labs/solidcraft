//! Explicit project commands. The caller lists every file. A link inside
//! the source can select one of those files but cannot grant access to another.
use solidcraft_io::{safe_write::write_files_atomic, safe_zip, vfs};
use solidscript_lab::{links, rename};
use solidscript_native::{Action, Snapshot, needs_base};
use std::collections::HashSet;
use std::io::{ErrorKind, Write};
use std::path::Path;

fn check_parents(path: &Path) -> Result<(), String> {
    // Check from the root down, before inspecting the file or its siblings.
    let parents = path.ancestors().skip(1).collect::<Vec<_>>();
    for parent in parents.into_iter().rev().filter(|p| !p.as_os_str().is_empty()) {
        let meta = parent.symlink_metadata().map_err(|e| format!("{}: {e}", parent.display()))?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(format!("{}: expected a directory without symlinks", parent.display()));
        }
    }
    Ok(())
}

fn absent(path: &Path, message: &str) -> Result<(), String> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(format!("{}: {message}", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn source(name: &str, limit: usize, allow_revision: bool) -> Result<String, String> {
    let path = Path::new(name);
    check_parents(path)?;
    if !allow_revision {
        for sibling in [super::REGISTRY, "base.sc"] {
            absent(&path.with_file_name(sibling), "include the native revision as the target source")?;
        }
    }
    let bytes = super::read(path, limit.min(1024 * 1024) as u64)?;
    String::from_utf8(bytes).map_err(|e| format!("{name}: {e}"))
}

fn snapshots(names: &[&str], focus: Option<&str>) -> Result<Vec<String>, String> {
    if names.is_empty() || names.len() > 256 {
        return Err("expected 1 to 256 project sources".into());
    }
    let mut seen = HashSet::new();
    for &name in names {
        if name.len() > 1024 || safe_zip::checked_path(name)? != name || vfs::remote(name).is_some() {
            return Err(format!("{name}: expected a canonical project-relative path"));
        }
        if !seen.insert(vfs::name_key(name)) {
            return Err(format!("ambiguous or repeated project path {name}"));
        }
    }
    let mut remaining = 4 * 1024 * 1024;
    let mut sources = Vec::with_capacity(names.len());
    for &name in names {
        let text = source(name, remaining, focus.is_none() || focus == Some(name))?;
        remaining = remaining.checked_sub(text.len()).ok_or("project exceeds 4 MiB")?;
        sources.push(text);
    }
    Ok(sources)
}

enum Edit<'a> {
    Rename(&'a str, &'a str),
    Pull(&'a str),
}

fn inspect(inputs: &[(&str, &str)]) -> Result<(), String> {
    let graph = links::analyze(inputs)?;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{} sources, {} links", inputs.len(), graph.links.len()).map_err(|e| e.to_string())?;
    for link in &graph.links {
        writeln!(stdout, "{}#{}.{} -> {}#{}", link.file, link.owner, link.alias, link.target_file, link.target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// A linked project may edit one native revision. Preserve its existing
// identity map and return every changed source and artifact together.
fn revision(inputs: &[(&str, &str)], target: &str, edit: &Edit<'_>) -> Result<(Vec<String>, Vec<safe_zip::File>), String> {
    let idx = inputs.iter().position(|(path, _)| *path == target).ok_or("missing project target")?;
    let path = Path::new(target);
    let text = inputs[idx].1;
    let Some(ids) = super::registry(path)? else {
        absent(&path.with_file_name("base.sc"), "a frozen part needs its native identity map")?;
        let Edit::Rename(old, new) = edit else { return Err("project-pull needs a previously built native revision".into()) };
        return Ok((rename::project(inputs, target, old, new)?, Vec::new()));
    };
    if path.file_name().is_none_or(|name| name != "design.solid") {
        return Err("a native revision must be selected through design.solid".into());
    }
    let base = needs_base(text)?.then(|| super::read(&path.with_file_name("base.sc"), super::MAX_NATIVE)).transpose()?;
    let snapshot = Snapshot { text, base: base.as_deref(), identities: Some(&ids) };
    let edited;
    let action = match edit {
        Edit::Rename(old, new) => Action::Rename(old, new),
        Edit::Pull(changed) => {
            edited = super::read(Path::new(changed), super::MAX_NATIVE)?;
            Action::Pull(&edited)
        }
    };
    let result = snapshot.apply(action)?;
    let mut updated = match &result.path_change {
        Some((old, new)) => rename::project(inputs, target, old, new)?,
        None => inputs.iter().map(|&(_, s)| s.to_owned()).collect(),
    };
    if matches!(edit, Edit::Rename(..)) && result.source != updated[idx] {
        return Err("native and project source edits disagree".into());
    }
    // A pull can contain literal edits in addition to a rename.
    updated[idx].clone_from(&result.source);
    let refs = inputs.iter().zip(&updated).map(|(&(name, _), s)| (name, s.as_str())).collect::<Vec<_>>();
    links::analyze(&refs)?;
    if super::registry(path)?.as_deref() != Some(&ids) {
        return Err("native identity map changed during edit".into());
    }
    if let Some(previous) = &base
        && &super::read(&path.with_file_name("base.sc"), super::MAX_NATIVE)? != previous
    {
        return Err("native base changed during edit".into());
    }
    let mut artifacts = super::revision_files(result)?;
    artifacts.retain(|f| f.path != "design.solid");
    for f in &mut artifacts {
        f.path = if let Some((dir, _)) = target.rsplit_once('/') { format!("{dir}/{}", f.path) } else { f.path.clone() };
    }
    Ok((updated, artifacts))
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let (change, files) = match args {
        [cmd, files @ ..] if cmd == "project-check" => (None, files),
        [cmd, file, path, name, output, files @ ..] if cmd == "project-rename" => (Some((file.as_str(), Edit::Rename(path, name), output)), files),
        [cmd, file, edited, output, files @ ..] if cmd == "project-pull" => (Some((file.as_str(), Edit::Pull(edited), output)), files),
        _ => return Err(super::USAGE.into()),
    };
    let mut names: Vec<_> = files.iter().map(String::as_str).collect();
    let focus = change.as_ref().map(|(file, ..)| *file);
    if let Some(file) = focus
        && !names.contains(&file)
    {
        names.insert(0, file);
    }
    let sources = snapshots(&names, focus)?;
    let inputs: Vec<_> = names.iter().copied().zip(sources.iter().map(String::as_str)).collect();
    let Some((file, edit, output)) = change else { return inspect(&inputs) };
    if output.is_empty() || vfs::remote(output).is_some() {
        return Err("expected a local output directory".into());
    }
    let output = Path::new(output);
    check_parents(output)?;
    absent(output, "provide a new project directory")?;
    let (updated, mut files) = revision(&inputs, file, &edit)?;
    if updated.len() != inputs.len() {
        return Err("incomplete project edit".into());
    }
    let paths = names.iter().map(|name| vfs::name_key(name)).collect::<HashSet<_>>();
    if files.iter().any(|f| paths.contains(&vfs::name_key(&f.path))) {
        return Err("source path conflicts with a native artifact".into());
    }
    files.extend(names.iter().zip(updated).map(|(&path, text)| safe_zip::File { path: path.into(), bytes: text.into_bytes() }));
    if snapshots(&names, focus)? != sources {
        return Err("project sources changed during rename".into());
    }
    check_parents(output)?;
    absent(output, "provide a new project directory")?;
    write_files_atomic(output, &files, false).map_err(|e| format!("{}: {e}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_engine::Session;
    use solidcraft_io::{read_design, write_design_container};
    use std::fs;

    const PLATE: &str = include_str!("../../../docs/solidscript/examples/plate.solid");
    const STATION: &str = include_str!("../../../docs/solidscript/examples/station.solid");

    #[test]
    fn project_references_preserve_unrelated_spelling() {
        let files = [("plate.solid", PLATE), ("station.solid", STATION)];
        let updated = rename::project(&files, "plate.solid", "Plate.stock", "slab").unwrap();
        assert_eq!(updated[1], STATION.replace(".stock.", ".slab."));
        let updated = rename::project(&files, "plate.solid", "Plate.gauge", "thickness").unwrap();
        assert_eq!(updated[1], STATION.replace("gauge", "thickness"));
        let updated = rename::project(&files, "plate.solid", "Plate", "Table").unwrap();
        assert_eq!(updated[1], STATION.replace("definition: Plate", "definition: Table"));
        assert!(rename::project(&files, "plate.solid", "Plate.gauge", "stock").is_err());
    }

    struct Scratch(String);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn linked_native_pull_stages_an_entire_revision_and_rejects_partial_publication() {
        // Inputs are relative to the project. Do not change the test process's cwd.
        let root = format!("solidscript-project-test-{}", std::process::id());
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let plate = format!("{root}/plate.solid");
        let station = format!("{root}/station.solid");
        let target = format!("{root}/part/design.solid");
        let revised = format!("{root}/revised");
        let next = format!("{root}/next");
        let edited = format!("{root}/edit.sc");
        let assembly = STATION.replace("plate.solid", "part/design.solid");
        fs::write(&plate, PLATE).unwrap();
        fs::write(&station, &assembly).unwrap();
        super::super::run(&["build".into(), plate, format!("{root}/part")]).unwrap();
        let initial = fs::read(format!("{root}/part/model.sc")).unwrap();
        let mut native = Session::new(read_design(&initial).unwrap());
        native.refresh();
        native.execute("timeline.rename", &json!({"feature":1,"name":"blank"})).unwrap();
        native.execute("parameters.change", &json!({"name":"gauge","expression":"9 mm"})).unwrap();
        fs::write(&edited, write_design_container(&native.doc).unwrap()).unwrap();
        let pull = ["project-pull".into(), target.clone(), edited.clone(), revised.clone(), station.clone()];
        run(&pull).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), PLATE);
        assert_eq!(fs::read_to_string(&station).unwrap(), assembly);
        assert_eq!(fs::read_to_string(format!("{revised}/{station}")).unwrap(), assembly.replace(".stock.", ".blank."));
        assert_eq!(fs::read_to_string(format!("{revised}/{target}")).unwrap(), PLATE.replace("stock", "blank").replace("8mm", "9mm"));
        let model = read_design(&fs::read(format!("{revised}/{root}/part/model.sc")).unwrap()).unwrap();
        assert_eq!(model.feature(1).unwrap().name, "blank");
        assert!(run(&pull).is_err());
        let mut rename = [
            "project-rename".into(),
            format!("{revised}/{target}"),
            "Plate.gauge".into(),
            "thick".into(),
            next.clone(),
            format!("{revised}/{station}"),
        ];
        fs::write(&rename[5], assembly.replace("part/design.solid", "missing.solid")).unwrap();
        assert!(run(&rename).is_err());
        assert!(!Path::new(&next).exists());
        fs::write(&rename[5], assembly.replace(".stock.", ".blank.")).unwrap();
        run(&rename).unwrap();
        assert_eq!(fs::read_to_string(format!("{next}/{}", rename[5])).unwrap(), assembly.replace(".stock.", ".blank.").replace("gauge", "thick"));
        assert!(Path::new(&format!("{next}/{revised}/{root}/part/.solidcraft-ids")).is_file());
        fs::remove_file(format!("{revised}/{root}/part/.solidcraft-ids")).unwrap();
        rename[4] = format!("{root}/missing-map");
        assert!(run(&rename).unwrap_err().contains("missing .solidcraft-ids"));
        assert!(!Path::new(&rename[4]).exists());
    }
}
