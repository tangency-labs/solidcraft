//! A small Markdown reader for assistant replies: paragraphs, headings, lists, quotes, fenced
//! code, rules, and bold, italic, code, link and picture spans. Tables are kept as preformatted text.
//!
//! It takes untrusted text and never fails: anything it does not understand stays text, and the
//! amount of work and output is bounded.

/// Longest input parsed; the rest is ignored.
pub const MAX_INPUT: usize = 256 * 1024;
/// Most blocks produced.
pub const MAX_BLOCKS: usize = 4000;
/// Longest link target kept.
const MAX_URL: usize = 2048;
/// Most columns drawn as a table; a wider one stays preformatted.
const MAX_COLUMNS: usize = 16;
/// Most rows a table may have besides its header; a longer one stays preformatted.
const MAX_TABLE_ROWS: usize = 200;
/// Most cells (header included) a table may have; the view lays out every one on every frame.
const MAX_TABLE_CELLS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
    /// A link with an `http` or `https` target; any other target is shown as its label only.
    Link {
        label: String,
        url: String,
    },
    /// A picture file on this computer, by its absolute path; a picture on the web is a link.
    Image {
        alt: String,
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Span>),
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Code {
        lang: String,
        text: String,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Span>>,
    },
    Quote(Vec<Span>),
    /// A `|` table: its header cells, its rows (each as wide as the header), and its Markdown as
    /// written, which is what copying takes.
    Table {
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
        source: String,
    },
    /// Preformatted text (a `|` table that is not well formed).
    Pre(String),
    Rule,
}

/// Parse `src` into blocks.
pub fn parse(src: &str) -> Vec<Block> {
    let src = cut(src, MAX_INPUT);
    let lines: Vec<&str> = src.lines().collect();
    let mut out: Vec<Block> = Vec::new();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    macro_rules! flush {
        () => {
            if !para.is_empty() {
                out.push(Block::Paragraph(spans(&para.join(" "))));
                para.clear();
            }
        };
    }
    while i < lines.len() && out.len() < MAX_BLOCKS {
        let line = lines[i];
        let t = line.trim_start();
        if let Some(fence) = fence_of(t) {
            flush!();
            let lang = t[fence.len()..].trim().to_string();
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with(&fence) {
                body.push(lines[i]);
                i += 1;
            }
            i += 1;
            out.push(Block::Code { lang, text: body.join("\n") });
            continue;
        }
        if t.is_empty() {
            flush!();
            i += 1;
            continue;
        }
        if is_rule(t) {
            flush!();
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if let Some((level, rest)) = heading(t) {
            flush!();
            out.push(Block::Heading { level, spans: spans(rest) });
            i += 1;
            continue;
        }
        if t.starts_with('|') {
            flush!();
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(lines[i].trim_end());
                i += 1;
            }
            out.push(table(&rows).unwrap_or_else(|| Block::Pre(rows.join("\n"))));
            continue;
        }
        if let Some(rest) = t.strip_prefix('>') {
            flush!();
            let mut q = vec![rest.trim()];
            i += 1;
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                q.push(lines[i].trim_start()[1..].trim());
                i += 1;
            }
            out.push(Block::Quote(spans(&q.join(" "))));
            continue;
        }
        if let Some((ordered, n, rest)) = list_item(t) {
            flush!();
            let mut items = vec![spans(rest)];
            i += 1;
            while i < lines.len() {
                let l = lines[i].trim_start();
                match list_item(l) {
                    Some((o, _, r)) if o == ordered => {
                        items.push(spans(r));
                        i += 1;
                    }
                    // A wrapped line of the previous item.
                    None if !l.is_empty() && lines[i].starts_with(' ') && fence_of(l).is_none() && !l.starts_with('|') => {
                        if let Some(last) = items.last_mut() {
                            last.push(Span::Text(" ".into()));
                            last.extend(spans(l));
                        }
                        i += 1;
                    }
                    _ => break,
                }
                if items.len() >= MAX_BLOCKS {
                    break;
                }
            }
            out.push(Block::List { ordered, start: n, items });
            continue;
        }
        para.push(t);
        i += 1;
    }
    flush!();
    out
}

/// The lines of a `|` table as a [`Block::Table`]; `None` when the second line is not the
/// `|---|---|` line under the header, the columns do not count 1 to [`MAX_COLUMNS`], or the table
/// has more than [`MAX_TABLE_ROWS`] rows or [`MAX_TABLE_CELLS`] cells.
fn table(lines: &[&str]) -> Option<Block> {
    let header = cells(lines.first()?);
    let columns = header.len();
    let rule = cells(lines.get(1)?);
    if !(1..=MAX_COLUMNS).contains(&columns) || rule.len() != columns || !rule.iter().all(|c| is_rule_cell(c)) {
        return None;
    }
    // The view lays out every cell on every frame, so a big table stays text (#16256).
    if lines.len() - 2 > MAX_TABLE_ROWS || columns * (lines.len() - 1) > MAX_TABLE_CELLS {
        return None;
    }
    let row = |line: &&str| {
        let mut row: Vec<Vec<Span>> = cells(line).iter().map(|c| spans(c)).collect();
        row.resize(columns, Vec::new());
        row
    };
    Some(Block::Table { header: header.iter().map(|c| spans(c)).collect(), rows: lines[2..].iter().map(row).collect(), source: lines.join("\n") })
}

/// The cells of a table row, without the outer `|`; `\|` is a `|` inside a cell.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let (mut out, mut cell) = (Vec::new(), String::new());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cell.push('|');
            }
            '|' => out.push(std::mem::take(&mut cell).trim().to_string()),
            _ => cell.push(c),
        }
    }
    // The text after the last `|` is a cell only if there is any.
    if !cell.trim().is_empty() {
        out.push(cell.trim().to_string());
    }
    out
}

/// A cell of the `|---|:--:|` line: dashes, with a `:` at either end for alignment.
fn is_rule_cell(c: &str) -> bool {
    let dashes = c.trim_start_matches(':').trim_end_matches(':');
    !dashes.is_empty() && dashes.chars().all(|d| d == '-')
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut e = max;
    while e > 0 && !s.is_char_boundary(e) {
        e -= 1;
    }
    &s[..e]
}

fn fence_of(t: &str) -> Option<String> {
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| c.to_string().repeat(n))
}

fn is_rule(t: &str) -> bool {
    let s: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    s.len() >= 3 && (s.chars().all(|c| c == '-') || s.chars().all(|c| c == '*') || s.chars().all(|c| c == '_'))
}

fn heading(t: &str) -> Option<(u8, &str)> {
    let n = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&n) && t[n..].starts_with(' ') { Some((n as u8, t[n..].trim())) } else { None }
}

fn list_item(t: &str) -> Option<(bool, u64, &str)> {
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some((false, 1, r.trim()));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, t[..digits].parse().unwrap_or(1), r.trim()));
        }
    }
    None
}

/// Inline spans of `s`.
pub fn spans(s: &str) -> Vec<Span> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<Span> = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    fn flush(out: &mut Vec<Span>, text: &mut String) {
        if !text.is_empty() {
            out.push(Span::Text(std::mem::take(text)));
        }
    }
    while i < c.len() {
        let rest = &c[i..];
        // Inline code.
        if c[i] == '`' {
            let n = rest.iter().take_while(|x| **x == '`').count();
            if let Some(end) = find_run(&c, i + n, '`', n) {
                flush(&mut out, &mut text);
                out.push(Span::Code(c[i + n..end].iter().collect::<String>().trim().to_string()));
                i = end + n;
                continue;
            }
        }
        // Bold.
        if (rest.starts_with(&['*', '*']) || rest.starts_with(&['_', '_'])) && rest.len() > 4 {
            let d = c[i];
            if let Some(end) = find_pair(&c, i + 2, d)
                && end > i + 2
            {
                flush(&mut out, &mut text);
                out.push(Span::Bold(c[i + 2..end].iter().collect()));
                i = end + 2;
                continue;
            }
        }
        // Italic (not inside words for `_`, so snake_case stays text).
        if (c[i] == '*' || (c[i] == '_' && (i == 0 || !c[i - 1].is_alphanumeric()))) && rest.len() > 2 && !rest[1].is_whitespace() {
            let d = c[i];
            let closes = |j: &usize| c[*j] == d && !c[*j - 1].is_whitespace() && (d == '*' || c.get(*j + 1).is_none_or(|n| !n.is_alphanumeric()));
            if let Some(end) = (i + 1..c.len()).find(closes)
                && end > i + 1
            {
                flush(&mut out, &mut text);
                out.push(Span::Italic(c[i + 1..end].iter().collect()));
                i = end + 1;
                continue;
            }
        }
        // Picture or link.
        let image = c[i] == '!';
        if let Some((label, target, end)) = link_at(&c, i + usize::from(image)) {
            flush(&mut out, &mut text);
            let lower = target.to_ascii_lowercase();
            let web = lower.starts_with("https://") || lower.starts_with("http://");
            if web && target.len() <= MAX_URL && !target.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
                out.push(Span::Link { label, url: target });
            } else if let Some(path) = local_path(&target).filter(|p| image || is_picture(p)) {
                out.push(Span::Image { alt: label, path });
            } else {
                out.push(Span::Text(if image && label.is_empty() { target } else { label }));
            }
            i = end + 1;
            continue;
        }
        // A backslash escapes the next marker.
        if c[i] == '\\' && c.get(i + 1).is_some_and(|n| "\\`*_[]()#-".contains(*n)) {
            text.push(c[i + 1]);
            i += 2;
            continue;
        }
        text.push(c[i]);
        i += 1;
    }
    flush(&mut out, &mut text);
    out
}

/// The `[label](target)` at `at`: its label, its target, and the place of its `)`. A target may stand
/// in `<…>`, and a path may hold brackets of its own and be followed by a `"title"`. A path whose
/// brackets are not all closed is still coming in: no link yet.
fn link_at(c: &[char], at: usize) -> Option<(String, String, usize)> {
    if c.get(at) != Some(&'[') {
        return None;
    }
    let close = at + 1 + c[at + 1..].iter().position(|x| *x == ']')?;
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let from = close + 2;
    let label = c[at + 1..close].iter().collect();
    let bracket = |from: usize| c[from..].iter().position(|x| *x == ')').map(|p| p + from);
    if c.get(from) == Some(&'<')
        && let Some(quoted) = c[from..].iter().position(|x| *x == '>').map(|p| p + from)
        && let Some(end) = bracket(quoted)
    {
        return Some((label, c[from + 1..quoted].iter().collect(), end));
    }
    let mut end = bracket(from)?;
    let mut target: String = c[from..end].iter().collect::<String>().trim().to_string();
    if local_path(&target).is_some() {
        let mut depth = 0_usize;
        let closes = |x: &char| {
            match x {
                '(' => depth += 1,
                ')' if depth == 0 => return true,
                ')' => depth -= 1,
                _ => {}
            }
            false
        };
        end = from + c[from..].iter().take(MAX_URL).position(closes)?;
        target = c[from..end].iter().collect::<String>().trim().to_string();
        if let Some((path, _)) = target.strip_suffix('"').and_then(|t| t.split_once(" \"")) {
            target = path.trim_end().to_string();
        }
    }
    Some((label, target, end))
}

/// The absolute path a link target names on this computer: a path, or a `file:` address of one. A
/// path to another computer (`//host/…`, `\\host\…`) is none: opening it would sign in there.
fn local_path(target: &str) -> Option<String> {
    let path = match target.get(..7).filter(|scheme| scheme.eq_ignore_ascii_case("file://")) {
        Some(_) => {
            let path = percent_decode(target[7..].strip_prefix("localhost").unwrap_or(&target[7..]));
            // `file:///C:/a.png` is `C:/a.png`.
            path.strip_prefix('/').filter(|p| has_drive(p)).map(str::to_string).unwrap_or(path)
        }
        None => target.to_string(),
    };
    let slash = |at: usize| matches!(path.as_bytes().get(at), Some(b'/' | b'\\'));
    let absolute = has_drive(&path) || (path.starts_with('/') && !slash(1));
    (absolute && path.len() <= MAX_URL && !path.chars().any(char::is_control)).then_some(path)
}

/// Whether `path` starts with a Windows drive (`C:\` or `C:/`).
fn has_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// The picture file on this computer that `target` names.
pub(super) fn picture_path(target: &str) -> Option<String> {
    local_path(target).filter(|path| is_picture(path))
}

/// The Markdown that shows the picture file at `path`, one [`picture_path`] gave. A `>` in it would
/// end the `<…>`, so such a path goes as an address.
pub(super) fn picture_reference(path: &str) -> String {
    if path.contains('>') { format!("![](<file://{}>)", path.replace('%', "%25").replace('>', "%3E")) } else { format!("![](<{path}>)") }
}

/// The paths a local `path` may stand for: itself, else what it says with its `%20` and the like
/// decoded.
pub(super) fn readings(path: &str) -> impl Iterator<Item = String> {
    [Some(path.to_string()), local_path(&percent_decode(path)).filter(|decoded| decoded != path)].into_iter().flatten()
}

fn is_picture(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| super::attach::PICTURE_EXTS.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// `%20` and the like as the characters they stand for; what is no such escape stays.
fn percent_decode(s: &str) -> String {
    let digit = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16)).and_then(|d| u8::try_from(d).ok());
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(b) = bytes.get(i) {
        if *b == b'%'
            && let (Some(high), Some(low)) = (digit(bytes.get(i + 1)), digit(bytes.get(i + 2)))
        {
            out.push(high << 4 | low);
            i += 3;
        } else {
            out.push(*b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The index of the next run of exactly `n` `ch` at or after `from`.
fn find_run(c: &[char], from: usize, ch: char, n: usize) -> Option<usize> {
    let mut j = from;
    while j < c.len() {
        if c[j] == ch {
            let run = c[j..].iter().take_while(|x| **x == ch).count();
            if run == n {
                return Some(j);
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

fn find_pair(c: &[char], from: usize, d: char) -> Option<usize> {
    (from..c.len().saturating_sub(1)).find(|&j| c[j] == d && c[j + 1] == d)
}

/// The plain text of spans, for copying and for exports.
pub fn plain(spans: &[Span]) -> String {
    spans
        .iter()
        .map(|s| match s {
            Span::Text(t) | Span::Bold(t) | Span::Italic(t) | Span::Code(t) => t.clone(),
            Span::Link { label, url } => format!("{label} ({url})"),
            Span::Image { alt, path } => if alt.is_empty() { path } else { alt }.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Span {
        Span::Text(s.into())
    }

    #[test]
    fn blocks() {
        let md = "# Title\n\nSome *emphasis* and **bold** with `code`.\nSecond line.\n\n- one\n- two\n  wrapped\n\n1. a\n2. b\n\n> quoted\n\n---\n\n```rust\nlet x = 1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let b = parse(md);
        assert_eq!(b[0], Block::Heading { level: 1, spans: vec![t("Title")] });
        assert_eq!(
            b[1],
            Block::Paragraph(vec![
                t("Some "),
                Span::Italic("emphasis".into()),
                t(" and "),
                Span::Bold("bold".into()),
                t(" with "),
                Span::Code("code".into()),
                t(". Second line.")
            ])
        );
        assert_eq!(b[2], Block::List { ordered: false, start: 1, items: vec![vec![t("one")], vec![t("two"), t(" "), t("wrapped")]] });
        assert_eq!(b[3], Block::List { ordered: true, start: 1, items: vec![vec![t("a")], vec![t("b")]] });
        assert_eq!(b[4], Block::Quote(vec![t("quoted")]));
        assert_eq!(b[5], Block::Rule);
        assert_eq!(b[6], Block::Code { lang: "rust".into(), text: "let x = 1;".into() });
        assert_eq!(
            b[7],
            Block::Table {
                header: vec![vec![t("a")], vec![t("b")]],
                rows: vec![vec![vec![t("1")], vec![t("2")]]],
                source: "| a | b |\n|---|---|\n| 1 | 2 |".into(),
            }
        );
        assert_eq!(b.len(), 8);
    }

    #[test]
    fn a_table_has_cells_of_spans_and_rows_as_wide_as_its_header() {
        let b = parse("| Name | Note |\n|:--|--:|\n| **x** | a \\| b |\n| short |\n| p | q | extra |");
        let Block::Table { header, rows, .. } = &b[0] else { panic!("a table: {b:?}") };
        assert_eq!(header, &vec![vec![t("Name")], vec![t("Note")]]);
        assert_eq!(rows[0], vec![vec![Span::Bold("x".into())], vec![t("a | b")]]);
        assert_eq!(rows[1], vec![vec![t("short")], vec![]], "a short row is filled up");
        assert_eq!(rows[2], vec![vec![t("p")], vec![t("q")]], "a long row loses what is past the header");
    }

    #[test]
    fn a_table_past_the_row_or_cell_limit_stays_preformatted() {
        let rule = |n: usize| "|---".repeat(n) + "|";
        let table = |columns: usize, rows: usize| {
            let row = "| x ".repeat(columns) + "|";
            format!("{}\n{}\n{}", row, rule(columns), vec![row.as_str(); rows].join("\n"))
        };
        // At the limit it is still a table.
        assert!(matches!(&parse(&table(2, MAX_TABLE_ROWS))[0], Block::Table { .. }));
        assert!(matches!(&parse(&table(MAX_TABLE_CELLS / MAX_TABLE_ROWS, MAX_TABLE_ROWS - 1))[0], Block::Table { .. }));
        // One row too many.
        assert!(matches!(&parse(&table(2, MAX_TABLE_ROWS + 1))[0], Block::Pre(_)));
        // Few rows, but too many cells.
        assert!(matches!(&parse(&table(MAX_COLUMNS, MAX_TABLE_CELLS / MAX_COLUMNS + 1))[0], Block::Pre(_)));
    }

    #[test]
    fn a_table_that_is_not_well_formed_stays_preformatted() {
        // No `|---|` line under the header.
        assert!(matches!(&parse("| a | b |\n| 1 | 2 |")[0], Block::Pre(_)));
        // The `|---|` line has another number of columns.
        assert!(matches!(&parse("| a | b |\n|---|\n| 1 | 2 |")[0], Block::Pre(_)));
        // Too many columns.
        let wide = format!("{0}\n{1}", "| a ".repeat(MAX_COLUMNS + 1) + "|", "|---".repeat(MAX_COLUMNS + 1) + "|");
        assert!(matches!(&parse(&wide)[0], Block::Pre(_)));
    }

    #[test]
    fn snake_case_and_stray_markers_stay_text() {
        assert_eq!(spans("use set_parameter and body_topology"), vec![t("use set_parameter and body_topology")]);
        assert_eq!(spans("2 * 3 * 4"), vec![t("2 * 3 * 4")]);
        assert_eq!(spans("unclosed **bold"), vec![t("unclosed **bold")]);
        assert_eq!(spans("a `b"), vec![t("a `b")]);
        assert_eq!(spans(r"\*not italic\*"), vec![t("*not italic*")]);
    }

    #[test]
    fn only_web_links_are_links() {
        assert_eq!(spans("[docs](https://example.com/a)"), vec![Span::Link { label: "docs".into(), url: "https://example.com/a".into() }]);
        for bad in ["[x](javascript:alert(1))", "[x](file:///etc/passwd)", "[x](ftp://a)", "[x](/relative)", "[x](https://a b)"] {
            let s = spans(bad);
            assert_eq!(s[0], t("x"), "{bad}");
            assert!(!s.iter().any(|x| matches!(x, Span::Link { .. })), "{bad}");
        }
    }

    #[test]
    fn pictures_on_this_computer_are_pictures() {
        let image = |alt: &str, path: &str| Span::Image { alt: alt.into(), path: path.into() };
        for (md, path) in [
            ("![a](/tmp/x.png)", "/tmp/x.png"),
            ("![a](</tmp/my file.png>)", "/tmp/my file.png"),
            ("![a](/tmp/my file.png)", "/tmp/my file.png"),
            ("![a](/tmp/view (2).png)", "/tmp/view (2).png"),
            ("![a](/tmp/x.png \"Front view\")", "/tmp/x.png"),
            ("![a](/tmp/no_extension_here)", "/tmp/no_extension_here"),
            ("![a](file:///tmp/my%20file.png)", "/tmp/my file.png"),
            ("![a](file://localhost/tmp/50%.png)", "/tmp/50%.png"),
            (r"![a](C:\pics\x.png)", r"C:\pics\x.png"),
            ("![a](<file:///C:/pics/x.png>)", "C:/pics/x.png"),
            ("[a](<file:///tmp/x.PNG>)", "/tmp/x.PNG"),
        ] {
            assert_eq!(spans(md), vec![image("a", path)], "{md}");
        }
        assert_eq!(spans("see ![](/a.png), then"), vec![t("see "), image("", "/a.png"), t(", then")]);
        assert_eq!(spans("![a](https://example.com/x.png)"), vec![Span::Link { label: "a".into(), url: "https://example.com/x.png".into() }]);
        for text in
            ["![a](x.png)", "![a](//host/x.png)", r"![a](\\host\x.png)", "![a](/\\host/x.png)", "![a](file://host/x.png)", "[a](/tmp/notes.txt)"]
        {
            assert_eq!(spans(text), vec![t("a")], "{text}");
        }
        assert_eq!(spans("![](x.png)"), vec![t("x.png")], "nothing vanishes");
        assert_eq!(spans("stop! [a"), vec![t("stop! [a")]);
        // While an answer streams in, a path is no picture before its last bracket is there.
        let whole = "![a](/tmp/view (2).png)";
        for end in 1..whole.len() {
            assert!(!spans(&whole[..end]).iter().any(|s| matches!(s, Span::Image { .. })), "{}", &whole[..end]);
        }
        assert_eq!(plain(&spans("![front](/a.png) ![](/b.png)")), "front /b.png");
    }

    #[test]
    fn a_path_is_read_as_written_then_decoded() {
        let of = |path: &str| readings(path).collect::<Vec<_>>();
        assert_eq!(of("/tmp/my%20file.png"), ["/tmp/my%20file.png", "/tmp/my file.png"]);
        assert_eq!(of("/tmp/50%.png"), ["/tmp/50%.png"]);
        assert_eq!(of("/%2Fhost/x.png"), ["/%2Fhost/x.png"], "never another computer's");
    }

    #[test]
    fn code_blocks_keep_everything() {
        let b = parse("```\n# not a heading\n- not a list\n```");
        assert_eq!(b, vec![Block::Code { lang: String::new(), text: "# not a heading\n- not a list".into() }]);
        // An unterminated fence runs to the end.
        let b = parse("```\nstill code");
        assert_eq!(b, vec![Block::Code { lang: String::new(), text: "still code".into() }]);
    }

    #[test]
    fn hostile_input_is_bounded_and_never_panics() {
        let mut seed = 0x1234_5678_u32;
        let alphabet: Vec<char> = "*_`[]()#->|\\~ \n\t1.ä🌍a!</%\":".chars().collect();
        for _ in 0..300 {
            let mut s = String::new();
            for _ in 0..200 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(alphabet[(seed >> 16) as usize % alphabet.len()]);
            }
            let _ = parse(&s);
        }
        let huge = "- x\n".repeat(MAX_INPUT);
        let blocks = parse(&huge);
        assert!(blocks.len() <= MAX_BLOCKS);
        let nested = "*".repeat(100_000);
        let _ = parse(&nested);
        let _ = parse(&"[".repeat(100_000));
        let _ = parse(&"`a".repeat(50_000));
    }

    #[test]
    fn plain_text_of_spans() {
        assert_eq!(plain(&spans("**a** [b](https://c.d) `e`")), "a b (https://c.d) e");
    }
}
