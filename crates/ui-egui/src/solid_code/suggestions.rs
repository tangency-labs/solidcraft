//! Completion for a draft, which need not yet parse. Never evaluate expressions or
//! try to recover an ID from a display name. All editor offsets are character counts.
use std::collections::BTreeSet;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Suggestion {
    pub(super) label: String,
    pub(super) replacement: String,
    pub(super) range: Range<usize>,
    pub(super) caret: usize,
}

// Generated from nativeFields by the command in typescript/tests/compiler.test.tsx.
// Keep this build independent of the TypeScript package. Never enumerate the
// full registry, which includes commands for files, plugins and host actions.
const NATIVE: &str = include_str!("suggestions/native.txt");
const KINDS: &str = "box chamfer combine cone cylinder extrude fillet frame_member hole loft mirror move \
    pattern pipe revolve sheet_base sheet_contour sheet_flange sheet_fold sketch sphere sweep thread torus";
const ELEMENTS: &str = "part assembly box hole linearPattern native op component revolute linkedDesign";
const HISTORY: &str = "parameter feature property";

fn feature_fields(kind: &str) -> &'static str {
    match kind {
        "box" => "corner centred height width length operation participants",
        "cone" => "base axis radius top_radius height operation",
        "mirror" => "features plane bodies combine placements",
        "sweep" => "sketch profiles path_sketch path orientation twist scale operation targets",
        "cylinder" => "base axis radius height operation participants",
        "sphere" => "center radius operation participants",
        "torus" => "center major minor operation",
        "sketch" => "plane sketch",
        "extrude" => "sketch profiles extent operation targets",
        "fillet" => "body edges edge_names edge_refs radius tangent_chain overflow turn",
        "chamfer" => "body edges edge_names edge_refs distance distance2 angle flip",
        "revolve" => "sketch profiles angle axis convention operation",
        "loft" => "sections operation targets rails",
        "combine" => "target tools operation keep_tools",
        "move" => "bodies translate angle rotate_axis origin",
        "pattern" => "pattern features bodies placements",
        "pipe" => "path path_sketch diameter operation targets",
        "frame_member" => "path_sketch profile names body_name",
        "sheet_base" => "sketch profiles rule flip",
        "sheet_contour" => "sketch curves distance rule",
        "sheet_flange" => "body edges edge_names angle height position",
        "sheet_fold" => "body a b angle position stays flip",
        "thread" => "face face_names designation class additional_faces target_bodies",
        "hole" => "position direction diameter depth thread targets",
        _ => "",
    }
}

fn attributes(tag: &str) -> &'static str {
    match tag {
        "history" => "format units",
        "feature" => "id type name suppressed component body_names param_names",
        "parameter" => "name expr unit model comment",
        "property" => "name value",
        "part" => "id name material",
        "assembly" => "id",
        "box" => "id name size keepCorner at width depth height center",
        "hole" => "id name at d diameter depth",
        "linearPattern" => "id name count count2 dx dy dz step step2 seed",
        "native" => "id command params",
        "op" => "id command name",
        "component" => "id ref source grounded",
        "revolute" => "id parent child angle",
        "linkedDesign" => "id name asset translate",
        _ => "",
    }
}

#[derive(Default)]
struct Tag<'a> {
    name: &'a str,
    field: &'a str,
    kind: &'a str,
    command: &'a str,
    id: &'a str,
    label: &'a str,
    present: BTreeSet<&'a str>,
    keys: BTreeSet<&'a str>,
    depth: usize,
    quoted: bool,
    previous: &'a str,
}

impl<'a> Tag<'a> {
    fn token(&mut self, word: &'a str) {
        if self.name.is_empty() {
            self.name = word;
        } else if self.depth == 0 && word.starts_with(ident) {
            self.field = word;
            self.present.insert(word);
        } else if self.depth <= 1 && matches!(self.previous, "=" | "{") {
            let value = word.trim_matches(['"', '\'']);
            match self.field {
                "id" => self.id = value,
                "name" => self.label = value,
                "type" => self.kind = value,
                "command" => self.command = value,
                _ => (),
            }
        }
        if self.depth == 2 && self.field == "params" && word == ":" {
            self.keys.insert(self.previous.trim_matches(['"', '\'']));
        }
        match word {
            "{" | "[" | "(" => self.depth += 1,
            "}" | "]" | ")" => self.depth = self.depth.saturating_sub(1),
            _ => (),
        }
        self.previous = word;
    }
}

#[derive(Default)]
struct Context<'a> {
    tag: Option<Tag<'a>>,
    history: bool,
    parameters: BTreeSet<&'a str>,
    sketches: BTreeSet<&'a str>,
    holes: BTreeSet<&'a str>,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

// Consume only complete tokens preceding the edited word. In particular do not
// treat '<' in a comment, quotation, or named edge expression as a tag opener.
fn context(mut src: &str) -> Option<Context<'_>> {
    let mut ctx = Context::default();
    let mut parameters = false;
    let mut nesting = 0_usize;
    let mut previous = "";
    loop {
        src = src.trim_start();
        let Some(c) = src.chars().next() else { break };
        if let Some(line) = src.strip_prefix("//") {
            src = line.get(line.find(['\r', '\n'])?..)?;
            continue;
        }
        if let Some(comment) = src.strip_prefix("/*") {
            src = comment.split_once("*/")?.1;
            continue;
        }
        let end = if matches!(c, '"' | '\'' | '\u{60}') {
            let mut chars = src.char_indices().skip(1);
            loop {
                match chars.next() {
                    Some((_, '\\')) => {
                        chars.next();
                    }
                    Some((i, q)) if c == q => break i + c.len_utf8(),
                    Some(_) => (),
                    None => {
                        let tag = ctx.tag.as_mut()?;
                        if tag.depth > 0 || tag.previous != "=" {
                            return None;
                        }
                        tag.quoted = true;
                        return Some(ctx);
                    }
                }
            }
        } else if ident(c) {
            src.find(|ch| !ident(ch)).unwrap_or(src.len())
        } else {
            c.len_utf8()
        };
        let (word, tail) = src.split_at(end);
        src = tail;
        if let Some(tag) = &mut ctx.tag {
            if word == ">" && tag.depth == 0 {
                if tag.name == "history" {
                    ctx.history = true;
                }
                if tag.name == "parameter" && !tag.label.is_empty() && tag.label.chars().all(ident) {
                    ctx.parameters.insert(tag.label);
                }
                if tag.name == "feature" && tag.kind == "sketch" && !tag.id.is_empty() && tag.id.bytes().all(|b| b.is_ascii_digit()) {
                    ctx.sketches.insert(tag.id);
                }
                if tag.name == "hole" && !tag.id.is_empty() && tag.id.chars().all(|c| ident(c) || c == '-') {
                    ctx.holes.insert(tag.id);
                }
                ctx.tag = None;
            } else {
                tag.token(word);
            }
        } else if word == "<" {
            ctx.tag = Some(Tag::default());
        } else if word == "defineParams" {
            parameters = true;
        } else if parameters {
            match word {
                "{" => nesting += 1,
                "}" => {
                    nesting = nesting.saturating_sub(1);
                    parameters = nesting > 0;
                }
                ":" if nesting == 1 && previous.starts_with(ident) => {
                    ctx.parameters.insert(previous);
                }
                _ => (),
            }
        }
        previous = word;
    }
    Some(ctx)
}

fn choices(ctx: &Context<'_>, tag: &Tag<'_>) -> Vec<String> {
    let words = |list: &str| list.split_ascii_whitespace().map(str::to_owned).collect::<Vec<_>>();
    if tag.name.is_empty() {
        return if ctx.history { words(HISTORY) } else { words(&format!("history {ELEMENTS}")) };
    }
    if tag.quoted {
        return match (tag.name, tag.field) {
            ("feature", "type") => words(KINDS),
            ("feature", "operation") => words("new_body join cut intersect"),
            ("property", "name") => words("appearances materials sheet components occurrences assembly links visibility"),
            ("native", "command") => words(NATIVE),
            ("op", "command") => {
                words("sketch.create sketch.line sketch.spline.control_point sketch.spline.fit_point sketch.finish solid.loft solid.extrude")
            }
            ("linearPattern", "seed") => ctx.holes.iter().map(|s| s.to_string()).collect(),
            ("history", "units") => words("mm cm m in"),
            ("parameter", "unit") => words("mm cm m in deg rad"),
            ("parameter", "expr") | ("feature", "radius" | "diameter" | "length" | "width" | "height" | "distance" | "angle") => {
                ctx.parameters.iter().map(|s| s.to_string()).collect()
            }
            _ => Vec::new(),
        };
    }
    if tag.depth == 0 {
        if tag.previous == "=" {
            return Vec::new();
        }
        let mut names = words(attributes(tag.name));
        if tag.name == "feature" {
            names.extend(words(feature_fields(tag.kind)));
        }
        if tag.name == "op" {
            names.extend(words(match tag.command {
                "sketch.create" => "z",
                "sketch.line" | "sketch.spline.control_point" | "sketch.spline.fit_point" => "points",
                "solid.loft" => "sections",
                "solid.extrude" => "sketch distance",
                _ => "",
            }));
        }
        names.retain(|name| !tag.present.contains(name.as_str()));
        return names;
    }
    if tag.name == "native" && tag.field == "params" && tag.depth == 2 && matches!(tag.previous, "{" | ",") {
        if NATIVE.split_ascii_whitespace().any(|name| name == tag.command)
            && let Some(contract) = solidcraft_engine::find_command(tag.command).and_then(|spec| spec.contract)
            && let Some(fields) = contract.input_schema().as_value().get("properties").and_then(|v| v.as_object())
        {
            return fields.keys().filter(|name| !tag.keys.contains(name.as_str())).cloned().collect();
        }
        return Vec::new();
    }
    match (tag.name, tag.field) {
        ("feature", "sketch" | "profile_sketch" | "path_sketch") if tag.depth == 1 => ctx.sketches.iter().map(|s| s.to_string()).collect(),
        ("feature", "suppressed" | "centred" | "keep_tools" | "flip") | ("parameter", "model") => words("false true"),
        ("feature" | "parameter" | "property" | "history", _) => Vec::new(),
        _ => ctx.parameters.iter().map(|s| s.to_string()).collect(),
    }
}

pub(super) fn suggest(source: &str, caret: usize) -> Vec<Suggestion> {
    let at = match source.char_indices().nth(caret) {
        Some((i, _)) => i,
        None if source.chars().count() == caret => source.len(),
        None => return Vec::new(),
    };
    let (before, after) = source.split_at(at);
    let boundary = |c| !(ident(c) || c == '.');
    let start = before.trim_end_matches(|c| !boundary(c));
    let Some(ctx) = context(start) else { return Vec::new() };
    let Some(tag) = ctx.tag.as_ref() else { return Vec::new() };
    // A dash can belong to an ID, but outside string values it is an operator.
    let member = |c| !boundary(c) || (c == '-' && tag.quoted && tag.field == "seed");
    let start = before.trim_end_matches(member);
    let prefix = &before[start.len()..];
    let left = start.chars().count();
    let right = left + prefix.chars().count() + after.chars().take_while(|&c| member(c)).count();
    let mut names = choices(&ctx, tag);
    names.retain(|name| name.starts_with(prefix));
    names.sort_unstable();
    names.dedup();
    names.into_iter().map(|name| Suggestion { caret: name.chars().count(), range: left..right, label: name.clone(), replacement: name }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(marked: &str, label: &str) -> String {
        let (before, after) = marked.split_once('|').unwrap();
        let text = format!("{before}{after}");
        let item = suggest(&text, before.chars().count()).into_iter().find(|x| x.label == label).unwrap();
        assert_eq!(item.caret, label.chars().count());
        let mut chars: Vec<_> = text.chars().collect();
        chars.splice(item.range, item.replacement.chars());
        chars.into_iter().collect()
    }

    #[test]
    fn replace_only_the_current_word_even_inside_a_line_with_unicode() {
        assert_eq!(apply("/* ðŸ›  */ <history>\n <fea|ure />", "feature"), "/* ðŸ›  */ <history>\n <feature />");
        assert_eq!(apply(r#"<feature type="fill|t" />"#, "fillet"), r#"<feature type="fillet" />"#);
        assert_eq!(apply(r#"<feature type="fillet" rad|s="4" />"#, "radius"), r#"<feature type="fillet" radius="4" />"#);
        assert_eq!(apply(r#"<native command="solid.fil|t" />"#, "solid.fillet"), r#"<native command="solid.fillet" />"#);
    }

    #[test]
    fn complete_existing_names_and_ids() {
        let starter = "export const p = defineParams({ pitch: {default: 3}, cols: {default: 2} }); <part><linearPattern dx={pi|ch} />";
        assert_eq!(apply(starter, "pitch"), starter.replace("pi|ch", "pitch"));
        let source = r#"<history><parameter name="width" expr="8 mm" /><feature length="wi|h" />"#;
        assert_eq!(apply(source, "width"), source.replace("wi|h", "width"));
        let source = r#"<history><feature id={21} type="sketch" /><feature type="extrude" sketch={2|} />"#;
        assert_eq!(apply(source, "21"), source.replace("2|", "21"));
        let source = r#"<part><hole id="pilot" /><linearPattern seed="pi|" />"#;
        assert_eq!(apply(source, "pilot"), source.replace("pi|", "pilot"));
    }

    #[test]
    fn no_host_commands_or_comments_or_duplicate_attributes() {
        for text in ["// <ho", "/* <fea", r#"<box name="<hol"#, r#"<native command="file."#, r#"<feature id={2} i"#] {
            assert!(suggest(text, text.chars().count()).is_empty(), "{text}");
        }
    }

    #[test]
    fn native_object_keys_follow_the_engine_schema() {
        solidcraft_engine_app::install();
        let command = r#"<native command="appearance.ass|n" />"#;
        assert_eq!(apply(command, "appearance.assign"), command.replace("ass|n", "assign"));
        let source = r#"<native command="solid.box" params={{ width: 42, hei|: 12 }} />"#;
        assert_eq!(apply(source, "height"), source.replace("hei|", "height"));
        let used = r#"<native command="solid.box" params={{ width: 42, wid"#;
        assert!(suggest(used, used.len()).is_empty());
    }
}
