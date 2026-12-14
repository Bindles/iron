//! Proc macros for `iron`: the `Model` derive and the `controller` attribute.
//!
//! `#[iron::controller]` turns an inherent controller `impl` into the
//! `iron::Controller` implementation, so a controller writes only its actions.
//! See [`controller`] for the field convention.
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
//! Associations use the same attribute: `#[model(has_many = "comments:Comment:post_id")]`
//! generates `comments()`, `has_one` generates an optional one-row method, and
//! `belongs_to = "author:Author:author_id"` reads the `author_id` field. The
//! generated methods use `iron::orm::active_record::database()`, so a
//! controller action can call them without passing a handle.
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
use syn::{
    parse_macro_input, Data, DeriveInput, Fields, ImplItem, ItemImpl, Lit, LitStr, Visibility,
};

/// Turn a controller's inherent `impl` into its `iron::Controller` impl.
///
/// ```ignore
/// pub struct PostsController {
///     ctx: Context,
/// }
///
/// #[iron::controller]
/// impl PostsController {
///     async fn index(&mut self) -> Result<Response> {
///         self.ctx.render()
///     }
/// }
/// ```
///
/// The attribute writes the four methods every controller would otherwise
/// repeat (`new`, `context`, `context_mut` and the async-trait wrapper) and
/// keeps the actions, filters and callbacks in the body. The struct must have
/// a `ctx: Context` field, which is the convention the rest of iron uses.
///
/// It belongs on the inherent impl, not on a separate `impl Controller for ...`.
/// Methods in the annotated block become trait methods, so helper methods stay
/// in a second, unannotated `impl`.
///
/// This example is `ignore`d because it needs the application's `Context`,
/// `Response` and views, not a standalone program. Controller compilation is
/// covered by iron's own tests and the CLI-generated project.
#[proc_macro_attribute]
pub fn controller(attribute: TokenStream, item: TokenStream) -> TokenStream {
    if !attribute.is_empty() {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "`#[iron::controller]` takes no arguments",
        )
        .to_compile_error()
        .into();
    }

    let mut item = parse_macro_input!(item as ItemImpl);
    if let Some((_, path, _)) = &item.trait_ {
        return syn::Error::new_spanned(
            path,
            "`#[iron::controller]` goes on an inherent `impl`, not a trait impl",
        )
        .to_compile_error()
        .into();
    }

    for impl_item in &mut item.items {
        match impl_item {
            ImplItem::Fn(function) => function.vis = Visibility::Inherited,
            other => {
                return syn::Error::new_spanned(
                    other,
                    "`#[iron::controller]` only accepts methods: actions, filters and callbacks",
                )
                .to_compile_error()
                .into()
            }
        }
    }

    let attributes = &item.attrs;
    let self_ty = &item.self_ty;
    let (impl_generics, _, where_clause) = item.generics.split_for_impl();
    let methods = &item.items;

    quote! {
        #(#attributes)*
        #[::iron::async_trait]
        impl #impl_generics ::iron::Controller for #self_ty #where_clause {
            fn new(ctx: ::iron::Context) -> Self {
                Self { ctx }
            }

            fn context(&self) -> &::iron::Context {
                &self.ctx
            }

            fn context_mut(&mut self) -> &mut ::iron::Context {
                &mut self.ctx
            }

            #(#methods)*
        }
    }
    .into()
}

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
/// Callbacks are declared the same way, as in `#[model(before_save =
/// "trim_title")]`. The named method must be an inherent method on the
/// struct taking `&mut self` and returning `Result<()>`; it runs around the
/// write in Rails' order (see `iron::orm::callbacks`). The load hooks
/// `after_find` and `after_initialize` run in that order when a row is loaded;
/// the generated `from_row` stays a pure codec.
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
    let mut field_metas: Vec<TokenStream2> = Vec::new();
    let mut id_field: Option<&syn::Field> = None;
    let mut has_created_at = false;
    let mut has_updated_at = false;

    for field in fields.iter() {
        let Some(ident) = field.ident.as_ref() else {
            continue;
        };
        let name = ident.to_string();
        columns.push(LitStr::new(&name, ident.span()));
        let (kind, nullable) = column_kind(&name, &field.ty);
        let kind = syn::Ident::new(kind, ident.span());
        let primary_key = name == "id";
        field_metas.push(quote! {
            ::iron::orm::FieldMeta {
                name: #name,
                kind: ::iron::orm::ColumnType::#kind,
                nullable: #nullable,
                primary_key: #primary_key,
            }
        });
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
    let associations = options.associations;

    let mut methods: Vec<TokenStream2> = Vec::new();

    methods.push(quote! {
        fn id(&self) -> ::std::option::Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = ::std::option::Option::Some(id);
        }

        fn from_row(row: ::serde_json::Value) -> ::iron::Result<Self> {
            ::serde_json::from_value(row).map_err(|error| {
                ::iron::Error::database(::std::format!(
                    "could not load a {} row: {error}",
                    <Self as ::iron::orm::Model>::table_name()
                ))
            })
        }

        fn to_row(&self) -> ::iron::Result<::serde_json::Value> {
            ::serde_json::to_value(self).map_err(|error| {
                ::iron::Error::database(::std::format!(
                    "could not store a {} row: {error}",
                    <Self as ::iron::orm::Model>::table_name()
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

    let mut managed_timestamps: Vec<LitStr> = Vec::new();
    if has_created_at {
        managed_timestamps.push(LitStr::new("created_at", struct_name.span()));
    }
    if has_updated_at {
        managed_timestamps.push(LitStr::new("updated_at", struct_name.span()));
    }
    if !managed_timestamps.is_empty() {
        methods.push(quote! {
            fn timestamp_columns() -> &'static [&'static str] {
                &[#(#managed_timestamps),*]
            }
        });
    }

    for hook in &options.hooks {
        let callback = syn::Ident::new(hook.callback, hook.method.span());
        let method = &hook.method;
        methods.push(quote! {
            fn #callback(&mut self) -> ::iron::Result<()> {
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

    let association_methods: Vec<TokenStream2> =
        associations.iter().map(association_method).collect();
    let association_impl = if association_methods.is_empty() {
        quote! {}
    } else {
        quote! {
            impl #impl_generics #struct_name #type_generics #where_clause {
                #(#association_methods)*
            }
        }
    };

    Ok(quote! {
        impl #impl_generics ::iron::orm::Model for #struct_name #type_generics #where_clause {
            const COLUMNS: &'static [&'static str] = &[#(#columns),*];
            const FIELDS: &'static [::iron::orm::FieldMeta] = &[#(#field_metas),*];

            #table_method

            #(#methods)*
        }

        #association_impl
    })
}

fn association_method(association: &Association) -> TokenStream2 {
    let method = &association.method;
    let target = &association.target;
    let foreign_key = &association.foreign_key;
    let foreign_key_lit = LitStr::new(&foreign_key.to_string(), foreign_key.span());
    match association.kind {
        AssociationKind::HasMany => quote! {
            /// Load this `has_many` association with the active database.
            pub async fn #method(&self) -> ::iron::Result<::std::vec::Vec<#target>> {
                let id = <Self as ::iron::orm::Model>::id(self).ok_or_else(|| {
                    ::iron::Error::database(::std::format!(
                        "cannot load `{}` for an unsaved {}",
                        ::std::stringify!(#method),
                        <Self as ::iron::orm::Model>::table_name()
                    ))
                })?;
                let db = ::iron::orm::active_record::database()?;
                db.has_many::<#target>(#foreign_key_lit, id).await
            }
        },
        AssociationKind::HasOne => quote! {
            /// Load this `has_one` association with the active database.
            pub async fn #method(&self) -> ::iron::Result<::std::option::Option<#target>> {
                let id = <Self as ::iron::orm::Model>::id(self).ok_or_else(|| {
                    ::iron::Error::database(::std::format!(
                        "cannot load `{}` for an unsaved {}",
                        ::std::stringify!(#method),
                        <Self as ::iron::orm::Model>::table_name()
                    ))
                })?;
                let db = ::iron::orm::active_record::database()?;
                db.has_one::<#target>(#foreign_key_lit, id).await
            }
        },
        AssociationKind::BelongsTo => quote! {
            /// Load this `belongs_to` association with the active database.
            pub async fn #method(&self) -> ::iron::Result<::std::option::Option<#target>> {
                let db = ::iron::orm::active_record::database()?;
                db.belongs_to::<#target>(self.#foreign_key).await
            }
        },
    }
}

/// The `#[model(...)]` options: a table override, callbacks and associations.
struct ModelOptions {
    table: Option<LitStr>,
    hooks: Vec<Hook>,
    associations: Vec<Association>,
}

struct Association {
    kind: AssociationKind,
    method: syn::Ident,
    target: syn::Type,
    foreign_key: syn::Ident,
}

#[derive(Clone, Copy, PartialEq)]
enum AssociationKind {
    HasMany,
    HasOne,
    BelongsTo,
}

impl AssociationKind {
    fn name(self) -> &'static str {
        match self {
            AssociationKind::HasMany => "has_many",
            AssociationKind::HasOne => "has_one",
            AssociationKind::BelongsTo => "belongs_to",
        }
    }
}

fn parse_association(kind: AssociationKind, text: &LitStr) -> syn::Result<Association> {
    let value = text.value();
    // Split at the first and last colon only: the middle is a Rust type and
    // may contain `::` (`crate::models::Comment`).
    let (Some(first), Some(last)) = (value.find(':'), value.rfind(':')) else {
        return Err(syn::Error::new_spanned(
            text,
            ::std::format!(
                "`{}` needs \"name:Type:foreign_key\", as in `{} = \"comments:Comment:post_id\"`",
                kind.name(),
                kind.name()
            ),
        ));
    };
    let (name, target, foreign_key) = (
        value[..first].trim(),
        value[first + 1..last].trim(),
        value[last + 1..].trim(),
    );
    if first == last || name.is_empty() || target.is_empty() || foreign_key.is_empty() {
        return Err(syn::Error::new_spanned(
            text,
            ::std::format!(
                "`{}` needs \"name:Type:foreign_key\", as in `{} = \"comments:Comment:post_id\"`",
                kind.name(),
                kind.name()
            ),
        ));
    }
    let method = syn::Ident::new(name, text.span());
    let target: syn::Type = syn::parse_str(target).map_err(|error| {
        syn::Error::new_spanned(
            text,
            ::std::format!(
                "`{}` target type `{target}` is not a Rust type: {error}",
                kind.name()
            ),
        )
    })?;
    // For `belongs_to` the key is a field of this model; for the other two it
    // is a column of the child table. Both must be a plain identifier.
    let foreign_key = syn::parse_str::<syn::Ident>(foreign_key).map_err(|_| {
        syn::Error::new_spanned(
            text,
            ::std::format!(
                "`{}` foreign key `{foreign_key}` must be an identifier",
                kind.name()
            ),
        )
    })?;
    Ok(Association {
        kind,
        method,
        target,
        foreign_key,
    })
}

/// One callback declared as `#[model(before_save = "method")]`.
struct Hook {
    callback: &'static str,
    method: syn::Ident,
}

/// Every callback the derive understands, named as `orm::Model` names them.
const CALLBACKS: [&str; 10] = [
    "before_save",
    "before_create",
    "before_update",
    "before_destroy",
    "after_create",
    "after_update",
    "after_destroy",
    "after_save",
    "after_find",
    "after_initialize",
];

/// Read `#[model(...)]`: the table override and the callbacks.
fn model_options(input: &DeriveInput) -> syn::Result<ModelOptions> {
    let mut options = ModelOptions {
        table: None,
        hooks: Vec::new(),
        associations: Vec::new(),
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
            } else if let Some(kind) = [
                AssociationKind::HasMany,
                AssociationKind::HasOne,
                AssociationKind::BelongsTo,
            ]
            .into_iter()
            .find(|kind| meta.path.is_ident(kind.name()))
            {
                let value = meta.value()?;
                let literal: Lit = value.parse()?;
                match literal {
                    Lit::Str(text) => {
                        let association = parse_association(kind, &text)?;
                        if options
                            .associations
                            .iter()
                            .any(|existing| existing.method == association.method)
                        {
                            return Err(syn::Error::new(
                                association.method.span(),
                                ::std::format!(
                                    "association `{}` is declared twice",
                                    association.method
                                ),
                            ));
                        }
                        options.associations.push(association);
                        Ok(())
                    }
                    other => Err(syn::Error::new_spanned(
                        other,
                        "an association must be written as a string, as in \
                         `has_many = \"comments:Comment:post_id\"`",
                    )),
                }
            } else {
                Err(meta.error(
                    "unsupported `#[model]` option; understood: `table = \"...\"`, the nine \
                     callbacks, and `has_many`, `has_one` or `belongs_to` associations",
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
