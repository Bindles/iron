#![cfg(feature = "auth")]

//! Proves that the neutral schema in `iron-auth-core` is exactly the schema the
//! iron auth migrations create. The core cannot depend on iron, so this check
//! lives here, outside the core's unit tests.

use std::collections::BTreeMap;

use iron::orm::migrations::SchemaOp;
use iron::orm::{ColumnType, Schema};
use iron_auth_core::{ColumnKind, SCHEMA};

fn kind(kind: ColumnKind) -> ColumnType {
    match kind {
        ColumnKind::BigInt => ColumnType::BigInt,
        ColumnKind::Integer => ColumnType::Integer,
        ColumnKind::Text => ColumnType::Text,
        ColumnKind::Timestamp => ColumnType::Timestamp,
    }
}

#[test]
fn the_core_schema_is_the_iron_auth_migration() {
    let mut tables = BTreeMap::new();
    let mut indexes = BTreeMap::new();

    for migration in iron::auth::migrations() {
        let mut schema = Schema::new();
        (migration.run)(&mut schema);
        for operation in schema.operations() {
            match operation {
                SchemaOp::CreateTable(table) => {
                    tables.insert(table.name.clone(), table.clone());
                }
                SchemaOp::AddIndex { table, index } => {
                    indexes.insert(
                        (table.clone(), index.name.clone()),
                        (index.columns.clone(), index.unique),
                    );
                }
                SchemaOp::AddColumn { table, column } => {
                    tables
                        .get_mut(table.as_str())
                        .unwrap_or_else(|| panic!("add column to missing table `{table}`"))
                        .columns
                        .push(column.clone());
                }
                other => panic!(
                    "auth migration `{}` contains an unexpected operation: {other:?}",
                    migration.name
                ),
            }
        }
    }

    assert_eq!(
        tables.len(),
        SCHEMA.len(),
        "the migrations and the core define a different number of auth tables"
    );

    for table in SCHEMA {
        let iron_table = tables
            .get(table.name)
            .unwrap_or_else(|| panic!("core table `{}` is missing from iron", table.name));
        assert_eq!(
            iron_table.columns.len(),
            table.columns.len(),
            "column count differs for `{}`",
            table.name
        );
        for (core_column, iron_column) in table.columns.iter().zip(&iron_table.columns) {
            assert_eq!(
                core_column.name, iron_column.name,
                "column order differs in `{}`",
                table.name
            );
            assert_eq!(
                kind(core_column.kind),
                iron_column.kind,
                "type differs for `{}.{}`",
                table.name,
                core_column.name
            );
            assert_eq!(
                core_column.nullable, iron_column.nullable,
                "nullability differs for `{}.{}`",
                table.name, core_column.name
            );
            assert_eq!(
                core_column.primary_key, iron_column.primary_key,
                "primary key differs for `{}.{}`",
                table.name, core_column.name
            );
        }

        for core_index in table.indexes {
            let key = (table.name.to_string(), core_index.name.to_string());
            let (iron_columns, iron_unique) = indexes.remove(&key).unwrap_or_else(|| {
                panic!(
                    "core index `{}` on `{}` is missing from iron",
                    core_index.name, table.name
                )
            });
            let core_columns: Vec<String> = core_index
                .columns
                .iter()
                .map(|column| (*column).to_string())
                .collect();
            assert_eq!(
                core_columns, iron_columns,
                "index columns differ for `{}`",
                core_index.name
            );
            assert_eq!(
                core_index.unique, iron_unique,
                "uniqueness differs for `{}`",
                core_index.name
            );
        }
    }

    assert!(
        indexes.is_empty(),
        "iron has auth indexes the core does not: {:?}",
        indexes.keys().collect::<Vec<_>>()
    );
}
