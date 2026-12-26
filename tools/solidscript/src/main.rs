//! A parser and source patch preview. The lab never writes the input file.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use solidscript_lab::{DefinitionKind, Dialect, Item, SourceFile, edit::set_literal, parse_file, rename::rename, upgrade_legacy_ids};
use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "usage: solidscript-lab parse FILE | points FILE PATH | offset FILE PATH[INDEX] VECTOR | \
    reset FILE PATH[INDEX] | set FILE PARAM_PATH NUMBER | rename FILE PATH NEW_NAME | upgrade FILE";

fn run(args: &[String]) -> Result<(), String> {
    enum Action<'a> {
        Parse,
        Points(&'a str),
        Offset(&'a str, Option<&'a str>),
        Set(&'a str, &'a str),
        Rename(&'a str, &'a str),
        Upgrade,
    }

    let (path, action) = match args {
        [cmd, path, target, value] if cmd == "offset" => (path, Action::Offset(target, Some(value))),
        [cmd, path, target] if cmd == "reset" => (path, Action::Offset(target, None)),
        [cmd, path, target] if cmd == "points" => (path, Action::Points(target)),
        [cmd, path] if cmd == "parse" => (path, Action::Parse),
        [cmd, path] if cmd == "upgrade" => (path, Action::Upgrade),
        [cmd, path, name, value] if cmd == "set" => (path, Action::Set(name, value)),
        [cmd, path, target, name] if cmd == "rename" => (path, Action::Rename(target, name)),
        _ => return Err(USAGE.into()),
    };
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut src = String::new();
    file.take(1024 * 1024 + 1).read_to_string(&mut src).map_err(|e| format!("{path}: {e}"))?;
    let mut out = io::stdout().lock();
    let edited = match action {
        Action::Offset(target, value) => solidscript_lab::edit::set_offset(&src, &src, target, value)?,
        Action::Points(target) => {
            for p in solidscript_lab::generator::points(&src, target)? {
                writeln!(out, "{target}[{}] {:?} mm", p.index, p.position).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        Action::Parse => {
            let doc = parse_file(&src).map_err(|e| format!("{path}:{e}"))?;
            outline(&doc, &mut out).map_err(|e| e.to_string())?;
            if doc.has_stubs() {
                return Err(format!("{path}: unsupported definitions in outline"));
            }
            return Ok(());
        }
        Action::Set(name, value) => set_literal(&src, &src, name, value).map_err(|e| format!("{path}: {e}"))?,
        Action::Rename(target, name) => rename(&src, &src, target, name).map_err(|e| format!("{path}: {e}"))?,
        Action::Upgrade => upgrade_legacy_ids(&src).map_err(|e| format!("{path}:{e}"))?,
    };
    out.write_all(edited.as_bytes()).map_err(|e| e.to_string())
}

fn outline(doc: &SourceFile, out: &mut impl Write) -> io::Result<()> {
    let language = match doc.dialect {
        Dialect::SolidScript1 => "SolidScript",
        Dialect::Partdown3 => "Partdown 3",
    };
    writeln!(out, "{language} (syntax only)")?;
    for def in &doc.definitions {
        if matches!(def.kind, DefinitionKind::Stub(_)) {
            write!(out, "unsupported ")?;
        }
        writeln!(out, "{:?} {} [{}..{})", def.kind, def.name, def.span.start, def.span.end)?;
        outline_items(&def.items, out, 2)?;
    }
    Ok(())
}

fn outline_items(items: &[Item], out: &mut impl Write, indent: usize) -> io::Result<()> {
    for item in items {
        writeln!(out, "{:indent$}{:?} {} [{}..{})", "", item.kind, item.name, item.rhs.start, item.rhs.end)?;
        outline_items(&item.children, out, indent + 2)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let Ok(args) = env::args_os().skip(1).take(5).map(|arg| arg.into_string()).collect::<Result<Vec<_>, _>>() else {
        let _ = writeln!(io::stderr().lock(), "arguments must be UTF-8");
        return ExitCode::FAILURE;
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_has_a_precise_round_trip() {
        let src = include_str!("../../../docs/solidscript/examples/rail.solid");
        let doc = solidscript_lab::parse(src).unwrap();
        let features: Vec<_> =
            doc.items.iter().filter(|x| x.kind == solidscript_lab::Kind::Feature).map(|x| &src[x.name_span.clone().unwrap()]).collect();
        assert_eq!(features, ["stock", "ports"]);
        let edit = set_literal(src, src, "bias", "4").unwrap();
        assert_eq!(edit, src.replacen("bias = 0mm", "bias = 4mm", 1));
        assert_eq!(set_literal(&edit, &edit, "bias", "0").unwrap(), src);
    }

    #[test]
    fn outline_includes_nested_items_and_unsupported_spans() {
        let src = "solidscript 1\npart Plate {\nsketch profile on XY {\nparam width = 3mm\n}\n}\nstudy Strength of Plate {\nload = 120N\n}\n";
        let doc = parse_file(src).unwrap();
        let mut out = Vec::new();
        outline(&doc, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\nPart Plate ["));
        assert!(text.contains("\n    Param width ["));
        assert!(text.contains(&format!("\nunsupported Stub(Study) Strength [{}..{})", src.find("study").unwrap(), src.trim_end().len())));
        assert!(doc.has_stubs());
    }
}
