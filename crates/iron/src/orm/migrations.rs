//! Migrations, in the same shape Rails uses: numbered, recorded so each one
//! runs exactly once, and reversible when the migration says how.
//!
//! ```ignore
//! fn create_posts(schema: &mut Schema) {
//!     schema.create_table("posts", |table| {
//!         table.timestamps();
//!         table.string("title", 200);
//!         table.text("body");
//!         table.boolean("published");
//!     });
//! }
//!
//! let migrations = vec![Migration::new("20261203000001", "create_posts", create_posts)];
//! db.migrate(&migrations).await?;
//! ```
//!
//! This module example is `ignore`d because it is a fragment: `db`, `?` and
//! the imports belong to the caller. [`Migration`] and [`Migrator`] have the
//! compiled forms.
//!
//! Applied versions are recorded in `_iron_migrations`, so a second run
//! reports "already up to date" rather than trying to create the table again.
//!
//! [`Migration::reversible`] adds the `down` half that
//! [`Migrator::rollback`] runs to undo the newest migrations. A migration
//! declared with [`Migration::new`] has no `down`, and a rollback refuses to
//! guess one: guessing would drop a column's values. `remove_column` and
//! `rename_column` rebuild the table (read the schema and rows, drop, create
//! again, restore), because the `Adapter` contract has no `ALTER` for them.
//! That is O(rows), and every other column keeps its name, its values and
//! its id.

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{
    Column, ColumnType, Direction, Index, Order, Query, TableSchema, Where, WhereOp,
};
use super::Database;
use crate::error::{Error, Result};
use crate::time;

/// The table that records applied migrations.
///
/// # Examples
///
/// ```rust
/// use iron::orm::migrations::MIGRATIONS_TABLE;
///
/// assert_eq!(MIGRATIONS_TABLE, "_iron_migrations");
/// ```
pub const MIGRATIONS_TABLE: &str = "_iron_migrations";

type DynamicMigration = std::sync::Arc<dyn Fn(&mut Schema) + Send + Sync>;

/// One schema change.
///
/// # Examples
///
/// ```rust
/// use iron::orm::{Migration, Schema};
///
/// fn create_posts(schema: &mut Schema) {
///     schema.create_table("posts", |table| {
///         table.string("title", 140);
///     });
/// }
///
/// let migration = Migration::new("20261206000000", "create_posts", create_posts);
/// assert_eq!(migration.name, "create_posts");
/// assert!(migration.revert.is_none());
/// ```
#[derive(Clone)]
pub struct Migration {
    /// Sortable identifier, `YYYYMMDDHHMMSS` by convention.
    pub version: String,
    /// The migration's name, shown in history and rollback errors.
    pub name: String,
    /// The forward operation, written against [`Schema`].
    pub run: fn(&mut Schema),
    /// The reverse operation, when the migration is reversible.
    ///
    /// `None` for a forward-only migration: [`Migrator::rollback`] refuses to
    /// guess an inverse, because guessing one would lose data the forward
    /// operation created.
    pub revert: Option<fn(&mut Schema)>,
    run_dynamic: Option<DynamicMigration>,
    revert_dynamic: Option<DynamicMigration>,
}

impl std::fmt::Debug for Migration {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Migration")
            .field("version", &self.version)
            .field("name", &self.name)
            .field("reversible", &self.has_revert())
            .finish()
    }
}

impl Migration {
    /// A forward-only migration. [`Migrator::rollback`] will not undo it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{Migration, Schema};
    ///
    /// fn create_posts(schema: &mut Schema) {
    ///     schema.create_table("posts", |table| {
    ///         table.text("body");
    ///     });
    /// }
    ///
    /// let migration = Migration::new("20261206000001", "create_posts", create_posts);
    /// assert_eq!(migration.version, "20261206000001");
    /// assert!(migration.revert.is_none());
    /// ```
    pub fn new(
        version: impl Into<String>,
        name: impl Into<String>,
        run: fn(&mut Schema),
    ) -> Migration {
        Migration {
            version: version.into(),
            name: name.into(),
            run,
            revert: None,
            run_dynamic: None,
            revert_dynamic: None,
        }
    }

    /// A migration with a reverse, so [`Migrator::rollback`] can undo it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{ColumnType, Migration, Schema};
    ///
    /// fn add_slug(schema: &mut Schema) {
    ///     schema.add_column("posts", "slug", ColumnType::Text);
    /// }
    /// fn remove_slug(schema: &mut Schema) {
    ///     schema.remove_column("posts", "slug");
    /// }
    /// let migration =
    ///     Migration::reversible("20261203000002", "add_slug", add_slug, remove_slug);
    /// ```
    pub fn reversible(
        version: impl Into<String>,
        name: impl Into<String>,
        run: fn(&mut Schema),
        revert: fn(&mut Schema),
    ) -> Migration {
        Migration {
            version: version.into(),
            name: name.into(),
            run,
            revert: Some(revert),
            run_dynamic: None,
            revert_dynamic: None,
        }
    }

    /// Attach closure-driven forward and reverse operations.
    ///
    /// This is the seam for a migration whose table names are chosen at
    /// runtime, such as one auth scope's prefixed tables. The closures
    /// replace the `run`/`revert` function pointers when present.
    pub fn with_dynamic_run(
        mut self,
        run: impl Fn(&mut Schema) + Send + Sync + 'static,
    ) -> Migration {
        self.run_dynamic = Some(std::sync::Arc::new(run));
        self
    }

    /// Attach a closure-driven reverse operation.
    pub fn with_dynamic_revert(
        mut self,
        revert: impl Fn(&mut Schema) + Send + Sync + 'static,
    ) -> Migration {
        self.revert_dynamic = Some(std::sync::Arc::new(revert));
        self
    }

    fn has_revert(&self) -> bool {
        self.revert.is_some() || self.revert_dynamic.is_some()
    }

    fn execute(&self, schema: &mut Schema) {
        if let Some(run) = &self.run_dynamic {
            run(schema);
        } else {
            (self.run)(schema);
        }
    }

    fn execute_revert(&self, schema: &mut Schema) {
        if let Some(revert) = &self.revert_dynamic {
            revert(schema);
        } else if let Some(revert) = self.revert {
            revert(schema);
        }
    }

    /// A migration stamped with the current time.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{Migration, Schema};
    ///
    /// fn create_posts(schema: &mut Schema) {
    ///     schema.create_table("posts", |table| {
    ///         table.text("body");
    ///     });
    /// }
    ///
    /// let migration = Migration::now("create_posts", create_posts);
    /// assert!(!migration.version.is_empty());
    /// ```
    pub fn now(name: impl Into<String>, run: fn(&mut Schema)) -> Migration {
        let stamp = time::now().to_db().replace(['-', ' ', ':'], "");
        Migration::new(stamp, name, run)
    }
}

/// What a migration asks the database to do.
///
/// # Examples
///
/// ```rust
/// use iron::orm::migrations::SchemaOp;
///
/// let operation = SchemaOp::DropTable("posts".to_string());
/// assert!(matches!(operation, SchemaOp::DropTable(ref table) if table == "posts"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaOp {
    /// Create a table, or add any missing columns to an existing one.
    CreateTable(TableSchema),
    /// Drop a table and every row in it.
    DropTable(String),
    /// Add a nullable column.
    AddColumn {
        /// The table to alter.
        table: String,
        /// The column to add.
        column: Column,
    },
    /// Remove a column, rebuilding the table.
    RemoveColumn {
        /// The table to alter.
        table: String,
        /// The column to remove.
        column: String,
    },
    /// Rename a column, rebuilding the table.
    RenameColumn {
        /// The table to alter.
        table: String,
        /// The old column name.
        from: String,
        /// The new column name.
        to: String,
    },
    /// Change a column's type and optional text limit, rebuilding the table.
    ChangeColumn {
        /// The table to alter.
        table: String,
        /// The column to change.
        column: String,
        /// The new type.
        kind: ColumnType,
        /// A text length limit, or `None`.
        limit: Option<usize>,
    },
    /// Add an index.
    AddIndex {
        /// The table to index.
        table: String,
        /// The index to create.
        index: Index,
    },
    /// Remove an index by name.
    RemoveIndex {
        /// The table the index belongs to.
        table: String,
        /// The index to drop.
        name: String,
    },
}

/// Collects the operations a migration wants.
///
/// # Examples
///
/// ```rust
/// use iron::orm::Schema;
///
/// let mut schema = Schema::new();
/// schema.drop_table("posts");
/// assert_eq!(schema.operations().len(), 1);
/// ```
#[derive(Debug, Clone, Default)]
pub struct Schema {
    operations: Vec<SchemaOp>,
}

impl Schema {
    /// An empty set of operations.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// assert!(Schema::new().operations().is_empty());
    /// ```
    pub fn new() -> Schema {
        Schema::default()
    }

    /// `create_table "posts" do |t| ... end`
    ///
    /// The table gets an `id` primary key automatically, exactly as Rails'
    /// `create_table` does.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.string("title", 140);
    ///     table.timestamps();
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn create_table(
        &mut self,
        name: &str,
        build: impl FnOnce(&mut TableBuilder),
    ) -> &mut Schema {
        let mut schema = TableSchema::new(name);
        // Every table gets an integer primary key named `id`, like Rails.
        schema.push(Column {
            name: "id".to_string(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        let mut builder = TableBuilder {
            schema: &mut schema,
        };
        build(&mut builder);
        self.operations.push(SchemaOp::CreateTable(schema));
        self
    }

    /// `drop_table "posts"`
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.drop_table("posts");
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn drop_table(&mut self, name: &str) -> &mut Schema {
        self.operations.push(SchemaOp::DropTable(name.to_string()));
        self
    }

    /// `add_column :posts, :slug, :text` — a nullable column.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{ColumnType, Schema};
    ///
    /// let mut schema = Schema::new();
    /// schema.add_column("posts", "slug", ColumnType::Text);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn add_column(&mut self, table: &str, name: &str, kind: ColumnType) -> &mut Schema {
        self.operations.push(SchemaOp::AddColumn {
            table: table.to_string(),
            column: Column {
                name: name.to_string(),
                kind,
                nullable: true,
                primary_key: false,
                limit: None,
            },
        });
        self
    }

    /// `remove_column :posts, :slug`
    ///
    /// The table is rebuilt: its schema and rows are read, the table is
    /// dropped and created again without the column, and the rows are
    /// restored. Everything except the column survives, including every id.
    /// An index that contains the removed column is dropped with it; every
    /// other index is recreated. The `id` column itself cannot be removed,
    /// and removing a column that does not exist is an error, not a silent
    /// no-op that hides a typo.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.remove_column("posts", "slug");
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn remove_column(&mut self, table: &str, column: &str) -> &mut Schema {
        self.operations.push(SchemaOp::RemoveColumn {
            table: table.to_string(),
            column: column.to_string(),
        });
        self
    }

    /// `rename_column :posts, :title, :headline`
    ///
    /// Same rebuild as [`Schema::remove_column`]. The column's definition
    /// (`text`, its length limit, its nullability) moves with its values, and
    /// every other column keeps its name and its values.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.rename_column("posts", "title", "headline");
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn rename_column(&mut self, table: &str, from: &str, to: &str) -> &mut Schema {
        self.operations.push(SchemaOp::RenameColumn {
            table: table.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        });
        self
    }

    /// `change_column :posts, :title, :text`
    ///
    /// The table is rebuilt like [`Schema::rename_column`]: the column keeps
    /// its name and nullability, takes the new type, and loses any length
    /// limit ([`Schema::change_column_with_limit`] sets one, for a text
    /// column only). Existing values are converted by [`ColumnType::coerce`]:
    /// text accepts any scalar, integer and float accept numbers and numeric
    /// strings, and boolean accepts booleans and its string spellings. A
    /// value outside those rules — a word where an integer is wanted, or a
    /// number where a boolean is wanted — fails the migration before the
    /// table is dropped, and the table is left as it was.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{ColumnType, Schema};
    ///
    /// let mut schema = Schema::new();
    /// schema.change_column("posts", "views", ColumnType::BigInt);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn change_column(&mut self, table: &str, column: &str, kind: ColumnType) -> &mut Schema {
        self.operations.push(SchemaOp::ChangeColumn {
            table: table.to_string(),
            column: column.to_string(),
            kind,
            limit: None,
        });
        self
    }

    /// [`Schema::change_column`] with a text length limit.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{ColumnType, Schema};
    ///
    /// let mut schema = Schema::new();
    /// schema.change_column_with_limit("posts", "title", ColumnType::Text, 140);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn change_column_with_limit(
        &mut self,
        table: &str,
        column: &str,
        kind: ColumnType,
        limit: usize,
    ) -> &mut Schema {
        self.operations.push(SchemaOp::ChangeColumn {
            table: table.to_string(),
            column: column.to_string(),
            kind,
            limit: Some(limit),
        });
        self
    }

    /// `add_index :posts, [:title]`
    ///
    /// The name is Rails': `index_posts_on_title`. Every adapter records the
    /// index; the two scanning adapters also enforce `unique`, and SQLite
    /// creates a real SQL index.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.add_index("posts", &["title", "body"]);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn add_index(&mut self, table: &str, columns: &[&str]) -> &mut Schema {
        self.push_index(table, index_name(table, columns), columns, false)
    }

    /// [`Schema::add_index`] with `UNIQUE`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.add_unique_index("posts", &["slug"]);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn add_unique_index(&mut self, table: &str, columns: &[&str]) -> &mut Schema {
        self.push_index(table, index_name(table, columns), columns, true)
    }

    /// An index with a caller-chosen name, as Rails' `name:` option does.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.add_named_index("posts", "index_posts_on_title", &["title"], true);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn add_named_index(
        &mut self,
        table: &str,
        name: &str,
        columns: &[&str],
        unique: bool,
    ) -> &mut Schema {
        self.push_index(table, name.to_string(), columns, unique)
    }

    /// `remove_index :posts, [:title]`
    ///
    /// The inverse of [`Schema::add_index`]: it drops the index that call
    /// created, by the same generated name. A missing index is an error that
    /// names it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.remove_index("posts", &["title", "body"]);
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn remove_index(&mut self, table: &str, columns: &[&str]) -> &mut Schema {
        let name = index_name(table, columns);
        self.remove_named_index(table, &name)
    }

    /// Remove an index with a caller-chosen name.
    ///
    /// Use this for an index that [`Schema::add_named_index`] created: its
    /// name is not the generated one that [`Schema::remove_index`] derives.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.remove_named_index("posts", "index_posts_on_title");
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn remove_named_index(&mut self, table: &str, name: &str) -> &mut Schema {
        self.operations.push(SchemaOp::RemoveIndex {
            table: table.to_string(),
            name: name.to_string(),
        });
        self
    }

    fn push_index(
        &mut self,
        table: &str,
        name: String,
        columns: &[&str],
        unique: bool,
    ) -> &mut Schema {
        self.operations.push(SchemaOp::AddIndex {
            table: table.to_string(),
            index: Index {
                name,
                columns: columns.iter().map(|column| (*column).to_string()).collect(),
                unique,
            },
        });
        self
    }

    /// The operations this migration asks for, in call order.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::migrations::SchemaOp;
    /// use iron::orm::{ColumnType, Schema};
    ///
    /// let mut schema = Schema::new();
    /// schema.add_column("posts", "slug", ColumnType::Text);
    /// assert!(matches!(
    ///     schema.operations(),
    ///     [SchemaOp::AddColumn { table, .. }] if table == "posts"
    /// ));
    /// ```
    pub fn operations(&self) -> &[SchemaOp] {
        &self.operations
    }
}

/// Rails' generated index name: `index_posts_on_title_and_body`.
fn index_name(table: &str, columns: &[&str]) -> String {
    let sanitize = |name: &str| name.replace(|ch: char| !ch.is_ascii_alphanumeric(), "_");
    let columns: Vec<String> = columns.iter().map(|column| sanitize(column)).collect();
    format!("index_{}_on_{}", sanitize(table), columns.join("_and_"))
}

/// The `t.` receiver inside `create_table`.
///
/// # Examples
///
/// ```rust
/// use iron::orm::{Schema, TableBuilder};
///
/// let mut schema = Schema::new();
/// schema.create_table("posts", |table: &mut TableBuilder| {
///     table.string("title", 140);
///     table.text("body");
/// });
/// assert_eq!(schema.operations().len(), 1);
/// ```
pub struct TableBuilder<'a> {
    schema: &'a mut TableSchema,
}

impl TableBuilder<'_> {
    fn add(&mut self, name: &str, kind: ColumnType, nullable: bool) {
        self.schema.push(Column {
            name: name.to_string(),
            kind,
            nullable,
            primary_key: false,
            limit: None,
        });
    }

    /// `t.string "title", 140` — text with a length limit the adapter enforces.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.string("title", 140);
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn string(&mut self, name: &str, max_length: usize) -> &mut Self {
        self.schema.push(Column {
            name: name.to_string(),
            kind: ColumnType::Text,
            nullable: true,
            primary_key: false,
            limit: Some(max_length),
        });
        self
    }

    /// `t.text "body"` — unbounded text, nullable.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.text("body");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn text(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Text, true);
        self
    }

    /// `t.integer "views"`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.integer("views");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn integer(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Integer, true);
        self
    }

    /// `t.bigint "views"`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.bigint("views");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn bigint(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::BigInt, true);
        self
    }

    /// `t.float "rating"`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.float("rating");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn float(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Float, true);
        self
    }

    /// `t.boolean "published"`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.boolean("published");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn boolean(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Boolean, true);
        self
    }

    /// `t.json "metadata"`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.json("metadata");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn json(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Json, true);
        self
    }

    /// A `NOT NULL` text column.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.required_string("title");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn required_string(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Text, false);
        self
    }

    /// `t.big_integer "count"` — a 64-bit integer column.
    pub fn big_integer(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::BigInt, true);
        self
    }

    /// `t.references "post"` → a `post_id` integer column.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::migrations::SchemaOp;
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("comments", |table| {
    ///     table.references("post");
    /// });
    /// let [SchemaOp::CreateTable(table)] = schema.operations() else {
    ///     unreachable!()
    /// };
    /// assert!(table.has_column("post_id"));
    /// ```
    pub fn references(&mut self, name: &str) -> &mut Self {
        self.add(&format!("{name}_id"), ColumnType::BigInt, true);
        self
    }

    /// `t.timestamps` → `created_at` and `updated_at`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::migrations::SchemaOp;
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.timestamps();
    /// });
    /// let [SchemaOp::CreateTable(table)] = schema.operations() else {
    ///     unreachable!()
    /// };
    /// assert!(table.has_column("created_at"));
    /// assert!(table.has_column("updated_at"));
    /// ```
    pub fn timestamps(&mut self) -> &mut Self {
        self.add("created_at", ColumnType::Timestamp, false);
        self.add("updated_at", ColumnType::Timestamp, false);
        self
    }

    /// A nullable timestamp such as `deleted_at`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Schema;
    ///
    /// let mut schema = Schema::new();
    /// schema.create_table("posts", |table| {
    ///     table.timestamp("deleted_at");
    /// });
    /// assert_eq!(schema.operations().len(), 1);
    /// ```
    pub fn timestamp(&mut self, name: &str) -> &mut Self {
        self.add(name, ColumnType::Timestamp, true);
        self
    }
}

/// Runs migrations in version order and records what it applied.
///
/// # Examples
///
/// ```rust
/// use iron::orm::Migrator;
///
/// let migrator = Migrator::new(Vec::new());
/// assert!(migrator.migrations().is_empty());
/// ```
#[derive(Debug, Clone, Default)]
pub struct Migrator {
    migrations: Vec<Migration>,
}

/// The result of a migration run.
///
/// # Examples
///
/// ```rust
/// use iron::orm::migrations::MigrationReport;
///
/// let report = MigrationReport {
///     applied: vec!["20261206000000".to_string()],
///     skipped: vec!["20261205000000".to_string()],
/// };
/// assert_eq!(report.applied.len(), 1);
/// assert_eq!(report.skipped.len(), 1);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Versions applied by this run, in order.
    pub applied: Vec<String>,
    /// Versions that had already run.
    pub skipped: Vec<String>,
}

impl MigrationReport {
    /// Whether this run applied nothing.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::migrations::MigrationReport;
    ///
    /// assert!(MigrationReport::default().is_up_to_date());
    /// ```
    pub fn is_up_to_date(&self) -> bool {
        self.applied.is_empty()
    }
}

impl Migrator {
    /// A migrator over `migrations`, sorted by version.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{Migration, Migrator, Schema};
    ///
    /// fn noop(_: &mut Schema) {}
    ///
    /// let migrator = Migrator::new(vec![
    ///     Migration::new("20261206000002", "second", noop),
    ///     Migration::new("20261206000001", "first", noop),
    /// ]);
    /// assert_eq!(migrator.migrations()[0].version, "20261206000001");
    /// ```
    pub fn new(mut migrations: Vec<Migration>) -> Migrator {
        migrations.sort_by(|a, b| a.version.cmp(&b.version));
        Migrator { migrations }
    }

    /// Add one migration, keeping the list in version order.
    ///
    /// This is a builder method on a collection, so it is named `push`
    /// rather than `add`: `add` would look like `std::ops::Add`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{Migration, Migrator, Schema};
    ///
    /// fn noop(_: &mut Schema) {}
    ///
    /// let migrator = Migrator::new(Vec::new())
    ///     .push(Migration::new("20261206000001", "create_posts", noop));
    /// assert_eq!(migrator.migrations().len(), 1);
    /// ```
    pub fn push(mut self, migration: Migration) -> Migrator {
        self.migrations.push(migration);
        self.migrations.sort_by(|a, b| a.version.cmp(&b.version));
        self
    }

    /// The migrations in version order.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::Migrator;
    ///
    /// assert!(Migrator::default().migrations().is_empty());
    /// ```
    pub fn migrations(&self) -> &[Migration] {
        &self.migrations
    }

    /// Ensure the bookkeeping table exists.
    async fn ensure_bookkeeping(&self, db: &Database) -> Result<()> {
        let mut schema = TableSchema::new(MIGRATIONS_TABLE);
        schema.push(Column {
            name: "id".to_string(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        schema.push(Column {
            name: "version".to_string(),
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
            limit: None,
        });
        schema.push(Column {
            name: "name".to_string(),
            kind: ColumnType::Text,
            nullable: true,
            primary_key: false,
            limit: None,
        });
        db.adapter().ensure_table(&schema).await
    }

    /// Which versions have already run.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Database, Migrator};
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(Vec::new());
    /// assert!(migrator.applied_versions(&db).await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn applied_versions(&self, db: &Database) -> Result<Vec<String>> {
        self.ensure_bookkeeping(db).await?;
        let rows = db.adapter().select(MIGRATIONS_TABLE, &Query::new()).await?;
        Ok(rows
            .iter()
            .filter_map(|row| row.get("version").and_then(|value| value.as_str()))
            .map(|version| version.to_string())
            .collect())
    }

    /// Apply every migration that has not run yet.
    ///
    /// A migration is a sequence of operations, not a transaction: each
    /// operation completes on its own, and a failure in a later operation
    /// leaves the earlier ones applied. The version is recorded only after
    /// every operation succeeds, so a failed migration is retried from the
    /// start; keep a migration to one change, or write it so a retry is safe.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Database, Migration, Migrator, Schema};
    /// # fn create_posts(schema: &mut Schema) {
    /// #     schema.create_table("posts", |table| { table.string("title", 140); });
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::new(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    /// )]);
    /// assert_eq!(migrator.run(&db).await?, vec!["20261206000000".to_string()]);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn run(&self, db: &Database) -> Result<Vec<String>> {
        Ok(self.migrate(db).await?.applied)
    }

    /// Apply migrations and report what was skipped.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Database, Migration, Migrator, Schema};
    /// # fn create_posts(schema: &mut Schema) { schema.create_table("posts", |_| {}); }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::new(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    /// )]);
    /// let report = migrator.migrate(&db).await?;
    /// assert_eq!(report.applied.len(), 1);
    /// assert!(report.skipped.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn migrate(&self, db: &Database) -> Result<MigrationReport> {
        let _writing = db.writing().await;
        self.ensure_bookkeeping(db).await?;
        let applied = self.applied_versions(db).await?;
        let mut report = MigrationReport::default();

        for migration in &self.migrations {
            if applied.contains(&migration.version) {
                report.skipped.push(migration.version.clone());
                continue;
            }

            let mut schema = Schema::new();
            migration.execute(&mut schema);

            for operation in schema.operations() {
                apply(db, operation).await?;
            }

            let mut row = JsonMap::new();
            row.insert(
                "version".to_string(),
                Json::String(migration.version.clone()),
            );
            row.insert("name".to_string(), Json::String(migration.name.clone()));
            db.adapter().insert(MIGRATIONS_TABLE, row).await?;
            report.applied.push(migration.version.clone());
        }

        Ok(report)
    }

    /// Applied migrations, with their names, newest first.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Database, Migration, Migrator, Schema};
    /// # fn create_posts(schema: &mut Schema) { schema.create_table("posts", |_| {}); }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::new(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    /// )]);
    /// migrator.run(&db).await?;
    /// assert_eq!(
    ///     migrator.history(&db).await?,
    ///     vec![("20261206000000".to_string(), "create_posts".to_string())]
    /// );
    /// # Ok(())
    /// # }
    /// ```
    pub async fn history(&self, db: &Database) -> Result<Vec<(String, String)>> {
        self.ensure_bookkeeping(db).await?;
        let rows = db
            .adapter()
            .select(
                MIGRATIONS_TABLE,
                &Query {
                    orders: vec![Order {
                        column: "version".to_string(),
                        direction: Direction::Desc,
                    }],
                    ..Query::new()
                },
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| {
                (
                    row.get("version")
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                    row.get("name")
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                )
            })
            .collect())
    }

    /// Has this migration version run?
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Database, Migration, Migrator, Schema};
    /// # fn create_posts(schema: &mut Schema) { schema.create_table("posts", |_| {}); }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::new(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    /// )]);
    /// migrator.run(&db).await?;
    /// assert!(migrator.is_applied(&db, "20261206000000").await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn is_applied(&self, db: &Database, version: &str) -> Result<bool> {
        Ok(self
            .applied_versions(db)
            .await?
            .iter()
            .any(|applied| applied == version))
    }

    /// Count rows matching one column, used by tests and seeds.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::orm::{Adapter, Database, Migration, Migrator, Schema};
    /// # fn create_posts(schema: &mut Schema) {
    /// #     schema.create_table("posts", |table| { table.string("title", 140); });
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::new(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    /// )]);
    /// migrator.run(&db).await?;
    /// db.adapter()
    ///     .insert(
    ///         "posts",
    ///         [("title".to_string(), serde_json::json!("Hello"))]
    ///             .into_iter()
    ///             .collect(),
    ///     )
    ///     .await?;
    /// assert_eq!(migrator.count_where(&db, "posts", "title", "Hello").await?, 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn count_where(
        &self,
        db: &Database,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<u64> {
        db.adapter()
            .count(
                table,
                &Query {
                    wheres: vec![Where::new(
                        column,
                        WhereOp::Eq,
                        Json::String(value.to_string()),
                    )],
                    ..Query::new()
                },
            )
            .await
    }

    /// Undo the last `steps` applied migrations, newest first.
    ///
    /// Each one runs its `down` and loses its bookkeeping row, so a later
    /// [`Migrator::migrate`] applies it again. The versions are returned in
    /// the order they were undone.
    ///
    /// Every selected migration is checked before anything is undone, so a
    /// migration without a `down` (or one that is not in this migrator's list)
    /// leaves the database exactly as it was. A failure *while* undoing is
    /// not atomic across steps: the migrations already undone stay undone,
    /// and the error is returned. Holding the write lock for the whole call
    /// is what keeps another writer from interleaving with it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron::orm::{Database, Migration, Migrator, Schema};
    ///
    /// fn create_posts(schema: &mut Schema) {
    ///     schema.create_table("posts", |table| {
    ///         table.string("title", 140);
    ///     });
    /// }
    /// fn drop_posts(schema: &mut Schema) {
    ///     schema.drop_table("posts");
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let db = Database::memory();
    /// let migrator = Migrator::new(vec![Migration::reversible(
    ///     "20261206000000",
    ///     "create_posts",
    ///     create_posts,
    ///     drop_posts,
    /// )]);
    /// migrator.run(&db).await?;
    /// assert_eq!(
    ///     migrator.rollback(&db, 1).await?,
    ///     vec!["20261206000000".to_string()]
    /// );
    /// assert!(migrator.applied_versions(&db).await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn rollback(&self, db: &Database, steps: usize) -> Result<Vec<String>> {
        if steps == 0 {
            return Ok(Vec::new());
        }
        let _writing = db.writing().await;
        self.ensure_bookkeeping(db).await?;

        let mut newest = self.applied_versions(db).await?;
        newest.sort_unstable();
        newest.reverse();
        newest.truncate(steps);

        // Resolve and check every step first: undoing half of a rollback and
        // then reporting a typo would leave the schema neither here nor
        // there.
        let mut selected: Vec<&Migration> = Vec::new();
        for version in &newest {
            let migration = self
                .migrations
                .iter()
                .find(|migration| &migration.version == version)
                .ok_or_else(|| {
                    Error::database(format!(
                        "cannot roll back version {version}: it is not in this migrator's list"
                    ))
                })?;
            if !migration.has_revert() {
                return Err(Error::database(format!(
                    "cannot roll back `{}` (version {}): it declares no `down`; declare it with \
                     `Migration::reversible`",
                    migration.name, migration.version
                )));
            }
            selected.push(migration);
        }

        let mut undone = Vec::new();
        for migration in selected {
            let mut schema = Schema::new();
            migration.execute_revert(&mut schema);
            for operation in schema.operations() {
                apply(db, operation).await?;
            }
            db.adapter()
                .delete_where(
                    MIGRATIONS_TABLE,
                    &Query {
                        wheres: vec![Where::new(
                            "version",
                            WhereOp::Eq,
                            Json::String(migration.version.clone()),
                        )],
                        ..Query::new()
                    },
                )
                .await?;
            undone.push(migration.version.clone());
        }
        Ok(undone)
    }
}

/// Apply one schema operation.
async fn apply(db: &Database, operation: &SchemaOp) -> Result<()> {
    match operation {
        SchemaOp::CreateTable(table) => db.adapter().ensure_table(table).await,
        SchemaOp::DropTable(table) => db.adapter().drop_table(table).await,
        SchemaOp::AddColumn { table, column } => {
            let mut schema = TableSchema::new(table);
            schema.push(column.clone());
            db.adapter().ensure_table(&schema).await
        }
        SchemaOp::RemoveColumn { table, column } => remove_column(db, table, column).await,
        SchemaOp::RenameColumn { table, from, to } => rename_column(db, table, from, to).await,
        SchemaOp::ChangeColumn {
            table,
            column,
            kind,
            limit,
        } => change_column(db, table, column, *kind, *limit).await,
        SchemaOp::AddIndex { table, index } => db.adapter().create_index(table, index).await,
        SchemaOp::RemoveIndex { table, name } => db.adapter().drop_index(table, name).await,
    }
}

/// The schema and rows the next two operations rebuild from.
async fn current_table(
    db: &Database,
    table: &str,
    operation: &str,
) -> Result<(TableSchema, Vec<JsonMap<String, Json>>)> {
    let schema = db.adapter().schema(table).await?.ok_or_else(|| {
        Error::database(format!(
            "cannot {operation}: table `{table}` does not exist"
        ))
    })?;
    let rows = db.adapter().select(table, &Query::new()).await?;
    Ok((schema, rows))
}

/// `remove_column`, applied through a rebuild.
async fn remove_column(db: &Database, table: &str, column: &str) -> Result<()> {
    if column == "id" {
        return Err(Error::database(format!(
            "cannot remove the primary key of `{table}`"
        )));
    }
    let (current, rows) = current_table(db, table, &format!("remove `{column}`")).await?;
    if !current.has_column(column) {
        return Err(Error::database(format!(
            "cannot remove `{column}`: `{table}` has no such column"
        )));
    }

    let mut next = TableSchema::new(table);
    for existing in &current.columns {
        if existing.name != column {
            next.push(existing.clone());
        }
    }

    let original = rows.clone();
    let mut kept = rows;
    for row in &mut kept {
        row.remove(column);
    }
    // An index over the removed column cannot survive it; the other indexes
    // are recreated by the rebuild.
    rebuild(db, &current, &next, &original, kept, |index| {
        !index.columns.iter().any(|indexed| indexed == column)
    })
    .await
}

/// `rename_column`, applied through the same rebuild.
async fn rename_column(db: &Database, table: &str, from: &str, to: &str) -> Result<()> {
    if from == "id" || to == "id" {
        return Err(Error::database(format!(
            "cannot rename the primary key of `{table}`"
        )));
    }
    let (current, rows) = current_table(db, table, &format!("rename `{from}`")).await?;
    if !current.has_column(from) {
        return Err(Error::database(format!(
            "cannot rename `{from}`: `{table}` has no such column"
        )));
    }
    if current.has_column(to) {
        return Err(Error::database(format!(
            "cannot rename `{from}` to `{to}`: `{table}` already has a `{to}` column"
        )));
    }

    let mut next = TableSchema::new(table);
    for existing in &current.columns {
        let mut column = existing.clone();
        if column.name == from {
            column.name = to.to_string();
        }
        next.push(column);
    }

    let original = rows.clone();
    let mut moved = rows;
    for row in &mut moved {
        if let Some(value) = row.remove(from) {
            row.insert(to.to_string(), value);
        }
    }
    // The index keeps its name but points at the renamed column, the way
    // SQLite's own `RENAME COLUMN` rewrites an index.
    rebuild(db, &current, &next, &original, moved, |index| {
        for indexed in &mut index.columns {
            if indexed == from {
                *indexed = to.to_string();
            }
        }
        true
    })
    .await
}

/// `change_column`, applied through the same rebuild.
async fn change_column(
    db: &Database,
    table: &str,
    column: &str,
    kind: ColumnType,
    limit: Option<usize>,
) -> Result<()> {
    if column == "id" {
        return Err(Error::database(format!(
            "cannot change the primary key of `{table}`"
        )));
    }
    if limit.is_some() && kind != ColumnType::Text {
        return Err(Error::database(
            "a length limit needs a text column; pass None for any other type",
        ));
    }
    let (current, rows) = current_table(db, table, &format!("change `{column}`")).await?;
    if !current.has_column(column) {
        return Err(Error::database(format!(
            "cannot change `{column}`: `{table}` has no such column"
        )));
    }

    let mut next = TableSchema::new(table);
    for existing in &current.columns {
        let mut changed = existing.clone();
        if changed.name == column {
            changed.kind = kind;
            changed.limit = limit;
        }
        next.push(changed);
    }

    // Convert before dropping anything: memory and file keep the JSON value
    // as written, while SQLite would re-read it through the new declared
    // type. Converting here keeps every adapter's rows the same, and a value
    // that cannot convert fails with the table still intact.
    let original = rows.clone();
    let mut converted = Vec::with_capacity(rows.len());
    for mut row in rows {
        if let Some(value) = row.remove(column) {
            row.insert(column.to_string(), kind.coerce(value)?);
        }
        converted.push(row);
    }
    rebuild(db, &current, &next, &original, converted, |_| true).await
}

/// Rebuild `table` from `next`, restoring `rows`.
///
/// A failed create or restore puts the old schema and rows back, so a failed
/// migration leaves the table it was changing as it was. This is best effort:
/// the adapter has no transaction here, and the caller holds the write lock,
/// so no other writer can observe the gap.
async fn rebuild<F>(
    db: &Database,
    current: &TableSchema,
    next: &TableSchema,
    original_rows: &[JsonMap<String, Json>],
    rows: Vec<JsonMap<String, Json>>,
    mut prepare_index: F,
) -> Result<()>
where
    F: FnMut(&mut Index) -> bool,
{
    let adapter = db.adapter();
    let table = current.name.as_str();
    // A rebuild drops the table, which drops its indexes too; the kept ones
    // are put back, rewritten for a rename or filtered for a remove. Reading
    // them is part of the migration: losing an index is worse than failing
    // while the table is still intact.
    let indexes = adapter.indexes(table).await?;
    let mut kept = Vec::new();
    for mut index in indexes.clone() {
        if prepare_index(&mut index) {
            kept.push(index);
        }
    }
    adapter.drop_table(table).await?;

    let outcome = async {
        adapter.ensure_table(next).await?;
        adapter.restore_rows(table, rows.clone()).await?;
        for index in &kept {
            adapter.create_index(table, index).await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = outcome {
        // Restore the schema, the rows as they were *before* the transform,
        // and the indexes as they were. The transformed rows belong to the
        // new schema `next`, not to the old one.
        let _ = adapter.drop_table(table).await;
        let recovery: Result<()> = async {
            adapter.ensure_table(current).await?;
            adapter.restore_rows(table, original_rows.to_vec()).await?;
            for index in &indexes {
                adapter.create_index(table, index).await?;
            }
            Ok(())
        }
        .await;
        if let Err(recovery_error) = recovery {
            return Err(Error::database(format!(
                "{error}; restoring the original table also failed: {recovery_error}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;

    fn create_posts(schema: &mut Schema) {
        schema.create_table("posts", |table| {
            table.timestamps();
            table.string("title", 200);
            table.text("body");
            table.boolean("published");
            table.references("author");
        });
    }

    fn add_slug(schema: &mut Schema) {
        schema.add_column("posts", "slug", ColumnType::Text);
    }

    fn create_comments(schema: &mut Schema) {
        schema.create_table("comments", |table| {
            table.timestamps();
            table.references("post");
            table.text("body");
        });
    }

    fn migrations() -> Vec<Migration> {
        vec![
            Migration::new("20261203000002", "add_slug", add_slug),
            Migration::new("20261203000001", "create_posts", create_posts),
            Migration::new("20261203000003", "create_comments", create_comments),
        ]
    }

    #[tokio::test]
    async fn creates_tables_and_records_versions() {
        let db = Database::memory();
        let report = Migrator::new(migrations()).migrate(&db).await.unwrap();
        assert_eq!(
            report.applied,
            vec!["20261203000001", "20261203000002", "20261203000003"]
        );

        let tables = db.tables().await.unwrap();
        assert!(tables.contains(&"posts".to_string()));
        assert!(tables.contains(&"comments".to_string()));

        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        assert!(schema.has_column("id"));
        assert!(schema.has_column("title"));
        assert!(schema.has_column("created_at"));
        assert!(schema.has_column("author_id"));
        assert!(schema.has_column("slug"));
    }

    #[tokio::test]
    async fn running_twice_is_a_no_op() {
        let db = Database::memory();
        Migrator::new(migrations()).run(&db).await.unwrap();
        let report = Migrator::new(migrations()).migrate(&db).await.unwrap();
        assert!(report.is_up_to_date());
        assert_eq!(report.skipped.len(), 3);
        assert_eq!(
            db.adapter()
                .count(MIGRATIONS_TABLE, &Query::new())
                .await
                .unwrap(),
            3
        );
    }

    #[tokio::test]
    async fn history_is_newest_first() {
        let db = Database::memory();
        Migrator::new(migrations()).run(&db).await.unwrap();
        let history = Migrator::new(migrations()).history(&db).await.unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].0, "20261203000003");
        assert_eq!(history[0].1, "create_comments");
    }

    #[tokio::test]
    async fn timestamps_and_references_are_expanded() {
        let db = Database::memory();
        Migrator::new(migrations()).run(&db).await.unwrap();
        let schema = db.adapter().schema("comments").await.unwrap().unwrap();
        assert!(schema.has_column("post_id"));
        assert!(schema.has_column("updated_at"));

        let mut row = JsonMap::new();
        row.insert("body".into(), Json::String("hi".into()));
        row.insert("post_id".into(), Json::from(1));
        db.adapter().insert("comments", row).await.unwrap();
        let row = db.adapter().find("comments", 1).await.unwrap().unwrap();
        assert_eq!(row.get("body").unwrap(), "hi");
    }

    // ----- schema operations and rollback --------------------------------

    fn disable_body(schema: &mut Schema) {
        schema.remove_column("posts", "body");
    }

    fn restore_body(schema: &mut Schema) {
        schema.add_column("posts", "body", ColumnType::Text);
    }

    fn rename_title(schema: &mut Schema) {
        schema.rename_column("posts", "title", "headline");
    }

    fn remove_missing(schema: &mut Schema) {
        schema.remove_column("posts", "nope");
    }

    fn drop_posts(schema: &mut Schema) {
        schema.drop_table("posts");
    }

    /// Two migrations that can be undone, newest first: `disable_body` then
    /// `create_posts`.
    fn reversible() -> Vec<Migration> {
        vec![
            Migration::reversible("20261203000001", "create_posts", create_posts, drop_posts),
            Migration::reversible("20261203000002", "disable_body", disable_body, restore_body),
        ]
    }

    async fn seed_posts(db: &Database) {
        for (title, body) in [("first", "one"), ("second", "two")] {
            let mut row = JsonMap::new();
            row.insert("title".to_string(), Json::from(title));
            row.insert("body".to_string(), Json::from(body));
            row.insert("published".to_string(), Json::from(true));
            row.insert("created_at".to_string(), Json::from("2026-12-03 00:00:00"));
            row.insert("updated_at".to_string(), Json::from("2026-12-03 00:00:00"));
            db.adapter().insert("posts", row).await.unwrap();
        }
    }

    fn by_id(mut rows: Vec<JsonMap<String, Json>>) -> Vec<JsonMap<String, Json>> {
        rows.sort_by_key(|row| row.get("id").and_then(Json::as_i64).unwrap_or(0));
        rows
    }

    #[tokio::test]
    async fn remove_column_keeps_every_other_value_on_every_adapter() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;

            Migrator::new(vec![Migration::new(
                "20261203000002",
                "disable_body",
                disable_body,
            )])
            .run(&db)
            .await
            .unwrap();

            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            assert!(!schema.has_column("body"), "{}", db.adapter().describe());
            assert!(schema.has_column("title"));

            let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
            assert_eq!(rows.len(), 2, "{}", db.adapter().describe());
            assert_eq!(rows[0].get("title"), Some(&Json::from("first")));
            assert_eq!(rows[0].get("published"), Some(&Json::from(true)));
            // The rebuild keeps ids, so a stored `post_path(id)` still resolves.
            assert_eq!(rows[0].get("id"), Some(&Json::from(1)));
            assert!(rows[0].get("body").is_none());
        }
    }

    #[tokio::test]
    async fn rename_column_moves_the_definition_and_the_values() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;

            Migrator::new(vec![Migration::new(
                "20261203000002",
                "rename_title",
                rename_title,
            )])
            .run(&db)
            .await
            .unwrap();

            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            assert!(!schema.has_column("title"), "{}", db.adapter().describe());
            let headline = schema.column("headline").expect("the renamed column");
            // The declaration moves with the name: still text, still 200 long.
            assert_eq!(headline.kind, ColumnType::Text);
            assert_eq!(headline.limit, Some(200));

            let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
            assert_eq!(rows[0].get("headline"), Some(&Json::from("first")));
            assert!(rows[0].get("title").is_none());
            assert_eq!(rows[0].get("body"), Some(&Json::from("one")));
        }
    }

    fn change_title(schema: &mut Schema) {
        schema.change_column_with_limit("posts", "title", ColumnType::Text, 20);
    }

    fn unique_title(schema: &mut Schema) {
        schema.add_unique_index("posts", &["title"]);
    }

    fn published_as_text(schema: &mut Schema) {
        schema.change_column("posts", "published", ColumnType::Text);
    }

    fn title_as_integer(schema: &mut Schema) {
        schema.change_column("posts", "title", ColumnType::Integer);
    }

    fn add_count(schema: &mut Schema) {
        schema.add_column("posts", "count", ColumnType::Text);
    }

    fn count_as_integer(schema: &mut Schema) {
        schema.change_column("posts", "count", ColumnType::Integer);
    }

    fn create_posts_and_comments(schema: &mut Schema) {
        create_posts(schema);
        create_comments(schema);
    }

    fn body_as_text(schema: &mut Schema) {
        schema.change_column("posts", "body", ColumnType::Text);
    }

    fn rename_title_column(schema: &mut Schema) {
        schema.rename_column("posts", "title", "headline");
    }

    fn drop_headline(schema: &mut Schema) {
        schema.remove_column("posts", "headline");
    }

    #[tokio::test]
    async fn change_column_keeps_the_values_and_takes_the_new_limit() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;

            Migrator::new(vec![Migration::new(
                "20261203000002",
                "change_title",
                change_title,
            )])
            .run(&db)
            .await
            .unwrap();

            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            let title = schema.column("title").expect("title");
            assert_eq!(title.kind, ColumnType::Text, "{}", db.adapter().describe());
            assert_eq!(title.limit, Some(20));
            // The change does not touch the other columns or the rows.
            assert_eq!(schema.column("body").unwrap().kind, ColumnType::Text);
            let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
            assert_eq!(rows[0].get("title"), Some(&Json::from("first")));
            assert_eq!(rows[1].get("body"), Some(&Json::from("two")));

            // The values are converted, not merely re-declared, so memory
            // and SQLite read the same JSON after the type change.
            Migrator::new(vec![Migration::new(
                "20261203000003",
                "published_as_text",
                published_as_text,
            )])
            .run(&db)
            .await
            .unwrap();
            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            assert_eq!(schema.column("published").unwrap().kind, ColumnType::Text);
            let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
            assert_eq!(rows[0].get("published"), Some(&Json::from("true")));
        }
    }

    #[tokio::test]
    async fn a_length_limit_needs_a_text_column() {
        let db = Database::memory();
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(&db)
        .await
        .unwrap();

        let error = Migrator::new(vec![Migration::new(
            "20261203000002",
            "bad_limit",
            |schema| {
                schema.change_column_with_limit("posts", "published", ColumnType::Integer, 10);
            },
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(error.message().contains("length limit"));
    }

    fn titled(title: &str) -> JsonMap<String, Json> {
        let mut row = JsonMap::new();
        row.insert("title".to_string(), Json::from(title));
        row.insert("body".to_string(), Json::from("body"));
        row.insert("published".to_string(), Json::from(true));
        row.insert("created_at".to_string(), Json::from("2026-12-03 00:00:00"));
        row.insert("updated_at".to_string(), Json::from("2026-12-03 00:00:00"));
        row
    }

    #[tokio::test]
    async fn a_unique_index_is_enforced_and_survives_a_rebuild() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000002",
                "unique_title",
                unique_title,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;

            let error = db
                .adapter()
                .insert("posts", titled("first"))
                .await
                .unwrap_err();
            assert!(
                error.message().to_lowercase().contains("unique"),
                "{}: {}",
                db.adapter().describe(),
                error.message()
            );

            db.adapter().insert("posts", titled("third")).await.unwrap();

            // An update is checked too, and nulls stay distinct as SQL's
            // unique indexes make them.
            let rows = db.adapter().select("posts", &Query::new()).await.unwrap();
            let second = rows
                .iter()
                .find(|row| row.get("title") == Some(&Json::from("second")))
                .unwrap();
            let second_id = second.get("id").unwrap().as_i64().unwrap();
            let mut changes = JsonMap::new();
            changes.insert("title".to_string(), Json::from("first"));
            assert!(db
                .adapter()
                .update("posts", second_id, changes)
                .await
                .is_err());
            let mut without_title = titled("unused");
            without_title.remove("title");
            db.adapter()
                .insert("posts", without_title.clone())
                .await
                .unwrap();
            db.adapter().insert("posts", without_title).await.unwrap();

            let indexes = db.adapter().indexes("posts").await.unwrap();
            assert_eq!(indexes.len(), 1, "{}", db.adapter().describe());
            assert_eq!(indexes[0].name, "index_posts_on_title");
            assert!(indexes[0].unique);

            // `remove_column` rebuilds the table; the index is put back.
            Migrator::new(vec![Migration::new(
                "20261203000003",
                "disable_body",
                disable_body,
            )])
            .run(&db)
            .await
            .unwrap();
            assert_eq!(db.adapter().indexes("posts").await.unwrap().len(), 1);
            assert!(db.adapter().insert("posts", titled("first")).await.is_err());
        }
    }

    #[tokio::test]
    async fn a_failed_rebuild_restores_the_original_rows_and_indexes() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000002",
                "unique_title",
                unique_title,
            )])
            .run(&db)
            .await
            .unwrap();
            for title in ["1", "01"] {
                db.adapter().insert("posts", titled(title)).await.unwrap();
            }

            // Both titles convert to the number 1, so recreating the unique
            // index on the new column fails after the table was rebuilt.
            let error = Migrator::new(vec![Migration::new(
                "20261203000003",
                "title_as_integer",
                title_as_integer,
            )])
            .run(&db)
            .await
            .unwrap_err();
            assert!(error.message().to_lowercase().contains("unique"));

            // The rollback has to put the pre-conversion rows and the index
            // back, not the converted rows the new schema wanted.
            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            let title = schema.column("title").unwrap();
            assert_eq!(title.kind, ColumnType::Text, "{}", db.adapter().describe());
            assert_eq!(title.limit, Some(200));
            let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
            assert_eq!(rows[0].get("title"), Some(&Json::from("1")));
            assert_eq!(rows[1].get("title"), Some(&Json::from("01")));
            let indexes = db.adapter().indexes("posts").await.unwrap();
            assert_eq!(indexes.len(), 1);
            assert!(db.adapter().insert("posts", titled("1")).await.is_err());
        }
    }

    #[tokio::test]
    async fn changing_a_nullable_text_column_keeps_nulls() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            let mut row = titled("n");
            row.remove("body");
            db.adapter().insert("posts", row).await.unwrap();

            Migrator::new(vec![Migration::new(
                "20261203000002",
                "body_as_text",
                body_as_text,
            )])
            .run(&db)
            .await
            .unwrap();
            let rows = db.adapter().select("posts", &Query::new()).await.unwrap();
            // Memory omits a key it never stored; SQLite reads the column as
            // null. Either way the value must be null, not the text "null".
            assert_eq!(
                rows[0].get("body").cloned().unwrap_or(Json::Null),
                Json::Null
            );
        }
    }

    #[tokio::test]
    async fn change_column_converts_a_numeric_string_to_a_number() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000002",
                "add_count",
                add_count,
            )])
            .run(&db)
            .await
            .unwrap();
            let mut row = titled("n");
            row.insert("count".to_string(), Json::from("42"));
            db.adapter().insert("posts", row).await.unwrap();

            Migrator::new(vec![Migration::new(
                "20261203000003",
                "count_as_integer",
                count_as_integer,
            )])
            .run(&db)
            .await
            .unwrap();
            let rows = db.adapter().select("posts", &Query::new()).await.unwrap();
            assert_eq!(rows[0].get("count"), Some(&Json::from(42)));
        }
    }

    #[tokio::test]
    async fn a_failed_conversion_leaves_the_table_intact() {
        let db = Database::memory();
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(&db)
        .await
        .unwrap();
        db.adapter().insert("posts", titled("first")).await.unwrap();

        let error = Migrator::new(vec![Migration::new(
            "20261203000002",
            "title_as_integer",
            title_as_integer,
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(error.message().contains("not an integer"));

        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        assert_eq!(schema.column("title").unwrap().kind, ColumnType::Text);
        let rows = db.adapter().select("posts", &Query::new()).await.unwrap();
        assert_eq!(rows[0].get("title"), Some(&Json::from("first")));
    }

    #[tokio::test]
    async fn index_names_are_global_on_every_adapter() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts_and_comments",
                create_posts_and_comments,
            )])
            .run(&db)
            .await
            .unwrap();

            let error = Migrator::new(vec![Migration::new(
                "20261203000002",
                "duplicate_index_name",
                |schema| {
                    schema.add_named_index("posts", "shared_index", &["title"], false);
                    schema.add_named_index("comments", "shared_index", &["body"], false);
                },
            )])
            .run(&db)
            .await
            .unwrap_err();
            assert!(error.message().to_lowercase().contains("exists"));
        }
    }

    #[tokio::test]
    async fn indexes_follow_a_rename_and_are_dropped_with_their_column() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000002",
                "unique_title",
                unique_title,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;

            Migrator::new(vec![Migration::new(
                "20261203000003",
                "rename_title",
                rename_title_column,
            )])
            .run(&db)
            .await
            .unwrap();
            let indexes = db.adapter().indexes("posts").await.unwrap();
            assert_eq!(indexes.len(), 1, "{}", db.adapter().describe());
            assert_eq!(indexes[0].columns, vec!["headline".to_string()]);

            // The rewritten index still enforces uniqueness.
            let mut duplicate = titled("first");
            let title = duplicate.remove("title").unwrap();
            duplicate.insert("headline".to_string(), title);
            assert!(db.adapter().insert("posts", duplicate).await.is_err());

            // Removing the indexed column drops that index rather than
            // failing to recreate it.
            Migrator::new(vec![Migration::new(
                "20261203000004",
                "drop_headline",
                drop_headline,
            )])
            .run(&db)
            .await
            .unwrap();
            assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
            let schema = db.adapter().schema("posts").await.unwrap().unwrap();
            assert!(!schema.has_column("headline"));
        }
    }

    async fn existing_duplicates_reject_a_unique_index(db: &Database) {
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(db)
        .await
        .unwrap();
        for _ in 0..2 {
            db.adapter().insert("posts", titled("dup")).await.unwrap();
        }

        let error = Migrator::new(vec![Migration::new(
            "20261203000002",
            "unique_title",
            unique_title,
        )])
        .run(db)
        .await
        .unwrap_err();
        assert!(
            error.message().to_lowercase().contains("unique"),
            "{}: {}",
            db.adapter().describe(),
            error.message()
        );
        assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_unique_index_refuses_existing_duplicates_on_every_adapter() {
        existing_duplicates_reject_a_unique_index(&Database::memory()).await;
        existing_duplicates_reject_a_unique_index(&Database::sqlite_memory().unwrap()).await;

        let path = std::env::temp_dir().join(format!(
            "iron-duplicate-index-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        let file = Database::file(&path).unwrap();
        existing_duplicates_reject_a_unique_index(&file).await;
        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn a_file_index_survives_a_reopen() {
        let path = std::env::temp_dir().join(format!(
            "iron-file-index-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let db = Database::file(&path).unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000002",
                "unique_title",
                unique_title,
            )])
            .run(&db)
            .await
            .unwrap();
            seed_posts(&db).await;
        }
        {
            let db = Database::file(&path).unwrap();
            let indexes = db.adapter().indexes("posts").await.unwrap();
            assert_eq!(indexes.len(), 1);
            assert!(indexes[0].unique);
            assert!(db.adapter().insert("posts", titled("first")).await.is_err());
        }
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn an_index_needs_at_least_one_column() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000001",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();

            let error = Migrator::new(vec![Migration::new(
                "20261203000002",
                "empty_index",
                |schema| {
                    schema.add_index("posts", &[]);
                },
            )])
            .run(&db)
            .await
            .unwrap_err();
            assert!(error.message().contains("at least one column"));
        }
    }

    #[tokio::test]
    async fn schema_changes_name_a_missing_column_or_primary_key() {
        let db = Database::memory();
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(&db)
        .await
        .unwrap();

        let missing = Migrator::new(vec![Migration::new(
            "20261203000002",
            "change_missing",
            |schema| {
                schema.change_column("posts", "nope", ColumnType::Text);
            },
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(missing.message().contains("no such column"));

        let primary = Migrator::new(vec![Migration::new(
            "20261203000002",
            "change_id",
            |schema| {
                schema.change_column("posts", "id", ColumnType::Text);
            },
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(primary.message().contains("primary key"));
    }

    #[tokio::test]
    async fn a_missing_column_is_an_error_and_is_not_recorded() {
        let db = Database::memory();
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(&db)
        .await
        .unwrap();

        let error = Migrator::new(vec![Migration::new(
            "20261203000002",
            "remove_missing",
            remove_missing,
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(
            error.message().contains("no such column"),
            "{}",
            error.message()
        );
        // Nothing was recorded, so fixing the migration and running again works.
        assert_eq!(
            Migrator::new(Vec::new())
                .applied_versions(&db)
                .await
                .unwrap(),
            vec!["20261203000001".to_string()]
        );
    }

    #[tokio::test]
    async fn rollback_undoes_the_newest_migrations_and_re_migrates() {
        let db = Database::memory();
        let migrator = Migrator::new(reversible());
        migrator.run(&db).await.unwrap();
        seed_posts(&db).await;

        let undone = migrator.rollback(&db, 1).await.unwrap();
        assert_eq!(undone, vec!["20261203000002"]);
        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        assert!(schema.has_column("body"));
        assert_eq!(migrator.history(&db).await.unwrap().len(), 1);
        // Undoing a column rebuilds the table without losing its rows.
        let rows = db.adapter().select("posts", &Query::new()).await.unwrap();
        assert_eq!(rows.len(), 2);

        let undone = migrator.rollback(&db, 1).await.unwrap();
        assert_eq!(undone, vec!["20261203000001"]);
        assert!(!db.tables().await.unwrap().contains(&"posts".to_string()));
        assert!(migrator.history(&db).await.unwrap().is_empty());

        let report = migrator.migrate(&db).await.unwrap();
        assert_eq!(report.applied, vec!["20261203000001", "20261203000002"]);
        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        assert!(!schema.has_column("body"));
    }

    #[tokio::test]
    async fn rollback_on_sqlite_undoes_a_removed_column() {
        let db = Database::sqlite_memory().unwrap();
        Migrator::new(vec![Migration::new(
            "20261203000001",
            "create_posts",
            create_posts,
        )])
        .run(&db)
        .await
        .unwrap();
        seed_posts(&db).await;

        // `create_posts` is already applied, so this run only removes `body`,
        // keeping the rows it was seeded with.
        let migrator = Migrator::new(reversible());
        migrator.run(&db).await.unwrap();
        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        assert!(!schema.has_column("body"));

        let undone = migrator.rollback(&db, 1).await.unwrap();
        assert_eq!(undone, vec!["20261203000002"]);
        let schema = db.adapter().schema("posts").await.unwrap().unwrap();
        // `restore_body` adds the column back, nullable and empty, which is
        // what a `down` for a `remove_column` does in Rails too.
        assert!(schema.has_column("body"));
        assert!(schema.column("body").unwrap().nullable);
        let rows = by_id(db.adapter().select("posts", &Query::new()).await.unwrap());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("title"), Some(&Json::from("first")));
        // `ADD COLUMN` fills the existing rows with null; the removed values
        // are gone, as the test above already checks.
        assert_eq!(rows[0].get("body"), Some(&Json::Null));
    }

    #[tokio::test]
    async fn a_rollback_refuses_a_migration_without_a_down() {
        let db = Database::memory();
        Migrator::new(migrations()).run(&db).await.unwrap();
        let tables = db.tables().await.unwrap();

        let error = Migrator::new(migrations())
            .rollback(&db, 1)
            .await
            .unwrap_err();
        assert!(
            error.message().contains("declares no `down`"),
            "{}",
            error.message()
        );
        // Every step is checked before any is undone, so nothing changed.
        assert_eq!(db.tables().await.unwrap(), tables);
        assert_eq!(
            Migrator::new(migrations())
                .applied_versions(&db)
                .await
                .unwrap()
                .len(),
            3
        );
        // Zero steps is a no-op, not an error.
        assert!(Migrator::new(migrations())
            .rollback(&db, 0)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn remove_index_drops_it_on_memory_and_sqlite() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000101",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000102",
                "add_title_index",
                |schema| {
                    schema.add_index("posts", &["title"]);
                },
            )])
            .run(&db)
            .await
            .unwrap();
            assert_eq!(db.adapter().indexes("posts").await.unwrap().len(), 1);

            Migrator::new(vec![Migration::new(
                "20261203000103",
                "remove_title_index",
                |schema| {
                    schema.remove_index("posts", &["title"]);
                },
            )])
            .run(&db)
            .await
            .unwrap();
            assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn remove_index_on_a_file_survives_a_reopen() {
        let path = std::env::temp_dir().join(format!(
            "iron-file-remove-index-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let db = Database::file(&path).unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000131",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![
                Migration::new("20261203000132", "add_title_index", |schema| {
                    schema.add_index("posts", &["title"]);
                }),
                Migration::new("20261203000133", "remove_title_index", |schema| {
                    schema.remove_index("posts", &["title"]);
                }),
            ])
            .run(&db)
            .await
            .unwrap();
            assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
        }
        {
            // The flush is the point: a reopen must not show the old index.
            let db = Database::file(&path).unwrap();
            assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
        }
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn rolling_back_a_removed_index_puts_it_back() {
        let db = Database::sqlite_memory().unwrap();
        let migrator = Migrator::new(vec![
            Migration::new("20261203000141", "create_posts", create_posts),
            Migration::new("20261203000142", "add_title_index", |schema| {
                schema.add_index("posts", &["title"]);
            }),
            Migration::reversible(
                "20261203000143",
                "remove_title_index",
                |schema| {
                    schema.remove_index("posts", &["title"]);
                },
                |schema| {
                    schema.add_index("posts", &["title"]);
                },
            ),
        ]);
        migrator.run(&db).await.unwrap();
        assert!(db.adapter().indexes("posts").await.unwrap().is_empty());

        let undone = migrator.rollback(&db, 1).await.unwrap();
        assert_eq!(undone, vec!["20261203000143"]);
        assert_eq!(db.adapter().indexes("posts").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn remove_named_index_drops_by_its_name() {
        let db = Database::memory();
        Migrator::new(vec![
            Migration::new("20261203000151", "create_posts", create_posts),
            Migration::new("20261203000152", "add_named", |schema| {
                schema.add_named_index("posts", "custom_title", &["title"], false);
            }),
            Migration::new("20261203000153", "remove_named", |schema| {
                schema.remove_named_index("posts", "custom_title");
            }),
        ])
        .run(&db)
        .await
        .unwrap();
        assert!(db.adapter().indexes("posts").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn removing_a_missing_index_names_it() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000111",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();

            let error = Migrator::new(vec![Migration::new(
                "20261203000112",
                "remove_missing_index",
                |schema| {
                    schema.remove_index("posts", &["body"]);
                },
            )])
            .run(&db)
            .await
            .unwrap_err();
            assert!(
                error.message().contains("index_posts_on_body"),
                "{}",
                error.message()
            );
        }
    }

    #[tokio::test]
    async fn a_removed_unique_index_stops_rejecting_duplicates() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            Migrator::new(vec![Migration::new(
                "20261203000121",
                "create_posts",
                create_posts,
            )])
            .run(&db)
            .await
            .unwrap();
            Migrator::new(vec![Migration::new(
                "20261203000122",
                "unique_title",
                |schema| {
                    schema.add_unique_index("posts", &["title"]);
                },
            )])
            .run(&db)
            .await
            .unwrap();

            let row = || {
                let mut row = JsonMap::new();
                row.insert("title".to_string(), Json::from("same"));
                row.insert("created_at".to_string(), Json::from("2026-12-09"));
                row.insert("updated_at".to_string(), Json::from("2026-12-09"));
                row
            };
            db.adapter().insert("posts", row()).await.unwrap();
            assert!(db.adapter().insert("posts", row()).await.is_err());

            Migrator::new(vec![Migration::new(
                "20261203000123",
                "remove_unique_title",
                |schema| {
                    schema.remove_index("posts", &["title"]);
                },
            )])
            .run(&db)
            .await
            .unwrap();
            db.adapter().insert("posts", row()).await.unwrap();
        }
    }

    #[tokio::test]
    async fn removing_an_index_from_a_missing_table_names_it() {
        let db = Database::memory();
        let error = Migrator::new(vec![Migration::new(
            "20261203000161",
            "remove_from_missing",
            |schema| {
                schema.remove_index("missing", &["title"]);
            },
        )])
        .run(&db)
        .await
        .unwrap_err();
        assert!(error.message().contains("`missing`"), "{}", error.message());
    }
}
