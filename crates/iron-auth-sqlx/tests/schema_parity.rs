//! The hand-written SQL migrations must match the core schema exactly.
//!
//! The check reads every backend's SQL files, applies the two migrations in
//! order, and compares tables, columns, types, nullability, primary keys and
//! indexes with `iron_auth_core::SCHEMA`. A SQLite test also runs the real
//! migrator and reads the live catalogue back.

use std::collections::BTreeMap;

use iron_auth_core::{ColumnKind, SCHEMA};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Declared {
    BigInt,
    Integer,
    Text,
    Timestamp,
}

#[derive(Debug, Clone)]
struct ColumnDef {
    name: String,
    declared: Declared,
    nullable: bool,
    primary_key: bool,
}

#[derive(Debug, Clone, Default)]
struct TableDef {
    columns: Vec<ColumnDef>,
}

#[derive(Debug, Clone)]
struct IndexDef {
    table: String,
    columns: Vec<String>,
    unique: bool,
}

fn parse(sql: &str, backend: &str) -> BTreeMap<String, TableDef> {
    let mut tables: BTreeMap<String, TableDef> = BTreeMap::new();
    let mut indexes: BTreeMap<String, IndexDef> = BTreeMap::new();
    for statement in sql.split(';') {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        let upper = statement.to_ascii_uppercase();
        if upper.starts_with("CREATE TABLE ") {
            let rest = statement["CREATE TABLE ".len()..].trim();
            let (name, body) = rest.split_once('(').expect("create table has a body");
            let name = name.trim().to_string();
            let body = body.strip_suffix(')').expect("create table body closes");
            let mut table = TableDef::default();
            for definition in split_top_level(body) {
                let definition = definition.trim();
                if definition.is_empty() {
                    continue;
                }
                let (name, declared, nullable, primary_key) = parse_column(definition, backend);
                table.columns.push(ColumnDef {
                    name,
                    declared,
                    nullable,
                    primary_key,
                });
            }
            tables.insert(name, table);
        } else if upper.starts_with("CREATE UNIQUE INDEX ") || upper.starts_with("CREATE INDEX ") {
            let unique = upper.starts_with("CREATE UNIQUE INDEX ");
            let prefix = if unique {
                "CREATE UNIQUE INDEX "
            } else {
                "CREATE INDEX "
            };
            let rest = statement[prefix.len()..].trim();
            let (index_name, rest) = rest.split_once(" ON ").expect("index has ON");
            let index_name = index_name.trim().to_string();
            let (table, columns) = rest.split_once('(').expect("index has columns");
            let columns = columns
                .trim()
                .strip_suffix(')')
                .expect("index columns close")
                .split(',')
                .map(|column| column.trim().trim_matches('`').to_string())
                .collect();
            indexes.insert(
                index_name,
                IndexDef {
                    table: table.trim().to_string(),
                    columns,
                    unique,
                },
            );
        } else if upper.starts_with("ALTER TABLE ") {
            let rest = statement["ALTER TABLE ".len()..].trim();
            let (table, rest) = rest.split_once(' ').expect("alter table has action");
            let rest = rest.trim();
            let rest = rest
                .strip_prefix("ADD COLUMN ")
                .or_else(|| rest.strip_prefix("add column "))
                .unwrap_or_else(|| panic!("unexpected alter table statement: {statement}"));
            let (name, declared, nullable, primary_key) = parse_column(rest, backend);
            tables
                .get_mut(table.trim())
                .unwrap_or_else(|| panic!("alter table names a missing table: {table}"))
                .columns
                .push(ColumnDef {
                    name,
                    declared,
                    nullable,
                    primary_key,
                });
        } else {
            panic!("unexpected statement in {backend} migrations: {statement}");
        }
    }

    // Compare indexes right after building the table map.
    let expected_indexes: BTreeMap<(String, String), (&[&str], bool)> = SCHEMA
        .iter()
        .flat_map(|table| {
            table.indexes.iter().map(move |index| {
                (
                    (table.name.to_string(), index.name.to_string()),
                    (index.columns, index.unique),
                )
            })
        })
        .collect();
    let actual_indexes: BTreeMap<(String, String), (&[String], bool)> = indexes
        .iter()
        .map(|(name, index)| {
            (
                (index.table.clone(), name.clone()),
                (index.columns.as_slice(), index.unique),
            )
        })
        .collect();
    assert_eq!(
        actual_indexes.len(),
        expected_indexes.len(),
        "{backend} index count differs from the core schema"
    );
    for (key, (columns, unique)) in &expected_indexes {
        let (actual_columns, actual_unique) = actual_indexes
            .get(key)
            .unwrap_or_else(|| panic!("{backend} is missing index `{}` on `{}`", key.1, key.0));
        let expected_columns: Vec<String> =
            columns.iter().map(|column| (*column).to_string()).collect();
        assert_eq!(
            *actual_columns, expected_columns,
            "{backend} index `{}` columns differ",
            key.1
        );
        assert_eq!(
            actual_unique, unique,
            "{backend} index `{}` uniqueness differs",
            key.1
        );
    }
    for key in actual_indexes.keys() {
        assert!(
            expected_indexes.contains_key(key),
            "{backend} has an extra index `{}` on `{}`",
            key.1,
            key.0
        );
    }

    tables
}

fn split_top_level(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in body.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    parts
}

fn parse_column(definition: &str, backend: &str) -> (String, Declared, bool, bool) {
    let tokens: Vec<&str> = definition.split_whitespace().collect();
    assert!(
        tokens.len() >= 2,
        "column definition is too short: {definition}"
    );
    let name = tokens[0].trim_matches('`').to_string();
    let raw_type = tokens[1].to_ascii_uppercase();
    let base = raw_type
        .split('(')
        .next()
        .unwrap_or(raw_type.as_str())
        .to_string();
    let rest = tokens[2..].join(" ").to_ascii_uppercase();
    let primary_key = rest.contains("PRIMARY KEY");
    let nullable = !(rest.contains("NOT NULL") || primary_key);
    let length = raw_type
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .and_then(|length| length.parse::<usize>().ok());
    let declared = match backend {
        "sqlite" => match base.as_str() {
            "INTEGER" if primary_key => Declared::BigInt,
            "INTEGER" => Declared::Integer,
            "BIGINT" => Declared::BigInt,
            "DATETIME" => Declared::Timestamp,
            "TEXT" | "VARCHAR" => Declared::Text,
            other => panic!("unexpected sqlite type {other} for {name}"),
        },
        "postgres" => match base.as_str() {
            "BIGSERIAL" | "BIGINT" => Declared::BigInt,
            "INTEGER" => Declared::Integer,
            "TEXT" | "VARCHAR" => Declared::Text,
            other => panic!("unexpected postgres type {other} for {name}"),
        },
        "mysql" => match base.as_str() {
            "BIGINT" => Declared::BigInt,
            "INT" | "INTEGER" => Declared::Integer,
            "TEXT" => Declared::Text,
            "VARCHAR" if length == Some(32) => Declared::Timestamp,
            "VARCHAR" => Declared::Text,
            other => panic!("unexpected mysql type {other} for {name}"),
        },
        other => panic!("unknown backend {other}"),
    };
    (name, declared, nullable, primary_key)
}

fn kind_matches(backend: &str, expected: ColumnKind, declared: Declared) -> bool {
    match expected {
        ColumnKind::BigInt => declared == Declared::BigInt,
        ColumnKind::Integer => declared == Declared::Integer,
        ColumnKind::Text => matches!(declared, Declared::Text | Declared::Timestamp),
        ColumnKind::Timestamp => {
            if backend == "sqlite" {
                declared == Declared::Timestamp
            } else {
                matches!(declared, Declared::Text | Declared::Timestamp)
            }
        }
    }
}

fn check_backend(backend: &str, sql: &str) {
    let tables = parse(sql, backend);
    assert_eq!(
        tables.len(),
        SCHEMA.len(),
        "{backend} migration table count differs from the core schema"
    );
    for expected in SCHEMA {
        let table = tables
            .get(expected.name)
            .unwrap_or_else(|| panic!("{backend} migration is missing table `{}`", expected.name));
        assert_eq!(
            table.columns.len(),
            expected.columns.len(),
            "{backend} column count differs for `{}`",
            expected.name
        );
        for (actual, expected) in table.columns.iter().zip(expected.columns) {
            assert_eq!(
                actual.name, expected.name,
                "{backend} column order differs in `{}`",
                expected.name
            );
            assert!(
                kind_matches(backend, expected.kind, actual.declared),
                "{backend} type differs for `{}.{}`: declared {:?}, expected {:?}",
                expected.name,
                expected.name,
                actual.declared,
                expected.kind
            );
            assert_eq!(
                actual.nullable, expected.nullable,
                "{backend} nullability differs for `{}.{}`",
                expected.name, expected.name
            );
            assert_eq!(
                actual.primary_key, expected.primary_key,
                "{backend} primary key differs for `{}.{}`",
                expected.name, expected.name
            );
        }
    }
}

const SQLITE_SQL: &str = concat!(
    include_str!("../migrations/sqlite/0001_auth.sql"),
    "\n",
    include_str!("../migrations/sqlite/0002_totp_step.sql")
);
const POSTGRES_SQL: &str = concat!(
    include_str!("../migrations/postgres/0001_auth.sql"),
    "\n",
    include_str!("../migrations/postgres/0002_totp_step.sql")
);
const MYSQL_SQL: &str = concat!(
    include_str!("../migrations/mysql/0001_auth.sql"),
    "\n",
    include_str!("../migrations/mysql/0002_totp_step.sql")
);

#[test]
fn every_backend_sql_matches_the_core_schema() {
    check_backend("sqlite", SQLITE_SQL);
    check_backend("postgres", POSTGRES_SQL);
    check_backend("mysql", MYSQL_SQL);
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn sqlite_migrator_creates_the_core_schema() {
    use iron_auth_core::table;
    use sqlx::sqlite::SqlitePoolOptions;
    use sqlx::Row;

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    iron_auth_sqlx::sqlite::MIGRATOR.run(&pool).await.unwrap();

    let rows = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut actual_tables: Vec<String> = rows
        .into_iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    let mut expected_tables: Vec<String> =
        SCHEMA.iter().map(|table| table.name.to_string()).collect();
    actual_tables.sort();
    expected_tables.sort();
    assert_eq!(actual_tables, expected_tables);

    for expected in SCHEMA {
        let columns = sqlx::query(sqlx::AssertSqlSafe(format!(
            "PRAGMA table_info({})",
            expected.name
        )))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            columns.len(),
            expected.columns.len(),
            "column count differs for `{}`",
            expected.name
        );
        for (row, expected_column) in columns.iter().zip(expected.columns) {
            let name: String = row.get("name");
            let declared_type: String = row.get("type");
            let not_null: i64 = row.get("notnull");
            let primary_key: i64 = row.get("pk");
            assert_eq!(name, expected_column.name);
            assert_eq!(
                (not_null != 0) || (primary_key != 0),
                !expected_column.nullable,
                "nullability differs for `{}.{}`",
                expected.name,
                expected_column.name
            );
            assert_eq!(
                primary_key != 0,
                expected_column.primary_key,
                "primary key differs for `{}.{}`",
                expected.name,
                expected_column.name
            );
            let upper = declared_type.to_ascii_uppercase();
            let matches = match expected_column.kind {
                ColumnKind::BigInt => upper == "BIGINT" || (upper == "INTEGER" && primary_key != 0),
                ColumnKind::Integer => upper == "INTEGER",
                ColumnKind::Text => upper.starts_with("VARCHAR") || upper == "TEXT",
                ColumnKind::Timestamp => upper == "DATETIME",
            };
            assert!(
                matches,
                "type differs for `{}.{}`: {declared_type}",
                expected.name, expected_column.name
            );
        }

        let index_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "PRAGMA index_list({})",
            expected.name
        )))
        .fetch_all(&pool)
        .await
        .unwrap();
        let mut actual_indexes: BTreeMap<String, (bool, Vec<String>)> = BTreeMap::new();
        for row in index_rows {
            let name: String = row.get("name");
            if name.starts_with("sqlite_autoindex_") {
                continue;
            }
            let unique: i64 = row.get("unique");
            let info = sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA index_info({name})")))
                .fetch_all(&pool)
                .await
                .unwrap();
            let columns: Vec<String> = info
                .into_iter()
                .map(|row| row.get::<String, _>("name"))
                .collect();
            actual_indexes.insert(name, (unique != 0, columns));
        }
        assert_eq!(
            actual_indexes.len(),
            expected.indexes.len(),
            "index count differs for `{}`",
            expected.name
        );
        for expected_index in expected.indexes {
            let (unique, columns) = actual_indexes.get(expected_index.name).unwrap_or_else(|| {
                panic!(
                    "missing index `{}` on `{}`",
                    expected_index.name, expected.name
                )
            });
            let expected_columns: Vec<String> = expected_index
                .columns
                .iter()
                .map(|column| (*column).to_string())
                .collect();
            assert_eq!(*columns, expected_columns);
            assert_eq!(*unique, expected_index.unique);
        }
        assert!(table(expected.name).is_some());
    }
}
