//! Colour the text buffer directly, including half-typed expressions. This is
//! deliberately independent of the model parser and never evaluates the input.
use egui::{
    Color32, FontId,
    text::{LayoutJob, TextFormat},
};
use solidcraft_theme::{Tokens, contrast_ratio};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Code,
    Tag,
    Template,
}

/// Keep each theme hue as far as the current field surface permits.
fn legible(ink: Color32, background: Color32, text: Color32) -> Color32 {
    let target = if contrast_ratio(text, background) >= 4.5 {
        text
    } else if contrast_ratio(Color32::BLACK, background) > contrast_ratio(Color32::WHITE, background) {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    (0..=16).map(|n| ink.lerp_to_gamma(target, n as f32 / 16.)).find(|&c| contrast_ratio(c, background) >= 4.5).unwrap_or(target)
}

fn keyword(s: &str) -> bool {
    matches!(
        s,
        "abstract"
            | "accessor"
            | "as"
            | "assert"
            | "asserts"
            | "async"
            | "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "declare"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "from"
            | "function"
            | "get"
            | "global"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "infer"
            | "instanceof"
            | "interface"
            | "is"
            | "keyof"
            | "let"
            | "module"
            | "namespace"
            | "new"
            | "null"
            | "of"
            | "out"
            | "override"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "readonly"
            | "require"
            | "return"
            | "satisfies"
            | "set"
            | "static"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "undefined"
            | "unique"
            | "using"
            | "var"
            | "while"
            | "with"
            | "yield"
    )
}

fn name_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '$')
}

fn number(s: &str) -> usize {
    let mut pos = 0;
    let bytes = s.as_bytes();
    if s.starts_with('0') && matches!(bytes.get(1), Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O')) {
        pos = 2;
        while bytes.get(pos).is_some_and(|b| b.is_ascii_hexdigit() || *b == b'_') {
            pos += 1;
        }
    } else {
        let digits = |pos: &mut usize| {
            while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit() || *b == b'_') {
                *pos += 1;
            }
        };
        digits(&mut pos);
        if bytes.get(pos) == Some(&b'.') {
            pos += 1;
            digits(&mut pos);
        }
        if matches!(bytes.get(pos), Some(b'e' | b'E')) {
            pos += 1;
            if matches!(bytes.get(pos), Some(b'-' | b'+')) {
                pos += 1;
            }
            digits(&mut pos);
        }
    }
    pos + usize::from(bytes.get(pos) == Some(&b'n'))
}

pub(super) fn highlight(source: &str, font: &FontId, wrap: f32, t: &Tokens) -> LayoutJob {
    let ink = |color| legible(color, t.input_fill(), t.text);
    let (plain, comment, operator) = (ink(t.text), ink(t.text_dim), ink(t.form_ink));
    // The frameless editor sits directly on the panel. Use its theme's cyan
    // ink for names, including member access and expressions nested in JSX.
    let identifier = legible(t.sheet_ink, t.panel, t.text);
    let (key, tag, attribute) = (ink(t.accent), ink(t.sketch_ink), ink(t.surface_ink));
    let (literal, numeric, ty) = (ink(t.agent_ok), ink(t.warning), ink(t.form_tab_ink));
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut mode = Mode::Code;
    let mut braces = Vec::new();
    let mut tag_name = false;
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let tail = &rest[c.len_utf8()..];
        let (len, color) = if mode == Mode::Template && rest.starts_with("${") {
            braces.push(mode);
            mode = Mode::Code;
            (2, operator)
        } else if mode == Mode::Template || matches!(c, '\'' | '"' | '`') {
            let continued = mode == Mode::Template;
            let quote = if continued { '`' } else { c };
            let mut len = if continued { 0 } else { 1 };
            let mut chars = rest[len..].chars();
            while let Some(next) = chars.next() {
                if quote == '`' && next == '$' && chars.as_str().starts_with('{') {
                    mode = Mode::Template;
                    break;
                }
                if quote != '`' && matches!(next, '\r' | '\n') {
                    break;
                }
                len += next.len_utf8();
                if next == quote {
                    if continued {
                        mode = Mode::Code;
                    }
                    break;
                }
                if next == '\\' {
                    len += chars.next().map_or(0, char::len_utf8);
                }
            }
            (len, literal)
        } else if rest.starts_with("//") {
            (rest.find(['\n', '\r']).unwrap_or(rest.len()), comment)
        } else if let Some(body) = rest.strip_prefix("/*") {
            (body.find("*/").map_or(rest.len(), |i| i + 4), comment)
        } else if c == '<' && tail.strip_prefix('/').unwrap_or(tail).chars().next().is_some_and(name_start) {
            mode = Mode::Tag;
            tag_name = true;
            (1 + usize::from(tail.starts_with('/')), operator)
        } else if c == '{' {
            braces.push(mode);
            mode = Mode::Code;
            (1, operator)
        } else if c == '}' {
            mode = braces.pop().unwrap_or(Mode::Code);
            (1, operator)
        } else if c == '>' && mode == Mode::Tag {
            mode = Mode::Code;
            (1, operator)
        } else if name_start(c) {
            let end =
                rest.find(|ch: char| !(name_start(ch) || ch.is_numeric() || mode == Mode::Tag && matches!(ch, '-' | ':'))).unwrap_or(rest.len());
            let word = &rest[..end];
            let color = if mode == Mode::Tag {
                if std::mem::take(&mut tag_name) { tag } else { attribute }
            } else if source[..source.len() - rest.len()].ends_with('.') {
                identifier
            } else if keyword(word) {
                key
            } else if c.is_uppercase()
                || matches!(
                    word,
                    "string" | "number" | "boolean" | "unknown" | "never" | "void" | "any" | "bigint" | "symbol" | "object" | "intrinsic"
                )
            {
                ty
            } else {
                identifier
            };
            (end, color)
        } else if c.is_ascii_digit() || c == '.' && tail.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            (number(rest), numeric)
        } else if c.is_whitespace() {
            (rest.find(|ch: char| !ch.is_whitespace()).unwrap_or(rest.len()), plain)
        } else {
            (c.len_utf8(), operator)
        };
        let (piece, next) = rest.split_at(len);
        job.append(piece, 0., TextFormat { font_id: font.clone(), color, ..Default::default() });
        rest = next;
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(s: &str, t: &Tokens) -> LayoutJob {
        let job = highlight(s, &FontId::monospace(t.font_label), 350., t);
        assert_eq!(job.text, s);
        let mut offset = 0;
        for part in &job.sections {
            assert_eq!(part.byte_range.start.0, offset);
            assert!(!part.byte_range.is_empty());
            assert!(contrast_ratio(part.format.color, t.input_fill()) >= 4.5);
            offset = part.byte_range.end.0;
        }
        assert_eq!(offset, s.len());
        job
    }

    #[test]
    fn preserves_every_utf8_prefix_including_incomplete_literals_and_templates() {
        let s = r#"/* α
comment */ const title = "a\"b"; // 🐾
const label = `π ${pitch + 1} mm`;
export default <Plate name='π' d={{ value: 4.2e-3 }}><hole id="ø"/></Plate>"#;
        for (end, _) in s.char_indices().chain(std::iter::once((s.len(), ' '))) {
            layout(&s[..end], &Tokens::light());
        }
        layout("const θ = '💡\\\r\nx'\r\n/* unfinished", &Tokens::dark());
    }

    #[test]
    fn live_theme_change_keeps_the_selected_range_and_updates_the_painted_keyword() {
        use crate::test_support::{context, raw_frame, text_shapes};
        let ctx = context();
        let id = egui::Id::unique("source-editor-test");
        let mut text = "const π = 1".to_string();
        let draw = |t: Tokens, events: Vec<egui::Event>, text: &mut String| {
            let _scope = solidcraft_theme::scoped_panel_tokens(t);
            let output = raw_frame(&ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                super::super::source_field(ui, id, text, &[]);
            });
            let painted = text_shapes(&output).find(|shape| shape.galley.text() == text).expect("editable source");
            painted.galley.job.sections[0].format.color
        };
        let light = draw(Tokens::light(), vec![], &mut text);
        ctx.memory_mut(|memory| memory.request_focus(id));
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(6), egui::text::CCursor::new(7))));
        egui::TextEdit::store_state(&ctx, id, state);
        let dark = draw(Tokens::dark(), vec![], &mut text);
        assert_ne!(light, dark);
        assert_eq!(text, "const π = 1");
        let mut custom = Tokens::dark();
        custom.accent = custom.agent_ok;
        let switched = draw(custom, vec![egui::Event::Text("pitch".into())], &mut text);
        assert_ne!(dark, switched);
        assert_eq!(text, "const pitch = 1");
    }

    #[test]
    fn contextual_words_distinguish_types_and_member_access() {
        let t = Tokens::light();
        for word in ["abstract", "namespace", "module", "override", "using", "debugger", "get", "set", "assert", "asserts", "is", "unique"] {
            assert_eq!(layout(word, &t).sections[0].format.color, legible(t.accent, t.input_fill(), t.text), "{word}");
            let member = format!("part.{word}");
            assert_eq!(layout(&member, &t).sections.last().unwrap().format.color, legible(t.sheet_ink, t.panel, t.text));
        }
        for word in ["object", "symbol", "bigint", "unknown", "boolean", "Frame"] {
            assert_eq!(layout(word, &t).sections[0].format.color, legible(t.form_tab_ink, t.input_fill(), t.text));
        }
    }

    #[test]
    fn parameter_names_keep_their_ink_from_declaration_to_jsx() {
        let source = r#"export const params = defineParams({ thickness: {}, pitch: {}, cols: {} });
const result = model(params, ({ thickness, pitch, cols }) => (
    <pattern height={thickness} count={cols} dx={pitch} step2={[0,pitch,0]} />
));"#;
        for t in [Tokens::dark(), Tokens::light()] {
            let color = legible(t.sheet_ink, t.panel, t.text);
            assert!(contrast_ratio(color, t.panel) >= 4.5);
            let job = layout(source, &t);
            let mut names = 0;
            for part in &job.sections {
                let word = &source[part.byte_range.start.0..part.byte_range.end.0];
                match word {
                    "params" | "thickness" | "pitch" | "cols" => {
                        names += 1;
                        assert_eq!(part.format.color, color, "{word}");
                    }
                    "{" | "}" | "[" | "]" | "," | "=" | "const" | "count" | "0" | "pattern" => {
                        assert_ne!(part.format.color, color, "{word}");
                    }
                    _ => {}
                }
            }
            assert_eq!(names, 12);
            let mut custom = t;
            custom.sheet_ink = t.render_ink;
            let updated = layout("pitch", &custom);
            assert_ne!(updated.sections[0].format.color, color);
            custom.sheet_ink = t.panel;
            let low_contrast = layout("pitch", &custom);
            assert!(contrast_ratio(low_contrast.sections[0].format.color, t.panel) >= 4.5);
        }
    }

    #[test]
    fn changes_with_theme_and_preserves_roles_across_jsx_expressions() {
        let source = "const pitch: number = 3;\n// α\n<part id=\"p\" x={pitch + 0.5} visible></part>";
        for t in [Tokens::light(), Tokens::dark()] {
            let job = layout(source, &t);
            let colors = |word: &str| {
                job.sections
                    .iter()
                    .filter(|part| source[part.byte_range.start.0..part.byte_range.end.0].contains(word))
                    .map(|part| part.format.color)
                    .collect::<Vec<_>>()
            };
            let ink = |c| legible(c, t.input_fill(), t.text);
            for (word, c) in [
                ("const", t.accent),
                ("pitch", t.sheet_ink),
                ("number", t.form_tab_ink),
                ("// α", t.text_dim),
                ("id", t.surface_ink),
                ("visible", t.surface_ink),
                ("\"p\"", t.agent_ok),
                ("+", t.form_ink),
                ("0.5", t.warning),
            ] {
                assert_eq!(colors(word).first(), Some(&ink(c)), "{word}");
            }
            assert_eq!(colors("part"), vec![ink(t.sketch_ink); 2]);
            let mut custom = t;
            custom.accent = t.agent_ok;
            let changed = layout(source, &custom);
            assert_ne!(job.sections[0].format.color, changed.sections[0].format.color);
            assert_eq!(job.text, changed.text);
        }
    }
}
