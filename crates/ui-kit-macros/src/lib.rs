//! `#[plugin]`: a UI kit function a plugin panel may call, read from its own signature.
//!
//! The function stays exactly as written; built-in dialogs call it as before. Next to it the
//! attribute adds `__plugin_<name>`, a `crate::plugin_ui::Export` that calls the same function
//! from a plugin node. Each parameter after the `&mut Ui` becomes what its type says:
//!
//! | Parameter | In a plugin node |
//! |---|---|
//! | `&str`, `String`, `impl Into<..>` | text, the prop of the parameter's name |
//! | `&mut T` | the control's value: shown from the prop or its `{"bind"}`, sent back with `on_change` |
//! | `impl FnOnce(&mut Ui) -> R` | the node's `children` |
//! | `impl AsIdSalt`, `egui::Id` | the node's own id |
//! | any other `T` / `&T` | the prop of the parameter's name, read by `T`'s own serde |
//!
//! A generic parameter is pinned with `#[plugin(T = f64)]`. There is nothing else to write: the
//! props, their schema and the docs come from the parameter names, the kit's own types and the
//! function's doc comment.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::{format_ident, quote};
use syn::visit_mut::VisitMut;
use syn::{FnArg, Ident, ItemFn, Lifetime, Pat, Type, TypeParamBound, parse_macro_input};

#[proc_macro_attribute]
pub fn plugin(attr: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    let pins = parse_macro_input!(attr with syn::punctuated::Punctuated::<syn::MetaNameValue, syn::Token![,]>::parse_terminated);
    match expand(&function, &pins) {
        Ok(export) => quote! { #function #export }.into(),
        Err(error) => {
            let error = error.to_compile_error();
            quote! { #function #error }.into()
        }
    }
}

/// What one parameter is to a plugin node.
enum Role {
    /// Text: decoded as a `String`, passed by reference (`&str`) or by value (`impl Into`).
    Text { by_ref: bool },
    /// A prop of its own type, by value or by reference.
    Prop { ty: Type, by_ref: bool },
    /// The control's value.
    Value(Type),
    /// The node's children.
    Children,
    /// The node's id, as an `egui::Id` or an id salt.
    Id,
}

fn expand(function: &ItemFn, pins: &syn::punctuated::Punctuated<syn::MetaNameValue, syn::Token![,]>) -> syn::Result<proc_macro2::TokenStream> {
    let sig = &function.sig;
    let name = sig.ident.to_string();
    let export = format_ident!("__plugin_{}", sig.ident);
    let callee = &sig.ident;
    let doc = function
        .attrs
        .iter()
        .filter_map(|attr| match &attr.meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => Some(text.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");

    let mut pinned = Vec::new();
    for pin in pins {
        let Some(ident) = pin.path.get_ident() else { return Err(syn::Error::new_spanned(&pin.path, "expected `T = Type`")) };
        let syn::Expr::Path(path) = &pin.value else { return Err(syn::Error::new_spanned(&pin.value, "expected a type")) };
        pinned.push((ident.clone(), Type::Path(syn::TypePath { qself: None, path: path.path.clone() })));
    }

    let mut inputs = sig.inputs.iter();
    match inputs.next() {
        Some(FnArg::Typed(first)) if matches!(&*first.ty, Type::Reference(r) if r.mutability.is_some()) => {}
        _ => return Err(syn::Error::new_spanned(sig, "#[plugin] functions take `ui: &mut Ui` first")),
    }

    let mut params = Vec::new();
    let mut decode = Vec::new();
    let mut args = Vec::new();
    let mut value = quote! { ::core::option::Option::<&()>::None };
    for input in inputs {
        let FnArg::Typed(typed) = input else { return Err(syn::Error::new_spanned(input, "no `self` in a #[plugin] function")) };
        let Pat::Ident(pat) = &*typed.pat else { return Err(syn::Error::new_spanned(&typed.pat, "#[plugin] parameters are plain names")) };
        let ident = &pat.ident;
        let key = ident.to_string().trim_start_matches('_').to_owned();
        let mut ty = (*typed.ty).clone();
        Pin(&pinned).visit_type_mut(&mut ty);
        let local = format_ident!("__arg_{}", key);
        let json = format_ident!("__json_{}", key);
        let (role, schema_ty) = match role(&ty)? {
            Role::Text { by_ref } => {
                let schema: Type = syn::parse_quote!(::std::string::String);
                (Role::Text { by_ref }, Some(schema))
            }
            Role::Prop { ty, by_ref } => {
                let mut schema = ty.clone();
                Static.visit_type_mut(&mut schema);
                (Role::Prop { ty, by_ref }, Some(schema))
            }
            Role::Value(ty) => {
                let mut schema = ty.clone();
                Static.visit_type_mut(&mut schema);
                (Role::Value(ty), Some(schema))
            }
            other => (other, None),
        };
        match &role {
            Role::Text { by_ref } => {
                decode.push(quote! { let #local: ::std::string::String = __call.text(#key)?; });
                args.push(if *by_ref {
                    quote! { &#local }
                } else {
                    quote! { #local }
                });
            }
            Role::Prop { ty, by_ref } => {
                decode.push(quote! {
                    let #json = __call.json(#key);
                    let #local: #ty = crate::plugin_ui::decode(&#json, #name, #key)?;
                });
                args.push(if *by_ref {
                    quote! { &#local }
                } else {
                    quote! { #local }
                });
            }
            Role::Value(ty) => {
                decode.push(quote! { let mut #local: #ty = __call.value(__ui, #key)?; });
                args.push(quote! { &mut #local });
                value = quote! { ::core::option::Option::Some(&#local) };
            }
            Role::Children => args.push(quote! { |__ui: &mut ::egui::Ui| __call.children(__ui) }),
            Role::Id => args.push(quote! { __ui.scope_id().with(__call.id()) }),
        }
        let kind = match &role {
            Role::Text { .. } | Role::Prop { .. } => quote! { crate::plugin_ui::Kind::Prop },
            Role::Value(_) => quote! { crate::plugin_ui::Kind::Value },
            Role::Children => quote! { crate::plugin_ui::Kind::Children },
            Role::Id => quote! { crate::plugin_ui::Kind::Id },
        };
        let (schema, optional) = match schema_ty {
            Some(ty) => (quote! { ::core::option::Option::Some(crate::plugin_ui::schema_of::<#ty>) }, quote! { crate::plugin_ui::optional::<#ty> }),
            None => (quote! { ::core::option::Option::None }, quote! { || true }),
        };
        params.push(quote! { crate::plugin_ui::Param { name: #key, kind: #kind, schema: #schema, optional: #optional } });
    }
    Ok(quote! {
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        pub const #export: crate::plugin_ui::Export = crate::plugin_ui::Export {
            name: #name,
            doc: #doc,
            params: &[#(#params),*],
            call: |__ui: &mut ::egui::Ui, __call: &mut crate::plugin_ui::Call<'_, '_>| {
                #(#decode)*
                let __out = #callee(__ui, #(#args),*);
                let __value = #value.map(crate::plugin_ui::to_json);
                __call.finish(__ui, &crate::plugin_ui::IntoOutcome::outcome(&__out), __value);
                ::core::result::Result::Ok(())
            },
        };
    })
}

fn role(ty: &Type) -> syn::Result<Role> {
    match ty {
        Type::Reference(reference) if reference.mutability.is_some() => Ok(Role::Value((*reference.elem).clone())),
        Type::Reference(reference) if is_str(&reference.elem) => Ok(Role::Text { by_ref: true }),
        Type::Reference(reference) => Ok(Role::Prop { ty: (*reference.elem).clone(), by_ref: true }),
        Type::ImplTrait(bounds) => {
            for bound in &bounds.bounds {
                let TypeParamBound::Trait(bound) = bound else { continue };
                let Some(last) = bound.path.segments.last() else { continue };
                match last.ident.to_string().as_str() {
                    "FnOnce" | "FnMut" | "Fn" => return Ok(Role::Children),
                    "AsIdSalt" | "Hash" => return Ok(Role::Id),
                    "Into" | "AsRef" | "ToString" => return Ok(Role::Text { by_ref: false }),
                    _ => {}
                }
            }
            Err(syn::Error::new_spanned(ty, "#[plugin] can't fill this `impl` parameter from a plugin node"))
        }
        Type::Path(path) if path.path.segments.last().is_some_and(|last| last.ident == "Id") => Ok(Role::Id),
        Type::Path(path) if path.path.is_ident("String") => Ok(Role::Text { by_ref: false }),
        other => Ok(Role::Prop { ty: other.clone(), by_ref: false }),
    }
}

fn is_str(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.is_ident("str"))
}

/// Replaces the pinned generic parameters (`T` in `#[plugin(T = f64)]`).
struct Pin<'a>(&'a [(Ident, Type)]);

impl VisitMut for Pin<'_> {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        if let Type::Path(path) = ty
            && path.qself.is_none()
            && let Some(ident) = path.path.get_ident()
            && let Some((_, pinned)) = self.0.iter().find(|(name, _)| name == ident)
        {
            *ty = pinned.clone();
            return;
        }
        syn::visit_mut::visit_type_mut(self, ty);
    }
}

/// Every lifetime becomes `'static`, for the schema of a type that borrows (`Text<'_>`).
struct Static;

impl VisitMut for Static {
    fn visit_lifetime_mut(&mut self, lifetime: &mut Lifetime) {
        *lifetime = Lifetime::new("'static", Span::call_site());
    }

    fn visit_type_reference_mut(&mut self, reference: &mut syn::TypeReference) {
        reference.lifetime = Some(Lifetime::new("'static", Span::call_site()));
        syn::visit_mut::visit_type_reference_mut(self, reference);
    }
}
