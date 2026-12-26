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
sc-source list IN.sc
sc-source read IN.sc [MODULE]
sc-source replace IN.sc OUT.sc [MODULE] < SOURCE
sc-source set IN.sc OUT.sc NAME VALUE [MODULE]
sc-source arg IN.sc OUT.sc FEATURE ARGUMENT VALUE [MODULE]
sc-source append IN.sc OUT.sc STATEMENT [MODULE]
sc-source rename IN.sc OUT.sc PATH NEW_NAME [MODULE]
sc-source suppress IN.sc OUT.sc LINE [MODULE]
sc-source restore IN.sc OUT.sc LINE [MODULE]
sc-source check IN.sc [POSE]
sc-source pin IN.sc OUT.sc TARGET ID REVISION CONTRACT_FILE
sc-source build IN.sc OUT.sc

Omit MODULE for the root source. MODULE is the logical import path inside the design.
A STEP, STP, STL, DXF or SVG module is read and replaced as raw bytes.
List shows the kind, byte length and path of each input, separated by tabs.
Set replaces only the number in one parameter declaration and keeps its unit.
Arg edits a numeric argument by zero-based position or label. Use sketch.entity for flat shapes.
Append adds one named feature. Rename updates linked callers. Suppress and restore take a 1-based line.
Check evaluates the model and its assertions without modifying the file.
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
    let mut assets = part_source::MAX_ASSETS;
    for mapping in paths {
        let (key, path) = mapping.split_once('=').ok_or("expected MODULE=FILE")?;
        if key.is_empty() || path.is_empty() || source.modules.contains_key(key) || source.assets.contains_key(key) {
            return Err(format!("invalid or duplicate module mapping {mapping}"));
        }
        if part_source::is_asset(key) {
            let bytes = bounded(open(path)?, path, assets.min(part_source::MAX_ASSET))?;
            assets -= bytes.len();
            source.assets.insert(key.into(), bytes);
            continue;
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

fn replace(source: &mut PartSource, path: &[&str], stdin: impl Read) -> Result<()> {
    if let [key] = path
        && part_source::is_asset(key)
    {
        let mut available = part_source::MAX_ASSETS;
        for (name, data) in &source.assets {
            if name != key {
                available = available.checked_sub(data.len()).ok_or("asset size limit exceeded")?;
            }
        }
        let asset = source.assets.get_mut(*key).ok_or_else(|| format!("no such asset {key}"))?;
        *asset = bounded(stdin, "stdin", available.min(part_source::MAX_ASSET))?;
        return Ok(());
    }
    let total = source.modules.values().try_fold(source.root.len(), |n, s| n.checked_add(s.len())).ok_or("source size overflow")?;
    let target = entry(source, path)?;
    let available = MAX_SOURCES.checked_sub(total - target.len()).ok_or("source size limit exceeded")?;
    *target = text(stdin, "stdin", available)?;
    Ok(())
}

fn list(source: &PartSource, mut out: impl Write) -> io::Result<()> {
    writeln!(out, "root\t{}\tdocument.part", source.root.len())?;
    for (name, data) in &source.modules {
        writeln!(out, "module\t{}\t{name}", data.len())?;
    }
    for (name, data) in &source.assets {
        writeln!(out, "asset\t{}\t{name}", data.len())?;
    }
    for pin in &source.contracts {
        writeln!(out, "contract\t{}\t{}", pin.bytes.len(), pin.target)?;
    }
    Ok(())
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

fn rename(source: &mut PartSource, module: &[&str], name: &str, new: &str) -> Result<()> {
    let file = module.first().copied().unwrap_or("document.part");
    let mut files = vec![("document.part", source.root.as_str())];
    files.extend(source.modules.iter().map(|(name, src)| (name.as_str(), src.as_str())));
    let assets = source.assets.keys().map(String::as_str).collect::<Vec<_>>();
    let updated = solidscript_lab::rename::project_with_assets(&files, &assets, file, name, new)?;
    if updated.len() != files.len() {
        return Err("incomplete project edit".into());
    }
    for (input, text) in std::iter::once(&mut source.root).chain(source.modules.values_mut()).zip(updated) {
        *input = text;
    }
    Ok(())
}

fn owner(source: &str) -> Result<String> {
    let file = solidscript_lab::parse_file(source).map_err(|e| e.to_string())?;
    let [part] = file.definitions.as_slice() else { return Err("expected one definition".into()) };
    Ok(part.name.clone())
}

fn run(args: &[&str], stdin: impl Read, mut stdout: impl Write) -> Result<()> {
    match args {
        ["--help" | "-h"] => stdout.write_all(HELP.as_bytes()).map_err(|e| e.to_string()),
        ["pack", output, paths @ ..] => save(output, part_source::pack(&assemble(stdin, paths)?)),
        ["list", input] => list(&load(input)?, stdout).map_err(|e| e.to_string()),
        ["check", input, pose @ ..] if pose.len() <= 1 => {
            let reports = part_source::check(&load(input)?, pose.first().copied()).map_err(|e| e.to_string())?;
            for report in reports {
                writeln!(stdout, "{report}").map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        ["set", input, output, name, value, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let target = entry(&mut source, path)?;
            *target = solidscript_lab::edit::set_literal(target, target, name, value).map_err(|e| e.to_string())?;
            save(output, part_source::pack(&source))
        }
        ["rename", input, output, name, new, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            rename(&mut source, path, name, new)?;
            save(output, part_source::pack(&source))
        }
        ["arg", input, output, feature, argument, value, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let target = entry(&mut source, path)?;
            *target = solidscript_lab::edit::set_argument(target, target, &owner(target)?, feature, argument, value).map_err(|e| e.to_string())?;
            save(output, part_source::pack(&source))
        }
        ["append", input, output, statement, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let target = entry(&mut source, path)?;
            *target = solidscript_lab::edit::append_feature(target, target, &owner(target)?, statement).map_err(|e| e.to_string())?;
            save(output, part_source::pack(&source))
        }
        [action @ ("suppress" | "restore"), input, output, line, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let target = entry(&mut source, path)?;
            let line = line.parse().map_err(|_| "expected a positive line number")?;
            *target = solidscript_lab::edit::set_suppressed(target, target, line, *action == "suppress").map_err(|e| e.to_string())?;
            save(output, part_source::pack(&source))
        }
        ["read", input, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            let bytes = match path {
                [key] if part_source::is_asset(key) => source.assets.get(*key).ok_or_else(|| format!("no such asset {key}"))?.as_slice(),
                _ => entry(&mut source, path)?.as_bytes(),
            };
            stdout.write_all(bytes).map_err(|e| e.to_string())
        }
        ["replace", input, output, path @ ..] if path.len() <= 1 => {
            let mut source = load(input)?;
            replace(&mut source, path, stdin)?;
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
    fn edit_feature_and_restore_without_reformatting() {
        let dir = tempfile::tempdir().unwrap();
        let paths = (0..6).map(|i| dir.path().join(format!("{i}.sc")).to_str().unwrap().to_owned()).collect::<Vec<_>>();
        let [a, b, c, d, e, f] = paths.as_slice() else { panic!() };
        invoke(&["pack", a], BASE).unwrap();
        invoke(&["arg", a, b, "plan.outline", "0", "92"], "").unwrap();
        invoke(&["arg", b, c, "stock", "1", "7"], "").unwrap();
        let expected = BASE.replace("90 mm", "92 mm").replace("6 mm)", "7 mm)");
        assert_eq!(invoke(&["read", c], "").unwrap(), expected.as_bytes());
        invoke(&["append", c, d, "tap = hole(stock.top, at: [0,0], d: 2 mm)"], "").unwrap();
        let edited = invoke(&["read", d], "").unwrap();
        let line = std::str::from_utf8(&edited).unwrap().lines().position(|s| s.contains("tap =")).unwrap() + 1;
        invoke(&["suppress", d, e, &line.to_string()], "").unwrap();
        assert!(String::from_utf8(invoke(&["read", e], "").unwrap()).unwrap().contains("//off tap ="));
        invoke(&["restore", e, f, &line.to_string()], "").unwrap();
        assert_eq!(invoke(&["read", f], "").unwrap(), edited);
    }

    #[test]
    fn rename_is_project_wide() {
        let mut project = PartSource {
            root: FIXTURE.into(),
            modules: std::collections::BTreeMap::from([("strip.part".into(), STRIP.into())]),
            ..Default::default()
        };
        rename(&mut project, &["strip.part"], "Index strip.pitch", "distance").unwrap();
        assert_eq!(project.root, FIXTURE.replace("pitch:", "distance:"));
        assert_eq!(project.modules["strip.part"], STRIP.replace("pitch", "distance"));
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
    fn binary_inputs_are_listed_read_and_replaced_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("initial.sc");
        let b = dir.path().join("edited.sc");
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let raw = dir.path().join("blob");
        let input = "partdown 3\npart \"Import\" {\n  block = import(\"body.step\")\n}\n";
        let data = [0, 0xff, 0x80, 42];
        create_atomic(&raw, &data).unwrap();
        let mapping = format!("body.step={}", raw.display());
        invoke(&["pack", a, &mapping], input).unwrap();
        assert!(String::from_utf8(invoke(&["list", a], "").unwrap()).unwrap().contains("asset\t4\tbody.step"));
        assert_eq!(invoke(&["read", a, "body.step"], "").unwrap(), data);
        assert!(invoke(&["set", a, b, "span", "50", "body.step"], "").is_err());
        let changed = [0xf0, 12, 0, 0xee];
        run(&["replace", a, b, "body.step"], changed.as_slice(), io::sink()).unwrap();
        assert_eq!(invoke(&["read", b, "body.step"], "").unwrap(), changed);
        assert_eq!(invoke(&["read", b], "").unwrap(), input.as_bytes());
    }

    #[test]
    fn setting_a_number_preserves_surrounding_source() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("initial.sc");
        let b = dir.path().join("edited.sc");
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        invoke(&["pack", a], BASE).unwrap();
        assert!(invoke(&["set", a, b, "span", "8 mm"], "").is_err());
        invoke(&["set", a, b, "span", "50"], "").unwrap();
        assert_eq!(invoke(&["read", b], "").unwrap(), BASE.replace("48 mm", "50 mm").as_bytes());
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn checks_report_the_requested_pose_without_rewriting_the_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.sc");
        let path = path.to_str().unwrap();
        let part = dir.path().join("strip.part");
        create_atomic(&part, STRIP.as_bytes()).unwrap();
        invoke(&["pack", path, &format!("strip.part={}", part.display())], FIXTURE).unwrap();
        let before = std::fs::read(path).unwrap();
        let report = String::from_utf8(invoke(&["check", path, "home"], "").unwrap()).unwrap();
        assert!(report.contains("no_collisions"));
        assert!(invoke(&["check", path, "missing"], "").is_err());
        assert_eq!(std::fs::read(path).unwrap(), before);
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
