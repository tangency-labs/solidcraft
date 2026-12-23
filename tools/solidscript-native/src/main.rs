//! Each command publishes one new revision directory. Inputs are read-only.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use solidcraft_io::{safe_write::write_files_atomic, safe_zip::File};
use solidscript_native::{Action, apply, faces, needs_base};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

const MAX_NATIVE: u64 = 64 * 1024 * 1024;
const USAGE: &str = "solidscript-native build|collapse SOURCE NEW_DIR
solidscript-native set SOURCE PARAM NUMBER NEW_DIR
solidscript-native argument SOURCE FEATURE ARG NUMBER NEW_DIR
solidscript-native track|direct SOURCE 'NAME = CALL(...)' NEW_DIR
solidscript-native pull SOURCE EDITED.sc NEW_DIR
solidscript-native faces SOURCE
solidscript-native check SOURCE [EXPRESSION]";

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

fn run(args: &[String]) -> Result<(), String> {
    let [cmd, path, rest @ ..] = args else { return Err(USAGE.into()) };
    let path = Path::new(path);
    let source = String::from_utf8(read(path, 1024 * 1024)?).map_err(|e| e.to_string())?;
    let base = needs_base(&source)?.then(|| read(&path.with_file_name("base.sc"), MAX_NATIVE)).transpose()?;
    if cmd == "check" && rest.len() <= 1 {
        let readings = solidscript_native::check(&source, base.as_deref(), rest.first().map(String::as_str))?;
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
        for f in faces(&source, base.as_deref())? {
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
    let result = apply(&source, base.as_deref(), action)?;
    for r in &result.readings {
        writeln!(std::io::stdout().lock(), "{r}").map_err(|e| e.to_string())?;
    }
    let mut files = vec![File { path: "design.solid".into(), bytes: result.source.into_bytes() }];
    for (name, data) in [("base.sc", result.base), ("model.sc", result.model)] {
        if let Some(bytes) = data {
            if bytes.len() as u64 > MAX_NATIVE {
                return Err(format!("{name} exceeds the native size limit"));
            }
            files.push(File { path: name.into(), bytes });
        }
    }
    write_files_atomic(output, &files, false).map_err(|e| format!("{}: {e}", output.display()))
}

fn main() -> ExitCode {
    solidcraft_engine_app::install();
    let Ok(args) = std::env::args_os().skip(1).take(7).map(|s| s.into_string()).collect::<Result<Vec<_>, _>>() else {
        let _ = writeln!(std::io::stderr().lock(), "arguments must be UTF-8");
        return ExitCode::FAILURE;
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "{e}");
            ExitCode::FAILURE
        }
    }
}
