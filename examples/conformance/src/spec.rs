//! Typed view of the fixture contract in `conformance/fixture/spec.json`.
//!
//! The fixture compiles the spec into the binary and reads tables, seed rows,
//! models, associations and validation rules from it. That keeps the host
//! implementation tied to fixture spec v11 rather than a second hand-copied
//! description.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

const SPEC_JSON: &str = include_str!("../../../conformance/fixture/spec.json");

/// The parsed fixture spec shared by every fixture instance.
pub fn spec() -> &'static FixtureSpec {
    static SPEC: OnceLock<FixtureSpec> = OnceLock::new();
    SPEC.get_or_init(|| {
        serde_json::from_str(SPEC_JSON).expect("conformance/fixture/spec.json is valid JSON")
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct FixtureSpec {
    pub fixture_spec: u32,
    pub protocol_version: u32,
    pub seed: u64,
    pub handshake: HandshakeSpec,
    pub clock: ClockSpec,
    pub auth: AuthSpec,
    pub tables: Vec<TableSpec>,
    pub models: BTreeMap<String, ModelSpec>,
    pub default_seed: SeedSpec,
    #[serde(default)]
    pub validations: BTreeMap<String, Vec<RuleSpec>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandshakeSpec {
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClockSpec {
    pub starts_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthSpec {
    pub maximum_attempts: u32,
    pub throttle_attempts: u32,
    pub trust_proxy_headers: bool,
    pub confirmable: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TableSpec {
    pub name: String,
    pub primary_key: Vec<String>,
    pub columns: Vec<ColumnSpec>,
    #[serde(default)]
    pub indexes: Vec<IndexSpec>,
}

impl TableSpec {
    pub fn column(&self, name: &str) -> Option<&ColumnSpec> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// True when the table has a single integer auto-increment primary key.
    pub fn auto_increment_column(&self) -> Option<&ColumnSpec> {
        let [only] = self.primary_key.as_slice() else {
            return None;
        };
        let column = self.column(only)?;
        column.auto_increment.then_some(column)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ColumnSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub nullable: bool,
    #[serde(default)]
    pub auto_increment: bool,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub references: Option<ReferenceSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReferenceSpec {
    pub table: String,
    pub column: String,
    #[serde(default)]
    pub on_delete: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IndexSpec {
    pub name: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub unique: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelSpec {
    pub table: String,
    pub primary_key: String,
    #[serde(default)]
    pub associations: BTreeMap<String, AssociationSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssociationSpec {
    pub kind: String,
    pub table: String,
    pub foreign_key: String,
    #[serde(default)]
    pub join_table: Option<String>,
    #[serde(default)]
    pub other_key: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SeedSpec {
    pub clock_at: String,
    pub rows: BTreeMap<String, Vec<Value>>,
    pub next_ids: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleSpec {
    pub field: String,
    pub rule: String,
    pub message: String,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub scope: Vec<String>,
    #[serde(default, rename = "on")]
    pub on: Vec<String>,
}
