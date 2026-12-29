//! `cargo xtask symbols <binary> --out <file>`: the symbol index a package carries for its crash
//! reports.
//!
//! The shipped app has no symbol table (104 MB of each architecture on macOS), and the Windows,
//! Linux and FreeBSD packages strip it too. Each package carries this index beside the app
//! instead: every function in the executable as `<address> <name>`, gzipped, about 6 MB per
//! architecture. `crates/engine/src/crash_symbols.rs` finds the image's run-time base from the
//! anchor entry and names a frame by its address.
//!
//! Addresses are the executable's own link-time virtual addresses (Mach-O and ELF virtual
//! addresses, PE image addresses), and `text` is the end of its text section, so one reader works
//! for every format. Names stay mangled and are demangled when a report is written: Rust names
//! are long, and demangling only the 60 frames of a report is cheaper than storing every name
//! demangled.

use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use object::read::{Object, ObjectSection, ObjectSymbol};
use object::{Architecture, BinaryFormat, SectionKind};

/// One function: its address, and its name as the linker wrote it (without Mach-O's leading
/// underscore).
#[derive(Debug, PartialEq, Eq)]
struct Symbol {
    address: u64,
    name: String,
}

/// The text symbols of one executable, sorted by address.
#[derive(Debug, PartialEq, Eq)]
struct Index {
    arch: &'static str,
    /// The address of the engine's `crash_symbols::slide_anchor`: its run-time address minus this
    /// is where the image was loaded.
    anchor: u64,
    /// The end of the text section: frames past it belong to another image.
    text_end: u64,
    symbols: Vec<Symbol>,
}

impl Index {
    /// The file's text: a four-line header, then `<address in hex> <name>` per symbol.
    fn render(&self) -> String {
        let mut out = format!("solidcraft-symbols 1\narch {}\nanchor {:#x}\ntext {:#x}\n", self.arch, self.anchor, self.text_end);
        for symbol in &self.symbols {
            out.push_str(&format!("{:016x} {}\n", symbol.address, symbol.name));
        }
        out
    }

    fn write_gzip(&self, path: &Path) -> Result<usize, String> {
        use std::io::Write as _;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(self.render().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        let bytes = encoder.finish().map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(bytes.len())
    }
}

/// The name the index file's `arch` line uses, matching `std::env::consts::ARCH` of the program
/// built for that architecture.
fn arch_name(arch: Architecture) -> Result<&'static str, String> {
    match arch {
        Architecture::Aarch64 => Ok("aarch64"),
        Architecture::X86_64 => Ok("x86_64"),
        Architecture::I386 => Ok("x86"),
        Architecture::Arm => Ok("arm"),
        Architecture::Riscv64 => Ok("riscv64"),
        other => Err(format!("unsupported architecture {other:?}")),
    }
}

/// Reads the text symbols of one executable: Mach-O, ELF or PE.
fn index_from_object(bytes: &[u8], require_anchor: bool) -> Result<Index, String> {
    let file = object::File::parse(bytes).map_err(|e| format!("not an executable this tool reads: {e}"))?;
    let arch = arch_name(file.architecture())?;
    // Mach-O names carry the format's extra leading underscore; the Rust mangling underneath is
    // what `rustc-demangle` reads at run time.
    let macho = file.format() == BinaryFormat::MachO;
    let text_end = file
        .sections()
        .filter(|section| section.kind() == SectionKind::Text)
        .map(|section| section.address().saturating_add(section.size()))
        .max()
        .ok_or("the binary has no text section")?;
    let mut symbols = Vec::new();
    for symbol in file.symbols() {
        if !symbol.is_definition() {
            continue;
        }
        let Some(index) = symbol.section_index() else { continue };
        match file.section_by_index(index) {
            Ok(section) if section.kind() == SectionKind::Text => {}
            _ => continue,
        }
        let Ok(name) = symbol.name() else { continue };
        let name = if macho { name.strip_prefix('_').unwrap_or(name) } else { name };
        // Linker labels name jump targets, not functions.
        if name.is_empty() || name.starts_with("ltmp") || name.starts_with("l_") || name.contains(['\n', '\r']) {
            continue;
        }
        let address = symbol.address();
        if address == 0 || address >= text_end {
            continue;
        }
        symbols.push(Symbol { address, name: name.to_string() });
        if symbols.len() > 2_000_000 {
            return Err("the binary has more text symbols than this tool indexes".into());
        }
    }
    symbols.sort_by_key(|symbol| symbol.address);
    symbols.dedup_by_key(|symbol| symbol.address);
    if symbols.is_empty() {
        return Err("the binary has no text symbols to index".into());
    }
    // The crash reporter needs one symbol it can find at run time by address: the engine's
    // `crash_symbols::slide_anchor` (crates/engine/src/crash_symbols.rs). Without it a report could
    // name no frame, so a package without it is an error, not a smaller index.
    let anchor = symbols.iter().find(|symbol| symbol.name.contains("12slide_anchor")).map(|symbol| symbol.address);
    match (anchor, require_anchor) {
        (Some(anchor), _) => Ok(Index { arch, anchor, text_end, symbols }),
        (None, false) => Ok(Index { arch, anchor: 0, text_end, symbols }),
        (None, true) => Err("the binary has no slide anchor: crash_symbols is not linked in".into()),
    }
}

/// `cargo xtask symbols <binary> --out <file>`.
pub fn run(root: &Path, rest: &[&str]) -> Result<(), String> {
    let mut binary: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--out" => {
                let value = rest.get(i + 1).ok_or("symbols: --out needs a file")?;
                out = Some(PathBuf::from(value));
                i += 2;
            }
            option if option.starts_with("--") => return Err(format!("symbols: unknown option {option}")),
            path => {
                binary = Some(PathBuf::from(path));
                i += 1;
            }
        }
    }
    let binary = binary.ok_or("usage: cargo xtask symbols <binary> --out <file>")?;
    let out = out.ok_or("usage: cargo xtask symbols <binary> --out <file>")?;
    let resolved = if binary.is_absolute() { binary } else { root.join(binary) };
    let bytes = std::fs::read(&resolved).map_err(|e| format!("{}: {e}", resolved.display()))?;
    let index = index_from_object(&bytes, true)?;
    let written = index.write_gzip(&out)?;
    println!(
        "symbols: {} {} text symbols from {} ({} KB gzipped) -> {}",
        index.arch,
        index.symbols.len(),
        resolved.display(),
        written / 1024,
        out.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riscv64_matches_the_crash_reporters_target_arch() {
        assert_eq!(arch_name(Architecture::Riscv64), Ok("riscv64"));
    }

    #[test]
    fn reads_this_test_executable() {
        let exe = std::env::current_exe().expect("the test executable");
        let bytes = std::fs::read(exe).expect("reads");
        let index = match index_from_object(&bytes, false) {
            // An MSVC binary has no COFF symbol table (its names are in the .pdb), so it has no text
            // symbols to index. Windows packages carry no index yet (docs/crash-reports.md), so an
            // MSVC build checks only that this refusal is the one it gets.
            Err(why) if cfg!(target_env = "msvc") && why == "the binary has no text symbols to index" => return,
            parsed => parsed.expect("parses"),
        };
        assert!(index.text_end > 0);
        assert!(index.symbols.iter().all(|symbol| symbol.address < index.text_end));
        assert!(index.symbols.windows(2).all(|pair| pair[0].address <= pair[1].address));
        assert!(index.symbols.len() > 100, "{} text symbols", index.symbols.len());
    }

    #[test]
    fn renders_the_header_and_sorted_symbols() {
        let index = Index {
            arch: "aarch64",
            anchor: 0xf60,
            text_end: 0x100,
            symbols: vec![Symbol { address: 0x10, name: "RS_function".into() }, Symbol { address: 0x20, name: "RS_second".into() }],
        };
        let text = index.render();
        assert!(text.starts_with("solidcraft-symbols 1\narch aarch64\nanchor 0xf60\ntext 0x100\n"));
        assert!(text.contains("\n0000000000000010 RS_function\n"));
    }

    #[test]
    fn the_index_is_gzipped() {
        let index = Index { arch: "aarch64", anchor: 0, text_end: 0x100, symbols: vec![Symbol { address: 0x10, name: "RS_function".into() }] };
        let path = std::env::temp_dir().join(format!("solidcraft-symbols-{}.gz", std::process::id()));
        let written = index.write_gzip(&path).expect("writes");
        let bytes = std::fs::read(&path).expect("reads");
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes.len(), written);
        assert_eq!(&bytes[..2], &[0x1f, 0x8b]);
    }

    #[test]
    fn refuses_a_file_that_is_not_an_executable() {
        let error = index_from_object(b"not a binary", false).expect_err("refused");
        assert!(error.contains("not an executable"), "{error}");
    }
}
