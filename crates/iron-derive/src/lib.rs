//! Derive macros for `iron`.
//!
//! `#[derive(Model)]` implements `iron::orm::Model` for a struct by
//! reading its field names. See `iron::orm::Model` for the contract.
//!
//! The generated implementation is deliberately mechanical: it names the
//! columns, moves rows in and out with `serde`, and wires up the timestamp
//! helpers when the struct has the corresponding fields. Everything else
//! (`find`, `all`, `save`, `destroy`, queries, associations) is a provided
//! method on the trait, so a model with no timestamps and a model with both
//! behave identically apart from those three methods.
//!
//! Callbacks are declared in `#[model(...)]` and implemented as ordinary
//! methods, which is what lets a derived model take part in them:
//!
//! ```ignore
//! #[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
//! #[model(before_save = "trim_title")]
//! struct Post { pub id: Option<i64>, pub title: String }
//!
//! impl Post {
//!     fn trim_title(&mut self) -> iron::Result<()> {
//!         self.title = self.title.trim().to_string();
//!         Ok(())
//!     }
//! }
//! ```
//!
//! The example is `ignore`d for a stated reason: a doctest here cannot link
//! `iron`, because `iron` depends on this crate. The derive is compiled by
//! `iron`'s own model tests.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{parse_macro_input, Data, DeriveInput, Fields, Lit, LitStr};

/// Derive `iron::orm::Model`.
///
/// ```ignore
/// #[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
/// struct Post {
///     pub id: Option<i64>,
///     pub title: String,
///     pub body: String,
///     pub created_at: String,
///     pub updated_at: String,
/// }
/// ```
///
/// This example is `ignore`d for a stated reason: it needs `iron`, which
/// depends on this crate, so a doctest here would be a dependency cycle. The
/// derive is compiled by every model in `iron`'s tests; `iron::orm::Model`
/// carries the runnable contract.
///
/// The struct must have an `id: Option<i64>` field. `created_at` and
/// `updated_at` are optional; when present they are maintained by
/// `Model::save`. The table name is inferred from the type (`Post` → `posts`)
/// unless `#[model(table = "...")]` overrides it.
///
/// Use `#[model(crate = "iron_orm")]` when the generated code must name a
/// crate other than `iron`. That crate must export `Model`, `Error`, `Result`,
/// `FieldMeta` and `ColumnType` at its root.
///
/// Callbacks are declared the same way, as in `#[model(before_save =
/// "trim_title")]`. The named method must be an inherent method on the
/// struct taking `&mut self` and returning `Result<()>`; it runs around the
/// write in Rails' order (see `iron::orm::callbacks`).
#[proc_macro_derive(Model, attributes(model))]
pub fn derive_model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand(input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn expand(input: DeriveInput) -> syn::Result<TokenStream2> {
    let struct_name = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();

    let fields = match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(named) => &named.named,
            _ => {
                return Err(syn::Error::new_spanned(
                    struct_name,
                    "iron Model requires a struct with named fields",
                ))
            }
        },
        Data::Enum(_) | Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                struct_name,
                "iron Model can only be derived for structs",
            ))
        }
    };

    let mut columns: Vec<LitStr> = Vec::new();
    let mut id_field: Option<&syn::Field> = None;
    let mut has_created_at = false;
    let mut has_updated_at = false;

    for field in fields.iter() {
        let Some(ident) = field.ident.as_ref() else {
            continue;
        };
        let name = ident.to_string();
        columns.push(LitStr::new(&name, ident.span()));
        match name.as_str() {
            "id" => id_field = Some(field),
            // Only treat the timestamp fields as managed when they really are
            // `String`; a `DateTime` field (or an unrelated same-named field)
            // is left alone rather than generating code that will not compile.
            "created_at" => has_created_at = is_string(&field.ty),
            "updated_at" => has_updated_at = is_string(&field.ty),
            _ => {}
        }
    }

    let Some(id_field) = id_field else {
        return Err(syn::Error::new_spanned(
            struct_name,
            "iron Model requires a field named `id` of type `Option<i64>`",
        ));
    };
    if !is_option_i64(&id_field.ty) {
        return Err(syn::Error::new_spanned(
            &id_field.ty,
            "the `id` field of an iron Model must have type `Option<i64>`",
        ));
    }

    let options = model_options(&input)?;
    let table = options.table;
    let krate = options.krate;

    let mut methods: Vec<TokenStream2> = Vec::new();

    methods.push(quote! {
        fn id(&self) -> ::std::option::Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = ::std::option::Option::Some(id);
        }

        fn from_row(row: ::serde_json::Value) -> #krate::Result<Self> {
            ::serde_json::from_value(row).map_err(|error| {
                #krate::Error::database(::std::format!(
                    "could not load a {} row: {error}",
                    <Self as #krate::Model>::table_name()
                ))
            })
        }

        fn to_row(&self) -> #krate::Result<::serde_json::Value> {
            ::serde_json::to_value(self).map_err(|error| {
                #krate::Error::database(::std::format!(
                    "could not store a {} row: {error}",
                    <Self as #krate::Model>::table_name()
                ))
            })
        }
    });

    if has_created_at {
        methods.push(quote! {
            fn created_at(&self) -> ::std::option::Option<&str> {
                ::std::option::Option::Some(&self.created_at)
            }
        });
    }

    if has_updated_at {
        methods.push(quote! {
            fn updated_at(&self) -> ::std::option::Option<&str> {
                ::std::option::Option::Some(&self.updated_at)
            }
        });
    }

    match (has_created_at, has_updated_at) {
        (true, true) => methods.push(quote! {
            fn set_timestamps(&mut self, created: &str, updated: &str) {
                if !created.is_empty() {
                    self.created_at = created.to_string();
                }
                self.updated_at = updated.to_string();
            }
        }),
        (true, false) => methods.push(quote! {
            fn set_timestamps(&mut self, created: &str, updated: &str) {
                let _ = updated;
                if !created.is_empty() {
                    self.created_at = created.to_string();
                }
            }
        }),
        (false, true) => methods.push(quote! {
            fn set_timestamps(&mut self, created: &str, updated: &str) {
                let _ = created;
                self.updated_at = updated.to_string();
            }
        }),
        (false, false) => {}
    }

    for hook in &options.hooks {
        let callback = syn::Ident::new(hook.callback, hook.method.span());
        let method = &hook.method;
        methods.push(quote! {
            fn #callback(&mut self) -> #krate::Result<()> {
                self.#method()
            }
        });
    }

    // Without an override, the trait's default inflects the type name, so the
    // method is simply omitted.
    let table_method = match table {
        Some(table) => quote! {
            fn table_name() -> ::std::string::String {
                #table.to_string()
            }
        },
        None => quote! {},
    };

    let fields = fields.iter().map(|field| {
        let Some(ident) = field.ident.as_ref() else {
            return quote! {};
        };
        let name = ident.to_string();
        let (kind, nullable) = column_kind(&name, &field.ty);
        let kind = syn::Ident::new(kind, ident.span());
        let primary_key = name == "id";
        quote! {
            #krate::FieldMeta {
                name: #name,
                kind: #krate::ColumnType::#kind,
                nullable: #nullable,
                primary_key: #primary_key,
            }
        }
    });

    Ok(quote! {
        impl #impl_generics #krate::Model for #struct_name #type_generics #where_clause {
            const COLUMNS: &'static [&'static str] = &[#(#columns),*];
            const FIELDS: &'static [#krate::FieldMeta] = &[#(#fields),*];

            #table_method

            #(#methods)*
        }
    })
}

/// The `#[model(...)]` options: a table override and callback methods.
struct ModelOptions {
    table: Option<LitStr>,
    krate: syn::Path,
    hooks: Vec<Hook>,
}

/// One callback declared as `#[model(before_save = "method")]`.
struct Hook {
    callback: &'static str,
    method: syn::Ident,
}

/// Every callback the derive understands, named as `orm::Model` names them.
const CALLBACKS: [&str; 8] = [
    "before_save",
    "before_create",
    "before_update",
    "before_destroy",
    "after_create",
    "after_update",
    "after_destroy",
    "after_save",
];

/// Read `#[model(...)]`: the table override and the callbacks.
fn model_options(input: &DeriveInput) -> syn::Result<ModelOptions> {
    let mut options = ModelOptions {
        table: None,
        krate: syn::parse_quote!(::iron),
        hooks: Vec::new(),
    };
    for attribute in &input.attrs {
        if !attribute.path().is_ident("model") {
            continue;
        }
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("table") {
                let value = meta.value()?;
                let literal: Lit = value.parse()?;
                match literal {
                    Lit::Str(text) => {
                        options.table = Some(text);
                        Ok(())
                    }
                    other => Err(syn::Error::new_spanned(
                        other,
                        "`table` must be a string literal, as in `#[model(table = \"people\")]`",
                    )),
                }
            } else if meta.path.is_ident("crate") {
                let value = meta.value()?;
                let literal: Lit = value.parse()?;
                match literal {
                    Lit::Str(text) => {
                        options.krate = syn::parse_str::<syn::Path>(&text.value()).map_err(
                            |_| {
                                syn::Error::new_spanned(
                                    &text,
                                    "`crate` must name a crate, as in `#[model(crate = \"iron_orm\")]`",
                                )
                            },
                        )?;
                        Ok(())
                    }
                    other => Err(syn::Error::new_spanned(
                        other,
                        "`crate` must be a string literal, as in `#[model(crate = \"iron_orm\")]`",
                    )),
                }
            } else if let Some(callback) = CALLBACKS.iter().find(|name| meta.path.is_ident(*name))
            {
                let value = meta.value()?;
                let literal: Lit = value.parse()?;
                match literal {
                    Lit::Str(text) => {
                        if options.hooks.iter().any(|hook| hook.callback == *callback) {
                            return Err(syn::Error::new(
                                text.span(),
                                ::std::format!("`{callback}` is declared twice"),
                            ));
                        }
                        let method = syn::Ident::new(&text.value(), text.span());
                        options.hooks.push(Hook {
                            callback,
                            method,
                        });
                        Ok(())
                    }
                    other => Err(syn::Error::new_spanned(
                        other,
                        "a callback must name a method, as in `#[model(before_save = \"trim_title\")]`",
                    )),
                }
            } else {
                Err(meta.error(
                    "unsupported `#[model]` option; understood: `table = \"...\"`, \
                     `crate = \"...\"` and the eight callbacks, as in \
                     `before_save = \"trim_title\"`",
                ))
            }
        })?;
    }
    Ok(options)
}

/// Render a type without whitespace, for the small amount of structural
/// matching the derive needs.
fn plain_type(ty: &syn::Type) -> String {
    quote!(#ty).to_string().replace(' ', "")
}

fn is_option_i64(ty: &syn::Type) -> bool {
    let rendered = plain_type(ty);
    rendered == "Option<i64>" || rendered.ends_with("::Option<i64>")
}

fn is_string(ty: &syn::Type) -> bool {
    let rendered = plain_type(ty);
    rendered == "String" || rendered.ends_with("::String")
}

/// The column kind and nullability for a Rust field type, matching the table in
/// `specs/01-orm.md`. An unknown type is `Json`: serde still stores and loads
/// it, so a wrong widget is a display bug, not a data bug.
fn column_kind(name: &str, ty: &syn::Type) -> (&'static str, bool) {
    let rendered = plain_type(ty);
    let (inner, nullable) = match rendered
        .strip_prefix("Option<")
        .or_else(|| rendered.split_once("::Option<").map(|(_, rest)| rest))
    {
        Some(rest) => (rest.trim_end_matches('>').to_string(), true),
        None => (rendered, false),
    };
    let leaf = inner.rsplit("::").next().unwrap_or(&inner);
    let kind = match leaf {
        "String" if name == "created_at" || name == "updated_at" => "Timestamp",
        "String" => "Text",
        "bool" => "Boolean",
        "i16" | "i32" | "u16" | "u32" | "i8" | "u8" => "Integer",
        "i64" | "u64" | "isize" | "usize" => "BigInt",
        "f32" | "f64" => "Float",
        _ => "Json",
    };
    (kind, nullable)
}
