//! Turn a model's compile-time metadata into the fields an admin shows.

use iron_foundation::{Error, Result};
use iron_orm::{ColumnType, FieldMeta, Model};

use crate::field::{Field, ResolvedField, Widget};
use crate::resource::AdminResource;

/// Merge `M::FIELDS` with `R::fields()`.
///
/// The model is the source of truth: every column appears, with a widget
/// chosen from its type. An override in `R::fields()` replaces that default
/// for the column it names. `id`, `created_at` and `updated_at` are read-only
/// unless an override says otherwise.
///
/// ```
/// use iron_admin::{resolve_fields, AdminResource, Field, Widget};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
/// #[model(crate = "iron_orm")]
/// struct Post {
///     id: Option<i64>,
///     title: String,
///     body: String,
/// }
///
/// impl iron_orm::Validate for Post {
///     fn validate(&self) -> iron_orm::Validation {
///         iron_orm::Validation::new()
///     }
/// }
///
/// struct PostsAdmin;
///
/// impl AdminResource for PostsAdmin {
///     type Model = Post;
///     fn resource_name() -> &'static str { "posts" }
///     fn fields() -> Vec<Field> {
///         vec![Field::textarea("body")]
///     }
/// }
///
/// let fields = resolve_fields::<Post, PostsAdmin>().unwrap();
/// assert_eq!(fields.len(), 3);
/// let body = fields.iter().find(|field| field.field.name() == "body").unwrap();
/// assert_eq!(body.field.widget(), Widget::Textarea);
/// assert!(fields[0].field.is_read_only());
/// ```
///
/// # Errors
///
/// - The model has no `FIELDS`: it was not derived with `#[derive(Model)]`.
/// - An override names a column the model does not have.
/// - A search field names a column the model does not have.
pub fn resolve_fields<M, R>() -> Result<Vec<ResolvedField>>
where
    M: Model,
    R: AdminResource<Model = M>,
{
    if M::FIELDS.is_empty() {
        let model = iron_foundation::inflect::demodulize(std::any::type_name::<M>());
        return Err(Error::internal(format!(
            "`{model}` has no field metadata; add `#[derive(Model)]` to `{model}` so the admin can read its columns"
        )));
    }

    let mut overrides = R::fields();
    for (index, field) in overrides.iter().enumerate() {
        if overrides[..index]
            .iter()
            .any(|other| other.name() == field.name())
        {
            return Err(Error::internal(format!(
                "`{}` declares field `{}` twice",
                R::resource_name(),
                field.name()
            )));
        }
    }

    let mut resolved = Vec::with_capacity(M::FIELDS.len());
    for meta in M::FIELDS {
        let field = match overrides.iter().position(|field| field.name() == meta.name) {
            Some(index) => overrides.remove(index),
            None => default_field(meta),
        };
        resolved.push(ResolvedField { meta: *meta, field });
    }

    if let Some(unknown) = overrides.first() {
        return Err(Error::internal(format!(
            "`{}` declares field `{}`, which is not a column of `{}`",
            R::resource_name(),
            unknown.name(),
            M::table_name()
        )));
    }

    for name in R::search_fields() {
        if !M::FIELDS.iter().any(|meta| meta.name == name) {
            return Err(Error::internal(format!(
                "`{}` searches `{name}`, which is not a column of `{}`",
                R::resource_name(),
                M::table_name()
            )));
        }
    }

    Ok(resolved)
}

/// The field a column gets without an override.
fn default_field(meta: &FieldMeta) -> Field {
    let field = match meta.kind {
        ColumnType::Text => Field::text(meta.name),
        ColumnType::Json => Field::textarea(meta.name),
        ColumnType::Boolean => Field::boolean(meta.name),
        ColumnType::Integer | ColumnType::BigInt | ColumnType::Float => Field::number(meta.name),
        ColumnType::Timestamp => Field::datetime(meta.name),
    };
    if meta.primary_key || meta.name == "created_at" || meta.name == "updated_at" {
        field.read_only()
    } else {
        field
    }
}

/// The widget a column type gets, for tests and for documentation.
#[allow(dead_code)]
pub(crate) fn default_widget(kind: ColumnType) -> Widget {
    default_field(&FieldMeta {
        name: "value",
        kind,
        nullable: false,
        primary_key: false,
    })
    .widget()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{render_form, render_index, render_show, FormAction, Page, RenderContext};
    use iron_orm::{Column, TableSchema, Validation};
    use serde::{Deserialize, Serialize};
    use serde_json::{json, Value as Json};

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
    #[model(crate = "iron_orm")]
    #[allow(dead_code)]
    struct Entry {
        id: Option<i64>,
        title: String,
        body: String,
        published: bool,
        views: i32,
        word_count: i64,
        rating: f64,
        metadata: Json,
        secret: String,
        created_at: String,
        updated_at: String,
    }

    impl iron_orm::Validate for Entry {
        fn validate(&self) -> Validation {
            Validation::new().presence("title", &self.title)
        }
    }

    struct EntriesAdmin;

    impl AdminResource for EntriesAdmin {
        type Model = Entry;

        fn resource_name() -> &'static str {
            "entries"
        }

        fn fields() -> Vec<Field> {
            vec![
                Field::textarea("body"),
                Field::boolean("published").label("Live"),
                Field::new("secret").hidden(),
            ]
        }

        fn search_fields() -> Vec<&'static str> {
            vec!["title", "body"]
        }
    }

    fn fields() -> Vec<ResolvedField> {
        resolve_fields::<Entry, EntriesAdmin>().unwrap()
    }

    fn field<'a>(fields: &'a [ResolvedField], name: &str) -> &'a ResolvedField {
        fields
            .iter()
            .find(|field| field.field.name() == name)
            .unwrap_or_else(|| panic!("field `{name}` is resolved"))
    }

    #[test]
    fn every_column_type_maps_to_a_widget() {
        let fields = fields();
        let expected = [
            ("id", Widget::Number),
            ("title", Widget::Text),
            ("body", Widget::Textarea),
            ("published", Widget::Checkbox),
            ("views", Widget::Number),
            ("word_count", Widget::Number),
            ("rating", Widget::Number),
            ("metadata", Widget::Textarea),
            ("secret", Widget::Text),
            ("created_at", Widget::Datetime),
            ("updated_at", Widget::Datetime),
        ];
        for (name, widget) in expected {
            assert_eq!(
                field(&fields, name).field.widget(),
                widget,
                "`{name}` has the wrong widget"
            );
        }
        assert_eq!(default_widget(ColumnType::Integer), Widget::Number);
        assert_eq!(default_widget(ColumnType::Text), Widget::Text);
        assert_eq!(default_widget(ColumnType::Json), Widget::Textarea);
    }

    #[test]
    fn an_override_wins() {
        let fields = fields();
        assert_eq!(field(&fields, "body").field.widget(), Widget::Textarea);
        assert_eq!(field(&fields, "body").meta.kind, ColumnType::Text);
        assert_eq!(field(&fields, "published").field.label_text(), "Live");
    }

    #[test]
    fn primary_key_and_timestamps_are_read_only_by_default() {
        let fields = fields();
        for name in ["id", "created_at", "updated_at"] {
            assert!(
                field(&fields, name).field.is_read_only(),
                "`{name}` is read-only"
            );
        }
        assert!(!field(&fields, "title").field.is_read_only());
    }

    #[test]
    fn a_read_only_field_is_in_show_and_not_in_the_form() {
        let fields = fields();
        let entry = entry();
        let context = context(&fields);
        let show = render_show::<Entry, EntriesAdmin>(&entry, &context);
        assert!(show.contains("2026-12-06T01:02:03Z"), "{show}");
        let form = render_form::<Entry, EntriesAdmin>(
            &entry,
            FormAction::Update,
            &Validation::new(),
            &context,
        );
        for name in ["id", "created_at", "updated_at"] {
            assert!(
                !form.contains(&format!("entries[{name}]")),
                "`{name}` is not editable"
            );
        }
    }

    #[test]
    fn a_hidden_field_is_in_none_of_the_pages() {
        let fields = fields();
        assert!(field(&fields, "secret").field.is_hidden());
        let entry = entry();
        let context = context(&fields);
        let index =
            render_index::<Entry, EntriesAdmin>(std::slice::from_ref(&entry), page(), &context);
        let show = render_show::<Entry, EntriesAdmin>(&entry, &context);
        let form = render_form::<Entry, EntriesAdmin>(
            &entry,
            FormAction::Update,
            &Validation::new(),
            &context,
        );
        for html in [index, show, form] {
            assert!(!html.contains("entries[secret]"));
            assert!(!html.contains("shh"));
        }
    }

    struct BadFieldAdmin;

    impl AdminResource for BadFieldAdmin {
        type Model = Entry;

        fn resource_name() -> &'static str {
            "entries"
        }

        fn fields() -> Vec<Field> {
            vec![Field::new("nope")]
        }
    }

    #[test]
    fn an_unknown_field_names_the_resource_and_the_field() {
        let error = resolve_fields::<Entry, BadFieldAdmin>().unwrap_err();
        let message = error.message();
        assert!(message.contains("entries"), "{message}");
        assert!(message.contains("nope"), "{message}");
    }

    struct BadSearchAdmin;

    impl AdminResource for BadSearchAdmin {
        type Model = Entry;

        fn resource_name() -> &'static str {
            "entries"
        }

        fn search_fields() -> Vec<&'static str> {
            vec!["nope"]
        }
    }

    #[test]
    fn an_unknown_search_field_names_the_resource_and_the_field() {
        let error = resolve_fields::<Entry, BadSearchAdmin>().unwrap_err();
        let message = error.message();
        assert!(message.contains("entries"), "{message}");
        assert!(message.contains("nope"), "{message}");
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    struct Bare {
        id: Option<i64>,
    }

    impl Model for Bare {
        const COLUMNS: &'static [&'static str] = &["id"];

        fn id(&self) -> Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = Some(id);
        }

        fn from_row(row: Json) -> iron_orm::Result<Self> {
            serde_json::from_value(row).map_err(|error| Error::database(error.to_string()))
        }

        fn to_row(&self) -> iron_orm::Result<Json> {
            serde_json::to_value(self).map_err(|error| Error::database(error.to_string()))
        }
    }

    impl iron_orm::Validate for Bare {
        fn validate(&self) -> Validation {
            Validation::new()
        }
    }

    struct BareAdmin;

    impl AdminResource for BareAdmin {
        type Model = Bare;

        fn resource_name() -> &'static str {
            "bares"
        }
    }

    #[test]
    fn an_empty_fields_list_names_the_model_and_the_derive() {
        let error = resolve_fields::<Bare, BareAdmin>().unwrap_err();
        let message = error.message();
        assert!(message.contains("Bare"), "{message}");
        assert!(message.contains("#[derive(Model)]"), "{message}");
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
    #[model(crate = "iron_orm")]
    #[allow(dead_code)]
    struct Article {
        id: Option<i64>,
        title: String,
        slug: String,
    }

    impl iron_orm::Validate for Article {
        fn validate(&self) -> Validation {
            Validation::new()
        }
    }

    struct ArticlesAdmin;

    impl AdminResource for ArticlesAdmin {
        type Model = Article;

        fn resource_name() -> &'static str {
            "articles"
        }
    }

    #[test]
    fn a_new_model_column_appears_without_a_resource_change() {
        let fields = resolve_fields::<Article, ArticlesAdmin>().unwrap();
        let names: Vec<&str> = fields.iter().map(|field| field.field.name()).collect();
        assert_eq!(names, vec!["id", "title", "slug"]);
        assert_eq!(
            fields[2].field.widget(),
            Widget::Text,
            "the new column gets the default widget"
        );
    }

    fn entry() -> Entry {
        Entry {
            id: Some(3),
            title: "Hello".to_string(),
            body: "Body".to_string(),
            published: true,
            views: 4,
            word_count: 500,
            rating: 4.5,
            metadata: json!({"a": 1}),
            secret: "shh".to_string(),
            created_at: "2026-12-06T01:02:03Z".to_string(),
            updated_at: "2026-12-06T01:02:03Z".to_string(),
        }
    }

    fn page() -> Page {
        Page {
            number: 1,
            per_page: 25,
            total: 1,
        }
    }

    fn context<'a>(fields: &'a [ResolvedField]) -> RenderContext<'a> {
        RenderContext {
            base_path: "/admin/entries",
            csrf_token: "token",
            flash: &[],
            fields,
            query: "",
            sort: None,
            dir: "asc",
        }
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
    #[model(crate = "iron_orm")]
    #[allow(dead_code)]
    struct StoredArticle {
        id: Option<i64>,
        title: String,
        body: String,
        published: bool,
        views: i32,
        word_count: i64,
        rating: f64,
        metadata: Json,
        created_at: String,
        updated_at: String,
    }

    impl iron_orm::Validate for StoredArticle {
        fn validate(&self) -> Validation {
            Validation::new()
        }
    }

    struct StoredArticlesAdmin;

    impl AdminResource for StoredArticlesAdmin {
        type Model = StoredArticle;

        fn resource_name() -> &'static str {
            "articles"
        }
    }

    #[tokio::test]
    async fn model_fields_match_the_sqlite_table() {
        let db = iron_orm::Database::sqlite(":memory:").unwrap();
        // Build the table from the model's own declaration, then read it back
        // through SQLite. A difference means the metadata does not survive a
        // round trip through the adapter, which is the startup mismatch this
        // check exists to catch.
        let mut table = TableSchema::new("articles");
        for meta in StoredArticle::FIELDS {
            table.push(Column {
                name: meta.name.to_string(),
                kind: meta.kind,
                nullable: meta.nullable,
                primary_key: meta.primary_key,
                limit: None,
            });
        }
        db.adapter().ensure_table(&table).await.unwrap();

        let schema = db.adapter().schema("articles").await.unwrap().unwrap();
        assert_eq!(schema.columns.len(), StoredArticle::FIELDS.len());
        for meta in StoredArticle::FIELDS {
            let column = schema
                .column(meta.name)
                .unwrap_or_else(|| panic!("the table has `{}`", meta.name));
            // SQLite stores `BIGINT PRIMARY KEY` as `INTEGER PRIMARY KEY`, so
            // the two integer kinds are one affinity there.
            let same_integer_affinity = matches!(
                (column.kind, meta.kind),
                (ColumnType::Integer, ColumnType::BigInt)
                    | (ColumnType::BigInt, ColumnType::Integer)
            );
            assert!(
                column.kind == meta.kind || same_integer_affinity,
                "`{}` kind: table has {:?}, model has {:?}",
                meta.name,
                column.kind,
                meta.kind
            );
            assert_eq!(
                column.nullable, meta.nullable,
                "`{}` nullability",
                meta.name
            );
            assert_eq!(
                column.primary_key, meta.primary_key,
                "`{}` primary key",
                meta.name
            );
        }

        let fields = resolve_fields::<StoredArticle, StoredArticlesAdmin>().unwrap();
        assert_eq!(fields.len(), StoredArticle::FIELDS.len());
    }
}
