//! OpenGL-only WGSL rewrite that keeps `@invariant @builtin(position)` on vertex outputs
//! (`TOut`, `FOut`) while giving fragment shaders non-invariant counterparts (#11357).
//!
//! Sharing `@invariant @builtin(position)` with fragment inputs makes naga's GLSL backend emit
//! `invariant gl_FragCoord;` in fragment shaders, which GLSL < 4.20 and TeraScale OpenGL drivers
//! reject. Non-OpenGL backends (Vulkan, D3D12, Metal, WebGPU) receive [`super::SHADER`] untouched
//! without allocating.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Viewport WGSL source for `backend`.
///
/// Every backend other than OpenGL gets [`super::SHADER`] byte-for-byte unchanged (`Cow::Borrowed`,
/// zero allocation). OpenGL (`wgpu::Backend::Gl`) gets a rewritten copy whose `@invariant` vertex
/// output structs are cloned without `@invariant` for fragment-stage functions and helpers.
pub(super) fn viewport_shader(backend: wgpu::Backend) -> Cow<'static, str> {
    if backend != wgpu::Backend::Gl {
        return Cow::Borrowed(super::SHADER);
    }
    match split_invariant_frag_inputs(super::SHADER) {
        Ok(source) => Cow::Owned(source),
        Err(reason) => {
            log::error!("OpenGL viewport shader rewrite failed ({reason}); falling back to default shader");
            Cow::Borrowed(super::SHADER)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ident,
    At,
    Dot,
    LBrace,
    RBrace,
    LParen,
    Semi,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

impl Token {
    fn text(self, src: &str) -> &str {
        src.get(self.start..self.end).unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Vertex,
    Fragment,
}

struct InvariantStruct<'a> {
    name: &'a str,
    frag_name: String,
    name_tok: usize,
    open_tok: usize,
    close_tok: usize,
    decl_start: usize,
    decl_end: usize,
}

struct FnItem<'a> {
    name: &'a str,
    stage: Option<Stage>,
    fn_tok: usize,
    body_open_tok: usize,
    close_tok: usize,
}

struct Edit {
    start: usize,
    end: usize,
    replacement: String,
}

/// Clone every top-level struct carrying `@invariant` into a `<Name>_gl_frag` counterpart without
/// `@invariant`, and rewrite every fragment-reachable function (entry points and helpers) to use
/// those counterparts while leaving vertex-stage functions on the original `@invariant` structs.
///
/// Fails with an `Err` if `src` drifts in a way that cannot be partitioned cleanly so tests catch
/// any regression immediately rather than silently rotting on OpenGL.
pub(super) fn split_invariant_frag_inputs(src: &str) -> Result<String, &'static str> {
    let tokens = tokenize(src)?;
    let mut structs: Vec<InvariantStruct<'_>> = Vec::new();
    let mut fns: Vec<FnItem<'_>> = Vec::new();
    let mut stage: Option<Stage> = None;
    let mut idx = 0usize;

    while let Some(&tok) = tokens.get(idx) {
        if tok.kind == Kind::At {
            if let Some(&next) = tokens.get(idx + 1)
                && next.kind == Kind::Ident
            {
                match next.text(src) {
                    "vertex" => stage = Some(Stage::Vertex),
                    "fragment" => stage = Some(Stage::Fragment),
                    _ => {}
                }
                idx += 2;
                continue;
            }
            idx += 1;
            continue;
        }
        if tok.kind == Kind::Ident && tok.text(src) == "struct" {
            let name_tok = idx + 1;
            let name = tokens.get(name_tok).filter(|t| t.kind == Kind::Ident).ok_or("malformed struct declaration in viewport shader")?.text(src);
            let open_tok = idx + 2;
            if tokens.get(open_tok).is_none_or(|t| t.kind != Kind::LBrace) {
                return Err("malformed struct body in viewport shader");
            }
            let close_tok = matching_rbrace(&tokens, open_tok)?;
            let mut decl_end = tokens.get(close_tok).ok_or("missing struct closing brace")?.end;
            let mut next_idx = close_tok + 1;
            if let Some(&semi) = tokens.get(next_idx)
                && semi.kind == Kind::Semi
            {
                decl_end = semi.end;
                next_idx += 1;
            }
            let has_invariant = (open_tok + 1..close_tok).any(|k| {
                tokens.get(k).is_some_and(|t| t.kind == Kind::At)
                    && tokens.get(k + 1).is_some_and(|t| t.kind == Kind::Ident && t.text(src) == "invariant")
            });
            if has_invariant {
                structs.push(InvariantStruct {
                    name,
                    frag_name: format!("{name}_gl_frag"),
                    name_tok,
                    open_tok,
                    close_tok,
                    decl_start: tok.start,
                    decl_end,
                });
            }
            stage = None;
            idx = next_idx;
            continue;
        }
        if tok.kind == Kind::Ident && tok.text(src) == "fn" {
            let name = tokens.get(idx + 1).filter(|t| t.kind == Kind::Ident).ok_or("malformed fn declaration in viewport shader")?.text(src);
            let mut open_tok = idx + 2;
            while let Some(&t) = tokens.get(open_tok) {
                if t.kind == Kind::LBrace {
                    break;
                }
                open_tok += 1;
            }
            if tokens.get(open_tok).is_none_or(|t| t.kind != Kind::LBrace) {
                return Err("malformed fn body in viewport shader");
            }
            let close_tok = matching_rbrace(&tokens, open_tok)?;
            fns.push(FnItem { name, stage, fn_tok: idx, body_open_tok: open_tok, close_tok });
            stage = None;
            idx = close_tok + 1;
            continue;
        }
        if tok.kind == Kind::LBrace {
            let close_tok = matching_rbrace(&tokens, idx)?;
            stage = None;
            idx = close_tok + 1;
            continue;
        }
        if tok.kind == Kind::Semi {
            stage = None;
        }
        idx += 1;
    }

    if structs.is_empty() {
        return Err("no @invariant struct found in viewport shader");
    }

    let all_idents: HashSet<&str> = tokens.iter().filter(|t| t.kind == Kind::Ident).map(|t| t.text(src)).collect();
    let mut struct_map: HashMap<&str, &str> = HashMap::with_capacity(structs.len());
    for s in &structs {
        if all_idents.contains(s.frag_name.as_str()) {
            return Err("fragment-input struct name already exists in viewport shader");
        }
        struct_map.insert(s.name, s.frag_name.as_str());
    }

    let fn_index: HashMap<&str, usize> = fns.iter().enumerate().map(|(i, f)| (f.name, i)).collect();
    let mut callees: Vec<Vec<usize>> = vec![Vec::new(); fns.len()];
    for (fi, f) in fns.iter().enumerate() {
        for k in f.body_open_tok + 1..f.close_tok {
            let Some(&tok) = tokens.get(k) else { continue };
            if tok.kind != Kind::Ident {
                continue;
            }
            if tokens.get(k + 1).is_some_and(|next| next.kind == Kind::LParen)
                && k.checked_sub(1).and_then(|p| tokens.get(p)).is_none_or(|prev| prev.kind != Kind::Dot)
                && let Some(&callee) = fn_index.get(tok.text(src))
                && let Some(list) = callees.get_mut(fi)
            {
                list.push(callee);
            }
        }
    }

    let reachable = |root: Stage| -> Vec<bool> {
        let mut seen = vec![false; fns.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (i, f) in fns.iter().enumerate() {
            if f.stage == Some(root)
                && let Some(slot) = seen.get_mut(i)
            {
                *slot = true;
                stack.push(i);
            }
        }
        while let Some(curr) = stack.pop() {
            if let Some(edges) = callees.get(curr) {
                for &next in edges {
                    if let Some(slot) = seen.get_mut(next)
                        && !*slot
                    {
                        *slot = true;
                        stack.push(next);
                    }
                }
            }
        }
        seen
    };

    let from_vertex = reachable(Stage::Vertex);
    let from_fragment = reachable(Stage::Fragment);

    let mut edits: Vec<Edit> = Vec::new();
    for s in &structs {
        let cloned = clone_without_invariant(src, &tokens, s)?;
        edits.push(Edit { start: s.decl_end, end: s.decl_end, replacement: format!("\n{cloned}") });
    }

    let mut rewritten_fns = 0usize;
    for (fi, f) in fns.iter().enumerate() {
        let mut refs: Vec<(usize, usize, &str)> = Vec::new();
        for k in f.fn_tok..=f.close_tok {
            let Some(&tok) = tokens.get(k) else { continue };
            if tok.kind != Kind::Ident {
                continue;
            }
            if k.checked_sub(1).and_then(|p| tokens.get(p)).is_some_and(|prev| prev.kind == Kind::Dot) {
                continue;
            }
            if let Some(&frag_name) = struct_map.get(tok.text(src)) {
                refs.push((tok.start, tok.end, frag_name));
            }
        }
        if refs.is_empty() {
            continue;
        }
        let v = from_vertex.get(fi).copied().unwrap_or(false);
        let fr = from_fragment.get(fi).copied().unwrap_or(false);
        match (v, fr) {
            (true, false) => {}
            (false, true) => {
                rewritten_fns += 1;
                for (start, end, frag_name) in refs {
                    edits.push(Edit { start, end, replacement: frag_name.to_owned() });
                }
            }
            (true, true) => {
                return Err("function referencing @invariant struct is shared between vertex and fragment stages");
            }
            (false, false) => {
                return Err("function referencing @invariant struct is unreachable from vertex or fragment entry points");
            }
        }
    }

    if rewritten_fns == 0 {
        return Err("no fragment-stage references to @invariant structs found in viewport shader");
    }

    apply_edits(src, 0, src.len(), &mut edits)
}

fn tokenize(src: &str) -> Result<Vec<Token>, &'static str> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while let Some(&c) = bytes.get(i) {
                i += 1;
                if c == b'\n' {
                    break;
                }
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            i += 2;
            while depth > 0 {
                match (bytes.get(i), bytes.get(i + 1)) {
                    (Some(&b'/'), Some(&b'*')) => {
                        depth += 1;
                        i += 2;
                    }
                    (Some(&b'*'), Some(&b'/')) => {
                        depth -= 1;
                        i += 2;
                    }
                    (Some(_), _) => i += 1,
                    (None, _) => return Err("unterminated block comment in viewport shader"),
                }
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while bytes.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                i += 1;
            }
            tokens.push(Token { kind: Kind::Ident, start, end: i });
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while bytes.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                i += 1;
            }
            tokens.push(Token { kind: Kind::Other, start, end: i });
            continue;
        }
        let kind = match b {
            b'@' => Kind::At,
            b'.' => Kind::Dot,
            b'{' => Kind::LBrace,
            b'}' => Kind::RBrace,
            b'(' => Kind::LParen,
            b';' => Kind::Semi,
            _ => Kind::Other,
        };
        let start = i;
        i += 1;
        while bytes.get(i).is_some_and(|c| (c & 0b1100_0000) == 0b1000_0000) {
            i += 1;
        }
        tokens.push(Token { kind, start, end: i });
    }
    Ok(tokens)
}

fn matching_rbrace(tokens: &[Token], open_tok: usize) -> Result<usize, &'static str> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_tok) {
        match tok.kind {
            Kind::LBrace => depth += 1,
            Kind::RBrace => {
                depth = depth.checked_sub(1).ok_or("unbalanced braces in viewport shader")?;
                if depth == 0 {
                    return Ok(idx);
                }
            }
            _ => {}
        }
    }
    Err("unterminated brace block in viewport shader")
}

fn clone_without_invariant(src: &str, tokens: &[Token], s: &InvariantStruct<'_>) -> Result<String, &'static str> {
    let mut inner: Vec<Edit> = Vec::new();
    let name_tok = tokens.get(s.name_tok).ok_or("missing struct name token")?;
    inner.push(Edit { start: name_tok.start, end: name_tok.end, replacement: s.frag_name.clone() });
    let mut stripped = 0usize;
    for k in s.open_tok + 1..s.close_tok {
        let Some(&at) = tokens.get(k) else { continue };
        if at.kind != Kind::At {
            continue;
        }
        if let Some(&ident) = tokens.get(k + 1)
            && ident.kind == Kind::Ident
            && ident.text(src) == "invariant"
        {
            let mut end = ident.end;
            if src.as_bytes().get(end) == Some(&b' ') {
                end += 1;
            }
            inner.push(Edit { start: at.start, end, replacement: String::new() });
            stripped += 1;
        }
    }
    if stripped == 0 {
        return Err("failed to strip @invariant from cloned struct");
    }
    apply_edits(src, s.decl_start, s.decl_end, &mut inner)
}

fn apply_edits(src: &str, start: usize, end: usize, edits: &mut [Edit]) -> Result<String, &'static str> {
    crate::sort::by_key(edits, |e| (e.start, e.end));
    let mut out = String::with_capacity(end.saturating_sub(start));
    let mut cursor = start;
    for edit in &*edits {
        if edit.start < cursor || edit.end < edit.start || edit.end > end {
            return Err("overlapping or out-of-range edit in viewport shader rewrite");
        }
        out.push_str(src.get(cursor..edit.start).ok_or("invalid slice in viewport shader rewrite")?);
        out.push_str(&edit.replacement);
        cursor = edit.end;
    }
    out.push_str(src.get(cursor..end).ok_or("invalid trailing slice in viewport shader rewrite")?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{split_invariant_frag_inputs, viewport_shader};
    use crate::view::SHADER;

    /// Every non-OpenGL backend receives `viewport.wgsl` byte-for-byte unchanged without
    /// allocating; OpenGL receives the split-struct rewrite (#11357).
    #[test]
    fn default_viewport_shader_is_untouched_outside_opengl() {
        for backend in [wgpu::Backend::Vulkan, wgpu::Backend::Dx12, wgpu::Backend::Metal, wgpu::Backend::BrowserWebGpu, wgpu::Backend::Noop] {
            let source = viewport_shader(backend);
            assert!(matches!(source, Cow::Borrowed(_)), "{backend:?} should borrow SHADER without allocating");
            assert_eq!(source.as_bytes(), SHADER.as_bytes(), "{backend:?} should pass SHADER byte-for-byte");
        }
        let gl = viewport_shader(wgpu::Backend::Gl);
        assert!(matches!(gl, Cow::Owned(_)), "OpenGL should rewrite SHADER");
        let rewritten = split_invariant_frag_inputs(SHADER).unwrap();
        assert_eq!(&*gl, rewritten);
        assert_ne!(&*gl, SHADER);
        assert!(gl.contains("struct TOut_gl_frag {"));
        assert!(gl.contains("struct FOut_gl_frag {"));
    }

    /// The OpenGL rewrite fails loudly if `viewport.wgsl` ever drifts out of the shape it expects
    /// (missing `@invariant` struct, shared vertex/fragment helper, unreachable helper, or name
    /// collision).
    #[test]
    fn split_invariant_frag_inputs_rejects_drifted_shaders() {
        let no_invariant = r#"
            struct Out { @builtin(position) pos: vec4<f32> };
            @vertex fn vs() -> Out { var o: Out; return o; }
            @fragment fn fs(i: Out) -> @location(0) vec4<f32> { return i.pos; }
        "#;
        assert!(split_invariant_frag_inputs(no_invariant).is_err());

        let shared_helper = r#"
            struct Out { @invariant @builtin(position) pos: vec4<f32> };
            fn shared(x: Out) -> Out { return x; }
            @vertex fn vs() -> Out { var o: Out; return shared(o); }
            @fragment fn fs(i: Out) -> @location(0) vec4<f32> { return shared(i).pos; }
        "#;
        assert!(split_invariant_frag_inputs(shared_helper).is_err());

        let unreachable_helper = r#"
            struct Out { @invariant @builtin(position) pos: vec4<f32> };
            fn orphan(x: Out) -> vec4<f32> { return x.pos; }
            @vertex fn vs() -> Out { var o: Out; return o; }
            @fragment fn fs(i: Out) -> @location(0) vec4<f32> { return i.pos; }
        "#;
        assert!(split_invariant_frag_inputs(unreachable_helper).is_err());

        let name_collision = r#"
            struct Out { @invariant @builtin(position) pos: vec4<f32> };
            struct Out_gl_frag { @builtin(position) pos: vec4<f32> };
            @vertex fn vs() -> Out { var o: Out; return o; }
            @fragment fn fs(i: Out) -> @location(0) vec4<f32> { return i.pos; }
        "#;
        assert!(split_invariant_frag_inputs(name_collision).is_err());
    }
}
