//! `cargo xtask symbols <binary> --out <file>`: the symbol index the macOS app bundle carries.
//!
//! The app ships stripped (the linker's symbol table was 104 MB of each architecture), and the
//! bundle carries this index beside it instead: every function in `__TEXT,__text` as
//! `<offset> <name>`, gzipped, about 6 MB per architecture. Offsets are from the image base, the
//! `__TEXT` segment's vmaddr, which is what `backtrace::Frame::module_base_address` returns at
//! run time; the crash reporter turns a frame's address into the name at that offset
//! (`crates/engine/src/crash_symbols.rs`, `docs/crash-reports.md`).
//!
//! Names stay mangled here and are demangled when a report is written: Rust names are long, and
//! demangling only the 60 frames of a report is cheaper than storing every name demangled.

use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;

/// One text symbol: its address from the image base, and its mangled name without Mach-O's
/// leading underscore.
#[derive(Debug, PartialEq, Eq)]
struct Symbol {
    offset: u64,
    name: String,
}

/// The text symbols of one architecture, sorted by address.
#[derive(Debug, PartialEq, Eq)]
struct Index {
    arch: &'static str,
    /// The text symbols' own `slide_anchor` (offset from the image base): the crash reporter
    /// subtracts it from the anchor's run-time address to find where dyld loaded the image.
    anchor: u64,
    /// The `__TEXT,__text` section's size: frames beyond it belong to another image.
    text: u64,
    symbols: Vec<Symbol>,
}

impl Index {
    /// The file's text: a four-line header, then `<offset in hex> <name>` per symbol.
    fn render(&self) -> String {
        let mut out = format!("solidcraft-symbols 1\narch {}\nanchor {:#x}\ntext {:#x}\n", self.arch, self.anchor, self.text);
        for symbol in &self.symbols {
            out.push_str(&format!("{:016x} {}\n", symbol.offset, symbol.name));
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

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The `__TEXT,__text` section of a thin 64-bit Mach-O: its 1-based section index, address and
/// size; and the segment's vmaddr, the image base.
struct TextSection {
    index: u8,
    addr: u64,
    size: u64,
    base: u64,
}

fn text_section(bytes: &[u8], ncmds: u32) -> Result<TextSection, String> {
    let mut at = 32usize;
    let mut sections = 0u8;
    let mut base = None;
    let mut text = None;
    for _ in 0..ncmds {
        let cmd = read_u32(bytes, at).ok_or("truncated load command")?;
        let size = read_u32(bytes, at + 4).ok_or("truncated load command")? as usize;
        if size < 8 {
            return Err("a load command is shorter than its header".into());
        }
        if cmd == 0x19 {
            // LC_SEGMENT_64
            let name = bytes.get(at + 8..at + 24).ok_or("truncated segment")?;
            let vmaddr = read_u64(bytes, at + 24).ok_or("truncated segment")?;
            let nsects = read_u32(bytes, at + 64).ok_or("truncated segment")?;
            if name.starts_with(b"__TEXT\0") && base.is_none() {
                base = Some(vmaddr);
            }
            for section in 0..nsects as usize {
                sections = sections.checked_add(1).ok_or("too many sections")?;
                let header = at + 72 + section * 80;
                let sect = bytes.get(header..header + 80).ok_or("truncated section")?;
                let sectname = &sect[0..16];
                let segname = &sect[16..32];
                if text.is_none() && sectname.starts_with(b"__text\0") && segname.starts_with(b"__TEXT\0") {
                    let addr = read_u64(bytes, header + 32).ok_or("truncated section")?;
                    let len = read_u64(bytes, header + 40).ok_or("truncated section")?;
                    text = Some((sections, addr, len));
                }
            }
        }
        at = at.checked_add(size).ok_or("load commands overflow")?;
    }
    let (index, addr, size) = text.ok_or("the binary has no __TEXT,__text section")?;
    let base = base.ok_or("the binary has no __TEXT segment")?;
    Ok(TextSection { index, addr, size, base })
}

/// Reads the text symbols of a thin 64-bit Mach-O.
fn index_from_macho(bytes: &[u8]) -> Result<Index, String> {
    if read_u32(bytes, 0) != Some(0xfeed_facf) {
        return Err("not a thin 64-bit Mach-O binary; pass the per-target binary, not the universal one".into());
    }
    let cputype = read_u32(bytes, 4).ok_or("truncated header")?;
    let arch = match cputype {
        0x0100_0007 => "x86_64",
        0x0100_000c => "aarch64",
        other => return Err(format!("unknown CPU type {other:#010x}")),
    };
    let ncmds = read_u32(bytes, 16).ok_or("truncated header")?;
    let text = text_section(bytes, ncmds)?;
    let mut at = 32usize;
    let mut symtab = None;
    for _ in 0..ncmds {
        let cmd = read_u32(bytes, at).ok_or("truncated load command")?;
        let size = read_u32(bytes, at + 4).ok_or("truncated load command")? as usize;
        if cmd == 0x2 {
            // LC_SYMTAB
            let symoff = read_u32(bytes, at + 8).ok_or("truncated LC_SYMTAB")? as usize;
            let nsyms = read_u32(bytes, at + 12).ok_or("truncated LC_SYMTAB")?;
            let stroff = read_u32(bytes, at + 16).ok_or("truncated LC_SYMTAB")? as usize;
            let strsize = read_u32(bytes, at + 20).ok_or("truncated LC_SYMTAB")? as usize;
            symtab = Some((symoff, nsyms, stroff, strsize));
            break;
        }
        at = at.checked_add(size).ok_or("load commands overflow")?;
    }
    let (symoff, nsyms, stroff, strsize) = symtab.ok_or("the binary has no symbol table")?;
    let strings = bytes.get(stroff..stroff.checked_add(strsize).ok_or("string table overflows")?).ok_or("truncated string table")?;
    let mut symbols = Vec::new();
    for i in 0..nsyms as usize {
        let entry = symoff + i * 16;
        let n_strx = read_u32(bytes, entry).ok_or("truncated symbol")? as usize;
        let n_type = *bytes.get(entry + 4).ok_or("truncated symbol")?;
        let n_sect = *bytes.get(entry + 5).ok_or("truncated symbol")?;
        let n_value = read_u64(bytes, entry + 8).ok_or("truncated symbol")?;
        // Stabs and undefined symbols name no code; only this section's symbols are functions.
        if n_type & 0xe0 != 0 || n_type & 0x0e != 0x0e || n_sect != text.index {
            continue;
        }
        if n_value < text.addr || n_value >= text.addr.saturating_add(text.size) {
            continue;
        }
        let Some(name) = strings.get(n_strx..) else { continue };
        let Some(end) = name.iter().position(|b| *b == 0) else { continue };
        let Ok(name) = std::str::from_utf8(&name[..end]) else { continue };
        // Mach-O prefixes every symbol with an underscore; linker labels (ltmp0, l_...) are
        // jump targets, not functions.
        let name = name.strip_prefix('_').unwrap_or(name);
        if name.is_empty() || name.starts_with("ltmp") || name.starts_with("l_") || name.contains(['\n', '\r']) {
            continue;
        }
        symbols.push(Symbol { offset: n_value - text.base, name: name.to_string() });
    }
    symbols.sort_by(|a, b| a.offset.cmp(&b.offset));
    symbols.dedup_by_key(|s| s.offset);
    if symbols.is_empty() {
        return Err("the binary has no text symbols to index".into());
    }
    // The crash reporter needs one symbol it can find at run time by address: the engine's
    // `crash_symbols::slide_anchor` (crates/engine/src/crash_symbols.rs). Without it the report
    // could name no frame, so a package without it is an error, not a smaller index.
    let anchor = symbols
        .iter()
        .find(|symbol| symbol.name.contains("12slide_anchor"))
        .map(|symbol| symbol.offset)
        .ok_or("the binary has no slide anchor: crash_symbols is not linked in")?;
    Ok(Index { arch, anchor, text: text.size, symbols })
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
    let index = index_from_macho(&bytes)?;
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

    /// A thin arm64 Mach-O with one `__TEXT,__text` section, two functions, the slide anchor, a
    /// label and a stab.
    fn sample() -> Vec<u8> {
        const HEADER: usize = 32;
        const SEGMENT: usize = 72 + 80;
        const SYMTAB: usize = 24;
        let load_commands = SEGMENT + SYMTAB;
        let strings_at = HEADER + load_commands;
        let names = ["_RS_test_function", "_RS_second", "_RS_12slide_anchor", "ltmp0", "_RS_data"];
        let mut strings = Vec::new();
        let mut strx = Vec::new();
        for name in names {
            strx.push(strings.len() as u32);
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }
        let symbols_at = strings_at + strings.len();
        let mut bytes = vec![0u8; symbols_at + names.len() * 16];

        bytes[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes());
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&(load_commands as u32).to_le_bytes());

        let seg = HEADER;
        bytes[seg..seg + 4].copy_from_slice(&0x19u32.to_le_bytes());
        bytes[seg + 4..seg + 8].copy_from_slice(&(SEGMENT as u32).to_le_bytes());
        bytes[seg + 8..seg + 14].copy_from_slice(b"__TEXT");
        bytes[seg + 24..seg + 32].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
        bytes[seg + 32..seg + 40].copy_from_slice(&0x1000u64.to_le_bytes());
        bytes[seg + 64..seg + 68].copy_from_slice(&1u32.to_le_bytes());
        let sect = seg + 72;
        bytes[sect..sect + 6].copy_from_slice(b"__text");
        bytes[sect + 16..sect + 22].copy_from_slice(b"__TEXT");
        bytes[sect + 32..sect + 40].copy_from_slice(&0x1_0000_0f50u64.to_le_bytes());
        bytes[sect + 40..sect + 48].copy_from_slice(&0x80u64.to_le_bytes());

        let sym = HEADER + SEGMENT;
        bytes[sym..sym + 4].copy_from_slice(&0x2u32.to_le_bytes());
        bytes[sym + 4..sym + 8].copy_from_slice(&(SYMTAB as u32).to_le_bytes());
        bytes[sym + 8..sym + 12].copy_from_slice(&(symbols_at as u32).to_le_bytes());
        bytes[sym + 12..sym + 16].copy_from_slice(&(names.len() as u32).to_le_bytes());
        bytes[sym + 16..sym + 20].copy_from_slice(&(strings_at as u32).to_le_bytes());
        bytes[sym + 20..sym + 24].copy_from_slice(&(strings.len() as u32).to_le_bytes());

        let add = |bytes: &mut Vec<u8>, which: usize, n_type: u8, n_sect: u8, value: u64| {
            let at = symbols_at + which * 16;
            bytes[at..at + 4].copy_from_slice(&strx[which].to_le_bytes());
            bytes[at + 4] = n_type;
            bytes[at + 5] = n_sect;
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        };
        add(&mut bytes, 0, 0x0f, 1, 0x1_0000_0f50);
        add(&mut bytes, 1, 0x0f, 1, 0x1_0000_0f80);
        add(&mut bytes, 2, 0x0f, 1, 0x1_0000_0f60);
        // A linker label, which names a jump target and no function.
        add(&mut bytes, 3, 0x0e, 1, 0x1_0000_0f70);
        // A stab (N_SO), which names a source file and no code.
        add(&mut bytes, 4, 0x64, 0, 0);
        bytes[strings_at..strings_at + strings.len()].copy_from_slice(&strings);
        bytes
    }

    #[test]
    fn reads_the_text_symbols_from_the_image_base() {
        let index = index_from_macho(&sample()).expect("sample parses");
        assert_eq!(index.arch, "aarch64");
        assert_eq!(
            index.symbols,
            vec![
                Symbol { offset: 0xf50, name: "RS_test_function".into() },
                Symbol { offset: 0xf60, name: "RS_12slide_anchor".into() },
                Symbol { offset: 0xf80, name: "RS_second".into() },
            ]
        );
        assert_eq!(index.anchor, 0xf60);
        assert_eq!(index.text, 0x80);
        assert!(index.render().starts_with("solidcraft-symbols 1\narch aarch64\nanchor 0xf60\ntext 0x80\n"));
        assert!(index.render().contains("\n0000000000000f50 RS_test_function\n"));
    }

    #[test]
    fn refuses_something_that_is_not_a_thin_macho() {
        assert!(index_from_macho(b"not a binary").unwrap_err().contains("Mach-O"));
        // A universal (fat) header, which the packaging never passes here.
        assert!(index_from_macho(&0xcafe_babeu32.to_le_bytes()).unwrap_err().contains("Mach-O"));
    }

    #[test]
    fn the_index_is_gzipped() {
        let path = std::env::temp_dir().join(format!("solidcraft-symbols-{}.gz", std::process::id()));
        let written = index_from_macho(&sample()).expect("sample parses").write_gzip(&path).expect("writes");
        let bytes = std::fs::read(&path).expect("reads");
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes.len(), written);
        assert_eq!(&bytes[..2], &[0x1f, 0x8b]);
    }
}
