//! A parser and source patch preview. The lab never writes the input file.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use solidscript_lab::{DefinitionKind, Item, SourceFile, edit::set_literal, parse_file};
use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn run(args: &[String]) -> Result<(), String> {
    let usage = "usage: solidscript-lab parse FILE | set FILE PARAM_PATH NUMBER";
    let (path, change) = match args {
        [cmd, file] if cmd == "parse" => (file, None),
        [cmd, file, name, value] if cmd == "set" => (file, Some((name, value))),
        _ => return Err(usage.into()),
    };
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut src = String::new();
    file.take(1024 * 1024 + 1).read_to_string(&mut src).map_err(|e| format!("{path}: {e}"))?;
    let mut out = io::stdout().lock();
    if let Some((name, value)) = change {
        let edited = set_literal(&src, &src, name, value).map_err(|e| format!("{path}: {e}"))?;
        return out.write_all(edited.as_bytes()).map_err(|e| e.to_string());
    }
    let doc = parse_file(&src).map_err(|e| format!("{path}:{e}"))?;
    outline(&doc, &mut out).map_err(|e| e.to_string())?;
    if doc.has_stubs() {
        return Err(format!("{path}: unsupported definitions in outline"));
    }
    Ok(())
}

fn outline(doc: &SourceFile, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "SolidScript (syntax only)")?;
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
        assert_eq!(doc.items.iter().filter_map(|x| x.id).collect::<Vec<_>>(), [10, 20]);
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
