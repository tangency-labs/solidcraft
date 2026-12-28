//! Direct compact-JSON `#[derive(SerializeJson)]` proc-macro.
//!
//! Standard `#[derive(serde::Serialize)]` monomorphizes `SerializeStruct::serialize_field<F>`,
//! `SerializeSeq`, and `FlatMapSerializeMap` across every field type and serializer backend.
//! `#[derive(SerializeJson)]` emits a single `#[inline(never)]` `DirectJson::write_direct_json`
//! body using pre-escaped byte-string field keys and shared non-generic primitive/value helpers
//! in `solidcraft_geom::json_ser`, while keeping a lossless `serde::Serialize` impl for every
//! serializer (fast-path on `JsonOutSerializer`, `serde_json::Value` fallback on all others).

use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Expr, ExprLit, Fields, Lit, LitByteStr, Meta, Token, Type};

#[derive(Clone, Copy, Default)]
enum RenameRule {
    #[default]
    None,
    LowerCase,
    UpperCase,
    PascalCase,
    CamelCase,
    SnakeCase,
    ScreamingSnakeCase,
    KebabCase,
    ScreamingKebabCase,
}

impl RenameRule {
    fn parse(s: &str, span: proc_macro2::Span) -> syn::Result<Self> {
        match s {
            "lowercase" => Ok(Self::LowerCase),
            "UPPERCASE" => Ok(Self::UpperCase),
            "PascalCase" => Ok(Self::PascalCase),
            "camelCase" => Ok(Self::CamelCase),
            "snake_case" => Ok(Self::SnakeCase),
            "SCREAMING_SNAKE_CASE" => Ok(Self::ScreamingSnakeCase),
            "kebab-case" => Ok(Self::KebabCase),
            "SCREAMING-KEBAB-CASE" => Ok(Self::ScreamingKebabCase),
            _ => Err(syn::Error::new(span, format!("unsupported serde rename_all rule `{s}`"))),
        }
    }

    fn apply_variant(self, variant: &str) -> String {
        match self {
            Self::None | Self::PascalCase => variant.to_owned(),
            Self::LowerCase => variant.to_ascii_lowercase(),
            Self::UpperCase => variant.to_ascii_uppercase(),
            Self::CamelCase => {
                let mut chars = variant.chars();
                match chars.next() {
                    Some(c) => c.to_ascii_lowercase().to_string() + chars.as_str(),
                    None => String::new(),
                }
            }
            Self::SnakeCase => {
                let mut out = String::new();
                for (i, ch) in variant.char_indices() {
                    if i > 0 && ch.is_uppercase() {
                        out.push('_');
                    }
                    out.push(ch.to_ascii_lowercase());
                }
                out
            }
            Self::ScreamingSnakeCase => Self::SnakeCase.apply_variant(variant).to_ascii_uppercase(),
            Self::KebabCase => Self::SnakeCase.apply_variant(variant).replace('_', "-"),
            Self::ScreamingKebabCase => Self::ScreamingSnakeCase.apply_variant(variant).replace('_', "-"),
        }
    }

    fn apply_field(self, field: &str) -> String {
        match self {
            Self::None | Self::LowerCase | Self::SnakeCase => field.to_owned(),
            Self::UpperCase | Self::ScreamingSnakeCase => field.to_ascii_uppercase(),
            Self::PascalCase => {
                let mut out = String::new();
                let mut cap = true;
                for ch in field.chars() {
                    if ch == '_' {
                        cap = true;
                    } else if cap {
                        out.push(ch.to_ascii_uppercase());
                        cap = false;
                    } else {
                        out.push(ch);
                    }
                }
                out
            }
            Self::CamelCase => {
                let p = Self::PascalCase.apply_field(field);
                let mut chars = p.chars();
                match chars.next() {
                    Some(c) => c.to_ascii_lowercase().to_string() + chars.as_str(),
                    None => String::new(),
                }
            }
            Self::KebabCase => field.replace('_', "-"),
            Self::ScreamingKebabCase => field.to_ascii_uppercase().replace('_', "-"),
        }
    }
}

#[derive(Default)]
struct ContainerAttrs {
    rename_all: RenameRule,
    tag: Option<String>,
    content: Option<String>,
    untagged: bool,
    transparent: bool,
}

#[derive(Default)]
struct VariantAttrs {
    rename: Option<String>,
    rename_all: RenameRule,
    skip: bool,
    untagged: bool,
}

#[derive(Default)]
struct FieldAttrs {
    rename: Option<String>,
    skip: bool,
    skip_serializing_if: Option<syn::ExprPath>,
    serialize_with: Option<syn::ExprPath>,
    flatten: bool,
}

fn str_lit(expr: &Expr) -> syn::Result<String> {
    if let Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) = expr { Ok(s.value()) } else { Err(syn::Error::new_spanned(expr, "expected string literal")) }
}

fn parse_path_lit(expr: &Expr) -> syn::Result<syn::ExprPath> {
    let s = str_lit(expr)?;
    syn::parse_str::<syn::ExprPath>(&s).map_err(|e| syn::Error::new_spanned(expr, e))
}

fn parse_container_attrs(attrs: &[Attribute]) -> syn::Result<ContainerAttrs> {
    let mut out = ContainerAttrs::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::NameValue(nv) if nv.path.is_ident("rename_all") => {
                    let s = str_lit(&nv.value)?;
                    out.rename_all = RenameRule::parse(&s, nv.value.span())?;
                }
                Meta::NameValue(nv) if nv.path.is_ident("tag") => {
                    out.tag = Some(str_lit(&nv.value)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("content") => {
                    out.content = Some(str_lit(&nv.value)?);
                }
                Meta::Path(p) if p.is_ident("untagged") => out.untagged = true,
                Meta::Path(p) if p.is_ident("transparent") => out.transparent = true,
                // Deserialize-only container attributes: safely ignored during serialization.
                Meta::Path(p) if p.is_ident("default") || p.is_ident("deny_unknown_fields") => {}
                Meta::NameValue(nv)
                    if nv.path.is_ident("default") || nv.path.is_ident("from") || nv.path.is_ident("try_from") || nv.path.is_ident("expecting") => {}
                other => {
                    return Err(syn::Error::new_spanned(other, "unsupported container serde attribute for `SerializeJson`"));
                }
            }
        }
    }
    Ok(out)
}

fn parse_variant_attrs(attrs: &[Attribute]) -> syn::Result<VariantAttrs> {
    let mut out = VariantAttrs::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::NameValue(nv) if nv.path.is_ident("rename") => {
                    out.rename = Some(str_lit(&nv.value)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("rename_all") => {
                    let s = str_lit(&nv.value)?;
                    out.rename_all = RenameRule::parse(&s, nv.value.span())?;
                }
                Meta::Path(p) if p.is_ident("skip") || p.is_ident("skip_serializing") => {
                    out.skip = true;
                }
                Meta::Path(p) if p.is_ident("untagged") => {
                    out.untagged = true;
                }
                Meta::Path(p) if p.is_ident("deny_unknown_fields") || p.is_ident("other") || p.is_ident("skip_deserializing") => {}
                Meta::NameValue(nv) if nv.path.is_ident("alias") => {}
                other => {
                    return Err(syn::Error::new_spanned(other, "unsupported variant serde attribute for `SerializeJson`"));
                }
            }
        }
    }
    Ok(out)
}

fn parse_field_attrs(attrs: &[Attribute]) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::NameValue(nv) if nv.path.is_ident("rename") => {
                    out.rename = Some(str_lit(&nv.value)?);
                }
                Meta::Path(p) if p.is_ident("skip") || p.is_ident("skip_serializing") => {
                    out.skip = true;
                }
                Meta::NameValue(nv) if nv.path.is_ident("skip_serializing_if") => {
                    out.skip_serializing_if = Some(parse_path_lit(&nv.value)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("serialize_with") => {
                    out.serialize_with = Some(parse_path_lit(&nv.value)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("with") => {
                    let mut p = parse_path_lit(&nv.value)?;
                    p.path.segments.push(syn::PathSegment::from(format_ident!("serialize")));
                    out.serialize_with = Some(p);
                }
                Meta::Path(p) if p.is_ident("flatten") => {
                    out.flatten = true;
                }
                // Deserialize-only field attributes: safely ignored during serialization.
                Meta::Path(p) if p.is_ident("default") || p.is_ident("borrow") || p.is_ident("skip_deserializing") => {}
                Meta::NameValue(nv)
                    if nv.path.is_ident("default")
                        || nv.path.is_ident("deserialize_with")
                        || nv.path.is_ident("alias")
                        || nv.path.is_ident("borrow") => {}
                other => {
                    return Err(syn::Error::new_spanned(other, "unsupported field serde attribute for `SerializeJson`"));
                }
            }
        }
    }
    Ok(out)
}

fn json_escape_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 2);
    out.push(b'"');
    for b in s.bytes() {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\x08' => out.extend_from_slice(b"\\b"),
            b'\x0c' => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0..=0x1f => {
                let hex = b"0123456789abcdef";
                out.extend_from_slice(&[b'\\', b'u', b'0', b'0', hex[(b >> 4) as usize], hex[(b & 0xf) as usize]]);
            }
            _ => out.push(b),
        }
    }
    out.push(b'"');
    out
}

fn key_colon_lit(key: &str) -> LitByteStr {
    let mut b = json_escape_bytes(key);
    b.push(b':');
    LitByteStr::new(&b, proc_macro2::Span::call_site())
}

fn raw_lit(bytes: &[u8]) -> LitByteStr {
    LitByteStr::new(bytes, proc_macro2::Span::call_site())
}

enum PrimKind {
    Str,
    Bool,
    F64,
    F32,
    U64,
    I64,
}

fn prim_kind(ty: &Type) -> Option<PrimKind> {
    let Type::Path(tp) = ty else { return None };
    if tp.qself.is_some() {
        return None;
    }
    let seg = tp.path.segments.last()?;
    if !seg.arguments.is_empty() {
        return None;
    }
    match seg.ident.to_string().as_str() {
        "String" => Some(PrimKind::Str),
        "bool" => Some(PrimKind::Bool),
        "f64" => Some(PrimKind::F64),
        "f32" => Some(PrimKind::F32),
        "u8" | "u16" | "u32" | "u64" | "usize" => Some(PrimKind::U64),
        "i8" | "i16" | "i32" | "i64" | "isize" => Some(PrimKind::I64),
        _ => None,
    }
}

fn option_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(tp) = ty else { return None };
    if tp.qself.is_some() {
        return None;
    }
    let seg = tp.path.segments.last()?;
    if seg.ident != "Option" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(ab) = &seg.arguments else { return None };
    if ab.args.len() != 1 {
        return None;
    }
    match ab.args.first()? {
        syn::GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn is_option_is_none(ep: &syn::ExprPath) -> bool {
    if ep.qself.is_some() {
        return false;
    }
    let segs: Vec<String> = ep.path.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(
        segs.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
        ["Option", "is_none"] | ["core", "option", "Option", "is_none"] | ["std", "option", "Option", "is_none"]
    )
}

fn emit_field_value_stmt(key_lit: &LitByteStr, expr: Tokens, ty: &Type, ser_with: Option<&syn::ExprPath>) -> Tokens {
    let js = quote!(::solidcraft_geom::json_ser);
    if let Some(sw) = ser_with {
        return quote! {
            #js::field_key_raw(&mut __first, #key_lit);
            #sw(#expr, #js::JsonOutSerializer)?;
        };
    }
    match prim_kind(ty) {
        Some(PrimKind::Str) => quote!(#js::field_str(&mut __first, #key_lit, #expr);),
        Some(PrimKind::Bool) => quote!(#js::field_bool(&mut __first, #key_lit, *#expr);),
        Some(PrimKind::F64) => quote!(#js::field_f64(&mut __first, #key_lit, *#expr)?;),
        Some(PrimKind::F32) => quote!(#js::field_f32(&mut __first, #key_lit, *#expr)?;),
        Some(PrimKind::U64) => quote!(#js::field_u64(&mut __first, #key_lit, *#expr as u64);),
        Some(PrimKind::I64) => quote!(#js::field_i64(&mut __first, #key_lit, *#expr as i64);),
        None => quote!(#js::field_val(&mut __first, #key_lit, #expr)?;),
    }
}

fn emit_raw_field_value_stmt(prefix_lit: &LitByteStr, expr: Tokens, ty: &Type, ser_with: Option<&syn::ExprPath>) -> Tokens {
    let js = quote!(::solidcraft_geom::json_ser);
    if let Some(sw) = ser_with {
        return quote! {
            #js::write_raw_bytes(#prefix_lit);
            #sw(#expr, #js::JsonOutSerializer)?;
        };
    }
    match prim_kind(ty) {
        Some(PrimKind::Str) => quote!(#js::raw_str(#prefix_lit, #expr);),
        Some(PrimKind::Bool) => quote!(#js::raw_bool(#prefix_lit, *#expr);),
        Some(PrimKind::F64) => quote!(#js::raw_f64(#prefix_lit, *#expr)?;),
        Some(PrimKind::F32) => quote!(#js::raw_f32(#prefix_lit, *#expr)?;),
        Some(PrimKind::U64) => quote!(#js::raw_u64(#prefix_lit, *#expr as u64);),
        Some(PrimKind::I64) => quote!(#js::raw_i64(#prefix_lit, *#expr as i64);),
        None => quote!(#js::raw_val(#prefix_lit, #expr)?;),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstState {
    AlwaysTrue,
    AlwaysFalse,
    Runtime,
}

fn gen_named_object(
    named: &syn::FieldsNamed,
    rename_all: RenameRule,
    open_bytes: &[u8],
    close_bytes: &[u8],
    initial_first: bool,
    access: impl Fn(&syn::Ident) -> Tokens,
) -> syn::Result<Tokens> {
    let js = quote!(::solidcraft_geom::json_ser);
    let has_cfg = named.named.iter().any(|f| f.attrs.iter().any(|a| a.path().is_ident("cfg")));
    if has_cfg {
        let stmts = gen_named_fields_body(named, rename_all, access)?;
        let open_stmt = if open_bytes == b"{" {
            quote!(#js::begin_obj();)
        } else {
            let lit = raw_lit(open_bytes);
            quote!(#js::write_raw_bytes(#lit);)
        };
        let close_stmt = if close_bytes == b"}" {
            quote!(#js::end_obj();)
        } else {
            let lit = raw_lit(close_bytes);
            quote!(#js::write_raw_bytes(#lit);)
        };
        return Ok(quote! {
            #open_stmt
            let mut __first = #initial_first;
            #(#stmts)*
            #close_stmt
        });
    }

    let mut stmts = Vec::new();
    let mut state = if initial_first { FirstState::AlwaysTrue } else { FirstState::AlwaysFalse };
    let mut pending_open: Option<Vec<u8>> = Some(open_bytes.to_vec());

    let flush_open = |pending: &mut Option<Vec<u8>>, out: &mut Vec<Tokens>| {
        if let Some(open) = pending.take() {
            if open == b"{" {
                out.push(quote!(#js::begin_obj();));
            } else {
                let lit = raw_lit(&open);
                out.push(quote!(#js::write_raw_bytes(#lit);));
            }
        }
    };

    for field in &named.named {
        let fa = parse_field_attrs(&field.attrs)?;
        if fa.skip {
            continue;
        }
        let ident = field.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(field, "expected named field"))?;
        let val_expr = access(ident);

        if fa.flatten {
            flush_open(&mut pending_open, &mut stmts);
            let flatten_call = |after: bool| {
                if let Some(sw) = &fa.serialize_with {
                    if after {
                        quote!(#js::flatten_fn_after(&mut || #sw(#val_expr, #js::JsonOutSerializer))?;)
                    } else {
                        quote!(#js::flatten_fn(&mut __first, &mut || #sw(#val_expr, #js::JsonOutSerializer))?;)
                    }
                } else if after {
                    quote!(#js::flatten_field_after(#val_expr)?;)
                } else {
                    quote!(#js::flatten_field(&mut __first, #val_expr)?;)
                }
            };
            match state {
                FirstState::AlwaysTrue => {
                    stmts.push(quote!(let mut __first = true;));
                    state = FirstState::Runtime;
                    let call = flatten_call(false);
                    let stmt = if let Some(pred) = &fa.skip_serializing_if { quote!(if !#pred(#val_expr) { #call }) } else { call };
                    stmts.push(stmt);
                }
                FirstState::AlwaysFalse => {
                    let call = flatten_call(true);
                    let stmt = if let Some(pred) = &fa.skip_serializing_if { quote!(if !#pred(#val_expr) { #call }) } else { call };
                    stmts.push(stmt);
                }
                FirstState::Runtime => {
                    let call = flatten_call(false);
                    let stmt = if let Some(pred) = &fa.skip_serializing_if { quote!(if !#pred(#val_expr) { #call }) } else { call };
                    stmts.push(stmt);
                }
            }
            continue;
        }

        let raw_name = ident.to_string();
        let clean_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
        let key_name = fa.rename.unwrap_or_else(|| rename_all.apply_field(clean_name));
        let mut key_colon = json_escape_bytes(&key_name);
        key_colon.push(b':');

        if let Some(pred) = &fa.skip_serializing_if {
            match state {
                FirstState::AlwaysTrue => {
                    flush_open(&mut pending_open, &mut stmts);
                    stmts.push(quote!(let mut __first = true;));
                    state = FirstState::Runtime;
                    let key_lit = raw_lit(&key_colon);
                    let stmt = if fa.serialize_with.is_none()
                        && is_option_is_none(pred)
                        && let Some(inner_ty) = option_inner(&field.ty)
                    {
                        let inner_emit = emit_field_value_stmt(&key_lit, quote!(__v), inner_ty, None);
                        quote!(if let ::core::option::Option::Some(__v) = #val_expr { #inner_emit })
                    } else {
                        let inner_emit = emit_field_value_stmt(&key_lit, val_expr.clone(), &field.ty, fa.serialize_with.as_ref());
                        quote!(if !#pred(#val_expr) { #inner_emit })
                    };
                    stmts.push(stmt);
                }
                FirstState::AlwaysFalse => {
                    flush_open(&mut pending_open, &mut stmts);
                    let mut comma_key = Vec::with_capacity(1 + key_colon.len());
                    comma_key.push(b',');
                    comma_key.extend_from_slice(&key_colon);
                    let prefix_lit = raw_lit(&comma_key);
                    let stmt = if fa.serialize_with.is_none()
                        && is_option_is_none(pred)
                        && let Some(inner_ty) = option_inner(&field.ty)
                    {
                        let inner_emit = emit_raw_field_value_stmt(&prefix_lit, quote!(__v), inner_ty, None);
                        quote!(if let ::core::option::Option::Some(__v) = #val_expr { #inner_emit })
                    } else {
                        let inner_emit = emit_raw_field_value_stmt(&prefix_lit, val_expr.clone(), &field.ty, fa.serialize_with.as_ref());
                        quote!(if !#pred(#val_expr) { #inner_emit })
                    };
                    stmts.push(stmt);
                }
                FirstState::Runtime => {
                    let key_lit = raw_lit(&key_colon);
                    let stmt = if fa.serialize_with.is_none()
                        && is_option_is_none(pred)
                        && let Some(inner_ty) = option_inner(&field.ty)
                    {
                        let inner_emit = emit_field_value_stmt(&key_lit, quote!(__v), inner_ty, None);
                        quote!(if let ::core::option::Option::Some(__v) = #val_expr { #inner_emit })
                    } else {
                        let inner_emit = emit_field_value_stmt(&key_lit, val_expr.clone(), &field.ty, fa.serialize_with.as_ref());
                        quote!(if !#pred(#val_expr) { #inner_emit })
                    };
                    stmts.push(stmt);
                }
            }
        } else {
            match state {
                FirstState::AlwaysTrue => {
                    let mut prefix = pending_open.take().unwrap_or_default();
                    prefix.extend_from_slice(&key_colon);
                    let prefix_lit = raw_lit(&prefix);
                    stmts.push(emit_raw_field_value_stmt(&prefix_lit, val_expr, &field.ty, fa.serialize_with.as_ref()));
                    state = FirstState::AlwaysFalse;
                }
                FirstState::AlwaysFalse => {
                    let mut prefix = pending_open.take().unwrap_or_default();
                    prefix.push(b',');
                    prefix.extend_from_slice(&key_colon);
                    let prefix_lit = raw_lit(&prefix);
                    stmts.push(emit_raw_field_value_stmt(&prefix_lit, val_expr, &field.ty, fa.serialize_with.as_ref()));
                }
                FirstState::Runtime => {
                    let key_lit = raw_lit(&key_colon);
                    stmts.push(emit_field_value_stmt(&key_lit, val_expr, &field.ty, fa.serialize_with.as_ref()));
                    state = FirstState::AlwaysFalse;
                }
            }
        }
    }

    if let Some(mut open) = pending_open.take() {
        open.extend_from_slice(close_bytes);
        let full_lit = raw_lit(&open);
        stmts.push(quote!(#js::write_raw_bytes(#full_lit);));
    } else if close_bytes == b"}" {
        stmts.push(quote!(#js::end_obj();));
    } else {
        let close_lit = raw_lit(close_bytes);
        stmts.push(quote!(#js::write_raw_bytes(#close_lit);));
    }

    Ok(quote!(#(#stmts)*))
}

fn emit_bare_value_stmt(expr: Tokens, ty: &Type, ser_with: Option<&syn::ExprPath>) -> Tokens {
    let js = quote!(::solidcraft_geom::json_ser);
    if let Some(sw) = ser_with {
        return quote!(#sw(#expr, #js::JsonOutSerializer)?;);
    }
    match prim_kind(ty) {
        Some(PrimKind::Str) => quote!(#js::write_str(#expr);),
        Some(PrimKind::Bool) => quote!(#js::write_bool(*#expr);),
        Some(PrimKind::F64) => quote!(#js::write_f64(*#expr)?;),
        Some(PrimKind::F32) => quote!(#js::write_f32(*#expr)?;),
        Some(PrimKind::U64) => quote!(#js::write_u64(*#expr as u64);),
        Some(PrimKind::I64) => quote!(#js::write_i64(*#expr as i64);),
        None => quote!(#js::emit_val(#expr)?;),
    }
}

fn bind_named_fields(named: &syn::FieldsNamed) -> syn::Result<Vec<(&syn::Ident, syn::Ident)>> {
    let mut binds = Vec::with_capacity(named.named.len());
    for (i, f) in named.named.iter().enumerate() {
        let id = f.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(f, "expected named field"))?;
        binds.push((id, format_ident!("__f{i}")));
    }
    Ok(binds)
}

fn bound_ident(binds: &[(&syn::Ident, syn::Ident)], id: &syn::Ident) -> Tokens {
    match binds.iter().find(|(k, _)| *k == id) {
        Some((_, b)) => quote!(#b),
        None => quote!(#id),
    }
}

fn gen_named_fields_body(named: &syn::FieldsNamed, rename_all: RenameRule, access: impl Fn(&syn::Ident) -> Tokens) -> syn::Result<Vec<Tokens>> {
    let js = quote!(::solidcraft_geom::json_ser);
    let mut stmts = Vec::new();
    for field in &named.named {
        let fa = parse_field_attrs(&field.attrs)?;
        if fa.skip {
            continue;
        }
        let f_cfgs: Vec<&Attribute> = field.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
        let ident = field.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(field, "expected named field"))?;
        let val_expr = access(ident);

        if fa.flatten {
            let call = if let Some(sw) = &fa.serialize_with {
                quote!(#js::flatten_fn(&mut __first, &mut || #sw(#val_expr, #js::JsonOutSerializer))?;)
            } else {
                quote!(#js::flatten_field(&mut __first, #val_expr)?;)
            };
            let stmt = if let Some(pred) = &fa.skip_serializing_if {
                quote! {
                    #(#f_cfgs)*
                    if !#pred(#val_expr) {
                        #call
                    }
                }
            } else {
                quote! {
                    #(#f_cfgs)*
                    #call
                }
            };
            stmts.push(stmt);
            continue;
        }

        let raw_name = ident.to_string();
        let clean_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
        let key_name = fa.rename.unwrap_or_else(|| rename_all.apply_field(clean_name));
        let key_lit = key_colon_lit(&key_name);

        let stmt = if let Some(pred) = &fa.skip_serializing_if {
            if fa.serialize_with.is_none()
                && is_option_is_none(pred)
                && let Some(inner_ty) = option_inner(&field.ty)
            {
                let inner_emit = emit_field_value_stmt(&key_lit, quote!(__v), inner_ty, None);
                quote! {
                    #(#f_cfgs)*
                    if let ::core::option::Option::Some(__v) = #val_expr {
                        #inner_emit
                    }
                }
            } else {
                let inner_emit = emit_field_value_stmt(&key_lit, val_expr.clone(), &field.ty, fa.serialize_with.as_ref());
                quote! {
                    #(#f_cfgs)*
                    if !#pred(#val_expr) {
                        #inner_emit
                    }
                }
            }
        } else {
            let inner_emit = emit_field_value_stmt(&key_lit, val_expr, &field.ty, fa.serialize_with.as_ref());
            quote! {
                #(#f_cfgs)*
                { #inner_emit }
            }
        };
        stmts.push(stmt);
    }
    Ok(stmts)
}

fn gen_tuple_fields_body(unnamed: &syn::FieldsUnnamed, access: impl Fn(usize) -> Tokens) -> syn::Result<Vec<Tokens>> {
    let js = quote!(::solidcraft_geom::json_ser);
    let mut stmts = Vec::new();
    for (idx, field) in unnamed.unnamed.iter().enumerate() {
        let fa = parse_field_attrs(&field.attrs)?;
        if fa.skip {
            continue;
        }
        let f_cfgs: Vec<&Attribute> = field.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
        let val_expr = access(idx);
        let inner = emit_bare_value_stmt(val_expr.clone(), &field.ty, fa.serialize_with.as_ref());
        let stmt = if let Some(pred) = &fa.skip_serializing_if {
            quote! {
                #(#f_cfgs)*
                if !#pred(#val_expr) {
                    #js::seq_sep(&mut __first);
                    #inner
                }
            }
        } else {
            quote! {
                #(#f_cfgs)*
                {
                    #js::seq_sep(&mut __first);
                    #inner
                }
            }
        };
        stmts.push(stmt);
    }
    Ok(stmts)
}

pub(crate) fn expand_serialize_json(input: &DeriveInput) -> syn::Result<Tokens> {
    let name = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "`SerializeJson` does not support generic types"));
    }
    let ca = parse_container_attrs(&input.attrs)?;
    let js = quote!(::solidcraft_geom::json_ser);

    match &input.data {
        Data::Struct(ds) => {
            let body = if ca.transparent {
                match &ds.fields {
                    Fields::Named(named) => {
                        let mut kept = Vec::new();
                        for f in &named.named {
                            let fa = parse_field_attrs(&f.attrs)?;
                            if !fa.skip {
                                kept.push((f, fa));
                            }
                        }
                        if kept.len() != 1 {
                            return Err(syn::Error::new_spanned(named, "transparent struct must have 1 non-skipped field"));
                        }
                        let (f, fa) = &kept[0];
                        let id = f.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(f, "expected ident"))?;
                        emit_bare_value_stmt(quote!(&self.#id), &f.ty, fa.serialize_with.as_ref())
                    }
                    Fields::Unnamed(unnamed) => {
                        let mut kept = Vec::new();
                        for (i, f) in unnamed.unnamed.iter().enumerate() {
                            let fa = parse_field_attrs(&f.attrs)?;
                            if !fa.skip {
                                kept.push((i, f, fa));
                            }
                        }
                        if kept.len() != 1 {
                            return Err(syn::Error::new_spanned(unnamed, "transparent struct must have 1 non-skipped field"));
                        }
                        let (i, f, fa) = &kept[0];
                        let idx = syn::Index::from(*i);
                        emit_bare_value_stmt(quote!(&self.#idx), &f.ty, fa.serialize_with.as_ref())
                    }
                    Fields::Unit => return Err(syn::Error::new_spanned(&ds.fields, "transparent unit struct unsupported")),
                }
            } else {
                match &ds.fields {
                    Fields::Unit => quote!(#js::write_null();),
                    Fields::Named(named) => gen_named_object(named, ca.rename_all, b"{", b"}", true, |id| quote!(&self.#id))?,
                    Fields::Unnamed(unnamed) => {
                        let mut non_skipped = Vec::new();
                        for (i, f) in unnamed.unnamed.iter().enumerate() {
                            let fa = parse_field_attrs(&f.attrs)?;
                            if !fa.skip {
                                non_skipped.push((i, f, fa));
                            }
                        }
                        if non_skipped.len() == 1 && unnamed.unnamed.len() == 1 {
                            let (i, f, fa) = &non_skipped[0];
                            let idx = syn::Index::from(*i);
                            emit_bare_value_stmt(quote!(&self.#idx), &f.ty, fa.serialize_with.as_ref())
                        } else {
                            let stmts = gen_tuple_fields_body(unnamed, |i| {
                                let idx = syn::Index::from(i);
                                quote!(&self.#idx)
                            })?;
                            quote! {
                                #js::begin_arr();
                                let mut __first = true;
                                #(#stmts)*
                                #js::end_arr();
                            }
                        }
                    }
                }
            };

            Ok(quote! {
                impl #js::DirectJson for #name {
                    #[inline(never)]
                    #[allow(unused_variables, unused_mut)]
                    fn write_direct_json(&self) -> ::core::result::Result<(), #js::JsonError> {
                        #body
                        Ok(())
                    }
                }

                impl ::serde::Serialize for #name {
                    fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {
                        #js::serialize_direct(serializer, self)
                    }
                }
            })
        }
        Data::Enum(de) => {
            // Fast path for pure unit-variant externally-tagged enums: compact match -> serialize_str.
            // Variant-level `#[serde(untagged)]` writes `null`, so exclude enums containing one.
            let mut all_unit = ca.tag.is_none() && !ca.untagged;
            if all_unit {
                for v in &de.variants {
                    if !matches!(v.fields, Fields::Unit) || parse_variant_attrs(&v.attrs)?.untagged {
                        all_unit = false;
                        break;
                    }
                }
            }
            if all_unit {
                let mut arms = Vec::new();
                for v in &de.variants {
                    let va = parse_variant_attrs(&v.attrs)?;
                    let v_cfgs: Vec<&Attribute> = v.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
                    let v_id = &v.ident;
                    if va.skip {
                        arms.push(quote! {
                            #(#v_cfgs)*
                            Self::#v_id => return Err(::serde::ser::Error::custom("cannot serialize skipped variant")),
                        });
                    } else {
                        let raw_name = v_id.to_string();
                        let clean_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
                        let v_name = va.rename.unwrap_or_else(|| ca.rename_all.apply_variant(clean_name));
                        arms.push(quote! {
                            #(#v_cfgs)*
                            Self::#v_id => #v_name,
                        });
                    }
                }
                return Ok(quote! {
                    impl ::serde::Serialize for #name {
                        fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {
                            let __s = match self {
                                #(#arms)*
                            };
                            serializer.serialize_str(__s)
                        }
                    }
                });
            }

            let mut arms = Vec::new();
            for v in &de.variants {
                let va = parse_variant_attrs(&v.attrs)?;
                let v_cfgs: Vec<&Attribute> = v.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
                let v_id = &v.ident;
                let raw_name = v_id.to_string();
                let clean_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
                let v_name = va.rename.unwrap_or_else(|| ca.rename_all.apply_variant(clean_name));
                let is_untagged = ca.untagged || va.untagged;

                if va.skip {
                    let pat = match &v.fields {
                        Fields::Unit => quote!(Self::#v_id),
                        Fields::Named(_) => quote!(Self::#v_id { .. }),
                        Fields::Unnamed(_) => quote!(Self::#v_id(..)),
                    };
                    arms.push(quote! {
                        #(#v_cfgs)*
                        #pat => return Err(#js::skipped_variant_err()),
                    });
                    continue;
                }

                let arm = match (&ca.tag, &ca.content, is_untagged) {
                    (_, _, true) => match &v.fields {
                        Fields::Unit => quote! {
                            #(#v_cfgs)*
                            Self::#v_id => { #js::write_null(); }
                        },
                        Fields::Unnamed(u) if u.unnamed.len() == 1 => {
                            let f = &u.unnamed[0];
                            let fa = parse_field_attrs(&f.attrs)?;
                            let emit = emit_bare_value_stmt(quote!(__v0), &f.ty, fa.serialize_with.as_ref());
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id(__v0) => { #emit }
                            }
                        }
                        Fields::Unnamed(u) => {
                            let pats: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__v{i}")).collect();
                            let stmts = gen_tuple_fields_body(u, |i| {
                                let p = format_ident!("__v{i}");
                                quote!(#p)
                            })?;
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id(#(#pats),*) => {
                                    #js::begin_arr();
                                    let mut __first = true;
                                    #(#stmts)*
                                    #js::end_arr();
                                }
                            }
                        }
                        Fields::Named(named) => {
                            let binds = bind_named_fields(named)?;
                            let pat_fields: Vec<_> = binds.iter().map(|(id, b)| quote!(#id: #b)).collect();
                            let obj_body = gen_named_object(named, va.rename_all, b"{", b"}", true, |id| bound_ident(&binds, id))?;
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id { #(#pat_fields),* } => { #obj_body }
                            }
                        }
                    },
                    // Internally tagged: `#[serde(tag = "t")]`
                    (Some(tag), None, false) => {
                        let mut tag_prefix = vec![b'{'];
                        tag_prefix.extend_from_slice(&json_escape_bytes(tag));
                        tag_prefix.push(b':');
                        tag_prefix.extend_from_slice(&json_escape_bytes(&v_name));
                        match &v.fields {
                            Fields::Unit => {
                                let mut full = tag_prefix;
                                full.push(b'}');
                                let lit = raw_lit(&full);
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id => { #js::write_raw_bytes(#lit); }
                                }
                            }
                            Fields::Named(named) => {
                                let binds = bind_named_fields(named)?;
                                let pat_fields: Vec<_> = binds.iter().map(|(id, b)| quote!(#id: #b)).collect();
                                let obj_body = gen_named_object(named, va.rename_all, &tag_prefix, b"}", false, |id| bound_ident(&binds, id))?;
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id { #(#pat_fields),* } => { #obj_body }
                                }
                            }
                            Fields::Unnamed(u) if u.unnamed.len() == 1 => {
                                let prefix_lit = raw_lit(&tag_prefix);
                                let f = &u.unnamed[0];
                                let fa = parse_field_attrs(&f.attrs)?;
                                let flatten_stmt = if let Some(sw) = fa.serialize_with.as_ref() {
                                    quote!(#js::flatten_fn_after(&mut || #sw(__v0, #js::JsonOutSerializer))?;)
                                } else {
                                    quote!(#js::flatten_field_after(__v0)?;)
                                };
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id(__v0) => {
                                        #js::write_raw_bytes(#prefix_lit);
                                        #flatten_stmt
                                        #js::end_obj();
                                    }
                                }
                            }
                            Fields::Unnamed(u) => {
                                return Err(syn::Error::new_spanned(u, "internally-tagged tuple variants with != 1 field are unsupported"));
                            }
                        }
                    }
                    // Adjacently tagged: `#[serde(tag = "t", content = "c")]`
                    (Some(tag), Some(content), false) => {
                        let mut tag_prefix = vec![b'{'];
                        tag_prefix.extend_from_slice(&json_escape_bytes(tag));
                        tag_prefix.push(b':');
                        tag_prefix.extend_from_slice(&json_escape_bytes(&v_name));
                        match &v.fields {
                            Fields::Unit => {
                                tag_prefix.push(b'}');
                                let lit = raw_lit(&tag_prefix);
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id => { #js::write_raw_bytes(#lit); }
                                }
                            }
                            Fields::Unnamed(u) if u.unnamed.len() == 1 => {
                                tag_prefix.push(b',');
                                tag_prefix.extend_from_slice(&json_escape_bytes(content));
                                tag_prefix.push(b':');
                                let lit = raw_lit(&tag_prefix);
                                let f = &u.unnamed[0];
                                let fa = parse_field_attrs(&f.attrs)?;
                                let emit = emit_bare_value_stmt(quote!(__v0), &f.ty, fa.serialize_with.as_ref());
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id(__v0) => {
                                        #js::write_raw_bytes(#lit);
                                        #emit
                                        #js::end_obj();
                                    }
                                }
                            }
                            Fields::Unnamed(u) => {
                                tag_prefix.push(b',');
                                tag_prefix.extend_from_slice(&json_escape_bytes(content));
                                tag_prefix.extend_from_slice(b":[");
                                let lit = raw_lit(&tag_prefix);
                                let pats: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__v{i}")).collect();
                                let stmts = gen_tuple_fields_body(u, |i| {
                                    let p = format_ident!("__v{i}");
                                    quote!(#p)
                                })?;
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id(#(#pats),*) => {
                                        #js::write_raw_bytes(#lit);
                                        let mut __first = true;
                                        #(#stmts)*
                                        #js::write_raw_bytes(b"]}");
                                    }
                                }
                            }
                            Fields::Named(named) => {
                                tag_prefix.push(b',');
                                tag_prefix.extend_from_slice(&json_escape_bytes(content));
                                tag_prefix.extend_from_slice(b":{");
                                let binds = bind_named_fields(named)?;
                                let pat_fields: Vec<_> = binds.iter().map(|(id, b)| quote!(#id: #b)).collect();
                                let obj_body = gen_named_object(named, va.rename_all, &tag_prefix, b"}}", true, |id| bound_ident(&binds, id))?;
                                quote! {
                                    #(#v_cfgs)*
                                    Self::#v_id { #(#pat_fields),* } => { #obj_body }
                                }
                            }
                        }
                    }
                    // Externally tagged (default)
                    (None, None, false) => match &v.fields {
                        Fields::Unit => {
                            let lit = raw_lit(&json_escape_bytes(&v_name));
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id => { #js::write_raw_bytes(#lit); }
                            }
                        }
                        Fields::Unnamed(u) if u.unnamed.len() == 1 => {
                            let mut prefix = vec![b'{'];
                            prefix.extend_from_slice(&json_escape_bytes(&v_name));
                            prefix.push(b':');
                            let lit = raw_lit(&prefix);
                            let f = &u.unnamed[0];
                            let fa = parse_field_attrs(&f.attrs)?;
                            let emit = emit_bare_value_stmt(quote!(__v0), &f.ty, fa.serialize_with.as_ref());
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id(__v0) => {
                                    #js::write_raw_bytes(#lit);
                                    #emit
                                    #js::end_obj();
                                }
                            }
                        }
                        Fields::Unnamed(u) => {
                            let mut prefix = vec![b'{'];
                            prefix.extend_from_slice(&json_escape_bytes(&v_name));
                            prefix.extend_from_slice(b":[");
                            let lit = raw_lit(&prefix);
                            let pats: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__v{i}")).collect();
                            let stmts = gen_tuple_fields_body(u, |i| {
                                let p = format_ident!("__v{i}");
                                quote!(#p)
                            })?;
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id(#(#pats),*) => {
                                    #js::write_raw_bytes(#lit);
                                    let mut __first = true;
                                    #(#stmts)*
                                    #js::write_raw_bytes(b"]}");
                                }
                            }
                        }
                        Fields::Named(named) => {
                            let mut prefix = vec![b'{'];
                            prefix.extend_from_slice(&json_escape_bytes(&v_name));
                            prefix.extend_from_slice(b":{");
                            let binds = bind_named_fields(named)?;
                            let pat_fields: Vec<_> = binds.iter().map(|(id, b)| quote!(#id: #b)).collect();
                            let obj_body = gen_named_object(named, va.rename_all, &prefix, b"}}", true, |id| bound_ident(&binds, id))?;
                            quote! {
                                #(#v_cfgs)*
                                Self::#v_id { #(#pat_fields),* } => { #obj_body }
                            }
                        }
                    },
                    (None, Some(_), false) => {
                        return Err(syn::Error::new_spanned(&input.ident, "`content` requires `tag`"));
                    }
                };
                arms.push(arm);
            }

            Ok(quote! {
                impl #js::DirectJson for #name {
                    #[inline(never)]
                    #[allow(unused_variables, unused_mut)]
                    fn write_direct_json(&self) -> ::core::result::Result<(), #js::JsonError> {
                        match self {
                            #(#arms)*
                        }
                        Ok(())
                    }
                }

                impl ::serde::Serialize for #name {
                    fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {
                        #js::serialize_direct(serializer, self)
                    }
                }
            })
        }
        Data::Union(u) => Err(syn::Error::new_spanned(u.union_token, "`SerializeJson` does not support unions")),
    }
}
