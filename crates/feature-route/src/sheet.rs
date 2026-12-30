//! A drawing sheet of plain strokes and text at true size, written as SVG or PDF.

use cad_geom::label_place::polar;
use cad_values::Vec2;
use std::fmt::Write as _;

use crate::harness::HarnessError;

/// The capital height of Helvetica as a share of its size.
const CAP_HEIGHT: f64 = 0.718;
/// The longest side of a PDF page all viewers show at its size (mm): 14,400 points.
const MAX_PDF_SIDE_MM: f64 = 5080.0;

/// The advance widths of Helvetica from the space to `~`, in thousandths of its size.
const WIDTHS: &[u16] = &[
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584,
    584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667,
    611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500,
    722, 500, 500, 500, 334, 260, 334, 584,
];

/// The width of `text` in capitals `height` high (mm), as Helvetica sets it.
pub fn text_width(text: &str, height: f64) -> f64 {
    let advance = |c: char| (c as usize).checked_sub(32).and_then(|i| WIDTHS.get(i)).map_or(800, |w| u32::from(*w));
    f64::from(text.chars().map(advance).sum::<u32>()) * 1e-3 * height / CAP_HEIGHT
}

/// Something drawn, in mm from the lower left corner of the sheet, Y up.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// A line through points.
    Stroke {
        /// The points.
        points: Vec<Vec2>,
        /// Its width.
        width: f64,
        /// The lengths of its dashes and gaps; empty for a solid line.
        dash: &'static [f64],
    },
    /// A line of text.
    Text {
        /// The left end of its baseline.
        at: Vec2,
        /// The height of its capitals.
        height: f64,
        /// Whether it is bold.
        bold: bool,
        /// The text.
        text: String,
    },
}

/// A drawing sheet at true size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// Its title, for the file's metadata.
    pub title: String,
    /// Its width (mm).
    pub width_mm: f64,
    /// Its height (mm).
    pub height_mm: f64,
    /// What is drawn on it.
    pub marks: Vec<Mark>,
}

impl Sheet {
    /// Draws a line through points.
    pub fn stroke(&mut self, points: Vec<Vec2>, width: f64, dash: &'static [f64]) {
        self.marks.push(Mark::Stroke { points, width, dash });
    }

    /// Draws the box from `corner`, `size` to its right and up.
    pub fn rectangle(&mut self, corner: Vec2, size: Vec2, width: f64) {
        let (across, up) = (Vec2::new(size.x, 0.0), Vec2::new(0.0, size.y));
        self.stroke(vec![corner, corner + across, corner + size, corner + up, corner], width, &[]);
    }

    /// Draws a circle.
    pub fn circle(&mut self, center: Vec2, radius: f64, width: f64) {
        let around = (0..=48).map(|i| center + polar(f64::from(i) * std::f64::consts::TAU / 48.0, radius));
        self.stroke(around.collect(), width, &[]);
    }

    /// Writes a line of text from the left end of its baseline. What no file can hold, such as a
    /// line break, becomes a space.
    pub fn text(&mut self, at: Vec2, height: f64, bold: bool, text: &str) {
        self.marks.push(Mark::Text { at, height, bold, text: printable(text) });
    }

    /// Writes a line of text no wider than `room`: smaller where it has to be, and cut off with
    /// `…` where that would make it too small to read.
    pub fn text_within(&mut self, at: Vec2, height: f64, bold: bool, text: &str, room: f64) {
        // Bold letters are wider.
        let room = if bold { room / 1.1 } else { room };
        let height = height * (room / text_width(text, height).max(1e-9)).clamp(0.6, 1.0);
        if text_width(text, height) <= room + 1e-9 {
            return self.text(at, height, bold, text);
        }
        let mut kept = text.to_owned();
        while kept.pop().is_some() && text_width(&kept, height) + text_width("…", height) > room {}
        kept.push('…');
        self.text(at, height, bold, &kept);
    }

    /// The sheet as an SVG file in mm.
    pub fn to_svg(&self) -> String {
        let (w, h) = (number(self.width_mm), number(self.height_mm));
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n<title>{}</title>\n\
             <rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>\n\
             <g fill=\"none\" stroke=\"#000\" stroke-linecap=\"round\" stroke-linejoin=\"round\" font-family=\"Helvetica, Arial, sans-serif\">\n",
            escape_markup(&printable(&self.title))
        );
        let place = |p: Vec2| (number(p.x), number(self.height_mm - p.y));
        for mark in &self.marks {
            match mark {
                Mark::Stroke { points, width, dash } => {
                    let points: Vec<String> = points.iter().map(|p| place(*p)).map(|(x, y)| format!("{x},{y}")).collect();
                    let _ = write!(out, "<polyline points=\"{}\" stroke-width=\"{}\"", points.join(" "), number(*width));
                    if !dash.is_empty() {
                        let _ = write!(out, " stroke-dasharray=\"{}\" stroke-linecap=\"butt\"", numbers(dash));
                    }
                    out.push_str("/>\n");
                }
                Mark::Text { at, height, bold, text } => {
                    let ((x, y), size) = (place(*at), number(height / CAP_HEIGHT));
                    let weight = if *bold { " font-weight=\"bold\"" } else { "" };
                    let text = escape_markup(text);
                    let _ = writeln!(out, "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\"{weight} fill=\"#000\" stroke=\"none\">{text}</text>");
                }
            }
        }
        out.push_str("</g>\n</svg>\n");
        out
    }

    /// The sheet as a PDF file of one page. Its fonts have the Western European letters only;
    /// others become `?`.
    ///
    /// # Errors
    ///
    /// A sheet larger than a page may be: viewers would show it at another size.
    pub fn to_pdf(&self) -> Result<Vec<u8>, HarnessError> {
        /// Points to a millimetre.
        const POINTS: f64 = 72.0 / 25.4;
        let fits = |side: f64| side > 0.0 && side <= MAX_PDF_SIDE_MM;
        if !fits(self.width_mm) || !fits(self.height_mm) {
            let reason =
                format!("a {:.0} × {:.0} mm sheet is not a PDF page, which has sides of up to {MAX_PDF_SIDE_MM} mm", self.width_mm, self.height_mm);
            return Err(HarnessError::new("write a PDF", reason));
        }
        let mut page: Vec<u8> = format!("{POINTS:.8} 0 0 {POINTS:.8} 0 0 cm 1 J 1 j\n").into_bytes();
        for mark in &self.marks {
            match mark {
                Mark::Stroke { points, width, dash } => {
                    let cap = i32::from(dash.is_empty());
                    let mut line = format!("{} w {cap} J [{}] 0 d", number(*width), numbers(dash));
                    for (i, p) in points.iter().enumerate() {
                        let _ = write!(line, " {} {} {}", number(p.x), number(p.y), if i == 0 { "m" } else { "l" });
                    }
                    page.extend_from_slice(line.as_bytes());
                    page.extend_from_slice(b" S\n");
                }
                Mark::Text { at, height, bold, text } => {
                    let font = if *bold { "F2" } else { "F1" };
                    let start = format!("BT /{font} {} Tf {} {} Td ", number(height / CAP_HEIGHT), number(at.x), number(at.y));
                    page.extend_from_slice(start.as_bytes());
                    page.extend_from_slice(&pdf_string(text));
                    page.extend_from_slice(b" Tj ET\n");
                }
            }
        }
        let font = |name: &str| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>").into_bytes();
        let media = format!("[0 0 {} {}]", number(self.width_mm * POINTS), number(self.height_mm * POINTS));
        let mut stream = format!("<< /Length {} >>\nstream\n", page.len()).into_bytes();
        stream.extend_from_slice(&page);
        stream.extend_from_slice(b"\nendstream");
        let mut info = b"<< /Title ".to_vec();
        info.extend_from_slice(&pdf_string(&self.title));
        info.extend_from_slice(b" >>");
        let objects = [
            // A viewer would otherwise offer to shrink the page to the printer's margins.
            b"<< /Type /Catalog /Pages 2 0 R /ViewerPreferences << /PrintScaling /None >> >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox {media} /Contents 4 0 R /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> >>")
                .into_bytes(),
            stream,
            font("Helvetica"),
            font("Helvetica-Bold"),
            info,
        ];
        let mut out = b"%PDF-1.6\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut index = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for (i, object) in objects.iter().enumerate() {
            let _ = writeln!(index, "{:010} 00000 n ", out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(object);
            out.extend_from_slice(b"\nendobj\n");
        }
        let start = out.len();
        let _ = write!(index, "trailer\n<< /Size {} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
        out.extend_from_slice(index.as_bytes());
        Ok(out)
    }
}

/// A number to a thousandth, without the zeros it can do without.
fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    match text.trim_end_matches('0').trim_end_matches('.') {
        "-0" => "0".into(),
        short => short.into(),
    }
}

fn numbers(values: &[f64]) -> String {
    values.iter().map(|v| number(*v)).collect::<Vec<_>>().join(" ")
}

/// Text for XML or HTML, in an element or a quoted attribute.
pub(crate) fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// A PDF string in the Windows Latin-1 encoding.
fn pdf_string(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in text.chars() {
        let byte = match c {
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32 as u8,
            '€' => 0x80,
            '…' => 0x85,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '™' => 0x99,
            c if c.is_control() => b' ',
            _ => b'?',
        };
        if matches!(byte, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out.push(b')');
    out
}

/// Text with a space for each character no XML file can hold.
fn printable(text: &str) -> String {
    text.chars().map(|c| if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') { ' ' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> Sheet {
        let mut sheet = Sheet { title: "A <b>".into(), width_mm: 420.0, height_mm: 297.0, marks: vec![] };
        sheet.stroke(vec![Vec2::new(10.0, 10.0), Vec2::new(110.0, 10.0)], 0.5, &[3.0, 2.0]);
        sheet.text(Vec2::new(10.0, 20.0), 2.5, true, "Ø4 (a\\b) <&>\n漢");
        sheet
    }

    #[test]
    fn an_svg_is_in_millimetres_with_its_text_escaped() {
        let svg = sheet().to_svg();
        assert!(svg.contains("width=\"420mm\" height=\"297mm\" viewBox=\"0 0 420 297\""));
        assert!(svg.contains("points=\"10,287 110,287\" stroke-width=\"0.5\" stroke-dasharray=\"3 2\""));
        assert!(svg.contains(">Ø4 (a\\b) &lt;&amp;&gt; 漢</text>") && svg.contains("<title>A &lt;b&gt;</title>"));
        assert!(Sheet { title: "A\u{1}B".into(), ..sheet() }.to_svg().contains("<title>A B</title>"));
    }

    #[test]
    fn a_pdf_finds_its_objects_and_its_size() {
        let pdf = sheet().to_pdf().unwrap();
        let find = |what: &[u8]| pdf.windows(what.len()).position(|w| w == what);
        assert!(find(b"/MediaBox [0 0 1190.551 841.89]").is_some());
        assert!(find(b"(\xd84 \\(a\\\\b\\) <&> ?) Tj").is_some());
        // The index names where each object starts, and the file's end where the index does.
        let index = find(b"xref\n").unwrap();
        assert!(find(format!("startxref\n{index}\n").as_bytes()).is_some());
        let entries = String::from_utf8(pdf[index..].to_vec()).unwrap();
        for (i, line) in entries.lines().skip(3).take(7).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()));
        }
        // The stream is as long as it says.
        let start = find(b"stream\n").unwrap() + 7;
        let length = find(b"\nendstream").unwrap() - start;
        assert!(find(format!("/Length {length} >>").as_bytes()).is_some());
        assert!(Sheet { width_mm: 6000.0, ..sheet() }.to_pdf().is_err());
    }

    #[test]
    fn text_is_fitted_to_its_room() {
        let mut sheet = Sheet::default();
        for room in [100.0, 18.0, 6.0] {
            sheet.text_within(Vec2::ZERO, 2.0, false, "MOLEX-43025", room);
        }
        let written: Vec<_> = sheet
            .marks
            .iter()
            .map(|m| match m {
                Mark::Text { height, text, .. } => (*height, text.as_str(), text_width(text, *height)),
                Mark::Stroke { .. } => panic!(),
            })
            .collect();
        assert_eq!((written[0].0, written[0].1), (2.0, "MOLEX-43025"));
        assert!(written[1].0 < 2.0 && written[1].1 == "MOLEX-43025" && written[1].2 <= 18.001, "{written:?}");
        assert!(written[2].1.ends_with('…') && written[2].2 <= 6.001, "{written:?}");
    }
}
