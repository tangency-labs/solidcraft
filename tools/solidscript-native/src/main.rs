//! Each command publishes one new revision directory. Inputs are read-only.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use solidcraft_io::{safe_write::write_files_atomic, safe_zip::File};
use solidscript_native::{Action, Snapshot, needs_base};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

mod project;
mod report;

const REGISTRY: &str = ".solidcraft-ids";
const MAX_NATIVE: u64 = 64 * 1024 * 1024;
const USAGE: &str = "solidscript-native build|collapse SOURCE NEW_DIR
solidscript-native set SOURCE PARAM NUMBER NEW_DIR
solidscript-native rename SOURCE PATH NEW_NAME NEW_DIR
solidscript-native rebind SOURCE OLD_FEATURE NEW_FEATURE NEW_DIR
solidscript-native project-check FILE...
solidscript-native project-pull RELATIVE_SOURCE EDITED.sc NEW_DIR [FILE...]
solidscript-native project-rename RELATIVE_SOURCE PATH NEW_NAME NEW_DIR [FILE...]
solidscript-native argument SOURCE FEATURE ARG NUMBER NEW_DIR
solidscript-native track|direct SOURCE 'NAME = CALL(...)' NEW_DIR
solidscript-native pull SOURCE EDITED.sc NEW_DIR
solidscript-native faces SOURCE
solidscript-native check SOURCE [EXPRESSION] [--json]";

fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = path.symlink_metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!("{}: expected a regular file of at most {limit} bytes", path.display()));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(error)?.take(limit + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > limit {
        return Err("input grew past limit".into());
    }
    Ok(bytes)
}

fn registry(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let sibling = path.with_file_name(REGISTRY);
    match sibling.symlink_metadata() {
        Ok(_) => read(&sibling, 1024 * 1024).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A fresh file has no history. Never silently reseed a saved native revision.
            if path.file_name().is_some_and(|f| f == "design.solid") {
                for name in ["base.sc", "model.sc"] {
                    match path.with_file_name(name).symlink_metadata() {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e.to_string()),
                        Ok(_) => {
                            return Err(format!(
                                "missing {REGISTRY} for existing revision. Restore the map or start a new history in a fresh directory"
                            ));
                        }
                    }
                }
            }
            Ok(None)
        }
        Err(e) => Err(e.to_string()),
    }
}

#[derive(PartialEq)]
struct Inputs {
    source: String,
    base: Option<Vec<u8>>,
    ids: Option<Vec<u8>>,
}

impl Inputs {
    fn load(path: &Path) -> Result<Self, String> {
        let source = String::from_utf8(read(path, 1024 * 1024)?).map_err(|e| e.to_string())?;
        let base = needs_base(&source)?.then(|| read(&path.with_file_name("base.sc"), MAX_NATIVE)).transpose()?;
        Ok(Self { source, base, ids: registry(path)? })
    }

    fn snapshot(&self) -> Snapshot<'_> {
        Snapshot { text: &self.source, base: self.base.as_deref(), identities: self.ids.as_deref() }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if matches!(args.first().map(String::as_str), Some("project-check" | "project-rename" | "project-pull")) {
        return project::run(args);
    }
    let [cmd, path, rest @ ..] = args else { return Err(USAGE.into()) };
    let path = Path::new(path);
    let files = Inputs::load(path)?;
    let snap = files.snapshot();
    if cmd == "check" && rest.len() <= 1 {
        let readings = snap.check(rest.first().map(String::as_str))?;
        let mut out = std::io::stdout().lock();
        if readings.is_empty() {
            writeln!(out, "No saved checks").map_err(|e| e.to_string())?;
        }
        for r in &readings {
            writeln!(out, "{r}").map_err(|e| e.to_string())?;
        }
        if readings.iter().any(|r| r.passed == Some(false)) {
            return Err("one or more checks failed".into());
        }
        return Ok(());
    }
    if cmd == "faces" && rest.is_empty() {
        let mut out = std::io::stdout().lock();
        for f in snap.faces()? {
            writeln!(out, "{f}").map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let [fields @ .., output] = rest else { return Err(USAGE.into()) };
    let output = Path::new(output);
    if output.try_exists().map_err(|e| e.to_string())? {
        return Err("provide a new revision directory".into());
    }
    let edited;
    let action = match (cmd.as_str(), fields) {
        ("build", []) => Action::Build,
        ("rename", [old, new]) => Action::Rename(old, new),
        ("rebind", [old, new]) => Action::Rebind(old, new),
        ("collapse", []) => Action::Collapse,
        ("track", [statement]) => Action::Track(statement),
        ("direct", [statement]) => Action::Direct(statement),
        ("set", [name, num]) => Action::Set(name, num),
        ("argument", [feature, arg, num]) => Action::Argument(feature, arg, num),
        ("pull", [input]) => {
            edited = read(Path::new(input), MAX_NATIVE)?;
            Action::Pull(&edited)
        }
        _ => return Err(USAGE.into()),
    };
    let result = snap.apply(action)?;
    if Inputs::load(path)? != files {
        return Err("input revision changed during replay".into());
    }
    for r in &result.readings {
        writeln!(std::io::stdout().lock(), "{r}").map_err(|e| e.to_string())?;
    }
    write_files_atomic(output, &revision_files(result)?, false).map_err(|e| format!("{}: {e}", output.display()))
}

fn revision_files(result: solidscript_native::Revision) -> Result<Vec<File>, String> {
    let mut files =
        vec![File { path: "design.solid".into(), bytes: result.source.into_bytes() }, File { path: REGISTRY.into(), bytes: result.identities }];
    for (name, data) in [("base.sc", result.base), ("model.sc", result.model)] {
        if let Some(bytes) = data {
            if bytes.len() as u64 > MAX_NATIVE {
                return Err(format!("{name} exceeds the native size limit"));
            }
            files.push(File { path: name.into(), bytes });
        }
    }
    Ok(files)
}

fn main() -> ExitCode {
    solidcraft_engine_app::install();
    let Ok(args) = std::env::args_os().skip(1).take(262).map(|s| s.into_string()).collect::<Result<Vec<_>, _>>() else {
        let _ = writeln!(std::io::stderr().lock(), "arguments must be UTF-8");
        return ExitCode::FAILURE;
    };
    if args.first().is_some_and(|arg| arg == "check") && args.last().is_some_and(|arg| arg == "--json") {
        return report::report(&args[1..args.len() - 1]);
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "{e}");
            ExitCode::FAILURE
        }
    }
}
