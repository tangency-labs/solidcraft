//! `#[derive(CloneNoInline)]` and `#[derive(PartialEqNoInline)]`: non-inline `Clone` and
//! `PartialEq` implementations for large enums/structs (e.g. `FeatureKind`, `dialogs::Kind`).
//!
//! Standard `#[derive(Clone, PartialEq)]` marks generated methods `#[inline]`, causing every
//! downstream crate and CGU that clones or compares a 140-variant enum to re-emit a full copy of
//! the match body (~40 KB each). Marking the impl `#[inline(never)]` emits one shared copy in the
//! defining crate.

use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DeriveInput, Fields, Index};

fn cfg_attrs(attrs: &[Attribute]) -> Vec<&Attribute> {
    attrs.iter().filter(|a| a.path().is_ident("cfg")).collect()
}

pub(crate) fn expand_clone(input: &DeriveInput) -> syn::Result<Tokens> {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let body = match &input.data {
        Data::Struct(s) => match &s.fields {
            Fields::Unit => quote!(Self),
            Fields::Unnamed(u) => {
                let elems: Vec<Tokens> = (0..u.unnamed.len())
                    .map(|i| {
                        let idx = Index::from(i);
                        quote!(::core::clone::Clone::clone(&self.#idx))
                    })
                    .collect();
                quote!(Self(#(#elems),*))
            }
            Fields::Named(n) => {
                let fields: Vec<Tokens> = n
                    .named
                    .iter()
                    .map(|f| {
                        let id = f.ident.as_ref();
                        quote!(#id: ::core::clone::Clone::clone(&self.#id))
                    })
                    .collect();
                quote!(Self { #(#fields),* })
            }
        },
        Data::Enum(e) => {
            if e.variants.is_empty() {
                quote!(match *self {})
            } else {
                let mut arms = Vec::with_capacity(e.variants.len());
                for v in &e.variants {
                    let cfgs = cfg_attrs(&v.attrs);
                    let vid = &v.ident;
                    match &v.fields {
                        Fields::Unit => {
                            arms.push(quote!(#(#cfgs)* Self::#vid => Self::#vid,));
                        }
                        Fields::Unnamed(u) => {
                            let vars: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__f_{i}")).collect();
                            arms.push(quote! {
                                #(#cfgs)*
                                Self::#vid(#(#vars),*) => Self::#vid(#(::core::clone::Clone::clone(#vars)),*),
                            });
                        }
                        Fields::Named(n) => {
                            let mut pats = Vec::with_capacity(n.named.len());
                            let mut inits = Vec::with_capacity(n.named.len());
                            for (i, f) in n.named.iter().enumerate() {
                                let id = f.ident.as_ref();
                                let var = format_ident!("__f_{i}");
                                pats.push(quote!(#id: #var));
                                inits.push(quote!(#id: ::core::clone::Clone::clone(#var)));
                            }
                            arms.push(quote! {
                                #(#cfgs)*
                                Self::#vid { #(#pats),* } => Self::#vid { #(#inits),* },
                            });
                        }
                    }
                }
                quote!(match self { #(#arms)* })
            }
        }
        Data::Union(u) => return Err(syn::Error::new_spanned(u.union_token, "`CloneNoInline` does not support unions")),
    };

    Ok(quote! {
        impl #impl_generics ::core::clone::Clone for #name #ty_generics #where_clause {
            #[inline(never)]
            #[allow(clippy::clone_on_copy)]
            fn clone(&self) -> Self {
                #body
            }
        }
    })
}

pub(crate) fn expand_partial_eq(input: &DeriveInput) -> syn::Result<Tokens> {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let body = match &input.data {
        Data::Struct(s) => match &s.fields {
            Fields::Unit => quote!(true),
            Fields::Unnamed(u) => {
                let cmps: Vec<Tokens> = (0..u.unnamed.len())
                    .map(|i| {
                        let idx = Index::from(i);
                        quote!(::core::cmp::PartialEq::eq(&self.#idx, &other.#idx))
                    })
                    .collect();
                quote!(true #(&& #cmps)*)
            }
            Fields::Named(n) => {
                let cmps: Vec<Tokens> = n
                    .named
                    .iter()
                    .map(|f| {
                        let id = f.ident.as_ref();
                        quote!(::core::cmp::PartialEq::eq(&self.#id, &other.#id))
                    })
                    .collect();
                quote!(true #(&& #cmps)*)
            }
        },
        Data::Enum(e) => {
            if e.variants.is_empty() {
                quote!(match *self {})
            } else {
                let mut arms = Vec::with_capacity(e.variants.len());
                for v in &e.variants {
                    let cfgs = cfg_attrs(&v.attrs);
                    let vid = &v.ident;
                    match &v.fields {
                        Fields::Unit => {
                            arms.push(quote!(#(#cfgs)* (Self::#vid, Self::#vid) => true,));
                        }
                        Fields::Unnamed(u) => {
                            let a_vars: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__a_{i}")).collect();
                            let b_vars: Vec<_> = (0..u.unnamed.len()).map(|i| format_ident!("__b_{i}")).collect();
                            arms.push(quote! {
                                #(#cfgs)*
                                (Self::#vid(#(#a_vars),*), Self::#vid(#(#b_vars),*)) => {
                                    true #(&& ::core::cmp::PartialEq::eq(#a_vars, #b_vars))*
                                }
                            });
                        }
                        Fields::Named(n) => {
                            let mut a_pats = Vec::with_capacity(n.named.len());
                            let mut b_pats = Vec::with_capacity(n.named.len());
                            let mut cmps = Vec::with_capacity(n.named.len());
                            for (i, f) in n.named.iter().enumerate() {
                                let id = f.ident.as_ref();
                                let av = format_ident!("__a_{i}");
                                let bv = format_ident!("__b_{i}");
                                a_pats.push(quote!(#id: #av));
                                b_pats.push(quote!(#id: #bv));
                                cmps.push(quote!(::core::cmp::PartialEq::eq(#av, #bv)));
                            }
                            arms.push(quote! {
                                #(#cfgs)*
                                (Self::#vid { #(#a_pats),* }, Self::#vid { #(#b_pats),* }) => {
                                    true #(&& #cmps)*
                                }
                            });
                        }
                    }
                }
                let fallback = if e.variants.len() > 1 { quote!(_ => false,) } else { quote!() };
                quote!(match (self, other) { #(#arms)* #fallback })
            }
        }
        Data::Union(u) => return Err(syn::Error::new_spanned(u.union_token, "`PartialEqNoInline` does not support unions")),
    };

    Ok(quote! {
        impl #impl_generics ::core::cmp::PartialEq for #name #ty_generics #where_clause {
            #[inline(never)]
            fn eq(&self, other: &Self) -> bool {
                #body
            }
        }
    })
}
