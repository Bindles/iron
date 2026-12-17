//! Schema 1 case parsing, validation, loading and canonical hashing.
//!
//! The format is defined in CONFORMANCE.md section 4. Validation rejects
//! unknown fields at each schema level, except fields whose name starts with
//! `x-`, which are ignored as extensions.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Case format version written by this crate.
pub const CASE_SCHEMA_VERSION: u32 = 1;

/// Fixture spec version the runner expects. Defined in
/// `conformance/fixture/spec.json` (fixture spec v4). A host handshake with a
/// different value is a setup error.
pub const FIXTURE_SPEC_VERSION: u32 = 4;

/// Test clock start for cases that do not set `clock.at`.
pub const DEFAULT_CLOCK: &str = "2026-01-01T00:00:00Z";

/// Case levels from CONFORMANCE.md section 4.9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Core,
    Extended,
    Quarantine,
}

impl Level {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "core" => Some(Self::Core),
            "extended" => Some(Self::Extended),
            "quarantine" => Some(Self::Quarantine),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Extended => "extended",
            Self::Quarantine => "quarantine",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Model operations from CONFORMANCE.md section 4.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelOp {
    Find,
    All,
    Count,
    Association,
    Save,
    Update,
    Destroy,
    Sql,
}

impl ModelOp {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "find" => Some(Self::Find),
            "all" => Some(Self::All),
            "count" => Some(Self::Count),
            "association" => Some(Self::Association),
            "save" => Some(Self::Save),
            "update" => Some(Self::Update),
            "destroy" => Some(Self::Destroy),
            "sql" => Some(Self::Sql),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Find => "find",
            Self::All => "all",
            Self::Count => "count",
            Self::Association => "association",
            Self::Save => "save",
            Self::Update => "update",
            Self::Destroy => "destroy",
            Self::Sql => "sql",
        }
    }
}

impl fmt::Display for ModelOp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One parsed case file.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub schema: u32,
    pub id: String,
    pub feature: String,
    pub level: Level,
    pub source: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    pub fixture: String,
    pub clock: Option<Clock>,
    pub given: Option<Given>,
    pub steps: Vec<Step>,
    raw: Value,
}

impl Case {
    /// The original parsed JSON document, including `x-` extensions.
    pub fn raw(&self) -> &Value {
        &self.raw
    }

    /// The canonical SHA-256 hash of this case.
    pub fn hash(&self) -> String {
        hash_case(self)
    }

    /// The clock start for this case, or `2026-01-01T00:00:00Z`.
    pub fn clock_at(&self) -> &str {
        self.clock
            .as_ref()
            .and_then(|clock| clock.at.as_deref())
            .unwrap_or(DEFAULT_CLOCK)
    }
}

/// An optional `clock` object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clock {
    pub at: Option<String>,
}

/// Setup rows from `given`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Given {
    /// Tables cleared before `records` are applied.
    pub replace: Vec<String>,
    /// Rows added after the default fixture seed.
    pub records: BTreeMap<String, Vec<Value>>,
}

/// One case step.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub when: When,
    pub then: Then,
    pub capture: BTreeMap<String, CaptureSpec>,
    pub advance: Option<u64>,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Http(HttpWhen),
    Model(ModelWhen),
}

impl When {
    /// The `when.kind` value.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Http(_) => "http",
            Self::Model(_) => "model",
        }
    }

    /// Whether `rows` on this step must compare in order.
    pub fn rows_are_ordered(&self) -> bool {
        match self {
            Self::Model(model) => {
                model.order.is_some() && matches!(model.op, ModelOp::All | ModelOp::Association)
            }
            Self::Http(_) => false,
        }
    }
}

/// An `http` step request.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpWhen {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub form: BTreeMap<String, String>,
    pub json: Option<Value>,
    pub body: Option<String>,
    pub cookies: Option<String>,
}

/// A `model` step request. Fields that do not apply to `op` are absent.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelWhen {
    pub op: ModelOp,
    pub model: Option<String>,
    pub id: Option<Value>,
    pub name: Option<String>,
    pub attributes: Option<Map<String, Value>>,
    pub r#where: Option<Where>,
    pub order: Option<Value>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub statement: Option<String>,
    pub binds: Option<Vec<Value>>,
}

/// A `where` tree from CONFORMANCE.md section 4.3.
#[derive(Debug, Clone, PartialEq)]
pub enum Where {
    Field { name: String, value: Value },
    And(Vec<Where>),
    Or(Vec<Where>),
    Not(Box<Where>),
}

/// The `then` assertions of a step.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Then {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<ThenBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audit: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flags: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookies: Option<Value>,
}

/// Body assertions inside `then`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThenBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_contains: Option<Vec<String>>,
}

/// One capture rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureSpec {
    /// Dotted path into the step's actual result, such as `mail.0.body`.
    pub from: String,
    /// Regular expression with exactly one capture group.
    pub match_pattern: String,
}

/// A case validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseError {
    message: String,
}

impl CaseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CaseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CaseError {}

/// A loader error, with the file path when it came from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub file: Option<String>,
    pub message: String,
}

impl LoadError {
    fn new(file: Option<String>, message: impl Into<String>) -> Self {
        Self {
            file,
            message: message.into(),
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.file {
            Some(file) => write!(formatter, "{file}: {}", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

impl std::error::Error for LoadError {}

/// Parse and validate one case JSON document.
pub fn parse_case(value: Value) -> Result<Case, CaseError> {
    let object = expect_object(&value, "case")?;
    check_unknown(
        object,
        &[
            "schema", "id", "feature", "level", "source", "notes", "tags", "fixture", "clock",
            "given", "steps",
        ],
        "case",
    )?;

    let schema_number = require(object, "schema", "case")?
        .as_u64()
        .ok_or_else(|| CaseError::new("case.schema: must be the integer 1"))?;
    if schema_number != u64::from(CASE_SCHEMA_VERSION) {
        return Err(CaseError::new(format!(
            "case.schema: unsupported schema {schema_number} (expected {CASE_SCHEMA_VERSION})"
        )));
    }

    let id = require_string(object, "id", "case")?;
    if !valid_case_id(&id) {
        return Err(CaseError::new(format!(
            "case.id: `{id}` must be a dotted feature.case_name using letters, digits, `_`, `-` or `.`"
        )));
    }
    let feature = require_string(object, "feature", "case")?;
    if feature.trim().is_empty() {
        return Err(CaseError::new("case.feature: must not be empty"));
    }
    let level_text = require_string(object, "level", "case")?;
    let level = Level::parse(&level_text).ok_or_else(|| {
        CaseError::new(format!(
            "case.level: unknown level `{level_text}` (expected core, extended or quarantine)"
        ))
    })?;

    let source = optional_string(object, "source", "case")?;
    let notes = optional_string(object, "notes", "case")?;
    let tags = parse_tags(object.get("tags"))?;
    let fixture =
        optional_string(object, "fixture", "case")?.unwrap_or_else(|| "default".to_string());
    if fixture.trim().is_empty() {
        return Err(CaseError::new("case.fixture: must not be empty"));
    }

    let clock = match object.get("clock") {
        Some(value) => Some(parse_clock(value, "case.clock")?),
        None => None,
    };
    let given = match object.get("given") {
        Some(value) => Some(parse_given(value, "case.given")?),
        None => None,
    };

    let steps_value = require(object, "steps", "case")?;
    let steps_array = steps_value
        .as_array()
        .ok_or_else(|| CaseError::new("case.steps: must be an array"))?;
    if steps_array.is_empty() {
        return Err(CaseError::new("case.steps: must have at least one step"));
    }
    let mut steps = Vec::with_capacity(steps_array.len());
    for (index, step_value) in steps_array.iter().enumerate() {
        steps.push(parse_step(
            step_value,
            &format!("case.steps[{index}]"),
            level,
            notes.as_deref(),
        )?);
    }

    Ok(Case {
        schema: CASE_SCHEMA_VERSION,
        id,
        feature,
        level,
        source,
        notes,
        tags,
        fixture,
        clock,
        given,
        steps,
        raw: value,
    })
}

/// Load every `.json` case file below `directory`, in sorted path order.
pub fn load_cases_dir(directory: &Path) -> Result<Vec<Case>, LoadError> {
    let metadata = fs::metadata(directory).map_err(|error| {
        LoadError::new(
            None,
            format!(
                "cannot read cases directory `{}`: {error}",
                directory.display()
            ),
        )
    })?;
    if !metadata.is_dir() {
        return Err(LoadError::new(
            None,
            format!("cases path `{}` is not a directory", directory.display()),
        ));
    }
    let mut files = Vec::new();
    collect_json_files(directory, &mut files)?;
    files.sort();

    let mut cases = Vec::new();
    let mut seen = HashSet::new();
    for path in files {
        let display = path.display().to_string();
        let text = fs::read_to_string(&path).map_err(|error| {
            LoadError::new(Some(display.clone()), format!("read failed: {error}"))
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            LoadError::new(Some(display.clone()), format!("invalid JSON: {error}"))
        })?;
        let case = parse_case(value)
            .map_err(|error| LoadError::new(Some(display.clone()), error.message))?;
        if !seen.insert(case.id.clone()) {
            return Err(LoadError::new(
                Some(display),
                format!("duplicate case id `{}`", case.id),
            ));
        }
        cases.push(case);
    }
    Ok(cases)
}

fn collect_json_files(directory: &Path, output: &mut Vec<PathBuf>) -> Result<(), LoadError> {
    let entries = fs::read_dir(directory).map_err(|error| {
        LoadError::new(
            Some(directory.display().to_string()),
            format!("read directory failed: {error}"),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            LoadError::new(
                Some(directory.display().to_string()),
                format!("read directory failed: {error}"),
            )
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            LoadError::new(
                Some(path.display().to_string()),
                format!("read file type failed: {error}"),
            )
        })?;
        if file_type.is_dir() {
            collect_json_files(&path, output)?;
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("json") {
            output.push(path);
        }
    }
    Ok(())
}

/// Load cases from already-parsed JSON values and reject duplicate ids.
pub fn load_cases_from_values<I>(values: I) -> Result<Vec<Case>, LoadError>
where
    I: IntoIterator<Item = Value>,
{
    let mut cases = Vec::new();
    let mut seen = HashSet::new();
    for (index, value) in values.into_iter().enumerate() {
        let case = parse_case(value).map_err(|error| {
            LoadError::new(None, format!("case #{}: {}", index + 1, error.message))
        })?;
        if !seen.insert(case.id.clone()) {
            return Err(LoadError::new(
                None,
                format!("duplicate case id `{}`", case.id),
            ));
        }
        cases.push(case);
    }
    Ok(cases)
}

/// The canonical JSON text of a value: compact, with sorted object keys.
pub fn canonical_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

/// SHA-256 of the canonical JSON of one case.
pub fn hash_case(case: &Case) -> String {
    sha256_hex(canonical_json(case.raw()).as_bytes())
}

/// SHA-256 of all cases sorted by case id.
pub fn hash_cases(cases: &[Case]) -> String {
    let mut sorted: Vec<&Case> = cases.iter().collect();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    let documents: Vec<&Value> = sorted.iter().map(|case| case.raw()).collect();
    let canonical = serde_json::to_string(&documents).unwrap_or_else(|_| "null".to_string());
    sha256_hex(canonical.as_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn parse_step(
    value: &Value,
    context: &str,
    level: Level,
    notes: Option<&str>,
) -> Result<Step, CaseError> {
    let object = expect_object(value, context)?;
    check_unknown(object, &["when", "then", "capture", "advance"], context)?;
    let when_value = require(object, "when", context)?;
    let then_value = require(object, "then", context)?;
    let when = parse_when(when_value, &format!("{context}.when"), level, notes)?;
    let then = parse_then(then_value, &format!("{context}.then"))?;
    let capture = match object.get("capture") {
        Some(value) => parse_capture(value, &format!("{context}.capture"))?,
        None => BTreeMap::new(),
    };
    let advance = match object.get("advance") {
        None => None,
        Some(value) => Some(value.as_u64().ok_or_else(|| {
            CaseError::new(format!(
                "{context}.advance: must be a non-negative integer number of seconds"
            ))
        })?),
    };
    Ok(Step {
        when,
        then,
        capture,
        advance,
    })
}

fn parse_when(
    value: &Value,
    context: &str,
    level: Level,
    notes: Option<&str>,
) -> Result<When, CaseError> {
    let object = expect_object(value, context)?;
    let kind = require_string(object, "kind", context)?;
    match kind.as_str() {
        "http" => parse_http_when(object, context).map(When::Http),
        "model" => parse_model_when(object, context, level, notes).map(When::Model),
        other => Err(CaseError::new(format!(
            "{context}.kind: unknown kind `{other}` (expected `http` or `model`)"
        ))),
    }
}

fn parse_http_when(object: &Map<String, Value>, context: &str) -> Result<HttpWhen, CaseError> {
    check_unknown(
        object,
        &[
            "kind", "method", "path", "headers", "form", "json", "body", "cookies",
        ],
        context,
    )?;
    let method = require_string(object, "method", context)?;
    if method.is_empty() || method.chars().any(char::is_whitespace) {
        return Err(CaseError::new(format!(
            "{context}.method: must be a non-empty HTTP method"
        )));
    }
    let path = require_string(object, "path", context)?;
    if !path.starts_with('/') {
        return Err(CaseError::new(format!(
            "{context}.path: must start with `/`"
        )));
    }
    let headers = match object.get("headers") {
        Some(value) => parse_string_map(value, &format!("{context}.headers"), false)?,
        None => BTreeMap::new(),
    };
    let form = match object.get("form") {
        Some(value) => parse_string_map(value, &format!("{context}.form"), true)?,
        None => BTreeMap::new(),
    };
    let json = object.get("json").cloned();
    let body = optional_string(object, "body", context)?;
    let cookies = optional_string(object, "cookies", context)?;
    Ok(HttpWhen {
        method,
        path,
        headers,
        form,
        json,
        body,
        cookies,
    })
}

fn parse_model_when(
    object: &Map<String, Value>,
    context: &str,
    level: Level,
    notes: Option<&str>,
) -> Result<ModelWhen, CaseError> {
    let op_text = require_string(object, "op", context)?;
    let op = ModelOp::parse(&op_text)
        .ok_or_else(|| CaseError::new(format!("{context}.op: unknown model op `{op_text}`")))?;
    let allowed: &[&str] = match op {
        ModelOp::Find => &["kind", "op", "model", "id"],
        ModelOp::All => &["kind", "op", "model", "where", "order", "limit", "offset"],
        ModelOp::Count => &["kind", "op", "model", "where"],
        ModelOp::Association => &["kind", "op", "model", "id", "name", "where", "order"],
        ModelOp::Save => &["kind", "op", "model", "attributes"],
        ModelOp::Update => &["kind", "op", "model", "id", "attributes"],
        ModelOp::Destroy => &["kind", "op", "model", "id"],
        ModelOp::Sql => &["kind", "op", "statement", "binds"],
    };
    check_unknown(object, allowed, context)?;

    if op == ModelOp::Sql {
        if level != Level::Extended {
            return Err(CaseError::new(format!(
                "{context}: `sql` steps are allowed only at extended level"
            )));
        }
        let has_note = notes.is_some_and(|note| !note.trim().is_empty());
        if !has_note {
            return Err(CaseError::new(format!(
                "{context}: a `sql` step needs a case `notes` entry explaining why the contract cannot express the operation"
            )));
        }
    }

    let mut out = empty_model(op);
    if op != ModelOp::Sql {
        out.model = Some(require_string(object, "model", context)?);
        if out
            .model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            return Err(CaseError::new(format!(
                "{context}.model: must not be empty"
            )));
        }
    }

    match op {
        ModelOp::Find | ModelOp::Destroy => {
            out.id = Some(parse_model_id(
                require(object, "id", context)?,
                &format!("{context}.id"),
            )?);
        }
        ModelOp::All => {
            out.r#where = parse_optional_where(object, context)?;
            out.order = parse_optional_order(object, context)?;
            out.limit = parse_optional_u64(object, "limit", context)?;
            out.offset = parse_optional_u64(object, "offset", context)?;
        }
        ModelOp::Count => {
            out.r#where = parse_optional_where(object, context)?;
        }
        ModelOp::Association => {
            out.id = Some(parse_model_id(
                require(object, "id", context)?,
                &format!("{context}.id"),
            )?);
            let name = require_string(object, "name", context)?;
            if name.trim().is_empty() {
                return Err(CaseError::new(format!("{context}.name: must not be empty")));
            }
            out.name = Some(name);
            out.r#where = parse_optional_where(object, context)?;
            out.order = parse_optional_order(object, context)?;
        }
        ModelOp::Save => {
            let attributes = require(object, "attributes", context)?;
            let map = attributes.as_object().ok_or_else(|| {
                CaseError::new(format!("{context}.attributes: must be an object"))
            })?;
            out.attributes = Some(map.clone());
        }
        ModelOp::Update => {
            out.id = Some(parse_model_id(
                require(object, "id", context)?,
                &format!("{context}.id"),
            )?);
            let attributes = require(object, "attributes", context)?;
            let map = attributes.as_object().ok_or_else(|| {
                CaseError::new(format!("{context}.attributes: must be an object"))
            })?;
            out.attributes = Some(map.clone());
        }
        ModelOp::Sql => {
            let statement = require_string(object, "statement", context)?;
            if statement.trim().is_empty() {
                return Err(CaseError::new(format!(
                    "{context}.statement: must not be empty"
                )));
            }
            out.statement = Some(statement);
            out.binds = match object.get("binds") {
                None => None,
                Some(value) => Some(
                    value
                        .as_array()
                        .ok_or_else(|| {
                            CaseError::new(format!("{context}.binds: must be an array"))
                        })?
                        .clone(),
                ),
            };
        }
    }
    Ok(out)
}

fn empty_model(op: ModelOp) -> ModelWhen {
    ModelWhen {
        op,
        model: None,
        id: None,
        name: None,
        attributes: None,
        r#where: None,
        order: None,
        limit: None,
        offset: None,
        statement: None,
        binds: None,
    }
}

fn parse_model_id(value: &Value, context: &str) -> Result<Value, CaseError> {
    match value {
        Value::String(text) if !text.is_empty() => Ok(value.clone()),
        Value::Number(number) if number.is_i64() || number.is_u64() => Ok(value.clone()),
        _ => Err(CaseError::new(format!(
            "{context}: must be a non-empty string or an integer"
        ))),
    }
}

fn parse_optional_where(
    object: &Map<String, Value>,
    context: &str,
) -> Result<Option<Where>, CaseError> {
    match object.get("where") {
        None => Ok(None),
        Some(value) => parse_where(value, &format!("{context}.where")).map(Some),
    }
}

fn parse_where(value: &Value, context: &str) -> Result<Where, CaseError> {
    let object = expect_object(value, context)?;
    if object.is_empty() {
        return Err(CaseError::new(format!(
            "{context}: where object must have one key"
        )));
    }
    if object.len() != 1 {
        return Err(CaseError::new(format!(
            "{context}: where object must have exactly one key (use `and` or `or` for more)"
        )));
    }
    let (key, value) = object
        .iter()
        .next()
        .ok_or_else(|| CaseError::new(format!("{context}: where object must have one key")))?;
    match key.as_str() {
        "and" | "or" => {
            let items = value
                .as_array()
                .filter(|items| !items.is_empty())
                .ok_or_else(|| {
                    CaseError::new(format!(
                        "{context}.{key}: must be a non-empty array of where objects"
                    ))
                })?;
            let mut parsed = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                parsed.push(parse_where(item, &format!("{context}.{key}[{index}]"))?);
            }
            if key == "and" {
                Ok(Where::And(parsed))
            } else {
                Ok(Where::Or(parsed))
            }
        }
        "not" => Ok(Where::Not(Box::new(parse_where(
            value,
            &format!("{context}.not"),
        )?))),
        field => {
            if field.is_empty() {
                return Err(CaseError::new(format!(
                    "{context}: where field name must not be empty"
                )));
            }
            if value.is_object() {
                return Err(CaseError::new(format!(
                    "{context}.{field}: equality value must not be an object"
                )));
            }
            Ok(Where::Field {
                name: field.to_string(),
                value: value.clone(),
            })
        }
    }
}

fn parse_optional_order(
    object: &Map<String, Value>,
    context: &str,
) -> Result<Option<Value>, CaseError> {
    let Some(value) = object.get("order") else {
        return Ok(None);
    };
    let context = format!("{context}.order");
    match value {
        Value::String(text) if !text.trim().is_empty() => Ok(Some(value.clone())),
        Value::Array(items)
            if !items.is_empty()
                && items
                    .iter()
                    .all(|item| item.as_str().is_some_and(|text| !text.trim().is_empty())) =>
        {
            Ok(Some(value.clone()))
        }
        _ => Err(CaseError::new(format!(
            "{context}: must be a non-empty field name or an array of field names"
        ))),
    }
}

fn parse_optional_u64(
    object: &Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Option<u64>, CaseError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            CaseError::new(format!("{context}.{key}: must be a non-negative integer"))
        }),
    }
}

fn parse_then(value: &Value, context: &str) -> Result<Then, CaseError> {
    let object = expect_object(value, context)?;
    check_unknown(
        object,
        &[
            "status", "headers", "body", "rows", "row", "count", "errors", "mail", "jobs", "trace",
            "audit", "flags", "cookies",
        ],
        context,
    )?;
    let mut then = Then {
        status: None,
        headers: None,
        body: None,
        rows: None,
        row: None,
        count: None,
        errors: None,
        mail: None,
        jobs: None,
        trace: None,
        audit: None,
        flags: None,
        cookies: None,
    };
    let mut assertions = 0usize;

    if let Some(value) = object.get("status") {
        let status = value.as_u64().ok_or_else(|| {
            CaseError::new(format!("{context}.status: must be an integer HTTP status"))
        })?;
        if !(100..=599).contains(&status) {
            return Err(CaseError::new(format!(
                "{context}.status: {status} is not an HTTP status"
            )));
        }
        then.status = Some(status as u16);
        assertions += 1;
    }
    if let Some(value) = object.get("headers") {
        then.headers = Some(parse_string_map(
            value,
            &format!("{context}.headers"),
            false,
        )?);
        assertions += 1;
    }
    if let Some(value) = object.get("body") {
        then.body = Some(parse_then_body(value, &format!("{context}.body"))?);
        assertions += 1;
    }
    if let Some(value) = object.get("rows") {
        let rows = value
            .as_array()
            .ok_or_else(|| CaseError::new(format!("{context}.rows: must be an array")))?;
        then.rows = Some(rows.clone());
        assertions += 1;
    }
    if let Some(value) = object.get("row") {
        then.row = Some(value.clone());
        assertions += 1;
    }
    if let Some(value) = object.get("count") {
        let count = value.as_i64().filter(|count| *count >= 0).ok_or_else(|| {
            CaseError::new(format!("{context}.count: must be a non-negative integer"))
        })?;
        then.count = Some(count);
        assertions += 1;
    }
    for key in [
        "errors", "mail", "jobs", "trace", "audit", "flags", "cookies",
    ] {
        if let Some(value) = object.get(key) {
            let expected = match key {
                "mail" | "trace" | "audit" | "flags" => "an array",
                "errors" | "jobs" | "cookies" => "an object",
                _ => "a value",
            };
            let shape_ok = match key {
                "mail" | "trace" | "audit" | "flags" => value.is_array(),
                "errors" | "jobs" | "cookies" => value.is_object(),
                _ => true,
            };
            if !shape_ok {
                return Err(CaseError::new(format!(
                    "{context}.{key}: must be {expected}"
                )));
            }
            match key {
                "errors" => then.errors = Some(value.clone()),
                "mail" => then.mail = Some(value.clone()),
                "jobs" => then.jobs = Some(value.clone()),
                "trace" => then.trace = Some(value.clone()),
                "audit" => then.audit = Some(value.clone()),
                "flags" => then.flags = Some(value.clone()),
                "cookies" => then.cookies = Some(value.clone()),
                _ => {}
            }
            assertions += 1;
        }
    }

    if assertions == 0 {
        return Err(CaseError::new(format!(
            "{context}: at least one expected result is required"
        )));
    }
    Ok(then)
}

fn parse_then_body(value: &Value, context: &str) -> Result<ThenBody, CaseError> {
    let object = expect_object(value, context)?;
    check_unknown(
        object,
        &["json", "text", "contains", "html", "not_contains"],
        context,
    )?;
    let json = object.get("json").cloned();
    let text = optional_string(object, "text", context)?;
    let contains = optional_string(object, "contains", context)?;
    let html = optional_string(object, "html", context)?;
    let not_contains = match object.get("not_contains") {
        None => None,
        Some(value) => {
            let items = value
                .as_array()
                .filter(|items| !items.is_empty())
                .ok_or_else(|| {
                    CaseError::new(format!(
                        "{context}.not_contains: must be a non-empty array of strings"
                    ))
                })?;
            let mut needles = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                let needle = item
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| {
                        CaseError::new(format!(
                            "{context}.not_contains[{index}]: must be a non-empty string"
                        ))
                    })?;
                needles.push(needle.to_string());
            }
            Some(needles)
        }
    };
    if json.is_none()
        && text.is_none()
        && contains.is_none()
        && html.is_none()
        && not_contains.is_none()
    {
        return Err(CaseError::new(format!(
            "{context}: at least one of json, text, contains, html or not_contains is required"
        )));
    }
    Ok(ThenBody {
        json,
        text,
        contains,
        html,
        not_contains,
    })
}

fn parse_capture(value: &Value, context: &str) -> Result<BTreeMap<String, CaptureSpec>, CaseError> {
    let object = expect_object(value, context)?;
    if object.is_empty() {
        return Err(CaseError::new(format!(
            "{context}: must have at least one capture"
        )));
    }
    let mut captures = BTreeMap::new();
    for (name, spec_value) in object {
        if !valid_capture_name(name) {
            return Err(CaseError::new(format!(
                "{context}: invalid capture name `{name}`"
            )));
        }
        let spec_context = format!("{context}.{name}");
        let spec = expect_object(spec_value, &spec_context)?;
        check_unknown(spec, &["from", "match"], &spec_context)?;
        let from = require_string(spec, "from", &spec_context)?;
        if from.is_empty() || from.split('.').any(|segment| segment.is_empty()) {
            return Err(CaseError::new(format!(
                "{spec_context}.from: must be a non-empty dotted path"
            )));
        }
        let pattern = require_string(spec, "match", &spec_context)?;
        let regex = Regex::new(&pattern).map_err(|error| {
            CaseError::new(format!("{spec_context}.match: invalid regex: {error}"))
        })?;
        let groups = regex.captures_len().saturating_sub(1);
        if groups != 1 {
            return Err(CaseError::new(format!(
                "{spec_context}.match: must have exactly one capture group (found {groups})"
            )));
        }
        captures.insert(
            name.clone(),
            CaptureSpec {
                from,
                match_pattern: pattern,
            },
        );
    }
    Ok(captures)
}

fn parse_given(value: &Value, context: &str) -> Result<Given, CaseError> {
    let object = expect_object(value, context)?;
    check_unknown(object, &["records", "replace"], context)?;
    let mut given = Given::default();

    if let Some(records) = object.get("records") {
        let table_map = expect_object(records, &format!("{context}.records"))?;
        for (table, rows) in table_map {
            if table.trim().is_empty() {
                return Err(CaseError::new(format!(
                    "{context}.records: table name must not be empty"
                )));
            }
            merge_rows(
                &mut given.records,
                table,
                rows,
                &format!("{context}.records.{table}"),
            )?;
        }
    }

    if let Some(replace) = object.get("replace") {
        match replace {
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    let table = item
                        .as_str()
                        .filter(|table| !table.trim().is_empty())
                        .ok_or_else(|| {
                            CaseError::new(format!(
                                "{context}.replace[{index}]: must be a non-empty table name"
                            ))
                        })?;
                    given.replace.push(table.to_string());
                }
            }
            Value::Object(table_map) => {
                for (table, rows) in table_map {
                    if table.trim().is_empty() {
                        return Err(CaseError::new(format!(
                            "{context}.replace: table name must not be empty"
                        )));
                    }
                    given.replace.push(table.clone());
                    merge_rows(
                        &mut given.records,
                        table,
                        rows,
                        &format!("{context}.replace.{table}"),
                    )?;
                }
            }
            _ => {
                return Err(CaseError::new(format!(
                    "{context}.replace: must be an array of table names or an object of rows"
                )));
            }
        }
    }
    Ok(given)
}

fn merge_rows(
    records: &mut BTreeMap<String, Vec<Value>>,
    table: &str,
    rows: &Value,
    context: &str,
) -> Result<(), CaseError> {
    let items = rows
        .as_array()
        .ok_or_else(|| CaseError::new(format!("{context}: must be an array of rows")))?;
    let mut parsed = Vec::with_capacity(items.len());
    for (index, row) in items.iter().enumerate() {
        if !row.is_object() {
            return Err(CaseError::new(format!(
                "{context}[{index}]: row must be an object"
            )));
        }
        parsed.push(row.clone());
    }
    records.entry(table.to_string()).or_default().extend(parsed);
    Ok(())
}

fn parse_clock(value: &Value, context: &str) -> Result<Clock, CaseError> {
    let object = expect_object(value, context)?;
    check_unknown(object, &["at"], context)?;
    let at = match object.get("at") {
        None => None,
        Some(Value::String(text)) => {
            if !is_iso_utc(text) {
                return Err(CaseError::new(format!(
                    "{context}.at: `{text}` is not an ISO 8601 UTC timestamp"
                )));
            }
            Some(text.clone())
        }
        Some(_) => {
            return Err(CaseError::new(format!(
                "{context}.at: must be an ISO 8601 UTC string"
            )));
        }
    };
    Ok(Clock { at })
}

fn parse_tags(value: Option<&Value>) -> Result<Vec<String>, CaseError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| CaseError::new("case.tags: must be an array of strings"))?;
    let mut tags = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let tag = item
            .as_str()
            .ok_or_else(|| CaseError::new(format!("case.tags[{index}]: must be a string")))?;
        tags.push(tag.to_string());
    }
    Ok(tags)
}

fn parse_string_map(
    value: &Value,
    context: &str,
    allow_scalars: bool,
) -> Result<BTreeMap<String, String>, CaseError> {
    let object = expect_object(value, context)?;
    let mut map = BTreeMap::new();
    for (key, item) in object {
        let text = match item {
            Value::String(text) => text.clone(),
            Value::Number(number) if allow_scalars => number.to_string(),
            Value::Bool(boolean) if allow_scalars => boolean.to_string(),
            _ => {
                let suffix = if allow_scalars {
                    "a string, number or boolean"
                } else {
                    "a string"
                };
                return Err(CaseError::new(format!("{context}.{key}: must be {suffix}")));
            }
        };
        map.insert(key.clone(), text);
    }
    Ok(map)
}

fn expect_object<'a>(value: &'a Value, context: &str) -> Result<&'a Map<String, Value>, CaseError> {
    value
        .as_object()
        .ok_or_else(|| CaseError::new(format!("{context}: must be an object")))
}

fn check_unknown(
    object: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), CaseError> {
    for key in object.keys() {
        if key.starts_with("x-") {
            continue;
        }
        if !allowed.contains(&key.as_str()) {
            return Err(CaseError::new(format!("{context}: unknown field `{key}`")));
        }
    }
    Ok(())
}

fn require<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a Value, CaseError> {
    object
        .get(key)
        .ok_or_else(|| CaseError::new(format!("{context}.{key}: missing required field")))
}

fn require_string(
    object: &Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<String, CaseError> {
    match object.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(CaseError::new(format!("{context}.{key}: must be a string"))),
        None => Err(CaseError::new(format!(
            "{context}.{key}: missing required field"
        ))),
    }
}

fn optional_string(
    object: &Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Option<String>, CaseError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(CaseError::new(format!("{context}.{key}: must be a string"))),
    }
}

fn valid_case_id(id: &str) -> bool {
    if id.is_empty() || !id.contains('.') || id.split('.').any(|segment| segment.is_empty()) {
        return false;
    }
    id.chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.'))
}

pub(crate) fn valid_capture_name(name: &str) -> bool {
    let mut characters = name.chars();
    match characters.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    characters
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.'))
}

fn is_iso_utc(text: &str) -> bool {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?Z$")
        .is_ok_and(|regex| regex.is_match(text))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn minimal_case() -> Value {
        json!({
            "schema": 1,
            "id": "orm.associations.has_many_through.returns_children",
            "feature": "orm.associations.has_many_through",
            "level": "core",
            "steps": [{
                "when": {
                    "kind": "model",
                    "op": "association",
                    "model": "Author",
                    "id": 1,
                    "name": "genres"
                },
                "then": { "rows": [{ "id": 100, "name": "Tech" }] }
            }]
        })
    }

    #[test]
    fn parses_the_contract_example() {
        let case = parse_case(minimal_case()).expect("example case should parse");
        assert_eq!(
            case.id,
            "orm.associations.has_many_through.returns_children"
        );
        assert_eq!(case.level, Level::Core);
        assert_eq!(case.fixture, "default");
        assert_eq!(case.clock_at(), DEFAULT_CLOCK);
        assert_eq!(case.steps.len(), 1);
        match &case.steps[0].when {
            When::Model(model) => {
                assert_eq!(model.op, ModelOp::Association);
                assert_eq!(model.model.as_deref(), Some("Author"));
                assert_eq!(model.id, Some(json!(1)));
                assert_eq!(model.name.as_deref(), Some("genres"));
            }
            When::Http(_) => panic!("expected a model step"),
        }
    }

    #[test]
    fn rejects_unknown_fields_but_keeps_x_extensions() {
        let mut value = minimal_case();
        value["bogus"] = json!(true);
        let error = parse_case(value).expect_err("unknown top-level field must fail");
        assert!(
            error.to_string().contains("unknown field `bogus`"),
            "{error}"
        );

        let mut extended = minimal_case();
        extended["x-note"] = json!("reader may ignore this");
        extended["steps"][0]["x-step"] = json!(1);
        extended["steps"][0]["when"]["x-kind"] = json!(true);
        extended["steps"][0]["then"]["x-then"] = json!(null);
        assert!(parse_case(extended).is_ok());

        let mut bad_step = minimal_case();
        bad_step["steps"][0]["then"]["bogus"] = json!(1);
        let error = parse_case(bad_step).expect_err("unknown then field must fail");
        assert!(
            error.to_string().contains("unknown field `bogus`"),
            "{error}"
        );
    }

    #[test]
    fn validates_envelope_and_steps() {
        let mut wrong_schema = minimal_case();
        wrong_schema["schema"] = json!(2);
        assert!(parse_case(wrong_schema).is_err());

        let mut no_steps = minimal_case();
        no_steps["steps"] = json!([]);
        assert!(parse_case(no_steps).is_err());

        let mut bad_id = minimal_case();
        bad_id["id"] = json!("nodot");
        assert!(parse_case(bad_id).is_err());

        let mut bad_level = minimal_case();
        bad_level["level"] = json!("extreme");
        assert!(parse_case(bad_level).is_err());

        let mut empty_then = minimal_case();
        empty_then["steps"][0]["then"] = json!({});
        assert!(parse_case(empty_then).is_err());

        let mut bad_advance = minimal_case();
        bad_advance["steps"][0]["advance"] = json!(-1);
        assert!(parse_case(bad_advance).is_err());
    }

    #[test]
    fn validates_http_and_model_shapes() {
        let mut http = minimal_case();
        http["steps"][0]["when"] = json!({
            "kind": "http",
            "method": "POST",
            "path": "/posts/${post_id}",
            "headers": { "Accept": "application/json" },
            "form": { "title": "Hi", "count": 2 },
            "body": "raw"
        });
        http["steps"][0]["then"] = json!({
            "status": 201,
            "body": { "json": { "id": "$any" }, "contains": "ok" }
        });
        let parsed = parse_case(http).expect("http case should parse");
        match &parsed.steps[0].when {
            When::Http(request) => {
                assert_eq!(request.method, "POST");
                assert_eq!(request.form.get("count").map(String::as_str), Some("2"));
            }
            When::Model(_) => panic!("expected an http step"),
        }

        let mut bad_path = minimal_case();
        bad_path["steps"][0]["when"] = json!({ "kind": "http", "method": "GET", "path": "posts" });
        assert!(parse_case(bad_path).is_err());

        let mut bad_http_field = minimal_case();
        bad_http_field["steps"][0]["when"] = json!({
            "kind": "http", "method": "GET", "path": "/", "bogus": 1
        });
        assert!(parse_case(bad_http_field).is_err());

        let mut find_with_name = minimal_case();
        find_with_name["steps"][0]["when"] = json!({
            "kind": "model", "op": "find", "model": "Post", "id": 1, "name": "comments"
        });
        assert!(parse_case(find_with_name).is_err());

        let mut find_missing_id = minimal_case();
        find_missing_id["steps"][0]["when"] =
            json!({ "kind": "model", "op": "find", "model": "Post" });
        assert!(parse_case(find_missing_id).is_err());

        let mut where_tree = minimal_case();
        where_tree["steps"][0]["when"] = json!({
            "kind": "model", "op": "all", "model": "Post",
            "where": { "and": [{ "published": true }, { "or": [{ "title": "A" }, { "not": { "draft": true } }] }] },
            "order": "id",
            "limit": 10,
            "offset": 0
        });
        let parsed = parse_case(where_tree).expect("where tree should parse");
        assert!(parsed.steps[0].when.rows_are_ordered());

        let mut bad_where = minimal_case();
        bad_where["steps"][0]["when"] = json!({
            "kind": "model", "op": "all", "model": "Post",
            "where": { "and": [] }
        });
        assert!(parse_case(bad_where).is_err());
    }

    #[test]
    fn validates_sql_level_and_note() {
        let mut core_sql = minimal_case();
        core_sql["steps"][0]["when"] = json!({
            "kind": "model", "op": "sql", "statement": "select 1"
        });
        let error = parse_case(core_sql).expect_err("sql at core must fail");
        assert!(error.to_string().contains("extended"), "{error}");

        let mut extended_without_note = minimal_case();
        extended_without_note["level"] = json!("extended");
        extended_without_note["steps"][0]["when"] = json!({
            "kind": "model", "op": "sql", "statement": "select 1", "binds": [1]
        });
        let error = parse_case(extended_without_note).expect_err("sql without notes must fail");
        assert!(error.to_string().contains("notes"), "{error}");

        let mut extended_sql = minimal_case();
        extended_sql["level"] = json!("extended");
        extended_sql["notes"] = json!("The equality tree cannot express a range query.");
        extended_sql["steps"][0]["when"] = json!({
            "kind": "model", "op": "sql", "statement": "select 1", "binds": []
        });
        let parsed = parse_case(extended_sql).expect("extended sql with a note should parse");
        match &parsed.steps[0].when {
            When::Model(model) => {
                assert_eq!(model.op, ModelOp::Sql);
                assert_eq!(model.statement.as_deref(), Some("select 1"));
                assert_eq!(model.binds, Some(vec![]));
            }
            When::Http(_) => panic!("expected a model step"),
        }
    }

    #[test]
    fn validates_capture_regex_groups_and_clock_and_given() {
        let mut case = minimal_case();
        case["steps"][0]["capture"] = json!({
            "token": { "from": "mail.0.body", "match": "token=([A-Za-z0-9_-]+)" }
        });
        let parsed = parse_case(case).expect("valid capture should parse");
        let capture = parsed.steps[0].capture.get("token").expect("token capture");
        assert_eq!(capture.from, "mail.0.body");
        assert_eq!(capture.match_pattern, "token=([A-Za-z0-9_-]+)");

        let mut two_groups = minimal_case();
        two_groups["steps"][0]["capture"] = json!({
            "token": { "from": "mail.0.body", "match": "(a)(b)" }
        });
        let error = parse_case(two_groups).expect_err("two groups must fail");
        assert!(
            error.to_string().contains("exactly one capture group"),
            "{error}"
        );

        let mut zero_groups = minimal_case();
        zero_groups["steps"][0]["capture"] = json!({
            "token": { "from": "mail.0.body", "match": "token=abc" }
        });
        assert!(parse_case(zero_groups).is_err());

        let mut bad_regex = minimal_case();
        bad_regex["steps"][0]["capture"] = json!({
            "token": { "from": "mail.0.body", "match": "(" }
        });
        assert!(parse_case(bad_regex).is_err());

        let mut bad_capture_name = minimal_case();
        bad_capture_name["steps"][0]["capture"] = json!({
            "bad name": { "from": "mail.0.body", "match": "(x)" }
        });
        assert!(parse_case(bad_capture_name).is_err());

        let mut clock = minimal_case();
        clock["clock"] = json!({ "at": "2026-03-04T05:06:07Z" });
        let parsed = parse_case(clock).expect("clock should parse");
        assert_eq!(parsed.clock_at(), "2026-03-04T05:06:07Z");

        let mut bad_clock = minimal_case();
        bad_clock["clock"] = json!({ "at": "2026-03-04 05:06:07" });
        assert!(parse_case(bad_clock).is_err());

        let mut given = minimal_case();
        given["given"] = json!({
            "records": {
                "authors": [{ "id": 1, "name": "Ada" }],
                "books": [{ "id": 10, "title": "Notes", "author_id": 1 }]
            },
            "replace": ["books"]
        });
        let parsed = parse_case(given).expect("given should parse");
        let parsed_given = parsed.given.expect("given");
        assert_eq!(parsed_given.replace, vec!["books".to_string()]);
        assert_eq!(parsed_given.records["authors"].len(), 1);
        assert_eq!(parsed_given.records["books"].len(), 1);

        let mut replace_map = minimal_case();
        replace_map["given"] = json!({
            "replace": { "posts": [{ "id": 99, "title": "Only" }] }
        });
        let parsed = parse_case(replace_map).expect("replace map should parse");
        let parsed_given = parsed.given.expect("given");
        assert_eq!(parsed_given.replace, vec!["posts".to_string()]);
        assert_eq!(parsed_given.records["posts"][0]["id"], json!(99));

        let mut bad_row = minimal_case();
        bad_row["given"] = json!({ "records": { "posts": ["not a row"] } });
        assert!(parse_case(bad_row).is_err());
    }

    #[test]
    fn loader_rejects_duplicate_ids() {
        let first = minimal_case();
        let error =
            load_cases_from_values(vec![first.clone(), first]).expect_err("duplicate id must fail");
        assert!(error.to_string().contains("duplicate case id"), "{error}");

        let mut second = minimal_case();
        second["id"] = json!("orm.associations.other");
        let loaded =
            load_cases_from_values(vec![minimal_case(), second]).expect("distinct ids should load");
        assert_eq!(loaded.len(), 2);
    }

    #[test]
    fn canonical_hash_ignores_key_order_and_whitespace() {
        let first = parse_case(minimal_case()).expect("case");
        let reordered: Value = serde_json::from_str(
            r#"{
                "steps": [{
                    "then": { "rows": [{ "name": "Tech", "id": 100 }] },
                    "when": { "name": "genres", "id": 1, "model": "Author", "op": "association", "kind": "model" }
                }],
                "level": "core",
                "feature": "orm.associations.has_many_through",
                "id": "orm.associations.has_many_through.returns_children",
                "schema": 1
            }"#,
        )
        .expect("reordered json");
        let second = parse_case(reordered).expect("case");
        assert_eq!(first.hash(), second.hash());
        assert_eq!(first.hash().len(), 64);

        let mut changed = minimal_case();
        changed["steps"][0]["then"]["rows"][0]["name"] = json!("Other");
        let changed = parse_case(changed).expect("case");
        assert_ne!(first.hash(), changed.hash());

        let mut other = minimal_case();
        other["id"] = json!("orm.associations.other");
        let other = parse_case(other).expect("case");
        assert_eq!(
            hash_cases(&[first.clone(), other.clone()]),
            hash_cases(&[other, first])
        );
    }
}
