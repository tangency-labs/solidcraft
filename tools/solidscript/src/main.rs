//! A parser and source patch preview. The lab never writes the input file.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)
)]

use solidscript_lab::{edit::set_literal, parse};
use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn run(args: &[String]) -> Result<(), String> {
    let usage = "usage: solidscript-lab parse FILE | set FILE PARAM NUMBER";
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
    let doc = parse(&src).map_err(|e| format!("{path}:{e}"))?;
    writeln!(out, "part {} (syntax only)", doc.name).map_err(|e| e.to_string())?;
    for item in doc.items {
        writeln!(out, "{:?} {} [{}..{})", item.kind, item.name, item.rhs.start, item.rhs.end)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).take(5).collect();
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
        let doc = parse(src).unwrap();
        assert_eq!(doc.items.iter().filter_map(|x| x.id).collect::<Vec<_>>(), [10, 20]);
        let edit = set_literal(src, src, "bias", "4").unwrap();
        assert_eq!(edit, src.replacen("bias = 0mm", "bias = 4mm", 1));
        assert_eq!(set_literal(&edit, &edit, "bias", "0").unwrap(), src);
    }
}
