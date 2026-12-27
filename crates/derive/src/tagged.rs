//! Direct map-popping `serde::Deserialize` derives for `solidcraft-doc` (`DeserializeTagged`,
//! `DeserializeDoc`) and `solidcraft-engine::schema` (`DeserializePath`).
//!
//! Standard `#[derive(serde::Deserialize)]` emits a per-type `__Field` enum, `__FieldVisitor`
//! (`visit_str`/`visit_bytes`/`visit_u64`/`expecting`), `__Visitor` (`visit_map` + dead
//! `visit_seq`), and monomorphizes every deserializer backend (`BudgetedDeserializer`,
//! `serde_json::Deserializer`, `ValuePathDeserializer`, `ContentDeserializer`) for every struct
//! and internally-tagged enum variant (~5–8 KB per type).
//!
//! Instead, these derives read fields directly from a `serde_json::Map<String, Value>` through a
//! shared concrete reader (`DocObjReader` or `PathObjReader`), keeping exact `serde` semantics,
//! memory-budget enforcement, and `PathError` locations with a tiny fraction of the code.

use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
use syn::{Attribute, Data, DeriveInput, Expr, ExprLit, Fields, Lit, Meta, Token, Type};

#[derive(Clone, Copy, Default)]
pub(crate) enum RenameRule {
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
    pub(crate) fn parse(s: &str, span: proc_macro2::Span) -> syn::Result<Self> {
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

    pub(crate) fn apply_variant(self, variant: &str) -> String {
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

    pub(crate) fn apply_field(self, field: &str) -> String {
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
    tag: Option<String>,
    content: Option<String>,
    rename_all: RenameRule,
    rename_all_fields: RenameRule,
    deny_unknown_fields: bool,
    default: bool,
    default_fn: Option<syn::Path>,
}

fn str_lit(expr: &Expr) -> syn::Result<String> {
    if let Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) = expr { Ok(s.value()) } else { Err(syn::Error::new_spanned(expr, "expected string literal")) }
}

fn parse_container_attrs(attrs: &[Attribute]) -> syn::Result<ContainerAttrs> {
    let mut out = ContainerAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::Path(p) if p.is_ident("deny_unknown_fields") => out.deny_unknown_fields = true,
                Meta::Path(p) if p.is_ident("default") => out.default = true,
                Meta::NameValue(nv) if nv.path.is_ident("tag") => out.tag = Some(str_lit(&nv.value)?),
                Meta::NameValue(nv) if nv.path.is_ident("content") => out.content = Some(str_lit(&nv.value)?),
                Meta::NameValue(nv) if nv.path.is_ident("rename_all") => {
                    let s = str_lit(&nv.value)?;
                    out.rename_all = RenameRule::parse(&s, nv.path.get_ident().map_or_else(proc_macro2::Span::call_site, syn::Ident::span))?;
                }
                Meta::NameValue(nv) if nv.path.is_ident("rename_all_fields") => {
                    let s = str_lit(&nv.value)?;
                    out.rename_all_fields = RenameRule::parse(&s, nv.path.get_ident().map_or_else(proc_macro2::Span::call_site, syn::Ident::span))?;
                }
                Meta::NameValue(nv) if nv.path.is_ident("default") => {
                    out.default = true;
                    out.default_fn = Some(syn::parse_str(&str_lit(&nv.value)?)?);
                }
                other => {
                    // Reject unsupported container attrs loudly rather than mis-deserializing.
                    return Err(syn::Error::new_spanned(other, "unsupported container #[serde(...)] attribute for direct map derive"));
                }
            }
        }
    }
    Ok(out)
}

#[derive(Default)]
struct VariantAttrs {
    rename: Option<String>,
    rename_all: Option<RenameRule>,
    aliases: Vec<String>,
    skip: bool,
    other: bool,
    deny_unknown_fields: bool,
}

fn parse_variant_attrs(attrs: &[Attribute]) -> syn::Result<VariantAttrs> {
    let mut out = VariantAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::Path(p) if p.is_ident("skip") || p.is_ident("skip_deserializing") => out.skip = true,
                Meta::Path(p) if p.is_ident("skip_serializing") => {}
                Meta::Path(p) if p.is_ident("other") => out.other = true,
                Meta::Path(p) if p.is_ident("deny_unknown_fields") => out.deny_unknown_fields = true,
                Meta::NameValue(nv) if nv.path.is_ident("rename") => out.rename = Some(str_lit(&nv.value)?),
                Meta::NameValue(nv) if nv.path.is_ident("rename_all") => {
                    let s = str_lit(&nv.value)?;
                    out.rename_all = Some(RenameRule::parse(&s, nv.path.get_ident().map_or_else(proc_macro2::Span::call_site, syn::Ident::span))?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("alias") => out.aliases.push(str_lit(&nv.value)?),
                other => return Err(syn::Error::new_spanned(other, "unsupported variant #[serde(...)] attribute")),
            }
        }
    }
    Ok(out)
}

#[derive(Default)]
struct FieldAttrs {
    rename: Option<String>,
    aliases: Vec<String>,
    default: bool,
    default_fn: Option<syn::Path>,
    deserialize_with: Option<syn::Path>,
    flatten: bool,
    skip_de: bool,
}

fn parse_field_attrs(attrs: &[Attribute]) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let nested = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        for meta in nested {
            match meta {
                Meta::Path(p) if p.is_ident("default") => out.default = true,
                Meta::Path(p) if p.is_ident("flatten") => out.flatten = true,
                Meta::Path(p) if p.is_ident("skip") || p.is_ident("skip_deserializing") => out.skip_de = true,
                Meta::Path(p) if p.is_ident("skip_serializing") => {}
                Meta::NameValue(nv) if nv.path.is_ident("skip_serializing_if") || nv.path.is_ident("serialize_with") => {}
                Meta::NameValue(nv) if nv.path.is_ident("default") => {
                    out.default = true;
                    out.default_fn = Some(syn::parse_str(&str_lit(&nv.value)?)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("rename") => out.rename = Some(str_lit(&nv.value)?),
                Meta::NameValue(nv) if nv.path.is_ident("alias") => out.aliases.push(str_lit(&nv.value)?),
                Meta::NameValue(nv) if nv.path.is_ident("deserialize_with") => {
                    out.deserialize_with = Some(syn::parse_str(&str_lit(&nv.value)?)?);
                }
                Meta::NameValue(nv) if nv.path.is_ident("with") => {
                    let mut p: syn::Path = syn::parse_str(&str_lit(&nv.value)?)?;
                    p.segments.push(format_ident!("deserialize").into());
                    out.deserialize_with = Some(p);
                }
                other => return Err(syn::Error::new_spanned(other, "unsupported field #[serde(...)] attribute")),
            }
        }
    }
    Ok(out)
}

fn single_type_arg<'a>(ty: &'a Type, expected_ident: &str) -> Option<&'a Type> {
    if let Type::Path(tp) = ty
        && tp.qself.is_none()
        && let Some(last) = tp.path.segments.last()
        && last.ident == expected_ident
        && let syn::PathArguments::AngleBracketed(ab) = &last.arguments
        && ab.args.len() == 1
        && let Some(syn::GenericArgument::Type(inner)) = ab.args.first()
    {
        return Some(inner);
    }
    None
}

fn is_option_type(ty: &Type) -> bool {
    single_type_arg(ty, "Option").is_some()
}

fn direct_option_inner(ty: &Type) -> Option<&Type> {
    let inner = single_type_arg(ty, "Option")?;
    if is_option_type(inner) {
        return None;
    }
    Some(inner)
}

fn direct_vec_inner(ty: &Type) -> Option<&Type> {
    single_type_arg(ty, "Vec")
}

/// True when `deserialize_with` names one of the standard `T::deserialize(d).map(Some)` helpers
/// (`present` / `super::present` / `super::types::present` / `some`) used on `Option<T>` fields.
/// Routing these directly through `PathObjReader::opt*` eliminates hundreds of per-field closures.
fn is_opt_present_helper(path: &syn::Path) -> bool {
    if path.leading_colon.is_some() || path.segments.iter().any(|s| !matches!(s.arguments, syn::PathArguments::None)) {
        return false;
    }
    let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(
        names.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
        ["present"] | ["super", "present"] | ["super", "types", "present"] | ["some"]
    )
}

#[derive(Clone, Copy)]
enum Backend {
    Doc,
    Path,
}

impl Backend {
    fn reader_ty(self) -> Tokens {
        let _ = self;
        quote!(::solidcraft_geom::path_de::PathObjReader)
    }
}

/// Emit field-reading statements and constructor expression for a named-fields struct or variant.
fn gen_named_fields(
    fields: &syn::FieldsNamed,
    rule: RenameRule,
    deny_unknown: bool,
    struct_default: bool,
    struct_default_fn: Option<&syn::Path>,
    constructor: Tokens,
    backend: Backend,
) -> syn::Result<Tokens> {
    let _ = backend.reader_ty();
    let mut expected_keys: Vec<String> = Vec::new();

    if struct_default {
        // Construct default once and overwrite present fields in place so large `#[serde(default)]`
        // structs (like `Prefs`) keep a single stack local and one drop path instead of N `Option`s,
        // an N-way branch, and duplicate constructors.
        let def_call = match struct_default_fn {
            Some(df) => quote!(#df()),
            None => quote!(<Self as ::core::default::Default>::default()),
        };
        let mut stmts = vec![quote!(let mut __out = #def_call;)];
        let mut flatten_fields: Vec<(&syn::Ident, FieldAttrs)> = Vec::new();

        for f in &fields.named {
            let ident = f.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(f, "expected named field"))?;
            let fa = parse_field_attrs(&f.attrs)?;

            if fa.skip_de {
                if let Some(df) = &fa.default_fn {
                    stmts.push(quote!(__out.#ident = #df();));
                } else {
                    stmts.push(quote!(__out.#ident = ::core::default::Default::default();));
                }
                continue;
            }

            if fa.flatten {
                flatten_fields.push((ident, fa));
                continue;
            }

            let raw_name = ident.to_string();
            let raw_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
            let key = fa.rename.unwrap_or_else(|| rule.apply_field(raw_name));
            expected_keys.push(key.clone());
            let aliases = &fa.aliases;

            let opt_inner = direct_option_inner(&f.ty);
            let vec_inner = direct_vec_inner(&f.ty);
            let opt_vec_inner = opt_inner.and_then(direct_vec_inner);
            let field_ty = &f.ty;

            if !fa.default {
                // Missing field stays at the container's default value in `__out.#ident`.
                let stmt = match (&fa.deserialize_with, aliases.is_empty()) {
                    (Some(de_fn), true) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote! {
                        if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                        __r.read_into_opt_key(#key, &mut __out.#ident)?;
                    },
                    (Some(de_fn), false) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote! {
                        if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                        __r.read_into_opt(#key, &[#(#aliases),*], &mut __out.#ident)?;
                    },
                    (Some(de_fn), true) => {
                        quote!(__r.read_into_with_key(#key, &mut __out.#ident, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?;)
                    }
                    (Some(de_fn), false) => {
                        quote!(__r.read_into_with(#key, &[#(#aliases),*], &mut __out.#ident, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?;)
                    }
                    (None, true) if opt_vec_inner.is_some() => quote!(__r.read_into_opt_vec_key(#key, &mut __out.#ident)?;),
                    (None, false) if opt_vec_inner.is_some() => quote!(__r.read_into_opt_vec(#key, &[#(#aliases),*], &mut __out.#ident)?;),
                    (None, true) if opt_inner.is_some() => quote!(__r.read_into_opt_null_key(#key, &mut __out.#ident)?;),
                    (None, false) if opt_inner.is_some() => quote!(__r.read_into_opt_null(#key, &[#(#aliases),*], &mut __out.#ident)?;),
                    (None, true) if vec_inner.is_some() => quote!(__r.read_into_vec_key(#key, &mut __out.#ident)?;),
                    (None, false) if vec_inner.is_some() => quote!(__r.read_into_vec(#key, &[#(#aliases),*], &mut __out.#ident)?;),
                    (None, true) => quote!(__r.read_into_key(#key, &mut __out.#ident)?;),
                    (None, false) => quote!(__r.read_into(#key, &[#(#aliases),*], &mut __out.#ident)?;),
                };
                stmts.push(stmt);
            } else {
                // Explicit field-level `#[serde(default)]` / `#[serde(default = "fn")]` overrides
                // the container default when absent.
                let expr = match (&fa.deserialize_with, &fa.default_fn, aliases.is_empty()) {
                    (Some(de_fn), None, true) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote!({
                        if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                        __r.opt_key(#key)?
                    }),
                    (Some(de_fn), None, false) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote!({
                        if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                        __r.opt(#key, &[#(#aliases),*])?
                    }),
                    (Some(de_fn), None, true) => {
                        quote!(__r.def_with_key(#key, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
                    }
                    (Some(de_fn), None, false) => {
                        quote!(__r.def_with(#key, &[#(#aliases),*], |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
                    }
                    (Some(de_fn), Some(df), true) => {
                        quote!(__r.def_fn_with_key(#key, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d), #df)?)
                    }
                    (Some(de_fn), Some(df), false) => {
                        quote!(__r.def_fn_with(#key, &[#(#aliases),*], |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d), #df)?)
                    }
                    (None, None, true) if opt_vec_inner.is_some() => quote!(__r.opt_vec_key(#key)?),
                    (None, None, false) if opt_vec_inner.is_some() => quote!(__r.opt_vec(#key, &[#(#aliases),*])?),
                    (None, None, true) if opt_inner.is_some() => quote!(__r.opt_null_key(#key)?),
                    (None, None, false) if opt_inner.is_some() => quote!(__r.opt_null(#key, &[#(#aliases),*])?),
                    (None, None, true) if vec_inner.is_some() => quote!(__r.vec_def_key(#key)?),
                    (None, None, false) if vec_inner.is_some() => quote!(__r.vec_def(#key, &[#(#aliases),*])?),
                    (None, Some(df), true) if vec_inner.is_some() => quote!(__r.vec_def_fn_key(#key, #df)?),
                    (None, Some(df), false) if vec_inner.is_some() => quote!(__r.vec_def_fn(#key, &[#(#aliases),*], #df)?),
                    (None, None, true) => quote!(__r.def_key(#key)?),
                    (None, None, false) => quote!(__r.def(#key, &[#(#aliases),*])?),
                    (None, Some(df), true) => quote!(__r.def_fn_key(#key, #df)?),
                    (None, Some(df), false) => quote!(__r.def_fn(#key, &[#(#aliases),*], #df)?),
                };
                stmts.push(quote!(__out.#ident = #expr;));
            }
        }

        if flatten_fields.len() > 1 {
            return Err(syn::Error::new_spanned(fields, "multiple #[serde(flatten)] fields are not supported by direct map derive"));
        }

        if let Some((ident, fa)) = flatten_fields.into_iter().next() {
            let rest_expr = match &fa.deserialize_with {
                Some(de_fn) => {
                    quote!(__out.#ident = __r.decode_rest_with(|__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?;)
                }
                None => quote!(__out.#ident = __r.decode_rest()?;),
            };
            stmts.push(rest_expr);
        } else if deny_unknown {
            stmts.push(quote!(__r.deny_unknown(&[#(#expected_keys),*])?;));
        }

        return Ok(quote! {
            #(#stmts)*
            Ok(__out)
        });
    }

    let mut normal_stmts = Vec::new();
    let mut flatten_fields: Vec<(syn::Ident, FieldAttrs)> = Vec::new();
    let mut field_names = Vec::new();
    let mut field_vars = Vec::new();

    for (idx, f) in fields.named.iter().enumerate() {
        let ident = f.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(f, "expected named field"))?;
        let var = format_ident!("__f_{idx}");
        let fa = parse_field_attrs(&f.attrs)?;
        field_names.push(ident);
        field_vars.push(var.clone());

        if fa.skip_de {
            if let Some(df) = &fa.default_fn {
                normal_stmts.push(quote!(let #var = #df();));
            } else {
                normal_stmts.push(quote!(let #var = ::core::default::Default::default();));
            }
            continue;
        }

        if fa.flatten {
            flatten_fields.push((var, fa));
            continue;
        }

        let raw_name = ident.to_string();
        let raw_name = raw_name.strip_prefix("r#").unwrap_or(&raw_name);
        let key = fa.rename.unwrap_or_else(|| rule.apply_field(raw_name));
        expected_keys.push(key.clone());
        let aliases = &fa.aliases;
        let opt_inner = direct_option_inner(&f.ty);
        let vec_inner = direct_vec_inner(&f.ty);
        let opt_vec_inner = opt_inner.and_then(direct_vec_inner);
        let opt_implicit_default = !fa.default && fa.deserialize_with.is_none() && is_option_type(&f.ty);
        let has_default = fa.default || opt_implicit_default;
        let field_ty = &f.ty;

        let expr = match (&fa.deserialize_with, has_default, &fa.default_fn, aliases.is_empty()) {
            (Some(de_fn), true, None, true) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote!({
                if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                __r.opt_key(#key)?
            }),
            (Some(de_fn), true, None, false) if opt_inner.is_some() && is_opt_present_helper(de_fn) => quote!({
                if false { let _ = |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| -> ::core::result::Result<#field_ty, ::solidcraft_geom::path_de::JsonError> { #de_fn(__d) }; }
                __r.opt(#key, &[#(#aliases),*])?
            }),
            (Some(de_fn), false, _, true) => {
                quote!(__r.req_with_key(#key, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
            }
            (Some(de_fn), false, _, false) => {
                quote!(__r.req_with(#key, &[#(#aliases),*], |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
            }
            (Some(de_fn), true, None, true) => {
                quote!(__r.def_with_key(#key, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
            }
            (Some(de_fn), true, None, false) => {
                quote!(__r.def_with(#key, &[#(#aliases),*], |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?)
            }
            (Some(de_fn), true, Some(df), true) => {
                quote!(__r.def_fn_with_key(#key, |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d), #df)?)
            }
            (Some(de_fn), true, Some(df), false) => {
                quote!(__r.def_fn_with(#key, &[#(#aliases),*], |__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d), #df)?)
            }
            (None, false, _, true) if vec_inner.is_some() => quote!(__r.vec_req_key(#key)?),
            (None, false, _, false) if vec_inner.is_some() => quote!(__r.vec_req(#key, &[#(#aliases),*])?),
            (None, true, None, true) if opt_vec_inner.is_some() => quote!(__r.opt_vec_key(#key)?),
            (None, true, None, false) if opt_vec_inner.is_some() => quote!(__r.opt_vec(#key, &[#(#aliases),*])?),
            (None, true, None, true) if opt_inner.is_some() => quote!(__r.opt_null_key(#key)?),
            (None, true, None, false) if opt_inner.is_some() => quote!(__r.opt_null(#key, &[#(#aliases),*])?),
            (None, true, None, true) if vec_inner.is_some() => quote!(__r.vec_def_key(#key)?),
            (None, true, None, false) if vec_inner.is_some() => quote!(__r.vec_def(#key, &[#(#aliases),*])?),
            (None, true, Some(df), true) if vec_inner.is_some() => quote!(__r.vec_def_fn_key(#key, #df)?),
            (None, true, Some(df), false) if vec_inner.is_some() => quote!(__r.vec_def_fn(#key, &[#(#aliases),*], #df)?),
            (None, false, _, true) => quote!(__r.req_key(#key)?),
            (None, false, _, false) => quote!(__r.req(#key, &[#(#aliases),*])?),
            (None, true, None, true) => quote!(__r.def_key(#key)?),
            (None, true, None, false) => quote!(__r.def(#key, &[#(#aliases),*])?),
            (None, true, Some(df), true) => quote!(__r.def_fn_key(#key, #df)?),
            (None, true, Some(df), false) => quote!(__r.def_fn(#key, &[#(#aliases),*], #df)?),
        };
        normal_stmts.push(quote!(let #var = #expr;));
    }

    if flatten_fields.len() > 1 {
        return Err(syn::Error::new_spanned(fields, "multiple #[serde(flatten)] fields are not supported by direct map derive"));
    }

    let mut post_stmts = Vec::new();
    if let Some((var, fa)) = flatten_fields.into_iter().next() {
        let rest_expr = match &fa.deserialize_with {
            Some(de_fn) => quote! {
                let #var = __r.decode_rest_with(|__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?;
            },
            None => quote! {
                let #var = __r.decode_rest()?;
            },
        };
        post_stmts.push(rest_expr);
    } else if deny_unknown {
        post_stmts.push(quote! {
            __r.deny_unknown(&[#(#expected_keys),*])?;
        });
    }

    Ok(quote! {
        #(#normal_stmts)*
        #(#post_stmts)*
        Ok(#constructor { #(#field_names: #field_vars,)* })
    })
}

fn expand_tagged(input: &DeriveInput, backend: Backend) -> syn::Result<Tokens> {
    let name = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "direct tagged derive does not support generic enums"));
    }
    let Data::Enum(data_enum) = &input.data else {
        return Err(syn::Error::new_spanned(input, "direct tagged derive can only be derived on enums"));
    };
    let ca = parse_container_attrs(&input.attrs)?;
    let Some(tag_field) = ca.tag else {
        return Err(syn::Error::new_spanned(input, "direct tagged derive requires `#[serde(tag = \"...\")]`"));
    };

    let reader_ty = backend.reader_ty();
    let mut arms = Vec::new();
    let mut expected_variants: Vec<String> = Vec::new();
    let mut other_variant: Option<&syn::Ident> = None;

    for variant in &data_enum.variants {
        let va = parse_variant_attrs(&variant.attrs)?;
        if va.skip {
            continue;
        }
        let v_ident = &variant.ident;
        if va.other {
            if !matches!(variant.fields, Fields::Unit) {
                return Err(syn::Error::new_spanned(variant, "#[serde(other)] is only supported on unit variants"));
            }
            if other_variant.is_some() {
                return Err(syn::Error::new_spanned(variant, "duplicate #[serde(other)] variant"));
            }
            other_variant = Some(v_ident);
            continue;
        }
        let v_cfgs: Vec<&Attribute> = variant.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
        let tag_val = va.rename.unwrap_or_else(|| ca.rename_all.apply_variant(&v_ident.to_string()));
        expected_variants.push(tag_val.clone());

        let mut pats = vec![quote!(#tag_val)];
        for a in &va.aliases {
            pats.push(quote!(#a));
        }

        let deny = ca.deny_unknown_fields || va.deny_unknown_fields;
        let arm_body = if let Some(content_field) = &ca.content {
            match &variant.fields {
                Fields::Unit => {
                    if deny {
                        quote! {
                            let _: ::core::option::Option<()> = __r.opt_key(#content_field)?;
                            __r.deny_unknown(&[#content_field])?;
                            Ok(Self::#v_ident)
                        }
                    } else {
                        quote! {
                            let _: ::core::option::Option<()> = __r.opt_key(#content_field)?;
                            Ok(Self::#v_ident)
                        }
                    }
                }
                Fields::Unnamed(unnamed) if unnamed.unnamed.len() == 1 => {
                    if deny {
                        quote! {
                            let __v = __r.req_key(#content_field)?;
                            __r.deny_unknown(&[#content_field])?;
                            Ok(Self::#v_ident(__v))
                        }
                    } else {
                        quote!(Ok(Self::#v_ident(__r.req_key(#content_field)?)))
                    }
                }
                Fields::Named(named) => {
                    let field_rule = va.rename_all.unwrap_or(ca.rename_all_fields);
                    let inner = gen_named_fields(named, field_rule, deny, false, None, quote!(Self::#v_ident), backend)?;
                    let check_outer = if deny { quote!(__r.deny_unknown(&[#content_field])?;) } else { quote!() };
                    quote! {
                        let __v = __r.with_sub_reader(#content_field, |mut __r: #reader_ty| { #inner })?;
                        #check_outer
                        Ok(__v)
                    }
                }
                Fields::Unnamed(unnamed) => {
                    return Err(syn::Error::new_spanned(unnamed, "adjacently-tagged multi-field tuple variants are not supported"));
                }
            }
        } else {
            match &variant.fields {
                Fields::Unit => {
                    if deny {
                        quote! {
                            __r.deny_unknown(&[])?;
                            Ok(Self::#v_ident)
                        }
                    } else {
                        quote!(Ok(Self::#v_ident))
                    }
                }
                Fields::Named(named) => {
                    let field_rule = va.rename_all.unwrap_or(ca.rename_all_fields);
                    gen_named_fields(named, field_rule, deny, false, None, quote!(Self::#v_ident), backend)?
                }
                Fields::Unnamed(unnamed) if unnamed.unnamed.len() == 1 => {
                    quote! {
                        Ok(Self::#v_ident(__r.decode_rest()?))
                    }
                }
                Fields::Unnamed(unnamed) => {
                    return Err(syn::Error::new_spanned(unnamed, "internally-tagged enums cannot have multi-field tuple variants"));
                }
            }
        };

        arms.push(quote! {
            #(#v_cfgs)*
            #(#pats)|* => { #arm_body }
        });
    }

    let fallback_arm = match other_variant {
        Some(other_ident) => quote!(_ => Ok(Self::#other_ident),),
        None => quote!(__other => Err(#reader_ty::unknown_variant(__other, &[#(#expected_variants),*])),),
    };

    Ok(quote! {
        impl<'de> ::serde::Deserialize<'de> for #name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::core::result::Result<Self, D::Error> {
                match Self::__deserialize_tagged_reader(#reader_ty::deserialize_from(deserializer)?) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(::solidcraft_geom::path_de::map_json_err(e)),
                }
            }
        }

        impl #name {
            #[inline(never)]
            #[doc(hidden)]
            pub(crate) fn __deserialize_tagged_reader(mut __r: #reader_ty) -> ::core::result::Result<Self, ::solidcraft_geom::path_de::JsonError> {
                let __tag = __r.take_tag(#tag_field)?;
                match __tag.as_str() {
                    #(#arms)*
                    #fallback_arm
                }
            }
        }
    })
}

pub(crate) fn expand_tagged_doc(input: &DeriveInput) -> syn::Result<Tokens> {
    expand_tagged(input, Backend::Doc)
}

fn expand_struct(input: &DeriveInput, backend: Backend) -> syn::Result<Tokens> {
    let name = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "direct map derive does not support generic structs"));
    }
    let Data::Struct(data_struct) = &input.data else {
        return Err(syn::Error::new_spanned(input, "direct map derive can only be derived on structs"));
    };
    let Fields::Named(named) = &data_struct.fields else {
        return Err(syn::Error::new_spanned(&data_struct.fields, "direct map derive requires named fields"));
    };
    let ca = parse_container_attrs(&input.attrs)?;
    let reader_ty = backend.reader_ty();
    let body = gen_named_fields(named, ca.rename_all, ca.deny_unknown_fields, ca.default, ca.default_fn.as_ref(), quote!(Self), backend)?;

    Ok(quote! {
        impl<'de> ::serde::Deserialize<'de> for #name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::core::result::Result<Self, D::Error> {
                match Self::__deserialize_map_reader(#reader_ty::deserialize_from(deserializer)?) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(::solidcraft_geom::path_de::map_json_err(e)),
                }
            }
        }

        impl #name {
            #[inline(never)]
            #[doc(hidden)]
            pub(crate) fn __deserialize_map_reader(mut __r: #reader_ty) -> ::core::result::Result<Self, ::solidcraft_geom::path_de::JsonError> {
                #body
            }
        }
    })
}

pub(crate) fn expand_doc_struct(input: &DeriveInput) -> syn::Result<Tokens> {
    expand_struct(input, Backend::Doc)
}

/// `#[derive(DeserializePath)]` on unit-only enums (no `#[serde(tag = ...)]`, all variants unit).
fn expand_unit_enum(input: &DeriveInput, data_enum: &syn::DataEnum, ca: &ContainerAttrs) -> syn::Result<Tokens> {
    let name = &input.ident;
    let name_str = name.to_string();
    let mut pairs = Vec::new();
    let mut expected = Vec::new();
    let mut arms = Vec::new();
    let mut idx: u16 = 0;

    for variant in &data_enum.variants {
        let va = parse_variant_attrs(&variant.attrs)?;
        if va.skip {
            continue;
        }
        let v_cfgs: Vec<&Attribute> = variant.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
        if !v_cfgs.is_empty() {
            return Err(syn::Error::new_spanned(variant, "DeserializePath unit enum does not support #[cfg] variants"));
        }
        let v_ident = &variant.ident;
        let wire = va.rename.unwrap_or_else(|| ca.rename_all.apply_variant(&v_ident.to_string()));
        expected.push(wire.clone());
        pairs.push(quote!((#wire, #idx)));
        for a in &va.aliases {
            pairs.push(quote!((#a, #idx)));
        }
        arms.push(quote!(#idx => Ok(Self::#v_ident),));
        idx = idx.checked_add(1).ok_or_else(|| syn::Error::new_spanned(variant, "too many variants for DeserializePath unit enum"))?;
    }

    Ok(quote! {
        impl<'de> ::serde::Deserialize<'de> for #name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::core::result::Result<Self, D::Error> {
                const __PAIRS: &[(&str, u16)] = &[#(#pairs),*];
                const __EXPECTED: &[&str] = &[#(#expected),*];
                let __idx = ::solidcraft_geom::path_de::deserialize_unit_enum(deserializer, #name_str, __PAIRS, __EXPECTED)?;
                match __idx {
                    #(#arms)*
                    _ => Err(::solidcraft_geom::path_de::invalid_variant_index_err()),
                }
            }
        }
    })
}

/// `#[derive(DeserializePath)]` on externally-tagged data enums (no `#[serde(tag = ...)]`, at
/// least one variant with fields).
fn expand_external_enum(input: &DeriveInput, data_enum: &syn::DataEnum, ca: &ContainerAttrs) -> syn::Result<Tokens> {
    let name = &input.ident;
    let reader_ty = Backend::Path.reader_ty();
    let mut arms = Vec::new();
    let mut expected_variants: Vec<String> = Vec::new();

    for variant in &data_enum.variants {
        let va = parse_variant_attrs(&variant.attrs)?;
        if va.skip {
            continue;
        }
        let v_ident = &variant.ident;
        let v_cfgs: Vec<&Attribute> = variant.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
        let tag_val = va.rename.unwrap_or_else(|| ca.rename_all.apply_variant(&v_ident.to_string()));
        expected_variants.push(tag_val.clone());

        let mut pats = vec![quote!(#tag_val)];
        for a in &va.aliases {
            pats.push(quote!(#a));
        }

        let deny = ca.deny_unknown_fields || va.deny_unknown_fields;
        let arm_body = match &variant.fields {
            Fields::Unit => {
                quote! {
                    __ext.unit()?;
                    Ok(Self::#v_ident)
                }
            }
            Fields::Named(named) => {
                let field_rule = va.rename_all.unwrap_or(ca.rename_all_fields);
                let fields_body = gen_named_fields(named, field_rule, deny, false, None, quote!(Self::#v_ident), Backend::Path)?;
                quote! {
                    let mut __r = __ext.struct_reader()?;
                    #fields_body
                }
            }
            Fields::Unnamed(unnamed) if unnamed.unnamed.is_empty() => {
                return Err(syn::Error::new_spanned(unnamed, "DeserializePath does not support 0-field tuple variants"));
            }
            Fields::Unnamed(unnamed) if unnamed.unnamed.len() == 1 => {
                let f = unnamed.unnamed.first().ok_or_else(|| syn::Error::new_spanned(unnamed, "missing tuple field"))?;
                let fa = parse_field_attrs(&f.attrs)?;
                if fa.default || fa.flatten || fa.skip_de || fa.rename.is_some() || !fa.aliases.is_empty() {
                    return Err(syn::Error::new_spanned(f, "unsupported newtype variant field #[serde(...)] attribute"));
                }
                match &fa.deserialize_with {
                    Some(de_fn) => quote! {
                        Ok(Self::#v_ident(__ext.newtype_with(|__d: ::solidcraft_geom::path_de::ValuePathDeserializer<'_>| #de_fn(__d))?))
                    },
                    None => quote! {
                        Ok(Self::#v_ident(__ext.newtype()?))
                    },
                }
            }
            Fields::Unnamed(unnamed) => {
                let mut vars = Vec::new();
                for (i, f) in unnamed.unnamed.iter().enumerate() {
                    let fa = parse_field_attrs(&f.attrs)?;
                    if fa.default || fa.flatten || fa.skip_de || fa.rename.is_some() || !fa.aliases.is_empty() || fa.deserialize_with.is_some() {
                        return Err(syn::Error::new_spanned(f, "unsupported tuple variant field #[serde(...)] attribute"));
                    }
                    vars.push(format_ident!("__t_{i}"));
                }
                quote! {
                    let (#(#vars,)*) = __ext.tuple()?;
                    Ok(Self::#v_ident(#(#vars,)*))
                }
            }
        };

        arms.push(quote! {
            #(#v_cfgs)*
            #(#pats)|* => { #arm_body }
        });
    }

    Ok(quote! {
        impl<'de> ::serde::Deserialize<'de> for #name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::core::result::Result<Self, D::Error> {
                match Self::__deserialize_ext_reader(::solidcraft_geom::path_de::ExtEnumReader::deserialize_from(deserializer)?) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(::solidcraft_geom::path_de::map_json_err(e)),
                }
            }
        }

        impl #name {
            #[inline(never)]
            #[doc(hidden)]
            pub(crate) fn __deserialize_ext_reader(__ext: ::solidcraft_geom::path_de::ExtEnumReader) -> ::core::result::Result<Self, ::solidcraft_geom::path_de::JsonError> {
                match __ext.variant() {
                    #(#arms)*
                    __other => Err(#reader_ty::unknown_variant(__other, &[#(#expected_variants),*])),
                }
            }
        }
    })
}

pub(crate) fn expand_path(input: &DeriveInput) -> syn::Result<Tokens> {
    match &input.data {
        Data::Struct(_) => expand_struct(input, Backend::Path),
        Data::Enum(data_enum) => {
            if !input.generics.params.is_empty() {
                return Err(syn::Error::new_spanned(&input.generics, "DeserializePath does not support generic enums"));
            }
            let ca = parse_container_attrs(&input.attrs)?;
            if ca.tag.is_some() {
                expand_tagged(input, Backend::Path)
            } else if data_enum.variants.iter().all(|v| matches!(v.fields, Fields::Unit)) {
                expand_unit_enum(input, data_enum, &ca)
            } else {
                expand_external_enum(input, data_enum, &ca)
            }
        }
        Data::Union(u) => Err(syn::Error::new_spanned(u.union_token, "`DeserializePath` does not support unions")),
    }
}
