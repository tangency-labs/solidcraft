//! The symbol index a package carries for its crash reports.
//!
//! Every shipped app is stripped (104 MB of each architecture on macOS), so each package carries
//! a symbol index instead, written by `cargo xtask symbols` (`xtask/src/symbols.rs`) from the
//! unstripped executable: every function as `<address> <mangled name>`, about 6 MB per
//! architecture. It sits beside the app on Windows, in `Contents/Resources` in the macOS app
//! bundle, and in `usr/lib/solidcraft` (Linux, the AppImage too) or `share/solidcraft` (FreeBSD)
//! next to `/usr/bin`. This module turns the frames `backtrace` captures into names with it, so
//! `report.json`'s `backtrace` still names functions.
//!
//! Nothing here may panic: it runs inside the panic hook, on a thread that is already unwinding.
//! A missing, unreadable or mismatched index is not an error for the report: the caller falls
//! back to the running binary's own symbol table, as an unstripped development build has.

use std::io::Read;
use std::path::PathBuf;

/// The index is about 6 MB gzipped; anything much larger is not ours (or is a decompression bomb).
const MAX_GZIPPED: u64 = 64 << 20;
/// Its text is about 75 MB per architecture.
const MAX_TEXT: u64 = 512 << 20;
const MAX_SYMBOLS: usize = 2_000_000;

/// A function of this executable whose index entry gives its link-time address. The difference
/// between its run-time address and that entry is where dyld loaded the image (its slide), which
/// every frame needs: the index's addresses are link-time ones. `cargo xtask symbols` fails
/// without it.
#[inline(never)]
fn slide_anchor() {}

/// Text symbols by address from the image base. The names stay in one string and the entries
/// point into it: a panic may be an out-of-memory panic, so the index costs as little as it can.
pub(crate) struct Index {
    names: String,
    /// (offset from the image base, name start, name length), sorted by offset.
    entries: Vec<(u64, u32, u32)>,
    /// The `slide_anchor` entry and the end of the text section, from the index's header.
    anchor: u64,
    text_end: u64,
}

impl Index {
    /// This architecture's index in the running app bundle, when the bundle has one.
    fn bundled() -> Option<Index> {
        let file = std::fs::File::open(index_path()?).ok()?;
        Index::parse(file.take(MAX_GZIPPED)).ok()
    }

    fn parse(reader: impl Read) -> Result<Index, String> {
        let mut text = String::new();
        flate2::read::GzDecoder::new(reader).take(MAX_TEXT).read_to_string(&mut text).map_err(|e| format!("symbol index: {e}"))?;
        let mut lines = text.lines();
        if lines.next() != Some("solidcraft-symbols 1") {
            return Err("symbol index: not a solidcraft-symbols 1 file".into());
        }
        let arch = lines.next().and_then(|line| line.strip_prefix("arch ")).ok_or("symbol index: no architecture")?;
        if arch != std::env::consts::ARCH {
            return Err(format!("symbol index: for {arch}, not {}", std::env::consts::ARCH));
        }
        let anchor = hex(header(&mut lines, "anchor ")?)?;
        let text_end = hex(header(&mut lines, "text ")?)?;
        let start = text.as_ptr() as usize;
        let mut entries: Vec<(u64, u32, u32)> = Vec::new();
        for line in lines {
            let Some((offset, name)) = line.split_once(' ') else { continue };
            let Ok(offset) = u64::from_str_radix(offset, 16) else { continue };
            if name.is_empty() {
                continue;
            }
            if entries.len() >= MAX_SYMBOLS {
                return Err("symbol index: too many symbols".into());
            }
            if entries.last().is_some_and(|(last, _, _)| *last > offset) {
                return Err("symbol index: not sorted by address".into());
            }
            let at = u32::try_from(name.as_ptr() as usize - start).map_err(|_| "symbol index: too large")?;
            let len = u32::try_from(name.len()).map_err(|_| "symbol index: name too long")?;
            entries.push((offset, at, len));
        }
        if entries.is_empty() {
            return Err("symbol index: no symbols".into());
        }
        Ok(Index { names: text, entries, anchor, text_end })
    }

    /// The name of the function an address from the image base falls in.
    fn at(&self, offset: u64) -> Option<&str> {
        let at = self.entries.partition_point(|(symbol, _, _)| *symbol <= offset).checked_sub(1)?;
        let (_, start, len) = *self.entries.get(at)?;
        let start = start as usize;
        self.names.get(start..start.checked_add(len as usize)?)
    }
}

fn header<'a>(lines: &mut impl Iterator<Item = &'a str>, prefix: &str) -> Result<&'a str, String> {
    lines.next().and_then(|line| line.strip_prefix(prefix)).ok_or_else(|| format!("symbol index: no {prefix} line"))
}

fn hex(value: &str) -> Result<u64, String> {
    let value = value.trim();
    let value = value.strip_prefix("0x").unwrap_or(value);
    u64::from_str_radix(value, 16).map_err(|e| format!("symbol index: bad number {value}: {e}"))
}

/// The index beside the executable, in the layout this package uses: beside the app (Windows,
/// portable trees), `../Resources` (the macOS app bundle), `../lib/solidcraft` (Linux packages and
/// the AppImage) and `../share/solidcraft` (FreeBSD).
fn index_path() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = tests::INDEX.with_borrow(Clone::clone) {
        return Some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let dir = exe.parent()?;
    let arch = format!("SolidCraft-{}.sym.gz", std::env::consts::ARCH);
    let mut candidates = vec![dir.join(&arch), dir.join("SolidCraft.sym.gz")];
    for folder in ["lib", "share"] {
        let at = dir.join("..").join(folder).join("solidcraft");
        candidates.push(at.join(&arch));
        candidates.push(at.join("SolidCraft.sym.gz"));
    }
    let resources = dir.join("..").join("Resources");
    candidates.push(resources.join(&arch));
    candidates.push(resources.join("SolidCraft.sym.gz"));
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// Where dyld loaded this image: its run-time base, from the anchor's known link-time offset.
fn runtime_base(index: &Index) -> Option<usize> {
    let anchor = usize::try_from(index.anchor).ok()?;
    (slide_anchor as *const () as usize).checked_sub(anchor)
}

/// This program's frames, named, when the bundle carries an index for this architecture.
pub(crate) fn frames() -> Option<Vec<String>> {
    let index = Index::bundled()?;
    symbolize_at(&index, runtime_base(&index)?)
}

/// Names the frames of this process with `index`, for an image loaded at `base`. Frames outside
/// the executable's text are left out: the index only knows this image.
fn symbolize_at(index: &Index, base: usize) -> Option<Vec<String>> {
    let captured = backtrace::Backtrace::new_unresolved();
    let mut out = Vec::new();
    for (depth, frame) in captured.frames().iter().enumerate() {
        let ip = frame.ip() as usize;
        if ip < base {
            continue;
        }
        let offset = (ip - base) as u64;
        // Every frame but the innermost holds a return address: the call's own instruction is the
        // byte before it, so a call that ends a function still names that function instead of the
        // one that starts where it returned.
        if let Some(name) = name_at(index, offset, depth > 0) {
            out.push(shown(name));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The function an address names. A return address (`return_address`) names the call's own
/// instruction, the byte before it, so a call that ends a function still names that function. An
/// address at or past the text section's end belongs to another image and names nothing.
fn name_at(index: &Index, offset: u64, return_address: bool) -> Option<&str> {
    let at = if return_address { offset.saturating_sub(1) } else { offset };
    if at >= index.text_end {
        return None;
    }
    index.at(at).or_else(|| index.at(offset))
}

/// The link-time address of a macOS executable's image: the linker puts it right after the 4 GB a
/// 64-bit process leaves unmapped. The index has link-time addresses, a recorded frame counts from
/// the image.
const MACOS_IMAGE: u64 = 0x1_0000_0000;

/// Names this app's own frames in the walk a native crash handler recorded in an earlier run
/// (`module+offset`, the faulting instruction first), which that handler could not: the shipped app
/// has no symbol table. Only for a run of this same build and architecture, as another build has its
/// functions elsewhere. The index is read only when a frame needs it; without a usable one, the
/// frames stay as they are.
pub(crate) fn name_recorded(walk: &mut [String]) {
    let Some(exe) = std::env::current_exe().ok().and_then(|exe| Some(exe.file_name()?.to_str()?.to_owned())) else { return };
    if walk.iter().any(|frame| recorded_offset(frame, &exe).is_some())
        && let Some(index) = Index::bundled()
    {
        name_recorded_with(&index, &exe, walk);
    }
}

fn name_recorded_with(index: &Index, exe: &str, walk: &mut [String]) {
    for (depth, frame) in walk.iter_mut().enumerate() {
        let Some(offset) = recorded_offset(frame, exe) else { continue };
        // All but the faulting instruction are return addresses, as in `symbolize_at`.
        if let Some(name) = offset.checked_add(MACOS_IMAGE).and_then(|at| name_at(index, at, depth > 0)) {
            *frame = format!("{exe}+0x{offset:X} {}", shown(name));
        }
    }
}

/// The offset into the executable `exe` of a recorded frame, `None` for another module's.
fn recorded_offset(frame: &str, exe: &str) -> Option<u64> {
    let offset = frame.strip_prefix(exe)?.strip_prefix("+0x")?.split(' ').next()?;
    u64::from_str_radix(offset, 16).ok()
}

/// A name as a report shows it: demangled, without the compiler's `.llvm.NNN` duplicate suffix.
fn shown(name: &str) -> String {
    // `{:#}` leaves out the compiler's per-crate hash, as `std::backtrace` does.
    let demangled = format!("{:#}", rustc_demangle::demangle(name));
    match demangled.find(".llvm.") {
        Some(i) => demangled.get(..i).unwrap_or(&demangled).to_string(),
        None => demangled,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// The index a test puts in the package's place, on its own thread.
        pub(crate) static INDEX: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn gzipped(text: &str) -> Vec<u8> {
        use std::io::Write as _;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(text.as_bytes()).expect("writes");
        encoder.finish().expect("finishes")
    }

    fn parsed(entries: &str) -> Index {
        let text = format!("solidcraft-symbols 1\narch {}\nanchor 0x10\ntext 0x100000\n{entries}", std::env::consts::ARCH);
        Index::parse(gzipped(&text).as_slice()).expect("parses")
    }

    #[test]
    fn finds_the_function_an_address_falls_in() {
        let index = parsed("0000000000000010 _ZN3std3foo\n0000000000000020 _ZN3std3bar\n");
        assert_eq!(index.at(0x0f), None);
        assert_eq!(index.at(0x10), Some("_ZN3std3foo"));
        assert_eq!(index.at(0x1f), Some("_ZN3std3foo"));
        assert_eq!(index.at(0x20), Some("_ZN3std3bar"));
        assert_eq!(index.at(u64::MAX), Some("_ZN3std3bar"));
    }

    #[test]
    fn an_index_for_another_architecture_is_not_used() {
        let text = "solidcraft-symbols 1\narch not-this-one\nanchor 0x0\ntext 0x0\n0000000000000010 _ZN3x3foo\n";
        let error = Index::parse(gzipped(text).as_slice()).err().expect("refused");
        assert!(error.contains("not-this-one"), "{error}");
    }

    #[test]
    fn a_file_that_is_not_an_index_is_refused() {
        assert!(Index::parse(gzipped("hello\n").as_slice()).err().is_some());
        assert!(Index::parse(b"not gzip".as_slice()).err().is_some());
        let unsorted = format!("solidcraft-symbols 1\narch {}\nanchor 0x0\ntext 0x0\n20 _ZN3x3b\n10 _ZN3x3a\n", std::env::consts::ARCH);
        assert!(Index::parse(gzipped(&unsorted).as_slice()).err().expect("refused").contains("sorted"));
    }

    #[test]
    fn the_text_range_and_return_addresses_name_the_right_function() {
        let text = format!(
            "solidcraft-symbols 1\narch {}\nanchor 0x0\ntext 0x1100\n0000000000001000 _ZN3x4first\n00000000000010f0 _ZN3x4last\n",
            std::env::consts::ARCH
        );
        let index = Index::parse(gzipped(&text).as_slice()).expect("parses");
        // The section start is inside the range, its end is not.
        assert_eq!(name_at(&index, 0x1000, false), Some("_ZN3x4first"));
        assert_eq!(name_at(&index, 0x10ff, false), Some("_ZN3x4last"));
        assert_eq!(name_at(&index, 0x1100, false), None);
        // A return address names the call's own function: at the end of the section that is the
        // last function, and at the next function's first address it is its predecessor.
        assert_eq!(name_at(&index, 0x1100, true), Some("_ZN3x4last"));
        assert_eq!(name_at(&index, 0x10f0, true), Some("_ZN3x4first"));
        assert_eq!(name_at(&index, 0x10f1, false), Some("_ZN3x4last"));
    }

    #[test]
    fn a_recorded_walk_gets_its_names_from_the_index() {
        let text = format!(
            "solidcraft-symbols 1\narch {}\nanchor 0x100001000\ntext 0x100003000\n0000000100001000 first\n0000000100002000 second\n",
            std::env::consts::ARCH
        );
        let index = Index::parse(gzipped(&text).as_slice()).expect("parses");
        let named = |walk: &[&str]| {
            let mut walk: Vec<String> = walk.iter().map(ToString::to_string).collect();
            name_recorded_with(&index, "SolidCraft", &mut walk);
            walk
        };
        // The faulting instruction names the function it is in, a return address the one that called.
        assert_eq!(named(&["SolidCraft+0x2000", "SolidCraft+0x2000"]), ["SolidCraft+0x2000 second", "SolidCraft+0x2000 first"]);
        // A name the system found for a stripped app is not the function's.
        assert_eq!(named(&["SolidCraft+0x1FFF _mh_execute_header+0x1FFF"]), ["SolidCraft+0x1FFF first"]);
        // Other modules, addresses outside the app's code and lines of another form stay.
        let kept = [
            "libsystem_kernel.dylib+0x1000 __pthread_kill+0x8",
            "SolidCraftHelper+0x1000",
            "SolidCraft+0x10",
            "SolidCraft+0x3001",
            "SolidCraft+0xFFFFFFFFFFFFFFFF",
            "SolidCraft+0x",
            "0x0000000100001000",
            "",
        ];
        assert_eq!(named(&kept), kept);
    }

    #[test]
    fn a_report_shows_a_plain_name_and_drops_the_duplicate_suffix() {
        assert_eq!(shown("main"), "main");
        assert_eq!(shown("main.llvm.1234"), "main");
    }

    /// The anchor turns its own run-time address into the image's base.
    #[test]
    fn the_anchor_gives_the_runtime_base() {
        let at = slide_anchor as *const () as usize;
        let Some(base) = at.checked_sub(0x1000) else { return };
        let index = Index { names: String::new(), entries: Vec::new(), anchor: 0x1000, text_end: 0 };
        assert_eq!(runtime_base(&index), Some(base));
    }

    /// The offsets and the lookup against a real backtrace of this test process.
    #[test]
    fn names_a_frame_of_this_test() {
        #[inline(never)]
        fn capture() -> Option<Vec<String>> {
            let at = capture as *const () as usize;
            // Pretend the image is loaded 4 KiB below this function's address.
            let base = at.checked_sub(0x1000)?;
            let name = "solidcraft_crash_symbols_test";
            let index = Index { names: name.into(), entries: vec![(0x1000, 0, name.len() as u32)], anchor: 0, text_end: 1 << 30 };
            symbolize_at(&index, base)
        }
        let Some(frames) = capture() else { return };
        assert!(frames.iter().any(|frame| frame == "solidcraft_crash_symbols_test"), "{frames:?}");
    }
}
