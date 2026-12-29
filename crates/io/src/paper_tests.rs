use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::paper::{Clip, Dashes, Group, Item, NoPictures, ObjectKind, Picture, Scene};

use super::png::tests::{Image, Provider, read};
use super::*;

const BLUES: [PaperColour; 2] = [PaperColour::Blueprint, PaperColour::PrussianBlue];

/// The listed grids are the writers' own: SVG's and PNG's whole nanometres, PDF's 10 nm. Each
/// writer's number text ends on its grid's step.
#[test]
fn the_writers_grids_are_listed_with_their_number_text() {
    use solidcraft_geom::paper::Grid;
    assert_eq!(writer_grids().unwrap(), [Grid::NANOMETRE, Grid::new(1e5).unwrap()]);
    for (decimals, step) in [(NANOMETRES, "0.000001"), (TEN_NANOMETRES, "0.00001")] {
        let mut text = String::new();
        decimals.push(&mut text, 1);
        assert_eq!(text, step);
        assert_eq!(decimals.grid().unwrap().per_mm(), decimals.per_mm());
    }
}

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// A 20 x 10 mm sheet: a line whose edges fall inside pixels, and a fill. At 254 dpi a millimetre
/// is 10 pixels.
fn sheet(mut items: Vec<Item>) -> Scene {
    items.push(Item::Stroke {
        path: vec![Seg2::Line { a: p(2.0, 5.03), b: p(18.0, 5.03) }],
        closed: false,
        width_mm: 1.0,
        pattern: None,
        layer: None,
    });
    let square = Loop2::polygon(&[p(2.0, 1.0), p(8.0, 1.0), p(8.0, 4.0), p(2.0, 4.0)]);
    items.push(Item::Fill { region: Region2 { outer: square, holes: vec![] } });
    Scene::new(p(20.0, 10.0), vec![Group { object: 1, kind: ObjectKind::DrawingBorder, items }])
}

fn picture(source: u64, opacity: f64) -> Item {
    Item::Picture(Picture { source, rect: Aabb2 { min: p(14.0, 7.0), max: p(16.0, 8.0) }, opacity, clip: None })
}

/// [`sheet`] with text in the drawing font, a dashed line, and a picture its object's clip cuts.
fn everything() -> Scene {
    use solidcraft_sketch::{TextStyle, paper_text};
    let (runs, fonts) = paper_text("⌀12 ±0.1", None, "", p(3.0, 7.5), 1.5, 0.0, &TextStyle::default()).unwrap().unwrap();
    let mut items: Vec<Item> = runs.into_iter().map(Item::Text).collect();
    let pattern = Some(Dashes { lengths_mm: vec![1.0, 0.5], phase_mm: 0.0 });
    items.push(Item::Stroke { path: vec![Seg2::Line { a: p(2.0, 9.0), b: p(12.0, 9.0) }], closed: false, width_mm: 0.35, pattern, layer: None });
    let mut scene = sheet(items);
    scene.groups.push(Group { object: 2, kind: ObjectKind::View, items: vec![picture(1, 1.0)] });
    Scene { fonts, clips: vec![(2, Clip::Rect { min: p(15.0, 6.0), max: p(19.0, 9.0) })], ..scene }
}

fn svg(scene: &Scene, paper: Option<PaperColour>) -> String {
    let (bytes, _) = paper_svg_on(&scene.prepare().unwrap(), paper, Lines::default(), &Provider::default(), 254.0).unwrap();
    String::from_utf8(bytes).unwrap()
}

fn png(scene: &Scene, colour: PngColour) -> Image {
    let mut out = Vec::new();
    paper_png(&scene.prepare().unwrap(), PngOptions { dpi: 254.0, colour }, &Provider::default(), &mut out).unwrap();
    read(&out)
}

/// Blue paper changes only the SVG's colours and adds its rectangle, under everything: lines, fills,
/// text, dashes and a picture cut by its clip are the same paths, and a picture's `<image>` the same
/// bytes. Without a paper, `paper_svg` is the same document.
#[test]
fn a_blue_svg_is_the_white_one_in_its_colours() {
    let scene = everything();
    let white = svg(&scene, None);
    assert_eq!(white.into_bytes(), paper_svg(&scene.prepare().unwrap(), &Provider::default(), 254.0).unwrap().0);
    let white = svg(&scene, None);
    for part in ["<image", "<clipPath", "stroke-dasharray", "<path fill=\"#000\" stroke=\"none\" d=\""] {
        assert!(white.contains(part), "{part}: {white}");
    }
    for (paper, hex) in BLUES.into_iter().zip(["#123A76", "#003153"]) {
        let (root_end, _) = white.match_indices(">\n").nth(1).unwrap();
        let rect = format!("<rect width=\"20\" height=\"10\" fill=\"{hex}\" stroke=\"none\"/>\n");
        let expected = format!("{}{rect}{}", &white[..root_end + 2], &white[root_end + 2..]).replace("#000", "#E2EEFC");
        assert_eq!(svg(&scene, Some(paper)), expected);
    }
}

/// Blue paper changes only the PNG's colours: its size and type are the RGB one's, and every pixel
/// lies between paper and ink as far as the RGB one lies between white and black, so edges blend
/// from one to the other. The line's middle is exactly the ink, the sheet's corner exactly the paper.
#[test]
fn a_blue_png_is_the_white_one_in_its_colours() {
    let scene = sheet(vec![]);
    let white = png(&scene, PngColour::Rgb);
    let edges = white.samples.iter().filter(|s| **s != 0 && **s != 255).count();
    assert!(edges > 0, "the sheet has edges inside pixels");
    for paper in BLUES {
        let blue = png(&scene, PngColour::On(paper));
        assert_eq!((blue.info.color_type, blue.info.width, blue.info.height), (white.info.color_type, white.info.width, white.info.height));
        assert_eq!(format!("{:?}", blue.info.pixel_dims), format!("{:?}", white.info.pixel_dims));
        assert_eq!(blue.at(0, 0), paper.rgb());
        assert_eq!(blue.at(100, 50), PaperColour::INK);
        for (i, (b, w)) in blue.samples.iter().zip(&white.samples).enumerate() {
            let (paper, ink) = (f64::from(paper.rgb()[i % 3]), f64::from(PaperColour::INK[i % 3]));
            let expected = paper + (ink - paper) * (1.0 - f64::from(*w) / 255.0);
            assert!((f64::from(*b) - expected).abs() <= 2.0, "sample {i}: {b}, expected {expected}");
        }
    }
}

/// A picture keeps its own colours on blue paper; what it lets through shows the paper. Lines are
/// the ink wherever a picture isn't.
#[test]
fn a_picture_keeps_its_colours_on_blue_paper() {
    let paper = PaperColour::Blueprint;
    let [r, g, b] = paper.rgb().map(f64::from);
    let solid = png(&sheet(vec![picture(1, 1.0)]), PngColour::On(paper));
    assert_eq!(solid.at(150, 25), [255, 0, 0], "red stays red");
    let half = png(&sheet(vec![picture(1, 0.5)]), PngColour::On(paper));
    let blended = [(255.0 + r) / 2.0, g / 2.0, b / 2.0];
    assert!(half.at(150, 25).iter().zip(blended).all(|(got, want)| (f64::from(*got) - want).abs() <= 1.0), "{:?}", half.at(150, 25));
    assert_eq!(half.at(0, 0), paper.rgb());
    assert_eq!(half.at(100, 50), PaperColour::INK);
}

/// A sheet with nothing on it is all paper, and white's `Rgb` is untouched by the blue rule.
#[test]
fn an_empty_sheet_is_all_paper() {
    let empty = Scene::new(p(20.0, 10.0), vec![]);
    let write = |colour| {
        let mut out = Vec::new();
        paper_png(&empty.prepare().unwrap(), PngOptions { dpi: 25.4, colour }, &NoPictures, &mut out).unwrap();
        read(&out)
    };
    assert!(write(PngColour::Rgb).samples.iter().all(|s| *s == 255));
    for paper in BLUES {
        assert!(write(PngColour::On(paper)).samples.chunks(3).all(|c| c == paper.rgb()));
    }
}

/// Each kind of mark has its role (#18989): a view's dashes by their pattern (two lengths, a hidden
/// line; more, a chain line), an annotation's words apart from its lines (feature control frames and
/// datum feature symbols too), centre marks and lines centre, the rest the ink.
#[test]
fn every_kind_of_mark_has_its_line_role() {
    use LineRole::{Centre, Hidden, Ink, Line, Text};
    let solid = Shape::Stroke { dashes: None };
    let (two, four, six) = (Shape::Stroke { dashes: Some(2) }, Shape::Stroke { dashes: Some(4) }, Shape::Stroke { dashes: Some(6) });
    for (kind, roles) in [
        (ObjectKind::View, [Ink, Hidden, Centre, Centre, Ink, Ink, Ink]),
        (ObjectKind::Dimension, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::Note, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::Balloon, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::FeatureFrame, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::DatumFeature, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::WeldAnnotation, [Line, Line, Line, Line, Line, Text, Ink]),
        (ObjectKind::ViewLabel, [Ink, Ink, Ink, Ink, Ink, Text, Ink]),
        (ObjectKind::CentreMark, [Centre, Centre, Centre, Centre, Centre, Text, Ink]),
        (ObjectKind::CentreLine, [Centre, Centre, Centre, Centre, Centre, Text, Ink]),
    ] {
        let got = [solid, two, four, six, Shape::Fill, Shape::Text, Shape::Picture].map(|shape| line_role(kind, shape));
        assert_eq!(got, roles, "{kind:?}");
    }
    for kind in [
        ObjectKind::SheetBorder,
        ObjectKind::DrawingBorder,
        ObjectKind::TitleBlock,
        ObjectKind::PartsList,
        ObjectKind::RevisionTable,
        ObjectKind::SheetImage,
        ObjectKind::RevisionTag,
        ObjectKind::Sketch,
        ObjectKind::Provenance,
        ObjectKind::PlacedSymbol,
        ObjectKind::Fill,
    ] {
        for shape in [solid, two, four, Shape::Fill, Shape::Text, Shape::Picture] {
            assert_eq!(line_role(kind, shape), Ink, "{kind:?} {shape:?}");
        }
    }
    // What each writer reads of an item is what the scene says.
    let dashed = Item::Stroke {
        path: vec![],
        closed: false,
        width_mm: 0.35,
        pattern: Some(Dashes { lengths_mm: vec![1.0, 0.5], phase_mm: 0.0 }),
        layer: None,
    };
    assert_eq!(Shape::from(&dashed), two);
}

/// A sheet with a view's visible, hidden and chain lines, and a dimension's line, arrowhead and
/// words, each its own object.
fn kinds() -> Scene {
    use solidcraft_sketch::{TextStyle, paper_text};
    let line = |y: f64, lengths_mm: Option<Vec<f64>>| Item::Stroke {
        path: vec![Seg2::Line { a: p(2.0, y), b: p(18.0, y) }],
        closed: false,
        width_mm: 0.5,
        pattern: lengths_mm.map(|lengths_mm| Dashes { lengths_mm, phase_mm: 0.0 }),
        layer: None,
    };
    let view = vec![line(9.0, None), line(8.0, Some(vec![1.0, 0.5])), line(7.0, Some(vec![3.0, 0.5, 0.5, 0.5]))];
    let (runs, fonts) = paper_text("25", None, "", p(3.0, 4.0), 1.5, 0.0, &TextStyle::default()).unwrap().unwrap();
    let head = Loop2::polygon(&[p(2.0, 2.0), p(3.0, 2.5), p(3.0, 1.5)]);
    let mut dimension = vec![line(2.0, None), Item::Fill { region: Region2 { outer: head, holes: vec![] } }];
    dimension.extend(runs.into_iter().map(Item::Text));
    let groups = vec![Group { object: 1, kind: ObjectKind::View, items: view }, Group { object: 2, kind: ObjectKind::Dimension, items: dimension }];
    Scene { fonts, ..Scene::new(p(20.0, 10.0), groups) }
}

fn upper([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// On white paper each kind of line is drawn in its colour (#18989), and the words of a
/// dimension in theirs, when asked for; `Lines::Black`, a writer's default, is the one black ink
/// of before, with no other colour (#18991).
#[test]
fn a_white_svg_draws_each_kind_of_line_in_its_colour() {
    let scene = kinds();
    let on = |lines| String::from_utf8(paper_svg_on(&scene.prepare().unwrap(), None, lines, &Provider::default(), 254.0).unwrap().0).unwrap();
    let kinds = on(Lines::Kinds(SheetLines::LIGHT));
    let c = SheetLines::LIGHT;
    let paths: Vec<&str> = kinds.lines().filter(|l| l.starts_with("<path")).collect();
    assert_eq!(paths.len(), 6, "{kinds}");
    assert!(!paths[0].contains("stroke=\"#"), "a visible line keeps the root's black: {}", paths[0]);
    assert!(paths[1].contains(&format!("stroke=\"{}\"", upper(c.hidden))), "{}", paths[1]);
    assert!(paths[2].contains(&format!("stroke=\"{}\"", upper(c.centre))), "{}", paths[2]);
    assert!(paths[3].contains(&format!("stroke=\"{}\"", upper(c.line))), "{}", paths[3]);
    assert!(paths[4].contains(&format!("fill=\"{}\"", upper(c.line))), "the arrowhead: {}", paths[4]);
    assert!(paths[5].contains(&format!("fill=\"{}\"", upper(c.text))), "the words: {}", paths[5]);
    let black = on(Lines::Black);
    assert_eq!(on(Lines::default()), black, "a writer's lines are black unless kinds are asked for");
    for colour in c.all() {
        assert!(!black.contains(&upper(colour)), "{black}");
    }
    assert_eq!(black.matches("fill=\"#000\"").count(), 2);
}

/// A person's own colours (Preferences › Design › Drawings) are written in place of SolidCraft's,
/// each for its own kind only.
#[test]
fn a_white_svg_draws_a_chosen_colour_for_its_kind() {
    let scene = kinds();
    let mine = [0x12, 0x34, 0x56];
    let chosen = SheetLines::LIGHT.with([Some(mine), None, None, None]);
    let svg = String::from_utf8(paper_svg_on(&scene.prepare().unwrap(), None, Lines::Kinds(chosen), &Provider::default(), 254.0).unwrap().0).unwrap();
    let paths: Vec<&str> = svg.lines().filter(|l| l.starts_with("<path")).collect();
    assert!(paths[1].contains(&format!("stroke=\"{}\"", upper(mine))), "the hidden line: {}", paths[1]);
    assert!(!svg.contains(&upper(SheetLines::LIGHT.hidden)), "{svg}");
    assert!(paths[2].contains(&format!("stroke=\"{}\"", upper(SheetLines::LIGHT.centre))), "the centre line keeps ours: {}", paths[2]);
}

/// A blue paper is one ink whatever the lines ask: everything in white, as a real blueprint.
#[test]
fn a_blue_export_is_one_ink_whatever_the_lines() {
    let scene = kinds();
    for paper in BLUES {
        let on = |lines| paper_svg_on(&scene.prepare().unwrap(), Some(paper), lines, &Provider::default(), 254.0).unwrap().0;
        assert_eq!(on(Lines::Kinds(SheetLines::LIGHT)), on(Lines::Black));
        let png = |lines| {
            let mut out = Vec::new();
            paper_png_with(&scene.prepare().unwrap(), PngOptions { dpi: 254.0, colour: PngColour::On(paper) }, lines, &Provider::default(), &mut out)
                .unwrap();
            out
        };
        assert_eq!(png(Lines::Kinds(SheetLines::LIGHT)), png(Lines::Black));
    }
}

/// A grey or black-and-white PNG can't hold a colour: it is one ink. An RGB one draws the hidden
/// line in its colour, where the black one has black.
#[test]
fn a_png_colours_its_lines_only_when_it_holds_colour() {
    let scene = kinds();
    let write = |colour, lines| {
        let mut out = Vec::new();
        paper_png_with(&scene.prepare().unwrap(), PngOptions { dpi: 254.0, colour }, lines, &Provider::default(), &mut out).unwrap();
        out
    };
    for colour in [PngColour::Grey, PngColour::BlackWhite] {
        assert_eq!(write(colour, Lines::Kinds(SheetLines::LIGHT)), write(colour, Lines::Black), "{colour:?}");
    }
    let (kinds, black) = (read(&write(PngColour::Rgb, Lines::Kinds(SheetLines::LIGHT))), read(&write(PngColour::Rgb, Lines::Black)));
    // The first dash of the hidden line at y = 8 mm (row 20), x = 2.5 mm (column 25).
    assert_eq!(kinds.at(25, 20), SheetLines::LIGHT.hidden);
    assert_eq!(black.at(25, 20), [0, 0, 0]);
}
