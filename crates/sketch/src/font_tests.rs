//! Font choice for sketch text. A small TrueType font is built here, so the outlines it must give are
//! known by hand; the repository's second font (BIZ UDPGothic, `assets/fonts/biz-udp-gothic`) stands for
//! a real one.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::path::PathBuf;

use cad_values::Vec2;

use crate::fonts::find_family_in;
use crate::tests::v;
use crate::*;

/// One glyph of the test font: its character, advance width and contours (font units, y up; an outer
/// contour runs clockwise, a counter counter-clockwise, as in TrueType).
pub(crate) struct Glyph {
    pub(crate) ch: char,
    pub(crate) advance: u16,
    pub(crate) contours: Vec<Vec<(i16, i16)>>,
}

pub(crate) fn block(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<(i16, i16)> {
    vec![(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
}

fn hole(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<(i16, i16)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// A TrueType font of 1000 units per em with these glyphs (and an empty `.notdef`), named `family`. It has
/// no OS/2 table, so it has no capital height of its own.
pub(crate) fn build_font(family: &str, glyphs: &[Glyph]) -> Vec<u8> {
    build_font_with(family, glyphs, [800, -200, 0], &[], None)
}

/// The same font with explicit hhea ascent, descent and line gap, and format-12 characters mapped to glyph zero.
fn build_font_with(family: &str, glyphs: &[Glyph], metrics: [i16; 3], notdef: &[char], os2: Option<Vec<u8>>) -> Vec<u8> {
    build_font_named(family, &format!("{family} Regular"), glyphs, metrics, notdef, os2)
}

/// The same font with an explicit full name.
fn build_font_named(family: &str, full: &str, glyphs: &[Glyph], metrics: [i16; 3], notdef: &[char], os2: Option<Vec<u8>>) -> Vec<u8> {
    fn u16s(out: &mut Vec<u8>, values: &[u16]) {
        values.iter().for_each(|v| out.extend(v.to_be_bytes()));
    }
    fn u32s(out: &mut Vec<u8>, values: &[u32]) {
        values.iter().for_each(|v| out.extend(v.to_be_bytes()));
    }
    let count = glyphs.len() as u16 + 1;
    // glyf and loca (long offsets).
    let (mut glyf, mut loca) = (Vec::new(), vec![0u32]);
    for g in std::iter::once(None).chain(glyphs.iter().map(Some)) {
        if let Some(g) = g {
            let pts: Vec<(i16, i16)> = g.contours.iter().flatten().copied().collect();
            let (xs, ys): (Vec<i16>, Vec<i16>) = pts.iter().copied().unzip();
            let (x0, x1, y0, y1) = (xs.iter().min(), xs.iter().max(), ys.iter().min(), ys.iter().max());
            u16s(&mut glyf, &[g.contours.len() as u16]);
            glyf.extend([x0, y0, x1, y1].map(|v| v.copied().unwrap_or(0)).iter().flat_map(|v| v.to_be_bytes()));
            let mut end = 0;
            for c in &g.contours {
                end += c.len() as u16;
                u16s(&mut glyf, &[end - 1]);
            }
            u16s(&mut glyf, &[0]); // no instructions
            glyf.extend(vec![1u8; pts.len()]); // on-curve points, 16-bit deltas
            for coords in [xs, ys] {
                let mut prev = 0;
                for v in coords {
                    glyf.extend((v - prev).to_be_bytes());
                    prev = v;
                }
            }
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
        }
        loca.push(glyf.len() as u32);
    }
    let mut head = Vec::new();
    u32s(&mut head, &[0x0001_0000, 0x0001_0000, 0, 0x5F0F_3CF5]);
    u16s(&mut head, &[0, 1000]);
    head.extend([0u8; 16]); // created, modified
    u16s(&mut head, &[0, 0, 1000, 1000, 0, 8, 2, 1, 0]); // box, style, smallest size, direction, long loca, format
    let mut hhea = Vec::new();
    u32s(&mut hhea, &[0x0001_0000]);
    u16s(&mut hhea, &metrics.map(|value| value as u16));
    u16s(&mut hhea, &[1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, count]);
    let mut maxp = Vec::new();
    u32s(&mut maxp, &[0x0001_0000]);
    u16s(&mut maxp, &[count]);
    let mut hmtx = Vec::new();
    u16s(&mut hmtx, &[0, 0]);
    for g in glyphs {
        u16s(&mut hmtx, &[g.advance, 0]);
    }
    // cmap: one format 12 subtable, a group per character.
    let mut chars: Vec<(u32, u32)> = glyphs.iter().enumerate().map(|(i, g)| (g.ch as u32, i as u32 + 1)).collect();
    chars.extend(notdef.iter().map(|ch| (*ch as u32, 0)));
    chars.sort();
    assert!(chars.windows(2).all(|pair| pair[0].0 < pair[1].0), "test cmap groups must not overlap");
    let mut cmap = Vec::new();
    u16s(&mut cmap, &[0, 1, 3, 10]);
    u32s(&mut cmap, &[12, 0x000C_0000, 16 + 12 * chars.len() as u32, 0, chars.len() as u32]);
    for (c, g) in chars {
        u32s(&mut cmap, &[c, c, g]);
    }
    // name: family (1), style (2), full name (4), all Windows Unicode.
    let strings = [(1u16, family.to_string()), (2, "Regular".to_string()), (4, full.to_string())];
    let (mut name, mut storage) = (Vec::new(), Vec::new());
    u16s(&mut name, &[0, strings.len() as u16, 6 + 12 * strings.len() as u16]);
    for (id, s) in &strings {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        u16s(&mut name, &[3, 1, 0x409, *id, 2 * utf16.len() as u16, storage.len() as u16]);
        utf16.iter().for_each(|u| storage.extend(u.to_be_bytes()));
    }
    name.extend(storage);
    // The table directory, tables sorted by tag.
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca.iter().flat_map(|o| o.to_be_bytes()).collect()),
        (b"maxp", maxp),
        (b"name", name),
    ];
    // Upper case sorts first.
    tables.splice(0..0, os2.map(|table| (b"OS/2", table)));
    let (mut dir, mut body) = (Vec::new(), Vec::new());
    u32s(&mut dir, &[0x0001_0000]);
    u16s(&mut dir, &[tables.len() as u16, 128, 3, 0]);
    for (tag, data) in &tables {
        dir.extend(*tag);
        u32s(&mut dir, &[0, 12 + 16 * tables.len() as u32 + body.len() as u32, data.len() as u32]);
        body.extend(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    dir.extend(body);
    dir
}

/// The test font "Tiny Block": H is a 600 x 700 block, I a 100 x 700 bar and O an 800 x 700 block with a
/// 400 x 300 counter at (200, 200), all in font units.
fn tiny_font() -> Vec<u8> {
    build_font(
        "Tiny Block",
        &[
            Glyph { ch: 'H', advance: 700, contours: vec![block(0, 0, 600, 700)] },
            Glyph { ch: 'I', advance: 200, contours: vec![block(0, 0, 100, 700)] },
            Glyph { ch: 'O', advance: 900, contours: vec![block(0, 0, 800, 700), hole(200, 200, 600, 500)] },
        ],
    )
}

/// A folder of the test font and a few things that are not fonts, removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("solidcraft-font-tests-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("nested").join("tiny.ttf"), tiny_font()).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a font").unwrap();
        std::fs::write(dir.join("broken.ttf"), "not a font either").unwrap();
        Folder(dir)
    }
    fn font(&self) -> String {
        self.0.join("nested").join("tiny.ttf").to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn web_fonts() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/biz-udp-gothic")
}

/// The corner points of the lines of `geometry`, as (min, max) over x and y.
fn extent(geometry: &[LinkGeom]) -> (Vec2, Vec2) {
    let pts: Vec<Vec2> = geometry
        .iter()
        .flat_map(|g| match g {
            LinkGeom::Line(a, b) => vec![*a, *b],
            other => panic!("only lines here: {other:?}"),
        })
        .collect();
    let lo = pts.iter().fold(Vec2::new(f64::INFINITY, f64::INFINITY), |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
    let hi = pts.iter().fold(Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| Vec2::new(m.x.max(p.x), m.y.max(p.y)));
    (lo, hi)
}

#[test]
fn a_font_file_sets_the_outlines_and_the_scale() {
    let folder = Folder::new("outlines");
    // The capital height is that of the font's H (700 units, no OS/2 table), so 7 mm tall text is 0.01 mm per unit:
    // the O is an 8 x 7 mm block (x 10 to 18, y 20 to 27) with a counter from (12, 22) to (16, 25).
    let o = text_geometry_in(Some(&folder.font()), "O", v(10.0, 20.0), 7.0, 0.0).unwrap();
    assert_eq!(o.len(), 8);
    let (lo, hi) = extent(&o);
    assert!((lo.x - 10.0).abs() < 1e-9 && (lo.y - 20.0).abs() < 1e-9 && (hi.x - 18.0).abs() < 1e-9 && (hi.y - 27.0).abs() < 1e-9, "{lo:?} {hi:?}");
    let inner = o.iter().filter(|g| matches!(g, LinkGeom::Line(a, _) if a.x > 10.5 && a.x < 17.5 && a.y > 20.5 && a.y < 26.5)).count();
    assert_eq!(inner, 4, "{o:?}");
    // The next glyph starts one advance later: an I after the 700 units of an H is 7 mm to the right.
    let hi_text = text_geometry_in(Some(&folder.font()), "HI", Vec2::ZERO, 7.0, 0.0).unwrap();
    let (lo, hi) = extent(&hi_text[4..]);
    assert!((lo.x - 7.0).abs() < 1e-9 && (hi.x - 8.0).abs() < 1e-9 && (hi.y - 7.0).abs() < 1e-9, "{lo:?} {hi:?}");
    // Without a font name the built-in one is used: its O is not a block.
    let builtin = text_geometry_in(None, "O", v(10.0, 20.0), 7.0, 0.0).unwrap();
    assert!(builtin.iter().all(|g| !matches!(g, LinkGeom::Line(..))));
    assert_eq!(builtin, text_geometry("O", v(10.0, 20.0), 7.0, 0.0).unwrap());
    // Turned by 90 degrees about its start, the 8 x 7 mm block stands 7 mm wide and 8 mm tall, left of the start.
    let turned = text_geometry_in(Some(&folder.font()), "O", Vec2::ZERO, 7.0, std::f64::consts::FRAC_PI_2).unwrap();
    let (lo, hi) = extent(&turned);
    assert!((lo.x + 7.0).abs() < 1e-9 && hi.x.abs() < 1e-9 && lo.y.abs() < 1e-9 && (hi.y - 8.0).abs() < 1e-9, "{lo:?} {hi:?}");
}

#[test]
fn a_font_without_a_capital_height_or_an_h_uses_seven_tenths_of_the_em() {
    let font = build_font("Bar", &[Glyph { ch: 'I', advance: 200, contours: vec![block(0, 0, 100, 700)] }]);
    let folder = Folder::new("no-h");
    let path = folder.0.join("bar.ttf");
    std::fs::write(&path, font).unwrap();
    // 0.7 em = 700 units: the 100 x 700 bar at a capital height of 14 mm is 2 x 14 mm.
    let bar = text_geometry_in(Some(&path.to_string_lossy()), "I", Vec2::ZERO, 14.0, 0.0).unwrap();
    let (lo, hi) = extent(&bar);
    assert!(lo.x.abs() < 1e-9 && lo.y.abs() < 1e-9 && (hi.x - 2.0).abs() < 1e-9 && (hi.y - 14.0).abs() < 1e-9, "{lo:?} {hi:?}");
}

#[test]
fn text_in_a_font_closes_into_profiles_with_counters() {
    let folder = Folder::new("profiles");
    let (at, height) = (v(10.0, 20.0), 7.0);
    let font = folder.font();
    let source = LinkSource::Text {
        text: "O".into(),
        at,
        height,
        angle: 0.0,
        font: Some(font.clone()),
        color: None,
        style: Default::default(),
        exprs: Default::default(),
    };
    let mut sk = Sketch::new();
    sk.add_link(LinkKind::Text, source, &text_geometry_in(Some(&font), "O", at, height, 0.0).unwrap()).unwrap();
    // The block with the counter in it is 8 x 7 mm minus 4 x 3 mm; the counter is a region of its own.
    let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!((areas[0] - 12.0).abs() < 1e-9 && (areas[1] - 44.0).abs() < 1e-9, "{areas:?}");
}

#[test]
fn fonts_resolve_by_file_by_installed_name_or_to_the_built_in_one() {
    let folder = Folder::new("names");
    // No name, an empty one or the built-in family in any spelling: the built-in font.
    for name in [None, Some(""), Some("  "), Some("Liberation Sans"), Some("liberation-sans")] {
        assert_eq!(font_data(name).unwrap().bytes(), font_data(None).unwrap().bytes(), "{name:?}");
    }
    // A file by its path; its bytes are those of the file.
    let by_file = font_data(Some(&folder.font())).unwrap();
    assert_eq!(by_file.bytes(), tiny_font().as_slice());
    // A family by name in a font folder (searched below it, other files skipped), in any spelling; also by its full name.
    for name in ["Tiny Block", "tiny_block", "TINYBLOCK", "tiny-block", "Tiny Block Regular"] {
        let found = find_family_in(std::slice::from_ref(&folder.0), name).unwrap().unwrap_or_else(|| panic!("{name}"));
        assert_eq!(found.bytes(), tiny_font().as_slice(), "{name}");
    }
    assert!(find_family_in(std::slice::from_ref(&folder.0), "No Such Family").unwrap().is_none());
    assert!(find_family_in(&[folder.0.join("missing")], "Tiny Block").unwrap().is_none());
    // The second font of the repository, by its family name.
    let bundled = find_family_in(&[web_fonts()], "BIZ UDPGothic").unwrap().unwrap();
    assert_eq!(bundled.bytes(), std::fs::read(web_fonts().join("BIZUDPGothic-Regular.ttf")).unwrap().as_slice());
}

#[test]
fn registry_files_are_searchable_and_listed_without_their_parent_folder() {
    let folder = Folder::new("registry-file");
    let file = PathBuf::from(folder.font());
    let sources = [file.clone(), file];
    assert_eq!(crate::families_in(&sources), ["Tiny Block"]);
    let full = find_family_in(&sources, "Tiny Block Regular").unwrap().expect("registry file full name");
    assert_eq!(full.bytes(), tiny_font().as_slice());
}

#[cfg(target_os = "linux")]
#[test]
fn a_font_registered_with_fontconfig_is_found_by_family() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    const FONT_FILE: &str = "SOLIDCRAFT_TEST_FONTCONFIG_FILE";
    if let Some(file) = std::env::var_os(FONT_FILE) {
        assert!(!crate::font_dirs().contains(&PathBuf::from(&file)), "drawing font search keys must stay compact");
        let font = font_data(Some("Tiny Block")).unwrap();
        assert_eq!(font.path(), Some(std::path::Path::new(&file)));
        assert!(crate::installed_families().iter().any(|family| family == "Tiny Block"));
        return;
    }

    // Give only the child process a Fontconfig listing. The font lives outside all search folders.
    let folder = Folder::new("fontconfig\nregistered");
    let list = folder.0.join("fc-list");
    std::fs::write(&list, "#!/bin/sh\nprintf '%s\"' \"$SOLIDCRAFT_TEST_FONTCONFIG_FILE\"\n").unwrap();
    std::fs::set_permissions(list, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "font_tests::a_font_registered_with_fontconfig_is_found_by_family", "--nocapture"])
        .env("PATH", &folder.0)
        .env(FONT_FILE, folder.font())
        .env_remove("SOLIDCRAFT_FONT_DIRS")
        .env_remove("CRAFT_FONTS_DIR")
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}

#[test]
fn a_warm_family_cache_still_resolves_full_names() {
    let folder = Folder::new("warm-full-name");
    let dirs = std::slice::from_ref(&folder.0);
    assert!(find_family_in(dirs, "Tiny Block").unwrap().is_some());
    assert_eq!(crate::families_in(dirs), ["Tiny Block"]);
    for _ in 0..2 {
        let full = find_family_in(dirs, "Tiny Block Regular").unwrap().expect("full name after family cache warmup");
        assert_eq!(full.bytes(), tiny_font().as_slice());
    }
}

/// A font file read before it was a whole font (a copy still being written) is read again once it
/// is written, by its path and by its name; so is a font replaced by another one at the same path.
#[test]
fn a_font_file_written_again_is_read_again() {
    let folder = Folder::new("written-again");
    let dirs = std::slice::from_ref(&folder.0);
    let file = folder.0.join("late.ttf");
    let path = file.to_string_lossy().into_owned();
    std::fs::write(&file, "half of a font").unwrap();
    assert!(font_data(Some(&path)).err().unwrap().to_string().contains("is not a TrueType/OpenType font"));
    assert!(find_family_in(dirs, "Late Block").unwrap().is_none());
    let bar = || Glyph { ch: 'I', advance: 200, contours: vec![block(0, 0, 100, 700)] };
    let late = build_font("Late Block", &[bar()]);
    std::fs::write(&file, &late).unwrap();
    assert_eq!(font_data(Some(&path)).unwrap().bytes(), late.as_slice());
    assert_eq!(find_family_in(dirs, "Late Block").unwrap().expect("the font written since").bytes(), late.as_slice());
    let other = build_font("Other Block", &[bar(), Glyph { ch: 'H', advance: 700, contours: vec![block(0, 0, 600, 700)] }]);
    std::fs::write(&file, &other).unwrap();
    assert_eq!(font_data(Some(&path)).unwrap().bytes(), other.as_slice());
    assert_eq!(find_family_in(dirs, "Other Block").unwrap().expect("the font that replaced it").bytes(), other.as_slice());
    assert!(find_family_in(dirs, "Late Block").unwrap().is_none());
}

#[test]
fn unknown_fonts_and_unreadable_files_are_errors() {
    let folder = Folder::new("errors");
    let message = |name: &str| font_data(Some(name)).err().unwrap().to_string();
    assert!(message("No Such Family 12345").contains("unknown font `No Such Family 12345`"));
    assert!(message("C:/no/such/dir/font.ttf").contains("font file `C:/no/such/dir/font.ttf`"));
    assert!(message(&folder.0.join("notes.txt").to_string_lossy()).contains("font file"));
    assert!(message(&folder.0.join("broken.ttf").to_string_lossy()).contains("is not a TrueType/OpenType font"));
    assert!(message(&"x".repeat(2000)).contains("too long"));
    // The error reaches text_geometry_in, which makes no geometry from it.
    assert!(text_geometry_in(Some("No Such Family 12345"), "A", Vec2::ZERO, 8.0, 0.0).is_err());
}

#[test]
fn a_font_name_is_a_path_when_it_has_a_separator_or_a_font_extension() {
    let message = |name: &str| font_data(Some(name)).err().unwrap().to_string();
    // A name with a separator or a font extension is a file, whatever else it looks like; `%VAR%` is expanded in it and a
    // variable that is not set (or no variable at all) stays as written.
    assert!(message("%NO_SUCH_VAR_SOLIDCRAFT%/a.ttf").contains("font file `%NO_SUCH_VAR_SOLIDCRAFT%/a.ttf`"));
    assert!(message("100% sure.ttf").contains("font file `100% sure.ttf`"));
    assert!(message("Arial.TTF").contains("font file `Arial.TTF`"));
    assert!(message("fonts/a.otf").contains("font file `fonts/a.otf`"));
    // Anything else is a family name.
    assert!(message("No Such Family 12345").contains("unknown font"));
}

#[test]
fn a_text_that_the_font_makes_too_large_is_refused() {
    // A glyph of 300 corner points, 20 000 lines at most in a link: 66 of them are 19 800 lines, 67 are 20 100.
    let ring: Vec<(i16, i16)> =
        (0..300).map(|i| ((500.0 * (f64::from(i) * 0.0209).det_cos()) as i16, (500.0 * (f64::from(i) * 0.0209).det_sin()) as i16)).collect();
    let font = build_font("Many", &[Glyph { ch: 'H', advance: 100, contours: vec![ring] }]);
    let folder = Folder::new("large");
    let path = folder.0.join("many.ttf").to_string_lossy().into_owned();
    std::fs::write(&path, font).unwrap();
    assert_eq!(text_geometry_in(Some(&path), &"H".repeat(66), Vec2::ZERO, 5.0, 0.0).unwrap().len(), 66 * 300);
    assert!(matches!(text_geometry_in(Some(&path), &"H".repeat(67), Vec2::ZERO, 5.0, 0.0), Err(SketchError::TooLarge)));
    // Too large to draw, not to measure: 67 times one H.
    let font = font_data(Some(&path)).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    let (one, all) = (m.line_width("H", 5.0).unwrap(), m.line_width(&"H".repeat(67), 5.0).unwrap());
    assert!(one > 0.0 && (all - 67.0 * one).abs() < 1e-12 * all, "{one} {all}");
}

#[test]
fn a_font_file_is_measured_by_its_own_tables() {
    let folder = Folder::new("metrics");
    let font = font_data(Some(&folder.font())).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    // Its H is 700 units tall, so at 7 mm a unit is 0.01 mm; ascender 800, descender -200 and no line gap put lines
    // 10 mm apart; H, I and O advance 700, 200 and 900 units.
    assert!((m.scale(7.0).unwrap() - 0.01).abs() < 1e-15);
    assert!((m.line_pitch(7.0).unwrap() - 10.0).abs() < 1e-12);
    assert!((m.line_width("HIO", 7.0).unwrap() - 18.0).abs() < 1e-12);
    // It has neither an x nor a `?`: an x is left out, taking no room and drawing nothing, but it is named.
    assert_eq!(m.line_width("HxI", 7.0).unwrap(), m.line_width("HI", 7.0).unwrap());
    assert_eq!(m.missing("xHx"), ['x', 'x']);
    let draw = |text: &str| text_geometry_in(Some(&folder.font()), text, Vec2::ZERO, 7.0, 0.0).unwrap();
    assert_eq!(draw("HxI"), draw("HI"));
    assert!(draw("xx").is_empty() && m.line_width("xx", 7.0).unwrap() == 0.0);
    // A face the file does not have (it is no collection) is an error.
    let mut elsewhere = font.clone();
    elsewhere.index = 1;
    assert!(TextMetrics::new(&elsewhere, &TextStyle::default()).is_err());
}

#[test]
fn a_nonpositive_font_pitch_uses_one_and_a_half_heights_for_measurement_and_outlines() {
    let folder = Folder::new("nonpositive-pitch");
    let glyphs = [Glyph { ch: 'H', advance: 700, contours: vec![block(0, 0, 600, 700)] }];
    let style = TextStyle { line_spacing: 1.25, ..Default::default() };
    // H supplies the 700-unit cap height. The hhea sums are 0, -100 and 1000 units.
    // At 7 mm the fallback is 7 * 1.5 * 1.25 = 13.125 mm; the positive control is 1000 * 0.01 * 1.25 = 12.5 mm.
    for (name, metrics, pitches) in
        [("zero", [800, -200, -1000], [13.125, 26.25]), ("negative", [800, -200, -1100], [13.125, 26.25]), ("positive", [800, -200, 0], [12.5, 25.0])]
    {
        let path = folder.0.join(format!("{name}.ttf")).to_string_lossy().into_owned();
        std::fs::write(&path, build_font_with("Pitch", &glyphs, metrics, &[], None)).unwrap();
        let font = font_data(Some(&path)).unwrap();
        let face = ttf_parser::Face::parse(font.bytes(), 0).unwrap();
        assert_eq!([face.ascender(), face.descender(), face.line_gap()], metrics);
        let m = TextMetrics::new(&font, &style).unwrap();
        // Reuse one measure at both heights; expected placement is independent of its returned pitch.
        for ((height, scale), expected_pitch) in [(7.0, 0.01), (14.0, 0.02)].into_iter().zip(pitches) {
            assert!((m.scale(height).unwrap() - scale).abs() < 1e-15, "{name}: {height}");
            assert!((m.line_pitch(height).unwrap() - expected_pitch).abs() < 1e-12, "{name}: {height}");
            let geometry = text_geometry_styled(Some(&path), "H\nH", v(10.0, 20.0), height, 0.0, &style, None).unwrap();
            assert_eq!(geometry.len(), 8, "{name}: {height}");
            for (row, baseline) in [20.0, 20.0 - expected_pitch].into_iter().enumerate() {
                let (lo, hi) = extent(&geometry[row * 4..(row + 1) * 4]);
                assert!(lo.dist(v(10.0, baseline)) < 1e-9, "{name}: {height}: {lo:?}");
                assert!(hi.dist(v(10.0 + 600.0 * scale, baseline + height)) < 1e-9, "{name}: {height}: {hi:?}");
            }
        }
    }
}

#[test]
fn format_twelve_missing_characters_keep_their_order_and_repetitions() {
    let folder = Folder::new("format-twelve-missing");
    // Explicit glyph zero in both planes, absent characters in both planes, and a present non-BMP glyph.
    let notdef = ['\u{e000}', '\u{10000}'];
    let text = "\u{e000}H\u{1f642}x\u{10000}\u{10ffff}\u{e000}x\u{10000}";
    let expected = ['\u{e000}', 'x', '\u{10000}', '\u{10ffff}', '\u{e000}', 'x', '\u{10000}'];
    for fallback in [false, true] {
        let mut glyphs = vec![
            Glyph { ch: 'H', advance: 700, contours: vec![block(0, 0, 600, 700)] },
            Glyph { ch: '\u{1f642}', advance: 200, contours: vec![block(0, 0, 100, 700)] },
        ];
        if fallback {
            glyphs.push(Glyph { ch: '?', advance: 300, contours: vec![block(0, 0, 200, 700)] });
        }
        let path = folder.0.join(format!("fallback-{fallback}.ttf")).to_string_lossy().into_owned();
        std::fs::write(&path, build_font_with("Missing", &glyphs, [800, -200, 0], &notdef, None)).unwrap();
        let font = font_data(Some(&path)).unwrap();
        let face = ttf_parser::Face::parse(font.bytes(), 0).unwrap();
        for ch in notdef {
            assert_eq!(face.glyph_index(ch), Some(ttf_parser::GlyphId(0)), "{ch:?}");
        }
        for ch in ['x', '\u{10ffff}'] {
            assert_eq!(face.glyph_index(ch), None, "{ch:?}");
        }
        assert_eq!(face.glyph_index('\u{1f642}'), Some(ttf_parser::GlyphId(2)));
        let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
        assert_eq!(m.missing(text), expected, "fallback: {fallback}");
        assert!(m.missing("").is_empty());
        assert!(m.missing("H\u{1f642}H").is_empty());
        // H and the present non-BMP glyph advance 9 mm together. Only the three absent characters use '?',
        // adding 3 * 3 mm when it exists. Explicit glyph zero is empty with zero advance in this original font.
        let expected_width = if fallback { 18.0 } else { 9.0 };
        assert!((m.line_width(text, 7.0).unwrap() - expected_width).abs() < 1e-12);
        assert_eq!(m.line_width("\u{e000}\u{10000}", 7.0).unwrap(), 0.0);
        let draw = |line: &str| text_geometry_in(Some(&path), line, Vec2::ZERO, 7.0, 0.0).unwrap();
        assert!(draw("\u{e000}\u{10000}").is_empty());
        let geometry = draw(text);
        assert_eq!(geometry, draw(if fallback { "H\u{1f642}???" } else { "H\u{1f642}" }));
        // Independent outline oracle: two blocks, or five with the three replacements; four lines each.
        assert_eq!(geometry.len(), if fallback { 20 } else { 8 });
        let boxes: &[(f64, f64)] =
            if fallback { &[(0.0, 6.0), (7.0, 8.0), (9.0, 11.0), (12.0, 14.0), (15.0, 17.0)] } else { &[(0.0, 6.0), (7.0, 8.0)] };
        for (&(lo_x, hi_x), glyph) in boxes.iter().zip(geometry.as_chunks::<4>().0) {
            let (lo, hi) = extent(glyph);
            assert!(lo.dist(v(lo_x, 0.0)) < 1e-9, "fallback: {fallback}: {lo:?}");
            assert!(hi.dist(v(hi_x, 7.0)) < 1e-9, "fallback: {fallback}: {hi:?}");
        }
    }
}

#[test]
fn a_font_is_kept_in_the_design_and_old_designs_read_without_one() {
    let source = |font: Option<&str>| LinkSource::Text {
        text: "I".into(),
        at: Vec2::ZERO,
        height: 5.0,
        angle: 0.0,
        font: font.map(str::to_string),
        color: None,
        style: Default::default(),
        exprs: Default::default(),
    };
    // No font: nothing is written, so the text of a design reads and writes as it did before fonts, and a design saved
    // before them reads as text in the built-in font.
    let plain = serde_json::to_string(&source(None)).unwrap();
    assert!(!plain.contains("font"), "{plain}");
    assert_eq!(serde_json::from_str::<LinkSource>(&plain).unwrap(), source(None));
    // A font name or path comes back as it was written.
    let json = serde_json::to_string(&source(Some("C:/fonts/Some Font.ttf"))).unwrap();
    assert!(json.contains(r#""font":"C:/fonts/Some Font.ttf""#), "{json}");
    assert_eq!(serde_json::from_str::<LinkSource>(&json).unwrap(), source(Some("C:/fonts/Some Font.ttf")));
}

#[test]
fn installed_families_skip_names_the_family_api_cannot_use() {
    let folder = Folder::new("invalid-family-names");
    // The family API accepts at most 1024 bytes on one line, and treats paths and font
    // extensions as files. Such name-table entries must not become picker choices.
    for (index, name) in ["Bad/Family".to_owned(), "Bad.ttf".to_owned(), "Bad\nFamily".to_owned(), "a".repeat(1025)].iter().enumerate() {
        std::fs::write(folder.0.join(format!("invalid-{index}.ttf")), build_font(name, &[])).unwrap();
    }
    assert_eq!(crate::families_in(std::slice::from_ref(&folder.0)), ["Tiny Block"]);
}

#[test]
fn installed_families_skip_faces_without_outlines() {
    let folder = Folder::new("no-outlines");
    let file = folder.0.join("bitmap-only.ttf");
    let mut bytes = build_font("No Outlines", &[]);
    // Remove the glyf directory entry's identity, leaving its name table intact. There is
    // no CFF/CFF2 table either, so this face cannot supply sketch outlines.
    let table = bytes[12..].as_chunks_mut::<16>().0.iter_mut().find(|record| record.starts_with(b"glyf")).unwrap();
    table[..4].copy_from_slice(b"none");
    std::fs::write(&file, bytes).unwrap();
    assert!(crate::families_in(&[file]).is_empty());
}

#[test]
fn installed_families_are_listed_by_name_once_without_the_built_in_one() {
    let folder = Folder::new("families");
    // A second copy of the tiny font, the built-in font and the repository's second font: each family once,
    // sorted; the built-in family is not among the installed ones, broken files and other files are skipped.
    std::fs::write(folder.0.join("copy.ttf"), tiny_font()).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/liberation-sans/LiberationSans-Regular.ttf"),
        folder.0.join("lib.ttf"),
    )
    .unwrap();
    std::fs::copy(web_fonts().join("BIZUDPGothic-Regular.ttf"), folder.0.join("biz.ttf")).unwrap();
    let families = crate::families_in(std::slice::from_ref(&folder.0));
    assert_eq!(families, ["BIZ UDPGothic", "Tiny Block"]);
    // Each name finds its font again.
    for family in &families {
        assert!(find_family_in(std::slice::from_ref(&folder.0), family).unwrap().is_some(), "{family}");
    }
    assert!(crate::families_in(&[folder.0.join("missing")]).is_empty());
}

/// The tiny font with these names in place of its own: `(Windows language, name id, name)`.
fn font_named(names: &[(u16, u16, &str)]) -> Vec<u8> {
    let (mut table, mut storage) = (Vec::new(), Vec::new());
    [0, names.len() as u16, 6 + 12 * names.len() as u16].iter().for_each(|v| table.extend(v.to_be_bytes()));
    for (language, id, name) in names {
        let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        [3, 1, *language, *id, text.len() as u16, storage.len() as u16].iter().for_each(|v| table.extend(v.to_be_bytes()));
        storage.extend(text);
    }
    table.extend(storage);
    let mut font = tiny_font();
    let (at, len) = (font.len() as u32, table.len() as u32);
    let record = font[12..].as_chunks_mut::<16>().0.iter_mut().find(|record| record.starts_with(b"name")).unwrap();
    record[8..12].copy_from_slice(&at.to_be_bytes());
    record[12..].copy_from_slice(&len.to_be_bytes());
    font.extend(table);
    font
}

#[test]
fn installed_families_know_their_names_in_other_languages() {
    let (english, china, taiwan, japan, brazil) = (0x409, 0x804, 0x404, 0x411, 0x416);
    let folder = Folder::new("other-names");
    let add = |file: &str, names: &[(u16, u16, &str)]| std::fs::write(folder.0.join(file), font_named(names)).unwrap();
    add("a.ttf", &[(china, 1, "正黑简"), (taiwan, 1, "正黑繁"), (english, 1, "Alpha Hei")]);
    // The typographic family counts only where there is no plain one, and a name no list can hold is left out.
    add("b.ttf", &[(english, 1, "Beta"), (taiwan, 16, "明體 W3"), (taiwan, 1, "明體"), (japan, 1, "明/朝"), (brazil, 16, "Letra")]);
    let families = crate::family_faces_in(std::slice::from_ref(&folder.0));
    let find = |name: &str| families.iter().find(|family| family.name == name).unwrap();
    let (alpha, beta, tiny) = (find("Alpha Hei"), find("Beta"), find("Tiny Block"));
    for (family, language, shown) in [
        (alpha, "zh", "正黑简"),
        (alpha, "zh-TW", "正黑繁"),
        (alpha, "en", "Alpha Hei"),
        (alpha, "ja", "Alpha Hei"),
        (alpha, "", "Alpha Hei"),
        (beta, "zh-TW", "明體"),
        // The other region's name reads better to someone using Chinese than the English one.
        (beta, "zh", "明體"),
        (beta, "ja", "Beta"),
        (beta, "pt-PT", "Letra"),
        (tiny, "zh", "Tiny Block"),
    ] {
        assert_eq!(family.name_in(language), shown, "{} in {language}", family.name);
    }
    // Any of its names finds a family, whatever the case, and so does a part of one.
    for query in ["正黑", "简", "alpha", "HEI", ""] {
        assert!(alpha.is_called(query), "{query}");
    }
    assert!(!alpha.is_called("明體") && !tiny.is_called("正黑"));
    // A real font: BIZ UDPGothic has a Japanese name too.
    let real = crate::family_faces_in(&[web_fonts().join("BIZUDPGothic-Regular.ttf")]);
    assert_eq!((real[0].name.as_str(), real[0].name_in("ja")), ("BIZ UDPGothic", "BIZ UDPゴシック"));
}

#[test]
fn a_family_keeps_the_names_that_repeat_or_sit_beside_its_own() {
    let (english, china, japan) = (0x409, 0x804, 0x411);
    let folder = Folder::new("beside-its-own");
    // Chinese calls the family by the name designs keep, Japanese gives only blanks, and English has
    // a second name, for the typographic family.
    let names = [(english, 1, "Gamma"), (english, 16, "Gamut W3"), (china, 1, "Gamma"), (china, 16, "Gamma 粗"), (japan, 1, "  ")];
    std::fs::write(folder.0.join("c.ttf"), font_named(&names)).unwrap();
    let families = crate::family_faces_in(std::slice::from_ref(&folder.0));
    let gamma = &families[0];
    assert_eq!(gamma.name, "Gamma");
    for language in ["zh", "ja", "en", "de"] {
        assert_eq!(gamma.name_in(language), "Gamma", "{language}");
    }
    assert!(gamma.is_called("gamut") && gamma.is_called("粗") && !gamma.is_called("delta"));
}

#[test]
fn installed_family_faces_prefers_regular_upright_over_bold_and_italic() {
    let folder = Folder::new("family-face-rank");
    let set_mac_style = |bytes: &mut [u8], style: u16| {
        let head_rec = bytes[12..].as_chunks::<16>().0.iter().find(|r| r.starts_with(b"head")).unwrap();
        let off = u32::from_be_bytes(head_rec[8..12].try_into().unwrap()) as usize;
        bytes[off + 44..off + 46].copy_from_slice(&style.to_be_bytes());
    };
    let glyphs = [Glyph { ch: 'A', advance: 500, contours: vec![block(0, 0, 400, 700)] }];
    let mut bold = build_font("Alpha Sans", &glyphs);
    set_mac_style(&mut bold, 1);
    let mut italic = build_font("Alpha Sans", &glyphs);
    set_mac_style(&mut italic, 2);
    let regular = build_font("Alpha Sans", &glyphs);
    // Space sorts before `.` in ASCII, so `Alpha Sans Bold.ttf` is visited before `Alpha Sans.ttf`.
    let bold_path = folder.0.join("Alpha Sans Bold.ttf");
    let italic_path = folder.0.join("Alpha Sans Italic.ttf");
    let regular_path = folder.0.join("Alpha Sans.ttf");
    std::fs::write(&bold_path, bold).unwrap();
    std::fs::write(&italic_path, italic).unwrap();
    std::fs::write(&regular_path, regular).unwrap();
    let entries = crate::family_faces_in(std::slice::from_ref(&folder.0));
    let alpha = entries.iter().find(|f| f.name == "Alpha Sans").expect("Alpha Sans should be listed");
    assert_eq!(alpha.path, regular_path, "regular upright face must beat earlier-sorting bold/italic files");
    assert_eq!(alpha.index, 0);
}

#[test]
fn preview_font_bytes_and_suitability_reject_missing_glyphs_and_oversized_files() {
    let folder = Folder::new("preview-checks");
    let glyphs = [
        Glyph { ch: 'A', advance: 500, contours: vec![block(0, 0, 400, 700)] },
        Glyph { ch: 'b', advance: 500, contours: vec![block(0, 0, 350, 500)] },
    ];
    let bytes = build_font("Ab", &glyphs);
    assert!(crate::face_suitable_for_preview(&bytes, 0, "Ab"));
    assert!(!crate::face_suitable_for_preview(&bytes, 0, "AbZ"), "missing glyph must fall back");
    assert!(!crate::face_suitable_for_preview(b"not a font", 0, "Ab"));

    let path = folder.0.join("ab.ttf");
    std::fs::write(&path, &bytes).unwrap();
    assert!(crate::preview_font_bytes(&path, 0, "Ab", 1 << 20).is_some());
    assert!(crate::preview_font_bytes(&path, 0, "AbZ", 1 << 20).is_none(), "stage-1 cmap precheck rejects missing glyph");
    assert!(crate::preview_font_bytes(&path, 0, "Ab", 16).is_none(), "oversized file rejected before read");
}

/// The left and right ends of a text's outline, from every point its curves give (the same points move with the text,
/// so a letter's ends in a word are its ends alone, moved along).
fn reach(geometry: &[LinkGeom]) -> (f64, f64) {
    let xs: Vec<f64> = geometry
        .iter()
        .flat_map(|g| match g {
            LinkGeom::Line(a, b) => vec![a.x, b.x],
            LinkGeom::Conic { a, apex, b, .. } => vec![a.x, apex.x, b.x],
            LinkGeom::Spline { pts, .. } => pts.iter().map(|p| p.x).collect(),
            _ => Vec::new(),
        })
        .collect();
    (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max))
}

/// Checks a right-to-left word set in `font` at 10 mm: the letters stand from right to left in reading order, so the
/// first letter is the line's right end and the last one its left end, and the line is as wide as its letters side by
/// side.
fn check_right_to_left(font: Option<&str>, word: &str) {
    let data = font_data(font).unwrap();
    let m = TextMetrics::new(&data, &TextStyle::default()).unwrap();
    let draw = |text: &str| text_geometry_in(font, text, Vec2::ZERO, 10.0, 0.0).unwrap();
    let (first, last) = (word.chars().next().unwrap().to_string(), word.chars().next_back().unwrap().to_string());
    let (width, first_width) = (m.line_width(word, 10.0).unwrap(), m.line_width(&first, 10.0).unwrap());
    let (left, right) = reach(&draw(word));
    // The first letter's right end, moved to where it stands at the right end of the line; the last letter at the start.
    assert!((right - (width - first_width + reach(&draw(&first)).1)).abs() < 1e-6, "right end {right}");
    assert!((left - reach(&draw(&last)).0).abs() < 1e-6, "left end {left}");
}

#[test]
fn hebrew_reads_right_to_left_in_the_built_in_font() {
    // Shalom in reading order: shin first, final mem last.
    check_right_to_left(None, "\u{5E9}\u{5DC}\u{5D5}\u{5DD}");
    // A left-to-right word before it keeps its place; the Hebrew after it still ends at the line's right end.
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    let line = "ab \u{5E9}\u{5DC}\u{5D5}\u{5DD}";
    let (_, right) = reach(&text_geometry_in(None, line, Vec2::ZERO, 10.0, 0.0).unwrap());
    let shin = reach(&text_geometry_in(None, "\u{5E9}", Vec2::ZERO, 10.0, 0.0).unwrap()).1;
    let shin_width = m.line_width("\u{5E9}", 10.0).unwrap();
    assert!((right - (m.line_width(line, 10.0).unwrap() - shin_width + shin)).abs() < 1e-6);
    let (left, _) = reach(&text_geometry_in(None, line, Vec2::ZERO, 10.0, 0.0).unwrap());
    assert!((left - reach(&text_geometry_in(None, "a", Vec2::ZERO, 10.0, 0.0).unwrap()).0).abs() < 1e-6, "a stays first");
    // Text without right-to-left characters keeps its width.
    assert!(m.line_width("ab", 10.0).unwrap() > 0.0);
    // A line break inside the line ends a paragraph of the bidirectional algorithm; the text after it still counts.
    let after = "\u{5D1}\u{5D1}\u{5D1}\u{5D1}";
    assert!(m.line_width(&format!("\u{5D0}\n{after}"), 10.0).unwrap() > m.line_width(after, 10.0).unwrap());
}

#[test]
fn arabic_letters_join_in_an_arabic_font() {
    // An installed Arabic font; a machine without one has nothing to check.
    let Ok(font) = font_data(Some("Noto Naskh Arabic")) else { return };
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    // "Algeria" in reading order. Set one letter at a time every letter takes its isolated form and width.
    let word = "\u{627}\u{644}\u{62C}\u{632}\u{627}\u{626}\u{631}";
    let isolated: f64 = word.chars().map(|c| m.line_width(&c.to_string(), 10.0).unwrap()).sum();
    let joined = m.line_width(word, 10.0).unwrap();
    assert!(joined > 0.0 && joined < isolated, "joined {joined} isolated {isolated}");
    // Its first letter, an alef, never joins to the one after it: it stands at the line's right end.
    check_right_to_left(Some("Noto Naskh Arabic"), word);
}

#[test]
fn hindi_and_indic_conjuncts_shape_with_harfrust() {
    let families = ["Nirmala UI", "Mangal", "Noto Sans Devanagari", "Kohinoor Devanagari", "Lohit Devanagari"];
    let Some((family, font)) = families.iter().find_map(|name| font_data(Some(name)).ok().map(|f| (*name, f))) else {
        return;
    };
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    let face = ttf_parser::Face::parse(font.bytes(), font.index).unwrap();
    let k = m.scale(10.0).unwrap();

    // Hindi greeting: conjuncts (स्त) and matras/marks shape into fewer glyphs than codepoints.
    let greeting = "नमस्ते दुनिया";
    let shaped = m.laid_out(greeting, k);
    let unshaped_ids: Vec<_> = greeting.chars().filter_map(|c| face.glyph_index(c)).collect();
    let shaped_ids: Vec<_> = shaped.glyphs.iter().map(|g| g.id).collect();
    assert!(
        shaped_ids.len() < greeting.chars().count(),
        "{family}: expected conjunct/mark shaping for {greeting}, got {} glyphs vs {} chars",
        shaped_ids.len(),
        greeting.chars().count()
    );
    assert_ne!(shaped_ids, unshaped_ids, "{family}: shaped glyphs must differ from codepoint-by-codepoint glyphs");
    assert!(!text_geometry_in(Some(family), greeting, Vec2::ZERO, 10.0, 0.0).unwrap().is_empty());

    // Conjuncts and pre-base matra reordering: क्षि, क्रि, त्र.
    for sample in ["क्षि", "क्रि", "त्र"] {
        let laid = m.laid_out(sample, k);
        let raw: Vec<_> = sample.chars().filter_map(|c| face.glyph_index(c)).collect();
        let got: Vec<_> = laid.glyphs.iter().map(|g| g.id).collect();
        assert!(
            got.len() < sample.chars().count(),
            "{family}: expected ligature/conjunct shaping for {sample}, got {} glyphs vs {} chars",
            got.len(),
            sample.chars().count()
        );
        assert_ne!(got, raw, "{family}: {sample} must not be laid out codepoint-by-codepoint");
    }

    // Mixed Latin + Devanagari must still shape the Devanagari piece with its own script.
    let mixed = m.laid_out("abc क्षि", k);
    let pure_dev = m.laid_out("क्षि", k);
    assert_eq!(
        mixed.glyphs.len(),
        "abc ".chars().count() + pure_dev.glyphs.len(),
        "{family}: mixed-script Latin prefix must not disable Devanagari shaping"
    );
}

#[test]
fn indic_sketch_text_falls_back_per_run_without_changing_latin_outlines() {
    let dev_font = build_font("Fallback Devanagari", &[Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(100, 0, 600, 700)] }]);
    let folder = Folder::new("indic-fallback");
    std::fs::write(folder.0.join("dev.ttf"), dev_font).unwrap();
    let dirs = std::slice::from_ref(&folder.0);

    let a_only = text_geometry("A", Vec2::ZERO, 10.0, 0.0).unwrap();
    let mixed = crate::text::text_geometry_styled_in(dirs, None, "A\u{0915}B", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None).unwrap();
    assert_eq!(&mixed[..a_only.len()], a_only.as_slice(), "Latin prefix keeps built-in Liberation Sans outlines");
    let question = text_geometry("A?B", Vec2::ZERO, 10.0, 0.0).unwrap();
    assert_ne!(mixed, question, "Indic character must use fallback font instead of '?'");

    let mut sk = Sketch::new();
    let source = LinkSource::Text {
        text: "A\u{0915}B".into(),
        at: Vec2::ZERO,
        height: 10.0,
        angle: 0.0,
        font: None,
        color: None,
        style: Default::default(),
        exprs: Default::default(),
    };
    sk.add_link(LinkKind::Text, source, &mixed).unwrap();
    assert!(find_profiles(&sk).len() >= 3, "Latin and Indic outlines must close into extrudable profiles");

    assert_eq!(crate::text::sketch_text_font_note_in(dirs, None, "AB", false, false), None);
    assert_eq!(
        crate::text::sketch_text_font_note_in(dirs, None, "A\u{0915}B", false, false),
        Some(SketchTextFontNote { fallback_families: vec!["Fallback Devanagari".into()], missing_scripts: Vec::new() })
    );
    assert_eq!(
        crate::text::sketch_text_font_note_in(&[], None, "A\u{0915}B", false, false),
        Some(SketchTextFontNote { fallback_families: Vec::new(), missing_scripts: vec!["Devanagari"] })
    );

    // Primary has base letter U+0915 but lacks combining virama U+094D; fallback has both.
    let base_only = build_font("Base Only Dev", &[Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(0, 0, 500, 700)] }]);
    let base_path = folder.0.join("base-only.ttf");
    std::fs::write(&base_path, base_only).unwrap();
    let seq_font = build_font(
        "Seq Fallback Dev",
        &[
            Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(100, 0, 600, 700)] },
            Glyph { ch: '\u{094D}', advance: 200, contours: vec![block(0, -100, 150, 0)] },
        ],
    );
    let seq_dir = Folder::new("indic-seq-fallback");
    std::fs::write(seq_dir.0.join("seq.ttf"), seq_font).unwrap();
    let base_data = font_data(Some(&base_path.to_string_lossy())).unwrap();
    let (seq_geom, unresolved, used_fallback) = crate::text::lay_text_in(
        std::slice::from_ref(&seq_dir.0),
        &base_data,
        false,
        "\u{0915}\u{094D}",
        Vec2::ZERO,
        10.0,
        0.0,
        &TextStyle::default(),
        None,
    )
    .unwrap();
    assert!(!unresolved, "combining sequence moved to fallback that covers both base and mark");
    assert!(used_fallback, "combining sequence used the fallback face");
    assert_eq!(seq_geom.len(), 8, "both base and mark outlined from fallback");

    // A saved text whose run uses a system fallback face reports a SavedFontNote so static text
    // keeps its saved outlines when reopened on another machine with a different fallback font.
    let (_saved_geom, saved_note) =
        crate::text::saved_text_geometry_in(dirs, None, "A\u{0915}B", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None).unwrap();
    assert!(saved_note.is_some(), "fallback run must return a SavedFontNote so saved outlines stay pinned");
}

#[test]
fn hindi_sketch_text_in_default_font_shapes_when_indic_font_is_installed() {
    let families = ["Nirmala UI", "Mangal", "Noto Sans Devanagari", "Kohinoor Devanagari", "Lohit Devanagari"];
    if !families.iter().any(|name| font_data(Some(name)).is_ok()) {
        return;
    }
    let note = sketch_text_font_note(None, "Part नमस्ते", false, false).expect("built-in font lacks Devanagari");
    assert!(!note.fallback_families.is_empty(), "{note:?}");
    assert!(note.missing_scripts.is_empty(), "{note:?}");

    let geom = text_geometry("Part नमस्ते", Vec2::ZERO, 10.0, 0.0).unwrap();
    assert!(!geom.is_empty());
    assert_ne!(geom, text_geometry("Part ??????", Vec2::ZERO, 10.0, 0.0).unwrap());

    let mut sk = Sketch::new();
    let source = LinkSource::Text {
        text: "Part नमस्ते".into(),
        at: Vec2::ZERO,
        height: 10.0,
        angle: 0.0,
        font: None,
        color: None,
        style: Default::default(),
        exprs: Default::default(),
    };
    sk.add_link(LinkKind::Text, source, &geom).unwrap();
    assert!(!find_profiles(&sk).is_empty(), "mixed Latin + Hindi text must produce closed profiles");
}

#[test]
fn saved_text_and_complex_fallback_report_only_unresolved_missing_glyphs() {
    let folder = Folder::new("missing-glyph-diagnostics");
    let custom_font = folder.font();
    let sk = Sketch::new();
    let make_src = |text: &str, font: Option<&str>, bold: bool| LinkSource::Text {
        text: text.into(),
        at: Vec2::ZERO,
        height: 7.0,
        angle: 0.0,
        font: font.map(str::to_string),
        color: None,
        style: TextStyle { bold, ..TextStyle::default() },
        exprs: Default::default(),
    };

    // Custom font: supported glyphs report none, unsupported glyphs are deduplicated in order.
    let (_, clean_missing) = sk.text_source_geometry_with_missing(&make_src("HIO", Some(&custom_font), false)).unwrap();
    assert!(clean_missing.is_empty());
    let (_, custom_missing) = sk.text_source_geometry_with_missing(&make_src("HxO\u{2161}x", Some(&custom_font), false)).unwrap();
    assert_eq!(custom_missing, ['x', '\u{2161}']);

    // Bold saved text in a font without a bold face is set in that font, drawn heavier.
    let heavier = sk.saved_text_source_geometry_with_missing(&make_src("Hx", Some(&custom_font), true)).unwrap();
    assert!(!heavier.used_builtin);
    assert!(heavier.note.is_none());
    assert_eq!(heavier.missing, ['x']);

    // Unknown saved font falling back to built-in Liberation Sans has used_builtin == true.
    let builtin_fallback = sk.saved_text_source_geometry_with_missing(&make_src("A\u{2161}H", Some("NoSuchFamily 98765"), false)).unwrap();
    assert!(builtin_fallback.used_builtin);
    assert!(builtin_fallback.note.is_some());
    assert_eq!(builtin_fallback.missing, ['\u{2161}']);

    // Complex-script fallback resolved vs unresolved.
    let dev_font = build_font("Fallback Devanagari", &[Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(100, 0, 600, 700)] }]);
    std::fs::write(folder.0.join("dev.ttf"), dev_font).unwrap();
    let dirs = std::slice::from_ref(&folder.0);
    let builtin = font_data(None).unwrap();

    let (_, unresolved, used_fallback, resolved_missing) =
        crate::text::lay_text_with_missing_in(dirs, &builtin, false, "A\u{0915}\u{2161}B", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None)
            .unwrap();
    assert!(!unresolved);
    assert!(used_fallback);
    assert_eq!(resolved_missing, ['\u{2161}']);

    let (_, unresolved, used_fallback, mixed_missing) =
        crate::text::lay_text_with_missing_in(dirs, &builtin, false, "A\u{0915}\u{0995}\u{2161}", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None)
            .unwrap();
    assert!(unresolved);
    assert!(used_fallback);
    assert_eq!(mixed_missing, ['\u{0995}', '\u{2161}']);

    let (_, unresolved, used_fallback, no_fallback_missing) =
        crate::text::lay_text_with_missing_in(&[], &builtin, false, "A\u{0915}\u{2161}\u{0915}B", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None)
            .unwrap();
    assert!(unresolved);
    assert!(!used_fallback);
    assert_eq!(no_fallback_missing, ['\u{0915}', '\u{2161}']);

    // Combining mark sequence moved to fallback that covers both base and mark reports no missing chars.
    let base_only = build_font("Base Only Dev", &[Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(0, 0, 500, 700)] }]);
    let base_path = folder.0.join("base-only.ttf");
    std::fs::write(&base_path, base_only).unwrap();
    let seq_font = build_font(
        "Seq Fallback Dev",
        &[
            Glyph { ch: '\u{0915}', advance: 700, contours: vec![block(100, 0, 600, 700)] },
            Glyph { ch: '\u{094D}', advance: 200, contours: vec![block(0, -100, 150, 0)] },
        ],
    );
    let seq_dir = Folder::new("indic-seq-missing");
    std::fs::write(seq_dir.0.join("seq.ttf"), seq_font).unwrap();
    let base_data = font_data(Some(&base_path.to_string_lossy())).unwrap();
    let (_, seq_unresolved, seq_used_fallback, seq_missing) = crate::text::lay_text_with_missing_in(
        std::slice::from_ref(&seq_dir.0),
        &base_data,
        false,
        "\u{0915}\u{094D}",
        Vec2::ZERO,
        10.0,
        0.0,
        &TextStyle::default(),
        None,
    )
    .unwrap();
    assert!(!seq_unresolved);
    assert!(seq_used_fallback);
    assert!(seq_missing.is_empty());
}

/// #33849: a character the font lacks is named once, with the installed fonts that have it; the outlines stay as they were.
#[test]
fn missing_characters_are_named_with_the_installed_fonts_that_have_them() {
    use crate::text::sketch_text_missing_characters_in;
    let folder = Folder::new("missing-characters");
    let square = || vec![block(100, 0, 600, 700)];
    let glyph = |ch: char| Glyph { ch, advance: 700, contours: square() };
    std::fs::write(folder.0.join("a.ttf"), build_font("Test Arrows", &[glyph('\u{25B6}'), glyph('\u{2713}')])).unwrap();
    std::fs::write(folder.0.join("b.ttf"), build_font("Test Numerals", &[glyph('\u{2161}')])).unwrap();
    let dirs = std::slice::from_ref(&folder.0);
    // The search runs on a thread of its own: asked again until it's done, as the window does.
    let searched = |text: &str| {
        for _ in 0..1000 {
            match sketch_text_missing_characters_in(dirs, None, text, false, false) {
                Some(missing) if missing.fonts.is_none() => std::thread::sleep(std::time::Duration::from_millis(10)),
                answer => return answer,
            }
        }
        panic!("the font search didn't finish");
    };
    let named = |characters: &[char], fonts: &[(&str, &[char])]| {
        let fonts = fonts.iter().map(|(family, has)| (family.to_string(), has.to_vec())).collect();
        Some(MissingCharacters { characters: characters.to_vec(), more: false, fonts: Some(fonts) })
    };

    assert_eq!(searched("AB"), None);
    assert_eq!(searched("A\u{25B6}B\n\u{25B6}"), named(&['\u{25B6}'], &[("Test Arrows", &['\u{25B6}'])]));
    // One font is named for all it has, another for the rest, and none for a character no font has.
    assert_eq!(
        searched("\u{25B6}\u{2161}\u{2713}\u{E123}"),
        named(&['\u{25B6}', '\u{2161}', '\u{2713}', '\u{E123}'], &[("Test Arrows", &['\u{25B6}', '\u{2713}']), ("Test Numerals", &['\u{2161}'])])
    );
    assert_eq!(searched("\u{E123}"), named(&['\u{E123}'], &[]));
    // The face its family gives lacks what another face of it has: choosing the family wouldn't help, so the file is named.
    std::fs::write(folder.0.join("c.ttf"), build_font("Test Split", &[glyph('A')])).unwrap();
    std::fs::write(folder.0.join("d.ttf"), build_font("Test Split", &[glyph('\u{2605}')])).unwrap();
    let file = folder.0.join("d.ttf").display().to_string();
    assert_eq!(searched("\u{2605}"), named(&['\u{2605}'], &[(file.as_str(), &['\u{2605}'])]));
    // A font without a space draws its box or `?` there, so the space is named.
    let tiny = folder.font();
    let spaced = sketch_text_missing_characters_in(&[], Some(&tiny), "H O", false, false).unwrap();
    assert_eq!(spaced.characters, [' ']);
    // Characters that print nothing aren't named, and a complex script has its own note.
    assert_eq!(searched("A\u{200B}\u{FE0F}\tB"), None);
    assert_eq!(searched("A\u{0915}B"), None);
    // Without font folders (the browser) there is nothing to wait for.
    assert_eq!(sketch_text_missing_characters_in(&[], None, "\u{25B6}", false, false), named(&['\u{25B6}'], &[]));
    // A text that lacks many names the first few.
    let many: String = ('\u{E100}'..'\u{E110}').collect();
    let few = sketch_text_missing_characters_in(&[], None, &many, false, false).unwrap();
    let first: Vec<char> = ('\u{E100}'..'\u{E108}').collect();
    assert_eq!((few.characters, few.more), (first, true));

    let drawn = crate::text::text_geometry_styled_in(dirs, None, "A\u{25B6}B", Vec2::ZERO, 10.0, 0.0, &TextStyle::default(), None).unwrap();
    assert_eq!(drawn, text_geometry("A?B", Vec2::ZERO, 10.0, 0.0).unwrap(), "the note changes no outline");
}

/// A bold text asks a family without a bold face for its nearest one; with Bold turned off the family can give another.
/// The character is looked for in that one, so a family that would not show it isn't named.
#[test]
fn a_family_without_bold_is_checked_in_the_face_it_gives_once_bold_is_off() {
    use crate::fonts::fallback::Han;
    let folder = Folder::new("missing-characters-bold");
    let glyph = |ch: char| Glyph { ch, advance: 700, contours: vec![block(100, 0, 600, 700)] };
    let metrics = [800, -200, 0];
    let has = folder.0.join("a.ttf");
    std::fs::write(&has, build_font_named("Test Pair", "Test Pair Book", &[glyph('\u{2605}')], metrics, &[], None)).unwrap();
    std::fs::write(folder.0.join("b.ttf"), build_font_named("Test Pair", "Test Pair", &[glyph('A')], metrics, &[], None)).unwrap();
    let dirs = std::slice::from_ref(&folder.0);
    let star = |bold: bool| {
        let (face, _, _) = crate::fonts::find_style_in(dirs, "Test Pair", bold, false).unwrap().expect("a face of the family");
        let metrics = TextMetrics::new(&face, &TextStyle::default()).unwrap();
        metrics.missing("\u{2605}").is_empty()
    };
    assert!(star(true) && !star(false), "the two styles give two faces");
    for bold in [true, false] {
        let found = crate::text::search_fonts_with(&(dirs.to_vec(), Han::SimplifiedChinese, bold, false, vec!['\u{2605}']));
        assert_eq!(found, [(has.display().to_string(), vec!['\u{2605}'])], "bold: {bold}");
    }
}

/// #45607: a Chinese sentence was set in two fonts, a Japanese one for the characters it has and
/// another for the rest, when no font of the language's list was installed.
#[test]
fn a_chinese_sentence_takes_one_chinese_font_over_a_japanese_and_a_pixel_font() {
    use crate::fonts::fallback::{Han, Query, answers};
    let (folder, without) = (Folder::new("one-chinese-font"), Folder::new("no-chinese-font"));
    let write = |folder: &Folder, name: &str, chars: &str| {
        let glyphs: Vec<Glyph> = chars.chars().map(|ch| Glyph { ch, advance: 700, contours: vec![block(100, 0, 600, 700)] }).collect();
        std::fs::write(folder.0.join(name), build_font(name, &glyphs)).unwrap();
    };
    // Sorted before the Chinese font: a pixel font with everything, and a Japanese font.
    let all = "明性线说这边說啟。：〔〕";
    write(&folder, "a-unifont.ttf", all);
    write(&folder, "b-japanese.ttf", "明性。：〔〕");
    write(&folder, "c-chinese.ttf", all);
    write(&without, "a-unifont.ttf", all);
    write(&without, "b-japanese.ttf", "明性");
    let fonts = |folder: &Folder, language: &str, text: &str| -> Vec<String> {
        let dirs = std::slice::from_ref(&folder.0);
        let queries: Vec<Query> = text.chars().map(|ch| Query::new(dirs, Han::of(language, text), false, false, ch)).collect();
        let found = answers(&queries, true).expect("waited for");
        found.into_iter().map(|answer| answer.expect("a font").0.file_name().unwrap().to_string_lossy().into_owned()).collect()
    };
    assert_eq!(fonts(&folder, "zh-CN", "明性线说"), ["c-chinese.ttf"; 4]);
    assert_eq!(fonts(&folder, "zh-TW", "明性說"), ["c-chinese.ttf"; 3]);
    // So does the punctuation of the sentence.
    assert_eq!(fonts(&folder, "zh-CN", "。：〔〕"), ["c-chinese.ttf"; 4]);
    // Characters the Japanese font has too, asked for on their own.
    assert_eq!(fonts(&folder, "zh-CN", "性"), ["c-chinese.ttf"]);
    // Other languages take the first font in order, as before.
    assert_eq!(fonts(&folder, "ja", "明性"), ["a-unifont.ttf"; 2]);
    // With no Chinese font, the Japanese one still goes before the pixel font.
    assert_eq!(fonts(&without, "zh-CN", "明性线"), ["b-japanese.ttf", "b-japanese.ttf", "a-unifont.ttf"]);
}

#[test]
fn shaping_controls_hidden_by_harfrust_are_not_reported_as_missing_while_plain_layout_still_warns() {
    let folder = Folder::new("shaping-controls");
    let sk = Sketch::new();
    let make_src = |text: &str, font: Option<&str>| LinkSource::Text {
        text: text.into(),
        at: Vec2::ZERO,
        height: 10.0,
        angle: 0.0,
        font: font.map(str::to_string),
        color: None,
        style: TextStyle::default(),
        exprs: Default::default(),
    };

    for (name, glyphs) in [
        ("arabic-no-space.ttf", vec![Glyph { ch: '\u{0628}', advance: 700, contours: vec![block(0, 0, 600, 700)] }]),
        (
            "arabic-with-space.ttf",
            vec![Glyph { ch: ' ', advance: 250, contours: vec![] }, Glyph { ch: '\u{0628}', advance: 700, contours: vec![block(0, 0, 600, 700)] }],
        ),
    ] {
        let path = folder.0.join(name);
        std::fs::write(&path, build_font(name, &glyphs)).unwrap();
        let font = path.to_string_lossy().into_owned();

        // Bidi/default-ignorable controls hidden by HarfRust produce no placeholder and must not be reported.
        let (_, hidden_missing) = sk.text_source_geometry_with_missing(&make_src("\u{0628}\u{202b}\u{0628}\u{202c}", Some(&font))).unwrap();
        assert!(hidden_missing.is_empty(), "{name}: {hidden_missing:?}");
        let (_, isolate_missing) = sk.text_source_geometry_with_missing(&make_src("\u{0628}\u{2066}\u{0628}\u{2069}", Some(&font))).unwrap();
        assert!(isolate_missing.is_empty(), "{name}: {isolate_missing:?}");

        // Real unmapped glyph next to hidden bidi controls reports only the unmapped glyph.
        let (_, real_missing) = sk.text_source_geometry_with_missing(&make_src("\u{0628}\u{202b}\u{2161}\u{202c}", Some(&font))).unwrap();
        assert_eq!(real_missing, ['\u{2161}'], "{name}: {real_missing:?}");

        // Multiple missing glyphs in an RTL line preserve logical first-appearance order.
        let (_, rtl_order) = sk.text_source_geometry_with_missing(&make_src("\u{0628}\u{2161}\u{0628}\u{2162}", Some(&font))).unwrap();
        assert_eq!(rtl_order, ['\u{2161}', '\u{2162}'], "{name}: {rtl_order:?}");
    }

    // Plain layout (unshaped) substitutes '?' for unmapped default-ignorable controls, so it still warns:
    // - U+2066 (LRI) is unmapped in Liberation Sans and stays on the unshaped plain layout path.
    let (plain_geom, plain_missing) = sk.text_source_geometry_with_missing(&make_src("A\u{2066}B", None)).unwrap();
    assert_eq!(plain_geom, text_geometry("A?B", Vec2::ZERO, 10.0, 0.0).unwrap());
    assert_eq!(plain_missing, ['\u{2066}']);
    // - U+202C (PDF) in a plain font that lacks it also substitutes '?' on the unshaped path.
    let latin_path = folder.0.join("latin-plain.ttf");
    std::fs::write(
        &latin_path,
        build_font(
            "Latin Plain",
            &[
                Glyph { ch: 'A', advance: 700, contours: vec![block(0, 0, 600, 700)] },
                Glyph { ch: 'B', advance: 700, contours: vec![block(0, 0, 600, 700)] },
                Glyph { ch: '?', advance: 500, contours: vec![block(0, 0, 400, 700)] },
            ],
        ),
    )
    .unwrap();
    let latin_font = latin_path.to_string_lossy().into_owned();
    let (latin_geom, latin_missing) = sk.text_source_geometry_with_missing(&make_src("A\u{202c}B", Some(&latin_font))).unwrap();
    assert_eq!(latin_geom, text_geometry_in(Some(&latin_font), "A?B", Vec2::ZERO, 10.0, 0.0).unwrap());
    assert_eq!(latin_missing, ['\u{202c}']);
}

/// A folder stamp is trusted only once the folder has stayed as it is for a while (see `SETTLED`).
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(250));
}

/// #33319: every text of a drawing looks its font up, and each lookup walked every font folder
/// again. A lookup made before, with the folders as they were, walks none: for a font that is
/// installed and for one that is not.
#[test]
fn a_repeated_font_lookup_does_not_walk_the_font_folders_again() {
    let folder = Folder::new("lookup-cache");
    let dirs = std::slice::from_ref(&folder.0);
    settle();
    let first = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().expect("the font");
    assert!(crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap().is_none());
    let walks = crate::fonts::dir_walks();
    for _ in 0..3 {
        let again = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().expect("the font again");
        assert_eq!(again.0.bytes(), first.0.bytes());
        assert_eq!((again.0.index, again.1, again.2), (first.0.index, first.1, first.2));
        assert!(crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap().is_none());
    }
    assert_eq!(crate::fonts::dir_walks(), walks, "a repeated lookup walked the font folders again");
}

/// A kept lookup is dropped when a font is added to a folder it walked (also a nested one), and when
/// the font it chose goes.
#[test]
fn a_kept_font_lookup_follows_the_font_folders() {
    let folder = Folder::new("lookup-follows");
    let dirs = std::slice::from_ref(&folder.0);
    settle();
    assert!(crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().is_some());
    assert!(crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap().is_none());
    // A font added in the nested folder is found by a name that found nothing before.
    let walks = crate::fonts::dir_walks();
    let zed = Glyph { ch: 'I', advance: 200, contours: vec![block(0, 0, 100, 700)] };
    let zed_file = folder.0.join("nested").join("zed.ttf");
    std::fs::write(&zed_file, build_font("Zed Block", &[zed])).unwrap();
    let found = crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap().expect("the font added");
    assert!(crate::fonts::dir_walks() > walks, "the added font was not looked for");
    assert_eq!(found.0.path(), Some(zed_file.as_path()));
    // The font a name was found in goes: the name is searched again and found nowhere.
    settle();
    assert!(crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().is_some());
    let walks = crate::fonts::dir_walks();
    std::fs::remove_file(folder.0.join("nested").join("tiny.ttf")).unwrap();
    assert!(crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().is_none());
    assert!(crate::fonts::dir_walks() > walks, "the removed font was still answered from the kept lookup");
}

/// The outlines of a text set in an installed font are the same whether its lookup was cached.
#[test]
fn text_outlines_are_the_same_with_a_cached_font_lookup() {
    let folder = Folder::new("outline-cache");
    let dirs = std::slice::from_ref(&folder.0);
    settle();
    let lay = || {
        let (font, _, _) = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().expect("the font");
        let style = TextStyle::default();
        crate::text::lay_text_with_missing_in(dirs, &font, false, "HIO\nOH", Vec2::new(1.0, 2.0), 7.0, 0.0, &style, None).unwrap().0
    };
    let walks = crate::fonts::dir_walks();
    let first = lay();
    assert_eq!(crate::fonts::dir_walks(), walks + 1, "the first lookup walks once");
    assert!(!first.is_empty());
    for _ in 0..3 {
        assert_eq!(lay(), first);
    }
    assert_eq!(crate::fonts::dir_walks(), walks + 1, "the later ones walk none");
}

/// Timing, to read by eye on a computer with the fonts (not a check): `cargo test -p solidcraft-sketch --lib
/// -- --ignored --nocapture timing_of_system_font_texts`. Sets a short text 500 times in each of the named
/// fonts through the public layout and prints the first call and the rest; and looks each font up alone,
/// to tell the lookup from the layout.
#[test]
#[ignore = "timing on a computer with Arial installed; prints only"]
fn timing_of_system_font_texts() {
    crate::fonts::set_recheck_ms(100);
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    for name in ["Arial", "ISOCPEUR", "No Such Font"] {
        let mut times = Vec::new();
        let mut ok = false;
        for _ in 0..500 {
            let started = std::time::Instant::now();
            ok = text_geometry_in(Some(name), "DRAWN BY 12.5", Vec2::ZERO, 3.5, 0.0).is_ok();
            times.push(started.elapsed());
        }
        let rest: std::time::Duration = times[1..].iter().sum();
        let started = std::time::Instant::now();
        for _ in 0..500 {
            let _ = crate::fonts::font_data_styled(Some(name), false, false);
        }
        eprintln!(
            "TIMING {name}: found={ok} first call {:.1} ms, calls 2-500 {:.1} ms in all ({:.3} ms each); lookup alone {:.3} ms each",
            ms(times[0]),
            ms(rest),
            ms(rest) / 499.0,
            ms(started.elapsed()) / 500.0
        );
    }
}

/// A change made while a slow walk goes on is seen by the next lookup: the walk's stamps are those
/// from before it listed each folder, not from after it ended.
#[test]
fn a_font_installed_during_a_slow_walk_is_found_by_the_next_lookup() {
    let folder = Folder::new("lookup-slow-walk");
    let dirs = std::slice::from_ref(&folder.0);
    settle();
    let zed_file = folder.0.join("zed.ttf");
    let zed = Glyph { ch: 'I', advance: 200, contours: vec![block(0, 0, 100, 700)] };
    let file = zed_file.clone();
    // The folders are listed, then the font is installed and the walk takes longer than `SETTLED`.
    crate::fonts::on_walk(move || {
        std::fs::write(&file, build_font("Zed Block", &[zed])).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
    });
    let first = crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap();
    assert!(first.is_none(), "the walk had listed the folder before the font came");
    let again = crate::fonts::find_style_in(dirs, "Zed Block", false, false).unwrap().expect("the font installed during the walk");
    assert_eq!(again.0.path(), Some(zed_file.as_path()));
}

/// A kept answer is used for a while without asking the disk again; with no such window the change is seen.
#[test]
fn a_kept_font_lookup_is_trusted_inside_its_recheck_window() {
    let folder = Folder::new("lookup-window");
    let dirs = std::slice::from_ref(&folder.0);
    settle();
    crate::fonts::set_recheck_ms(60_000);
    let first = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().expect("the font");
    // The first lookup compared nothing yet, so a second one inside the window is the kept one.
    let again = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().expect("the font again");
    assert_eq!(again.0.bytes(), first.0.bytes());
    let walks = crate::fonts::dir_walks();
    std::fs::remove_file(folder.0.join("nested").join("tiny.ttf")).unwrap();
    let inside = crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap();
    assert!(inside.is_some(), "inside the window the kept answer is used");
    assert_eq!(crate::fonts::dir_walks(), walks, "inside the window nothing is walked");
    crate::fonts::set_recheck_ms(0);
    assert!(crate::fonts::find_style_in(dirs, "Tiny Block", false, false).unwrap().is_none(), "outside it the change is seen");
    assert!(crate::fonts::dir_walks() > walks);
}

/// Some of macOS's own Bold faces (Avenir Next Bold Italic, Kohinoor Gujarati Bold) do not say
/// they are bold, only that their weight is 700, and a family can hold a heavier bold face than
/// Bold (Charter Black). Each style is still given its own face.
#[test]
fn a_family_style_is_chosen_by_weight_as_well_as_by_the_bold_flag() {
    let folder = Folder::new("style-by-weight");
    let dir = folder.0.join("weights");
    std::fs::create_dir_all(&dir).unwrap();
    let glyphs = [Glyph { ch: 'A', advance: 500, contours: vec![block(0, 0, 400, 700)] }];
    // An OS/2 table (version 0) with a weight class and the italic (1) and bold (32) flags.
    let face = |family: &str, weight: u16, selection: u16| {
        let mut os2 = vec![0u8; 78];
        os2[4..6].copy_from_slice(&weight.to_be_bytes());
        os2[62..64].copy_from_slice(&selection.to_be_bytes());
        build_font_with(family, &glyphs, [800, -200, 0], &[], Some(os2))
    };
    // A collection, the faces in the order given: the wrong one of each pair comes first.
    let collection = |family: &str, faces: &[(u16, u16)]| {
        let mut out = b"ttcf\0\x01\0\0".to_vec();
        out.extend((faces.len() as u32).to_be_bytes());
        let mut at = out.len() + 4 * faces.len();
        let mut body = Vec::new();
        for &(weight, selection) in faces {
            let mut font = face(family, weight, selection);
            out.extend((at as u32).to_be_bytes());
            // A collection's table offsets count from the start of the file.
            for record in 0..usize::from(u16::from_be_bytes([font[4], font[5]])) {
                let offset = 12 + 16 * record + 8;
                let table = u32::from_be_bytes(font[offset..offset + 4].try_into().unwrap()) + at as u32;
                font[offset..offset + 4].copy_from_slice(&table.to_be_bytes());
            }
            at += font.len();
            body.extend(font);
        }
        out.extend(body);
        std::fs::write(dir.join(format!("{family}.ttc")), out).unwrap();
    };
    // Bold and Bold Italic unflagged, then Regular and Italic.
    collection("Alpha", &[(700, 0), (700, 1), (400, 0), (400, 1)]);
    // Black, Bold, Regular.
    collection("Beta", &[(900, 32), (700, 32), (400, 0)]);
    let chosen = |dirs: &[PathBuf], family: &str, bold: bool, italic: bool| {
        let (data, is_bold, is_italic) = crate::fonts::find_style_in(dirs, family, bold, italic).unwrap().unwrap();
        assert_eq!((is_bold, is_italic), (bold, italic), "{family}: bold {bold}, italic {italic}");
        (data.path().unwrap().parent().unwrap().to_path_buf(), data.index)
    };
    let one = std::slice::from_ref(&dir);
    for (family, bold, italic, index) in [
        ("Alpha", false, false, 2),
        ("Alpha", false, true, 3),
        ("Alpha", true, false, 0),
        ("Alpha", true, true, 1),
        ("Beta", true, false, 1),
        ("Beta", false, false, 2),
    ] {
        assert_eq!(chosen(one, family, bold, italic).1, index, "{family}: bold {bold}, italic {italic}");
    }
    // A bold face in an earlier folder is kept, whatever its weight says.
    let first = folder.0.join("first");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::write(first.join("Beta.ttf"), face("Beta", 400, 32)).unwrap();
    assert_eq!(chosen(&[first.clone(), dir.clone()], "Beta", true, false), (first.clone(), 0));
    // A file given by its path: an unflagged Bold is not made heavier again, a Regular is.
    for (weight, heavier) in [(700, false), (400, true)] {
        let file = first.join(format!("Gamma{weight}.ttf"));
        std::fs::write(&file, face("Gamma", weight, 0)).unwrap();
        let (data, _) = crate::fonts::font_data_styled(file.to_str(), true, false).unwrap();
        assert_eq!(data.heavier, heavier, "weight {weight}");
    }
}
