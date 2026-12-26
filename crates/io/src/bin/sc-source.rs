//! Read or edit a single source entry without unpacking host paths from a design.
//! All writes publish a new file. Only the build command requests a fresh model cache.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use solidcraft_format::container::digest;
use solidcraft_io::{
    limits::max_design_bytes,
    part_source::{self, ContractBinding, PartSource},
    safe_write::create_atomic,
};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

const HELP: &str = "\
sc-source pack OUT.sc [MODULE=FILE ...] < SOURCE
sc-source read IN.sc [MODULE]
sc-source replace IN.sc OUT.sc [MODULE] < SOURCE
sc-source pin IN.sc OUT.sc TARGET ID REVISION CONTRACT_FILE
sc-source build IN.sc OUT.sc

Omit MODULE for the root source. MODULE is the logical import path inside the design.
TARGET identifies a root frame or occurrence, for example 'Base plate.mount'.
Outputs must be new files. Changes discard derived caches. Use build for native replay.
";

const MAX_SOURCE: usize = 1 << 20;
const MAX_SOURCES: usize = 4 << 20;
const MAX_FILES: usize = 256;
const MAX_CONTRACT: usize = 2 << 20;
const MAX_CONTRACTS: usize = 16 << 20;

type Result<T> = std::result::Result<T, String>;

fn bounded(reader: impl Read, name: &str, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take((limit as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("{name} exceeds the {limit} byte input limit"));
    }
    Ok(bytes)
}

fn open(name: &str) -> Result<File> {
    File::open(name).map_err(|e| format!("{name}: {e}"))
}

fn text(reader: impl Read, name: &str, available: usize) -> Result<String> {
    let bytes = bounded(reader, name, MAX_SOURCE.min(available))?;
    String::from_utf8(bytes).map_err(|_| format!("{name} must be UTF-8"))
}

fn load(name: &str) -> Result<PartSource> {
    let bytes = bounded(open(name)?, name, max_design_bytes())?;
    part_source::read(&bytes).map_err(|e| format!("{name}: {e}"))
}

fn save(name: &str, data: solidcraft_io::Result<Vec<u8>>) -> Result<()> {
    let bytes = data.map_err(|e| e.to_string())?;
    create_atomic(Path::new(name), &bytes).map_err(|e| format!("{name}: {e}"))
}

fn assemble(root: impl Read, paths: &[&str]) -> Result<PartSource> {
    if paths.len() >= MAX_FILES {
        return Err("too many modules".into());
    }
    let mut source = PartSource { root: text(root, "stdin", MAX_SOURCE)?, ..Default::default() };
    let mut available = MAX_SOURCES - source.root.len();
    for mapping in paths {
        let (key, path) = mapping.split_once('=').ok_or("expected MODULE=FILE")?;
        if key.is_empty() || path.is_empty() || source.modules.contains_key(key) {
            return Err(format!("invalid or duplicate module mapping {mapping}"));
        }
        let value = text(open(path)?, path, available)?;
        available -= value.len();
        source.modules.insert(key.into(), value);
    }
    Ok(source)
}

fn entry<'a>(source: &'a mut PartSource, path: &[&str]) -> Result<&'a mut String> {
    match path {
        [] => Ok(&mut source.root),
        [key] => source.modules.get_mut(*key).ok_or_else(|| format!("no such module {key}")),
        _ => Err(HELP.into()),
    }
}

fn pin(source: &mut PartSource, target: &str, id: &str, revision: &str, path: &str) -> Result<()> {
    let mut available = MAX_CONTRACTS;
    for old in &source.contracts {
        if old.target != target {
            available = available.checked_sub(old.bytes.len()).ok_or("contract size limit exceeded")?;
        }
    }
    let bytes = bounded(open(path)?, path, MAX_CONTRACT.min(available))?;
    let binding = ContractBinding { target: target.into(), id: id.into(), revision: revision.into(), sha256: digest(&bytes), bytes };
    if let Some(old) = source.contracts.iter_mut().find(|c| c.target == target) {
        if old.id == id && old.revision == revision && old.sha256 != binding.sha256 {
            return Err("changed contract bytes require a new revision".into());
        }
        *old = binding;
    } else {
        source.contracts.push(binding);
    }
    Ok(())
}

fn run(args: &[&str], stdin: impl Read, mut stdout: impl Write) -> Result<()> {
    match args {
        ["--help" | "-h"] => stdout.write_all(HELP.as_bytes()).map_err(|e| e.to_string()),
        ["pack", output, paths @ ..] => save(output, part_source::pack(&assemble(stdin, paths)?)),
        ["read", input, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            stdout.write_all(entry(&mut source, path)?.as_bytes()).map_err(|e| e.to_string())
        }
        ["replace", input, output, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let total = source.modules.values().try_fold(source.root.len(), |n, s| n.checked_add(s.len())).ok_or("source size overflow")?;
            let target = entry(&mut source, path)?;
            let available = MAX_SOURCES.checked_sub(total - target.len()).ok_or("source size limit exceeded")?;
            *target = text(stdin, "stdin", available)?;
            save(output, part_source::pack(&source))
        }
        ["pin", input, output, target, id, revision, filename] => {
            let mut source = load(input)?;
            pin(&mut source, target, id, revision, filename)?;
            save(output, part_source::pack(&source))
        }
        ["build", input, output] => save(output, part_source::build(&load(input)?)),
        _ => Err(HELP.into()),
    }
}

fn main() -> ExitCode {
    let args = env::args_os()
        .skip(1)
        .take(MAX_FILES + 2)
        .map(|a| a.into_string().map_err(|_| "arguments must be UTF-8".to_owned()))
        .collect::<Result<Vec<_>>>();
    let result = args.and_then(|args| run(&args.iter().map(String::as_str).collect::<Vec<_>>(), io::stdin().lock(), io::stdout().lock()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    const BASE: &str = include_str!("../../tests/partdown/base.part");
    const FIXTURE: &str = include_str!("../../tests/partdown/fixture.asm");
    const STRIP: &str = include_str!("../../tests/partdown/strip.part");

    fn invoke(args: &[&str], input: &str) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        run(args, input.as_bytes(), &mut output)?;
        Ok(output)
    }

    #[test]
    fn edits_are_exact_and_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("initial.sc");
        let b = dir.path().join("changed.sc");
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let source = BASE.replace('\n', "\r\n");
        invoke(&["pack", a], &source).unwrap();
        assert!(invoke(&["replace", a, a], BASE).is_err());
        assert!(invoke(&["replace", a, b], "invalid source").is_err());
        assert!(!Path::new(b).exists());
        let changed = source.replace("48 mm", "50 mm");
        invoke(&["replace", a, b], &changed).unwrap();
        assert_eq!(invoke(&["read", a], "").unwrap(), source.as_bytes());
        assert_eq!(invoke(&["read", b], "").unwrap(), changed.as_bytes());
    }

    #[test]
    fn imports_resolve_only_from_explicit_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("fixture.sc");
        let b = dir.path().join("next.sc");
        let part = dir.path().join("arbitrary-name.txt");
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        create_atomic(&part, STRIP.as_bytes()).unwrap();
        let mapping = format!("strip.part={}", part.display());
        assert!(invoke(&["pack", a, &mapping, &mapping], FIXTURE).is_err());
        invoke(&["pack", a, &mapping], FIXTURE).unwrap();
        std::fs::remove_file(&part).unwrap();
        let changed = STRIP.replace("16 mm", "17 mm");
        assert!(invoke(&["replace", a, b, "unknown.part"], &changed).is_err());
        invoke(&["replace", a, b, "strip.part"], &changed).unwrap();
        assert_eq!(invoke(&["read", a, "strip.part"], "").unwrap(), STRIP.as_bytes());
        assert_eq!(invoke(&["read", b, "strip.part"], "").unwrap(), changed.as_bytes());
        assert_eq!(invoke(&["read", b], "").unwrap(), FIXTURE.as_bytes());
    }

    #[test]
    fn limits_apply_to_streams_and_explicit_files() {
        assert!(bounded(io::repeat(0), "stdin", MAX_SOURCE).is_err());
        assert!(text(&[255u8][..], "fixture", MAX_SOURCE).is_err());
        assert!(assemble(io::empty(), &["x=y"; MAX_FILES]).is_err());
        assert_eq!(bounded(&b"abc"[..], "stdin", 3).unwrap(), b"abc");
    }

    #[test]
    fn changing_contract_bytes_requires_a_new_revision() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("previous");
        let b = dir.path().join("next");
        create_atomic(&a, b"original").unwrap();
        create_atomic(&b, b"updated").unwrap();
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let mut source = PartSource::default();
        pin(&mut source, "A.f", "test", "r1", a).unwrap();
        pin(&mut source, "A.g", "test", "r1", a).unwrap();
        assert!(pin(&mut source, "A.f", "test", "r1", b).is_err());
        pin(&mut source, "A.f", "test", "r2", b).unwrap();
        assert_eq!(source.contracts.len(), 2);
        assert_eq!(source.contracts[0].sha256, digest(b"updated"));
        assert_eq!(source.contracts[1].sha256, digest(b"original"));
    }
}
