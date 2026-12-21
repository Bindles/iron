//! Rust subset: syn parses the file, the tree is extracted, then a canonical
//! token comparison refuses anything outside the declared core shape.
//!
//! Any unsupported Rust construct is reported with the plain label
//! `Rust-only`.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{
    BinOp, Expr, ExprIf, ExprLit, ExprUnary, Fields, ImplItem, ImplItemFn, Item, ItemConst, ItemFn,
    ItemImpl, ItemStruct, Lit, Member, Signature, Stmt, Type, TypePath, UnOp,
};

use crate::ast::{
    belongs_to_message, format_literal, length_long_message, length_short_message,
    not_found_message, range_long_message, range_short_message, restrict_message, to_snake_case,
    unique_message, validation_message, Action, ActionKind, BelongsTo, Condition, Controller,
    DeleteRule, Field, FieldType, Literal, Model, ParseError, Program, Resource, Unit, Validation,
    ValidationRule,
};
use crate::line::{push_comments, quote_double};

fn rust_only(detail: impl AsRef<str>) -> ParseError {
    ParseError::rust_only(detail)
}

fn scan_comments(source: &str) -> Result<BTreeMap<usize, String>, ParseError> {
    let mut comments = BTreeMap::new();
    for (index, raw) in source.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("//") {
            if rest.starts_with('/') || rest.starts_with('!') {
                return Err(rust_only("a doc comment"));
            }
            let text = rest.strip_prefix(' ').unwrap_or(rest).trim_end();
            comments.insert(line_no, text.to_string());
            continue;
        }
        if trimmed.starts_with("/*") {
            return Err(rust_only("a block comment"));
        }
        if line_has_code_comment(line) {
            return Err(rust_only("a comment attached to a code line"));
        }
    }
    Ok(comments)
}

fn line_has_code_comment(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;
    while index < bytes.len() {
        let ch = bytes[index] as char;
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            index += 1;
            continue;
        }
        if ch == '/' && index + 1 < bytes.len() {
            let next = bytes[index + 1] as char;
            if next == '/' || next == '*' {
                return true;
            }
        }
        index += 1;
    }
    false
}

struct CommentBank {
    lines: BTreeMap<usize, String>,
    used: BTreeSet<usize>,
}

impl CommentBank {
    fn new(lines: BTreeMap<usize, String>) -> Self {
        Self {
            lines,
            used: BTreeSet::new(),
        }
    }

    fn take_above(&mut self, line: usize) -> Vec<String> {
        let mut block = Vec::new();
        let mut current = line;
        while current > 1 {
            let above = current - 1;
            if self.used.contains(&above) {
                break;
            }
            if let Some(text) = self.lines.get(&above) {
                block.push(text.clone());
                self.used.insert(above);
                current = above;
            } else {
                break;
            }
        }
        block.reverse();
        block
    }

    fn finish(self) -> Result<(), ParseError> {
        if let Some((line, _)) = self
            .lines
            .iter()
            .find(|(line, _)| !self.used.contains(line))
        {
            return Err(rust_only(format!(
                "a comment at line {line} is not attached to a supported node"
            )));
        }
        Ok(())
    }
}

fn line_is_blank(source: &str, line_no: usize) -> bool {
    line_no > 0
        && source
            .lines()
            .nth(line_no - 1)
            .map(|line| line.trim().is_empty())
            .unwrap_or(false)
}

fn item_start_line(span: Span, attrs: &[syn::Attribute]) -> usize {
    let mut line = span.start().line;
    for attr in attrs {
        line = line.min(attr.span().start().line);
    }
    line
}

fn check_fn_supported(sig: &Signature, what: &str) -> Result<(), ParseError> {
    if sig.asyncness.is_some() {
        return Err(rust_only(format!("an async {what}")));
    }
    if sig.constness.is_some() {
        return Err(rust_only(format!("a const {what}")));
    }
    if sig.unsafety.is_some() {
        return Err(rust_only(format!("an unsafe {what}")));
    }
    if sig.abi.is_some() {
        return Err(rust_only(format!("an extern {what}")));
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err(rust_only(format!("a generic {what}")));
    }
    if sig.variadic.is_some() {
        return Err(rust_only(format!("a variadic {what}")));
    }
    Ok(())
}

fn describe_item(item: &Item) -> String {
    match item {
        Item::Use(_) => "a use declaration".to_string(),
        Item::Mod(_) => "a module".to_string(),
        Item::Enum(_) => "an enum".to_string(),
        Item::Trait(_) => "a trait".to_string(),
        Item::TraitAlias(_) => "a trait alias".to_string(),
        Item::Macro(_) => "a macro invocation".to_string(),
        Item::Type(_) => "a type alias".to_string(),
        Item::Union(_) => "a union".to_string(),
        Item::Static(_) => "a static item".to_string(),
        Item::ExternCrate(_) => "an extern crate".to_string(),
        Item::ForeignMod(_) => "a foreign module".to_string(),
        Item::Fn(function) => format!("a function `{}`", function.sig.ident),
        Item::Struct(structure) => format!("a struct `{}`", structure.ident),
        Item::Const(constant) => format!("a const `{}`", constant.ident),
        Item::Impl(_) => "an implementation".to_string(),
        _ => "an item outside the core".to_string(),
    }
}

fn extract_field_type(ty: &Type) -> Result<FieldType, ParseError> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return Err(rust_only("a non-path field type"));
    };
    if path.segments.len() != 1 {
        return Err(rust_only("a multi-segment field type"));
    }
    let segment = &path.segments[0];
    let name = segment.ident.to_string();
    if !matches!(segment.arguments, syn::PathArguments::None) {
        return Err(rust_only(format!("a generic field type `{name}`")));
    }
    match name.as_str() {
        "i64" => Ok(FieldType::Integer),
        "String" => Ok(FieldType::String),
        "bool" => Ok(FieldType::Boolean),
        _ => Err(rust_only(format!("the field type `{name}`"))),
    }
}

fn parse_str_const(constant: &ItemConst) -> Result<String, ParseError> {
    if !constant.generics.params.is_empty() || constant.generics.where_clause.is_some() {
        return Err(rust_only(format!("a generic const `{}`", constant.ident)));
    }
    match &*constant.expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) => Ok(value.value()),
        _ => Err(rust_only(format!(
            "a value other than a string literal in const `{}`",
            constant.ident
        ))),
    }
}

fn parse_bool_const(constant: &ItemConst) -> Result<bool, ParseError> {
    if !constant.generics.params.is_empty() || constant.generics.where_clause.is_some() {
        return Err(rust_only(format!("a generic const `{}`", constant.ident)));
    }
    match &*constant.expr {
        Expr::Lit(ExprLit {
            lit: Lit::Bool(value),
            ..
        }) => Ok(value.value),
        _ => Err(rust_only(format!(
            "a value other than a boolean literal in const `{}`",
            constant.ident
        ))),
    }
}

fn parse_str_slice_const(constant: &ItemConst) -> Result<Vec<String>, ParseError> {
    if !constant.generics.params.is_empty() || constant.generics.where_clause.is_some() {
        return Err(rust_only(format!("a generic const `{}`", constant.ident)));
    }
    let Expr::Reference(reference) = &*constant.expr else {
        return Err(rust_only(format!(
            "a value other than a string slice in const `{}`",
            constant.ident
        )));
    };
    let Expr::Array(array) = &*reference.expr else {
        return Err(rust_only(format!(
            "a value other than a string slice in const `{}`",
            constant.ident
        )));
    };
    let mut items = Vec::new();
    for element in &array.elems {
        let Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) = element
        else {
            return Err(rust_only(format!(
                "a value other than a string slice in const `{}`",
                constant.ident
            )));
        };
        items.push(value.value());
    }
    Ok(items)
}

fn parse_belongs_to_const(constant: &ItemConst) -> Result<BelongsTo, ParseError> {
    if !constant.generics.params.is_empty() || constant.generics.where_clause.is_some() {
        return Err(rust_only(format!("a generic const `{}`", constant.ident)));
    }
    let Expr::Tuple(tuple) = &*constant.expr else {
        return Err(rust_only(format!(
            "a value other than a three-string tuple in const `{}`",
            constant.ident
        )));
    };
    if tuple.elems.len() != 3 {
        return Err(rust_only(format!(
            "a value other than a three-string tuple in const `{}`",
            constant.ident
        )));
    }
    let mut values = Vec::new();
    for element in &tuple.elems {
        let Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) = element
        else {
            return Err(rust_only(format!(
                "a value other than a three-string tuple in const `{}`",
                constant.ident
            )));
        };
        values.push(value.value());
    }
    let on_delete = match values[2].as_str() {
        "restrict" => DeleteRule::Restrict,
        "cascade" => DeleteRule::Cascade,
        other => {
            return Err(rust_only(format!(
                "a belongs_to delete rule `{other}` (use restrict or cascade)"
            )))
        }
    };
    Ok(BelongsTo {
        model: values[0].clone(),
        field: values[1].clone(),
        on_delete,
    })
}

fn type_last_ident(ty: &Type) -> Option<String> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return None;
    };
    path.segments
        .last()
        .map(|segment| segment.ident.to_string())
}

/// When a struct has the controller shape (`records: Vec<Model>` and
/// `next_id: i64`), return the model name.
fn controller_model(structure: &ItemStruct) -> Option<String> {
    let Fields::Named(named) = &structure.fields else {
        return None;
    };
    if named.named.len() != 2 {
        return None;
    }
    let mut records_model = None;
    let mut has_next_id = false;
    for field in &named.named {
        let name = field.ident.as_ref()?.to_string();
        match name.as_str() {
            "records" => {
                let Type::Path(TypePath { qself: None, path }) = &field.ty else {
                    return None;
                };
                let segment = path.segments.last()?;
                if segment.ident != "Vec" {
                    return None;
                }
                let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                    return None;
                };
                if arguments.args.len() != 1 {
                    return None;
                }
                let syn::GenericArgument::Type(inner) = arguments.args.first()? else {
                    return None;
                };
                records_model = type_last_ident(inner);
            }
            "next_id" => {
                has_next_id = extract_field_type(&field.ty).ok()? == FieldType::Integer;
            }
            _ => return None,
        }
    }
    has_next_id.then_some(records_model).flatten()
}

fn field_member(expr: &Expr) -> Option<String> {
    let Expr::Field(field) = expr else {
        return None;
    };
    match &field.member {
        Member::Named(ident) => Some(ident.to_string()),
        Member::Unnamed(_) => None,
    }
}

fn expr_to_literal(expr: &Expr) -> Result<Literal, ParseError> {
    match expr {
        Expr::Lit(literal) => lit_to_literal(&literal.lit),
        Expr::Unary(ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => match &**expr {
            Expr::Lit(ExprLit {
                lit: Lit::Int(int), ..
            }) => {
                if !int.suffix().is_empty() {
                    return Err(rust_only(format!("an integer suffix `{}`", int.suffix())));
                }
                let magnitude: i128 = int
                    .base10_parse()
                    .map_err(|_| rust_only("an integer literal out of range"))?;
                let value = i64::try_from(-magnitude)
                    .map_err(|_| rust_only("an integer literal out of range"))?;
                Ok(Literal::Integer(value))
            }
            _ => Err(rust_only("a negative non-integer literal")),
        },
        Expr::Group(group) => expr_to_literal(&group.expr),
        Expr::Paren(paren) => expr_to_literal(&paren.expr),
        _ => Err(rust_only(
            "a condition literal other than an integer, string or boolean",
        )),
    }
}

fn lit_to_literal(lit: &Lit) -> Result<Literal, ParseError> {
    match lit {
        Lit::Str(value) => Ok(Literal::String(value.value())),
        Lit::Bool(value) => Ok(Literal::Bool(value.value)),
        Lit::Int(value) => {
            if !value.suffix().is_empty() {
                return Err(rust_only(format!("an integer suffix `{}`", value.suffix())));
            }
            value
                .base10_parse::<i64>()
                .map(Literal::Integer)
                .map_err(|_| rust_only("an integer literal out of range"))
        }
        Lit::Float(_) => Err(rust_only("a float literal")),
        Lit::Char(_) => Err(rust_only("a character literal")),
        Lit::ByteStr(_) | Lit::Byte(_) => Err(rust_only("a byte literal")),
        _ => Err(rust_only("a literal outside the core")),
    }
}

fn parse_u16(expr: &Expr) -> Result<u16, ParseError> {
    let Expr::Lit(ExprLit {
        lit: Lit::Int(value),
        ..
    }) = expr
    else {
        return Err(rust_only("a reject status that is not an integer literal"));
    };
    if !value.suffix().is_empty() {
        return Err(rust_only(format!("an integer suffix `{}`", value.suffix())));
    }
    value
        .base10_parse::<u16>()
        .map_err(|_| rust_only("a reject status outside the u16 range"))
}

fn parse_u32(expr: &Expr) -> Result<u32, ParseError> {
    let Expr::Lit(ExprLit {
        lit: Lit::Int(value),
        ..
    }) = expr
    else {
        return Err(rust_only("a length bound that is not an integer literal"));
    };
    if !value.suffix().is_empty() {
        return Err(rust_only(format!("an integer suffix `{}`", value.suffix())));
    }
    value
        .base10_parse::<u32>()
        .map_err(|_| rust_only("a length bound outside the u32 range"))
}

fn parse_i64(expr: &Expr) -> Result<i64, ParseError> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Int(value),
            ..
        }) => {
            if !value.suffix().is_empty() {
                return Err(rust_only(format!("an integer suffix `{}`", value.suffix())));
            }
            value
                .base10_parse::<i64>()
                .map_err(|_| rust_only("a range bound outside the i64 range"))
        }
        Expr::Unary(ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => {
            let inner = parse_i64(expr)?;
            inner
                .checked_neg()
                .ok_or_else(|| rust_only("a range bound outside the i64 range"))
        }
        Expr::Group(group) => parse_i64(&group.expr),
        Expr::Paren(paren) => parse_i64(&paren.expr),
        _ => Err(rust_only("a range bound that is not an integer literal")),
    }
}

fn parse_string_expr(expr: &Expr) -> Result<String, ParseError> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) => Ok(value.value()),
        Expr::MethodCall(call)
            if call.method == "to_string" && call.args.is_empty() && call.turbofish.is_none() =>
        {
            match &*call.receiver {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(value),
                    ..
                }) => Ok(value.value()),
                _ => Err(rust_only("a reject message that is not a string literal")),
            }
        }
        _ => Err(rust_only("a reject message that is not a string literal")),
    }
}

fn parse_err_runtime_error(expr: &Expr) -> Result<(u16, String), ParseError> {
    let Expr::Call(call) = expr else {
        return Err(rust_only(
            "a destroy reject that is not `Err(RuntimeError { .. })`",
        ));
    };
    let Expr::Path(function) = &*call.func else {
        return Err(rust_only("a destroy reject function call"));
    };
    let is_err = function
        .path
        .segments
        .last()
        .map(|segment| segment.ident == "Err")
        .unwrap_or(false);
    if !is_err || call.args.len() != 1 {
        return Err(rust_only(
            "a destroy reject that is not `Err(RuntimeError { .. })`",
        ));
    }
    let Some(Expr::Struct(structure)) = call.args.iter().next() else {
        return Err(rust_only(
            "a destroy reject that is not `Err(RuntimeError { .. })`",
        ));
    };
    let is_runtime_error = structure
        .path
        .segments
        .last()
        .map(|segment| segment.ident == "RuntimeError")
        .unwrap_or(false);
    if !is_runtime_error || structure.rest.is_some() {
        return Err(rust_only(
            "a destroy reject that is not `Err(RuntimeError { .. })`",
        ));
    }
    let mut status = None;
    let mut message = None;
    for field in &structure.fields {
        let Member::Named(ident) = &field.member else {
            return Err(rust_only("a runtime error field"));
        };
        match ident.to_string().as_str() {
            "status" => status = Some(parse_u16(&field.expr)?),
            "message" => message = Some(parse_string_expr(&field.expr)?),
            other => return Err(rust_only(format!("a RuntimeError field `{other}`"))),
        }
    }
    let (Some(status), Some(message)) = (status, message) else {
        return Err(rust_only("a RuntimeError without status and message"));
    };
    Ok((status, message))
}

fn parse_condition_if(if_expr: &ExprIf, action: &str) -> Result<Condition, ParseError> {
    let Expr::Binary(binary) = &*if_expr.cond else {
        return Err(rust_only(format!(
            "a {action} condition other than `field == literal`"
        )));
    };
    if !matches!(binary.op, BinOp::Eq(_)) {
        return Err(rust_only(format!(
            "a {action} condition operator other than `==`"
        )));
    }
    let Some(field) = field_member(&binary.left) else {
        return Err(rust_only(format!("a {action} condition field access")));
    };
    let value = expr_to_literal(&binary.right)?;
    let Some(Stmt::Expr(Expr::Return(ret), _)) = if_expr.then_branch.stmts.first() else {
        return Err(rust_only(format!(
            "a {action} condition without a reject return"
        )));
    };
    let Some(returned) = &ret.expr else {
        return Err(rust_only(format!(
            "a {action} condition with a bare return"
        )));
    };
    let (reject_status, reject_message) = parse_err_runtime_error(returned)?;
    Ok(Condition {
        field,
        value,
        reject_status,
        reject_message,
    })
}

/// The optional (update) or required (destroy) guard of a method.
fn extract_condition(
    method: &ImplItemFn,
    action: &str,
    required: bool,
) -> Result<Option<Condition>, ParseError> {
    let is_guard = |if_expr: &ExprIf| match &*if_expr.cond {
        Expr::Binary(binary) => {
            matches!(binary.op, BinOp::Eq(_)) && field_member(&binary.left).is_some()
        }
        _ => false,
    };
    let mut found: Option<&ExprIf> = None;
    for statement in &method.block.stmts {
        if let Stmt::Expr(Expr::If(if_expr), None) = statement {
            if !is_guard(if_expr) {
                continue;
            }
            if found.is_some() {
                return Err(rust_only(format!("more than one condition in {action}")));
            }
            found = Some(if_expr);
        }
    }
    let Some(if_expr) = found else {
        if required {
            return Err(rust_only(format!(
                "a {action} action without its supported condition"
            )));
        }
        return Ok(None);
    };
    Ok(Some(parse_condition_if(if_expr, action)?))
}

fn returned_err_string(statement: &Stmt) -> Result<String, ParseError> {
    let Stmt::Expr(Expr::Return(ret), _) = statement else {
        return Err(rust_only("a validation check without a return"));
    };
    let Some(returned) = &ret.expr else {
        return Err(rust_only("a validation check with a bare return"));
    };
    let Expr::Call(call) = &**returned else {
        return Err(rust_only("a validation check that does not return Err"));
    };
    let Expr::Path(function) = &*call.func else {
        return Err(rust_only("a validation check that does not return Err"));
    };
    let is_err = function
        .path
        .segments
        .last()
        .map(|segment| segment.ident == "Err")
        .unwrap_or(false);
    if !is_err || call.args.len() != 1 {
        return Err(rust_only("a validation check that does not return Err"));
    }
    parse_string_expr(call.args.first().expect("one argument"))
}

fn validation_presence_field(cond: &Expr) -> Option<String> {
    let Expr::MethodCall(is_empty) = cond else {
        return None;
    };
    if is_empty.method != "is_empty" || !is_empty.args.is_empty() {
        return None;
    }
    let Expr::MethodCall(trim) = &*is_empty.receiver else {
        return None;
    };
    if trim.method != "trim" || !trim.args.is_empty() {
        return None;
    }
    field_member(&trim.receiver)
}

enum ValidationCheck {
    Presence(String),
    Length(String, u32, bool),
    Range(String, i64, bool),
    Unique(String),
}

fn simple_path_name(expr: &Expr) -> Option<String> {
    let Expr::Path(path) = expr else {
        return None;
    };
    path.path.get_ident().map(|ident| ident.to_string())
}

fn validation_check(cond: &Expr, helper: &str) -> Result<Option<ValidationCheck>, ParseError> {
    if let Some(field) = validation_presence_field(cond) {
        return Ok(Some(ValidationCheck::Presence(field)));
    }
    if let Expr::Call(call) = cond {
        let Some(name) = simple_path_name(&call.func) else {
            return Err(rust_only(
                "a validation condition other than the supported checks",
            ));
        };
        let prefix = format!("unique_{helper}_");
        let Some(field) = name.strip_prefix(&prefix) else {
            return Err(rust_only(
                "a validation condition other than the supported checks",
            ));
        };
        if call.args.len() != 2
            || simple_path_name(&call.args[0]).as_deref() != Some("post")
            || simple_path_name(&call.args[1]).as_deref() != Some("records")
        {
            return Err(rust_only(
                "a unique validation call that is not `unique_<model>_<field>(post, records)`",
            ));
        }
        return Ok(Some(ValidationCheck::Unique(field.to_string())));
    }
    let Expr::Binary(binary) = cond else {
        return Err(rust_only(
            "a validation condition other than the supported checks",
        ));
    };
    let is_lower = match binary.op {
        BinOp::Lt(_) => true,
        BinOp::Gt(_) => false,
        _ => {
            return Err(rust_only(
                "a validation condition other than the supported checks",
            ))
        }
    };
    if let Expr::MethodCall(count) = &*binary.left {
        if count.method == "count" && count.args.is_empty() {
            let Expr::MethodCall(chars) = &*count.receiver else {
                return Err(rust_only(
                    "a validation condition other than the supported checks",
                ));
            };
            if chars.method != "chars" || !chars.args.is_empty() {
                return Err(rust_only(
                    "a validation condition other than the supported checks",
                ));
            }
            let Some(field) = field_member(&chars.receiver) else {
                return Err(rust_only(
                    "a validation condition other than the supported checks",
                ));
            };
            return Ok(Some(ValidationCheck::Length(
                field,
                parse_u32(&binary.right)?,
                is_lower,
            )));
        }
    }
    let Some(field) = field_member(&binary.left) else {
        return Err(rust_only(
            "a validation condition other than the supported checks",
        ));
    };
    Ok(Some(ValidationCheck::Range(
        field,
        parse_i64(&binary.right)?,
        is_lower,
    )))
}

fn validation_rules(function: &ItemFn, helper: &str) -> Result<Vec<Validation>, ParseError> {
    check_fn_supported(&function.sig, "function")?;
    let stmts = &function.block.stmts;
    let mut rules = Vec::new();
    let mut index = 0;
    while index < stmts.len() {
        if let Stmt::Expr(Expr::Call(call), _) = &stmts[index] {
            let is_ok = matches!(&*call.func, Expr::Path(path) if path.path.is_ident("Ok"));
            if !is_ok || call.args.len() != 1 {
                return Err(rust_only(
                    "a validation statement other than the supported checks",
                ));
            }
            if index != stmts.len() - 1 {
                return Err(rust_only(
                    "a validation statement after the closing `Ok(())`",
                ));
            }
            break;
        }
        let Stmt::Expr(Expr::If(if_expr), None) = &stmts[index] else {
            return Err(rust_only(
                "a validation statement other than the supported checks",
            ));
        };
        if if_expr.else_branch.is_some() {
            return Err(rust_only("a validation check with an else branch"));
        }
        let Some(first) = if_expr.then_branch.stmts.first() else {
            return Err(rust_only("a validation check without a return"));
        };
        let message = returned_err_string(first)?;
        let Some(check) = validation_check(&if_expr.cond, helper)? else {
            return Err(rust_only(
                "a validation condition other than the supported checks",
            ));
        };
        match check {
            ValidationCheck::Presence(field) => {
                let default = validation_message(&field);
                let custom = if message == default {
                    None
                } else {
                    crate::ast::validate_message_text(&message, "presence validation")?;
                    Some(message)
                };
                rules.push(Validation {
                    field,
                    rule: ValidationRule::Presence,
                    message: custom,
                });
                index += 1;
            }
            ValidationCheck::Unique(field) => {
                let default = unique_message(&field);
                let custom = if message == default {
                    None
                } else {
                    crate::ast::validate_message_text(&message, "unique validation")?;
                    Some(message)
                };
                rules.push(Validation {
                    field,
                    rule: ValidationRule::Unique,
                    message: custom,
                });
                index += 1;
            }
            ValidationCheck::Length(field, min, is_lower) => {
                if !is_lower {
                    return Err(ParseError::new(
                        "Rust-only: a length upper-bound check needs its lower-bound check before it",
                    ));
                }
                let Some(Stmt::Expr(Expr::If(upper_if), None)) = stmts.get(index + 1) else {
                    return Err(ParseError::new(
                        "Rust-only: a length lower-bound check needs its upper-bound check next",
                    ));
                };
                if upper_if.else_branch.is_some() {
                    return Err(rust_only("a validation check with an else branch"));
                }
                let Some(ValidationCheck::Length(upper_field, max, upper_is_lower)) =
                    validation_check(&upper_if.cond, helper)?
                else {
                    return Err(rust_only(
                        "a validation condition other than the supported checks",
                    ));
                };
                if upper_is_lower || upper_field != field {
                    return Err(ParseError::new(format!(
                        "Rust-only: a length lower-bound check for `{field}` needs its upper-bound check next"
                    )));
                }
                let Some(upper_first) = upper_if.then_branch.stmts.first() else {
                    return Err(rust_only("a validation check without a return"));
                };
                let upper_message = returned_err_string(upper_first)?;
                let short_default = length_short_message(&field, min);
                let long_default = length_long_message(&field, max);
                let custom = if message == short_default && upper_message == long_default {
                    None
                } else {
                    if message != upper_message {
                        return Err(ParseError::new(
                            "Rust-only: a length rule uses one message for both bounds",
                        ));
                    }
                    crate::ast::validate_message_text(&message, "length validation")?;
                    Some(message)
                };
                rules.push(Validation {
                    field,
                    rule: ValidationRule::Length { min, max },
                    message: custom,
                });
                index += 2;
            }
            ValidationCheck::Range(field, min, is_lower) => {
                if !is_lower {
                    return Err(ParseError::new(
                        "Rust-only: a range upper-bound check needs its lower-bound check before it",
                    ));
                }
                let Some(Stmt::Expr(Expr::If(upper_if), None)) = stmts.get(index + 1) else {
                    return Err(ParseError::new(
                        "Rust-only: a range lower-bound check needs its upper-bound check next",
                    ));
                };
                if upper_if.else_branch.is_some() {
                    return Err(rust_only("a validation check with an else branch"));
                }
                let Some(ValidationCheck::Range(upper_field, max, upper_is_lower)) =
                    validation_check(&upper_if.cond, helper)?
                else {
                    return Err(rust_only(
                        "a validation condition other than the supported checks",
                    ));
                };
                if upper_is_lower || upper_field != field {
                    return Err(ParseError::new(format!(
                        "Rust-only: a range lower-bound check for `{field}` needs its upper-bound check next"
                    )));
                }
                let Some(upper_first) = upper_if.then_branch.stmts.first() else {
                    return Err(rust_only("a validation check without a return"));
                };
                let upper_message = returned_err_string(upper_first)?;
                let short_default = range_short_message(&field, min);
                let long_default = range_long_message(&field, max);
                let custom = if message == short_default && upper_message == long_default {
                    None
                } else {
                    if message != upper_message {
                        return Err(ParseError::new(
                            "Rust-only: a range rule uses one message for both bounds",
                        ));
                    }
                    crate::ast::validate_message_text(&message, "range validation")?;
                    Some(message)
                };
                rules.push(Validation {
                    field,
                    rule: ValidationRule::Range { min, max },
                    message: custom,
                });
                index += 2;
            }
        }
    }
    Ok(rules)
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Group(char, Vec<Token>),
    Ident(String),
    Punct(char),
    Literal(String),
}

fn flatten_tokens(stream: TokenStream, out: &mut Vec<Token>) {
    for tree in stream {
        match tree {
            TokenTree::Group(group) => {
                let delimiter = match group.delimiter() {
                    Delimiter::Parenthesis => '(',
                    Delimiter::Bracket => '[',
                    Delimiter::Brace => '{',
                    Delimiter::None => ' ',
                };
                let mut inner = Vec::new();
                flatten_tokens(group.stream(), &mut inner);
                out.push(Token::Group(delimiter, inner));
            }
            TokenTree::Ident(ident) => out.push(Token::Ident(ident.to_string())),
            TokenTree::Punct(punct) => out.push(Token::Punct(punct.as_char())),
            TokenTree::Literal(literal) => out.push(Token::Literal(literal.to_string())),
        }
    }
}

fn normalized_tokens(source: &str) -> Result<Vec<Token>, ParseError> {
    let stream = TokenStream::from_str(source)
        .map_err(|error| rust_only(format!("a tokenization error: {error}")))?;
    let mut out = Vec::new();
    flatten_tokens(stream, &mut out);
    Ok(out)
}

struct ParsedController {
    structure: ItemStruct,
    implementation: Option<ItemImpl>,
    model_name: String,
}

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let comment_lines = scan_comments(source)?;
    let file = syn::parse_file(source).map_err(|error| {
        ParseError::new(format!(
            "Rust-only: syntax error outside Iron core v0: {error}"
        ))
        .at_line(error.span().start().line)
    })?;

    let mut model_structs: Vec<ItemStruct> = Vec::new();
    let mut controllers: Vec<ParsedController> = Vec::new();
    let mut functions: Vec<ItemFn> = Vec::new();
    let mut segment_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut controller_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut filters_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut sorts_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut has_many_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut belongs_to_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut html_consts: BTreeMap<String, ItemConst> = BTreeMap::new();
    let mut impls: BTreeMap<String, ItemImpl> = BTreeMap::new();
    let mut runtime_struct: Option<ItemStruct> = None;

    for item in file.items {
        match item {
            Item::Struct(structure) => {
                if structure.ident == "RuntimeError" {
                    if runtime_struct.is_some() {
                        return Err(rust_only("a second `RuntimeError` struct"));
                    }
                    runtime_struct = Some(structure);
                } else if let Some(model_name) = controller_model(&structure) {
                    controllers.push(ParsedController {
                        structure,
                        implementation: None,
                        model_name,
                    });
                } else {
                    model_structs.push(structure);
                }
            }
            Item::Fn(function) => functions.push(function),
            Item::Const(constant) => {
                let name = constant.ident.to_string();
                if let Some(prefix) = name.strip_suffix("_RESOURCE_SEGMENT") {
                    if segment_consts
                        .insert(prefix.to_string(), constant)
                        .is_some()
                    {
                        return Err(rust_only(format!(
                            "a second `{prefix}_RESOURCE_SEGMENT` const"
                        )));
                    }
                } else if let Some(prefix) = name.strip_suffix("_RESOURCE_CONTROLLER") {
                    if controller_consts
                        .insert(prefix.to_string(), constant)
                        .is_some()
                    {
                        return Err(rust_only(format!(
                            "a second `{prefix}_RESOURCE_CONTROLLER` const"
                        )));
                    }
                } else if let Some(prefix) = name.strip_suffix("_FILTERS") {
                    if filters_consts
                        .insert(prefix.to_string(), constant)
                        .is_some()
                    {
                        return Err(rust_only(format!("a second `{prefix}_FILTERS` const")));
                    }
                } else if let Some(prefix) = name.strip_suffix("_SORTS") {
                    if sorts_consts.insert(prefix.to_string(), constant).is_some() {
                        return Err(rust_only(format!("a second `{prefix}_SORTS` const")));
                    }
                } else if let Some(prefix) = name.strip_suffix("_HAS_MANY") {
                    if has_many_consts
                        .insert(prefix.to_string(), constant)
                        .is_some()
                    {
                        return Err(rust_only(format!("a second `{prefix}_HAS_MANY` const")));
                    }
                } else if let Some(prefix) = name.strip_suffix("_BELONGS_TO") {
                    if belongs_to_consts
                        .insert(prefix.to_string(), constant)
                        .is_some()
                    {
                        return Err(rust_only(format!("a second `{prefix}_BELONGS_TO` const")));
                    }
                } else if let Some(prefix) = name.strip_suffix("_RESPOND_HTML") {
                    if html_consts.insert(prefix.to_string(), constant).is_some() {
                        return Err(rust_only(format!("a second `{prefix}_RESPOND_HTML` const")));
                    }
                } else {
                    return Err(rust_only(format!("a const `{name}`")));
                }
            }
            Item::Impl(implementation) => {
                if implementation.trait_.is_some() {
                    return Err(rust_only("a trait implementation"));
                }
                if implementation.unsafety.is_some() {
                    return Err(rust_only("an unsafe implementation"));
                }
                if !implementation.generics.params.is_empty()
                    || implementation.generics.where_clause.is_some()
                {
                    return Err(rust_only("a generic implementation"));
                }
                let Some(target) = type_last_ident(&implementation.self_ty) else {
                    return Err(rust_only("an implementation for another type"));
                };
                if impls.insert(target.clone(), implementation).is_some() {
                    return Err(rust_only(format!(
                        "a second implementation block for `{target}`"
                    )));
                }
            }
            other => return Err(rust_only(describe_item(&other))),
        }
    }

    if runtime_struct.is_none() {
        return Err(rust_only("a missing fixed `RuntimeError` helper struct"));
    }
    if controllers.is_empty() {
        return Err(rust_only("a controller struct"));
    }
    if model_structs.is_empty() {
        return Err(rust_only("a model struct"));
    }

    // Unit order follows the model structs in source order.
    let mut starts: Vec<(usize, String)> = model_structs
        .iter()
        .map(|structure| {
            (
                item_start_line(structure.span(), &structure.attrs),
                structure.ident.to_string(),
            )
        })
        .collect();
    starts.sort_by_key(|(line, _)| *line);
    let model_order: Vec<String> = starts.into_iter().map(|(_, name)| name).collect();

    for controller in &mut controllers {
        let controller_name = controller.structure.ident.to_string();
        let Some(implementation) = impls.remove(&controller_name) else {
            return Err(rust_only(format!(
                "a missing implementation for `{controller_name}`"
            )));
        };
        controller.implementation = Some(implementation);
    }
    if let Some((other, _)) = impls.iter().next() {
        return Err(rust_only(format!(
            "an implementation for another type `{other}`"
        )));
    }

    let mut bank = CommentBank::new(comment_lines);

    // Program comments live above the first model struct, before a blank line.
    // A leading comment block directly above the struct belongs to the model.
    let first_model_name = model_order.first().expect("at least one model").clone();
    let first_model = model_structs
        .iter()
        .find(|structure| structure.ident == first_model_name)
        .expect("model exists");
    let first_start = item_start_line(first_model.span(), &first_model.attrs);
    let first_block = bank.take_above(first_start);
    let model_block_start = first_start.saturating_sub(first_block.len());
    let program_comments = if model_block_start >= 2 && line_is_blank(source, model_block_start - 1)
    {
        bank.take_above(model_block_start - 1)
    } else {
        Vec::new()
    };
    let mut first_model_comments = Some(first_block);

    let mut units_by_model: BTreeMap<String, Unit> = BTreeMap::new();
    let mut all_prefixes: BTreeSet<String> = BTreeSet::new();

    for model_name in &model_order {
        let model_struct = model_structs
            .iter()
            .find(|structure| structure.ident == *model_name)
            .expect("model exists");
        if !model_struct.generics.params.is_empty() || model_struct.generics.where_clause.is_some()
        {
            return Err(rust_only("a generic model struct"));
        }
        let model_comments = first_model_comments.take().unwrap_or_else(|| {
            bank.take_above(item_start_line(model_struct.span(), &model_struct.attrs))
        });
        let Fields::Named(named_fields) = &model_struct.fields else {
            return Err(rust_only("a tuple or unit model struct"));
        };
        let mut fields = Vec::new();
        for field in &named_fields.named {
            let Some(ident) = &field.ident else {
                return Err(rust_only("a tuple field in the model"));
            };
            let ty = extract_field_type(&field.ty)?;
            let start = item_start_line(field.span(), &field.attrs);
            let comments = bank.take_above(start);
            fields.push(Field {
                comments,
                name: ident.to_string(),
                ty,
            });
        }

        let helper = to_snake_case(model_name);
        let prefix = helper.to_ascii_uppercase();
        if !all_prefixes.insert(prefix.clone()) {
            return Err(rust_only(format!(
                "two resources with the same const prefix `{prefix}`"
            )));
        }
        let validate_name = format!("validate_{helper}");
        let matching: Vec<&ItemFn> = functions
            .iter()
            .filter(|function| function.sig.ident == validate_name)
            .collect();
        if matching.is_empty() {
            return Err(rust_only(format!("a `{validate_name}` function")));
        }
        if matching.len() > 1 {
            return Err(rust_only(format!("a second `{validate_name}` function")));
        }
        let validation = validation_rules(matching[0], &helper)?;
        let filters = match filters_consts.remove(&prefix) {
            Some(constant) => parse_str_slice_const(&constant)?,
            None => Vec::new(),
        };
        let sorts = match sorts_consts.remove(&prefix) {
            Some(constant) => parse_str_slice_const(&constant)?,
            None => Vec::new(),
        };
        let has_many = match has_many_consts.remove(&prefix) {
            Some(constant) => parse_str_slice_const(&constant)?,
            None => Vec::new(),
        };
        let belongs_to = match belongs_to_consts.remove(&prefix) {
            Some(constant) => Some(parse_belongs_to_const(&constant)?),
            None => None,
        };
        let html = match html_consts.remove(&prefix) {
            Some(constant) => parse_bool_const(&constant)?,
            None => false,
        };

        let Some(segment_const) = segment_consts.remove(&prefix) else {
            return Err(rust_only(format!(
                "a missing `{prefix}_RESOURCE_SEGMENT` const"
            )));
        };
        let Some(controller_const) = controller_consts.remove(&prefix) else {
            return Err(rust_only(format!(
                "a missing `{prefix}_RESOURCE_CONTROLLER` const"
            )));
        };
        let segment = parse_str_const(&segment_const)?;
        let controller_name = parse_str_const(&controller_const)?;
        let route_comments =
            bank.take_above(item_start_line(segment_const.span(), &segment_const.attrs));

        let controller = controllers
            .iter()
            .find(|controller| controller.structure.ident == controller_name)
            .ok_or_else(|| rust_only(format!("a controller struct `{controller_name}`")))?;
        if controller.model_name != *model_name {
            return Err(rust_only(format!(
                "a controller struct `{controller_name}` whose store holds another model"
            )));
        }
        if !controller.structure.generics.params.is_empty()
            || controller.structure.generics.where_clause.is_some()
        {
            return Err(rust_only("a generic controller struct"));
        }
        let controller_comments = bank.take_above(item_start_line(
            controller.structure.span(),
            &controller.structure.attrs,
        ));

        let implementation = controller
            .implementation
            .as_ref()
            .expect("controller implementation is attached");
        if implementation.items.is_empty() {
            return Err(rust_only("a controller implementation without methods"));
        }
        let mut actions = Vec::new();
        let mut saw_new = false;
        for (index, item) in implementation.items.iter().enumerate() {
            let ImplItem::Fn(method) = item else {
                return Err(rust_only(
                    "an associated item other than a controller method",
                ));
            };
            let method_name = method.sig.ident.to_string();
            if index == 0 {
                if method_name != "new" {
                    return Err(rust_only(
                        "a controller implementation that does not start with `new`",
                    ));
                }
                check_fn_supported(&method.sig, "method")?;
                saw_new = true;
                continue;
            }
            if method_name == "new" {
                return Err(rust_only("a second `new` method"));
            }
            check_fn_supported(&method.sig, "method")?;
            let comments = bank.take_above(item_start_line(method.span(), &method.attrs));
            let kind = match method_name.as_str() {
                "index" => ActionKind::Index,
                "query" => continue,
                "show" => ActionKind::Show,
                "create" => ActionKind::Create,
                "update" => {
                    ActionKind::Update(extract_condition(method, "update", false)?)
                }
                "destroy" => ActionKind::Destroy(
                    extract_condition(method, "destroy", true)?
                        .expect("destroy condition is required"),
                ),
                other => {
                    return Err(rust_only(format!(
                        "a controller method `{other}` (only index, show, create, update and destroy are supported)"
                    )))
                }
            };
            actions.push(Action { comments, kind });
        }
        if !saw_new {
            return Err(rust_only("a missing `new` constructor"));
        }

        units_by_model.insert(
            model_name.clone(),
            Unit {
                model: Model {
                    comments: model_comments,
                    name: model_name.clone(),
                    fields,
                    validation,
                    filters,
                    sorts,
                    belongs_to,
                    has_many,
                },
                resource: Resource {
                    comments: route_comments,
                    segment,
                    controller: controller_name.clone(),
                },
                controller: Controller {
                    comments: controller_comments,
                    name: controller_name,
                    model: model_name.clone(),
                    actions,
                    html,
                },
            },
        );
    }

    let mut allowed_functions: BTreeSet<String> = BTreeSet::new();
    for unit in units_by_model.values() {
        let helper = to_snake_case(&unit.model.name);
        allowed_functions.insert(format!("validate_{helper}"));
        if !unit.model.has_many.is_empty() {
            allowed_functions.insert(format!("destroy_{helper}"));
        }
        for validation in &unit.model.validation {
            if validation.rule == ValidationRule::Unique {
                allowed_functions.insert(format!("unique_{helper}_{}", validation.field));
            }
        }
    }
    if let Some(function) = functions
        .iter()
        .find(|function| !allowed_functions.contains(&function.sig.ident.to_string()))
    {
        return Err(rust_only(format!("a function `{}`", function.sig.ident)));
    }
    for (map, suffix) in [
        (&filters_consts, "_FILTERS"),
        (&sorts_consts, "_SORTS"),
        (&has_many_consts, "_HAS_MANY"),
        (&belongs_to_consts, "_BELONGS_TO"),
        (&html_consts, "_RESPOND_HTML"),
    ] {
        if let Some(prefix) = map.keys().next() {
            return Err(rust_only(format!("a const `{prefix}{suffix}`")));
        }
    }
    if let Some(prefix) = segment_consts.keys().next() {
        return Err(rust_only(format!("a const `{prefix}_RESOURCE_SEGMENT`")));
    }
    if let Some(prefix) = controller_consts.keys().next() {
        return Err(rust_only(format!("a const `{prefix}_RESOURCE_CONTROLLER`")));
    }
    if let Some(controller) = controllers
        .iter()
        .find(|controller| !model_order.contains(&controller.model_name))
    {
        return Err(rust_only(format!(
            "an extra struct `{}`",
            controller.structure.ident
        )));
    }

    bank.finish()?;

    let mut units: Vec<Unit> = Vec::new();
    for model in &model_order {
        let Some(unit) = units_by_model.remove(model) else {
            continue;
        };
        units.push(unit);
    }

    let program = Program {
        comments: program_comments,
        units,
    };
    if let Err(error) = program.validate() {
        return Err(ParseError::new(format!("Rust-only: {error}")));
    }

    let canonical = print(&program)?;
    if normalized_tokens(source)? != normalized_tokens(&canonical)? {
        return Err(ParseError::new(
            "Rust-only: a construct, signature, statement or value outside the Iron core v0 shape is present",
        ));
    }
    Ok(program)
}

pub fn print(program: &Program) -> Result<String, ParseError> {
    program.validate()?;
    let mut out = String::new();
    push_comments(&mut out, "", &program.comments, "//");
    if !program.comments.is_empty() {
        out.push('\n');
    }
    for (index, unit) in program.units.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&print_unit(unit, program));
    }
    out.push('\n');
    out.push_str("#[derive(Clone, Debug, PartialEq, Eq)]\npub struct RuntimeError {\n    pub status: u16,\n    pub message: String,\n}\n");
    Ok(out)
}

fn print_unit(unit: &Unit, program: &Program) -> String {
    let model = &unit.model;
    let resource = &unit.resource;
    let controller = &unit.controller;
    let helper = to_snake_case(&model.name);
    let prefix = helper.to_ascii_uppercase();
    let mut out = String::new();

    push_comments(&mut out, "", &model.comments, "//");
    out.push_str("#[derive(Clone, Debug, PartialEq, Eq)]\n");
    out.push_str(&format!("pub struct {} {{\n", model.name));
    for field in &model.fields {
        push_comments(&mut out, "    ", &field.comments, "//");
        out.push_str(&format!(
            "    pub {}: {},\n",
            field.name,
            field.ty.rust_name()
        ));
    }
    out.push_str("}\n\n");

    let validate_name = format!("validate_{helper}");
    out.push_str(&format!(
        "pub fn {validate_name}(post: &{}, records: &[{}]) -> Result<(), String> {{\n",
        model.name, model.name
    ));
    for validation in &model.validation {
        let message = validation.text();
        match &validation.rule {
            ValidationRule::Presence => {
                out.push_str(&format!(
                    "    if post.{}.trim().is_empty() {{\n        return Err({}.to_string());\n    }}\n",
                    validation.field,
                    quote_double(&message)
                ));
            }
            ValidationRule::Length { min, max } => {
                let short = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| length_short_message(&validation.field, *min));
                let long = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| length_long_message(&validation.field, *max));
                out.push_str(&format!(
                    "    if post.{field}.chars().count() < {min} {{\n        return Err({short}.to_string());\n    }}\n    if post.{field}.chars().count() > {max} {{\n        return Err({long}.to_string());\n    }}\n",
                    field = validation.field,
                    short = quote_double(&short),
                    long = quote_double(&long),
                ));
            }
            ValidationRule::Range { min, max } => {
                let short = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| range_short_message(&validation.field, *min));
                let long = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| range_long_message(&validation.field, *max));
                out.push_str(&format!(
                    "    if post.{field} < {min} {{\n        return Err({short}.to_string());\n    }}\n    if post.{field} > {max} {{\n        return Err({long}.to_string());\n    }}\n",
                    field = validation.field,
                    short = quote_double(&short),
                    long = quote_double(&long),
                ));
            }
            ValidationRule::Unique => {
                out.push_str(&format!(
                    "    if unique_{helper}_{field}(post, records) {{\n        return Err({}.to_string());\n    }}\n",
                    quote_double(&message),
                    field = validation.field
                ));
            }
        }
    }
    out.push_str("    Ok(())\n}\n\n");
    for validation in &model.validation {
        if validation.rule == ValidationRule::Unique {
            out.push_str(&format!(
                "fn unique_{helper}_{field}(post: &{model}, records: &[{model}]) -> bool {{\n    records.iter().any(|item| item.{field} == post.{field} && item.id != post.id)\n}}\n\n",
                field = validation.field,
                model = model.name
            ));
        }
    }

    push_comments(&mut out, "", &resource.comments, "//");
    out.push_str(&format!(
        "pub const {prefix}_RESOURCE_SEGMENT: &str = {};\n",
        quote_double(&resource.segment)
    ));
    out.push_str(&format!(
        "pub const {prefix}_RESOURCE_CONTROLLER: &str = {};\n",
        quote_double(&resource.controller)
    ));
    if !model.filters.is_empty() {
        let items: Vec<String> = model
            .filters
            .iter()
            .map(|field| quote_double(field))
            .collect();
        out.push_str(&format!(
            "pub const {prefix}_FILTERS: &[&str] = &[{}];\n",
            items.join(", ")
        ));
    }
    if !model.sorts.is_empty() {
        let items: Vec<String> = model
            .sorts
            .iter()
            .map(|field| quote_double(field))
            .collect();
        out.push_str(&format!(
            "pub const {prefix}_SORTS: &[&str] = &[{}];\n",
            items.join(", ")
        ));
    }
    if !model.has_many.is_empty() {
        let items: Vec<String> = model
            .has_many
            .iter()
            .map(|child| quote_double(child))
            .collect();
        out.push_str(&format!(
            "pub const {prefix}_HAS_MANY: &[&str] = &[{}];\n",
            items.join(", ")
        ));
    }
    if let Some(relation) = &model.belongs_to {
        out.push_str(&format!(
            "pub const {prefix}_BELONGS_TO: (&str, &str, &str) = ({}, {}, {});\n",
            quote_double(&relation.model),
            quote_double(&relation.field),
            quote_double(relation.on_delete.up_name())
        ));
    }
    if controller.html {
        out.push_str(&format!("pub const {prefix}_RESPOND_HTML: bool = true;\n"));
    }
    out.push('\n');

    push_comments(&mut out, "", &controller.comments, "//");
    out.push_str(&format!(
        "pub struct {} {{\n    records: Vec<{}>,\n    next_id: i64,\n}}\n\n",
        controller.name, model.name
    ));
    out.push_str(&format!("impl {} {{\n", controller.name));
    out.push_str(
        "    pub fn new() -> Self {\n        Self {\n            records: Vec::new(),\n            next_id: 1,\n        }\n    }\n",
    );
    if !model.filters.is_empty() || !model.sorts.is_empty() {
        out.push('\n');
        out.push_str(&format!(
            "    pub fn query(&self, limit: u32, offset: u64, filters: &[(&str, String)], sort: Option<(&str, bool)>) -> Result<Vec<{model_name}>, RuntimeError> {{\n",
            model_name = model.name
        ));
        out.push_str("        let mut active_filters: Vec<(&str, String)> = Vec::new();\n");
        out.push_str("        for (name, raw) in filters {\n            let name = *name;\n            match name {\n");
        for field_name in &model.filters {
            let field = model
                .field(field_name)
                .expect("validated filters name a field");
            match field.ty {
                crate::ast::FieldType::String => {
                    out.push_str(&format!(
                        "                {field_name:?} => active_filters.push((name, raw.clone())),\n"
                    ));
                }
                crate::ast::FieldType::Integer => {
                    out.push_str(&format!(
                        "                {field_name:?} => {{\n                    match raw.parse::<i64>() {{\n                        Ok(value) => active_filters.push((name, value.to_string())),\n                        Err(_) => {{\n                            return Err(RuntimeError {{\n                                status: 400,\n                                message: {message}.to_string(),\n                            }});\n                        }}\n                    }}\n                }}\n",
                        message = quote_double(&format!(
                            "invalid query: filter `{field_name}` needs a integer value"
                        ))
                    ));
                }
                crate::ast::FieldType::Boolean => {
                    out.push_str(&format!(
                        "                {field_name:?} => {{\n                    match raw.as_str() {{\n                        \"true\" | \"false\" => active_filters.push((name, raw.clone())),\n                        _ => {{\n                            return Err(RuntimeError {{\n                                status: 400,\n                                message: {message}.to_string(),\n                            }});\n                        }}\n                    }}\n                }}\n",
                        message = quote_double(&format!(
                            "invalid query: filter `{field_name}` needs a boolean value"
                        ))
                    ));
                }
            }
        }
        out.push_str("                _ => {\n                    return Err(RuntimeError {\n                        status: 400,\n                        message: format!(\"invalid query: unknown filter `{name}`\"),\n                    });\n                }\n            }\n        }\n");
        let sort_list: Vec<String> = model.sorts.iter().map(|name| format!("{name:?}")).collect();
        out.push_str(&format!(
            "        let sorts: &[&str] = &[{}];\n",
            sort_list.join(", ")
        ));
        out.push_str("        let sort_spec: Option<(&str, bool)> = match sort {\n            Some((field, descending)) => match field {\n");
        for field_name in &model.sorts {
            out.push_str(&format!(
                "                {field_name:?} => Some(({field_name:?}, descending)),\n"
            ));
        }
        out.push_str("                other => {\n                    let message = if sorts.is_empty() {\n                        \"invalid query: sort is not supported\".to_string()\n                    } else {\n                        format!(\"invalid query: `sort` must be one of: {}\", sorts.join(\", \"))\n                    };\n                    let _ = other;\n                    return Err(RuntimeError { status: 400, message });\n                }\n            },\n            None => None,\n        };\n");
        out.push_str(&format!(
            "        let mut records: Vec<{model_name}> = self.records.iter().filter(|record| {{\n            active_filters.iter().all(|(name, raw)| match *name {{\n",
            model_name = model.name
        ));
        for field_name in &model.filters {
            let field = model
                .field(field_name)
                .expect("validated filters name a field");
            let comparison = match field.ty {
                crate::ast::FieldType::String => format!("record.{field_name} == *raw"),
                crate::ast::FieldType::Integer => {
                    format!("record.{field_name}.to_string() == *raw")
                }
                crate::ast::FieldType::Boolean => {
                    format!("format!(\"{{}}\", record.{field_name}) == *raw")
                }
            };
            out.push_str(&format!(
                "                {field_name:?} => {comparison},\n"
            ));
        }
        out.push_str(
            "                _ => false,\n            })\n        }).cloned().collect();\n",
        );
        out.push_str("        records.sort_by(|left, right| {\n            let by_id = left.id.cmp(&right.id);\n            match sort_spec {\n");
        for field_name in &model.sorts {
            let field = model
                .field(field_name)
                .expect("validated sorts name a field");
            match field.ty {
                crate::ast::FieldType::String
                | crate::ast::FieldType::Integer
                | crate::ast::FieldType::Boolean => {
                    out.push_str(&format!(
                        "                Some(({field_name:?}, descending)) => {{\n                    let order = left.{field_name}.cmp(&right.{field_name});\n                    let order = if descending {{ order.reverse() }} else {{ order }};\n                    order.then(by_id)\n                }}\n"
                    ));
                }
            }
        }
        out.push_str("                _ => by_id,\n            }\n        });\n        Ok(records.into_iter().skip(offset as usize).take(limit as usize).collect())\n    }\n");
    }

    let model_name = &model.name;
    let not_found = quote_double(&not_found_message(model_name));
    for action in &controller.actions {
        out.push('\n');
        push_comments(&mut out, "    ", &action.comments, "//");
        match &action.kind {
            ActionKind::Index => {
                out.push_str(&format!(
                    "    pub fn index(&self, limit: u32, offset: u64) -> Vec<{model_name}> {{\n        self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()\n    }}\n"
                ));
            }
            ActionKind::Show => {
                out.push_str(&format!(
                    "    pub fn show(&self, id: i64) -> Result<{model_name}, RuntimeError> {{\n"
                ));
                out.push_str(
                    "        match self.records.iter().find(|record| record.id == id) {\n",
                );
                out.push_str("            Some(record) => Ok(record.clone()),\n");
                out.push_str(&format!(
                    "            None => Err(RuntimeError {{\n                status: 404,\n                message: {not_found}.to_string(),\n            }}),\n"
                ));
                out.push_str("        }\n    }\n");
            }
            ActionKind::Create => {
                let parent_param = match &model.belongs_to {
                    Some(relation) => format!(", parents: &[{}]", relation.model),
                    None => String::new(),
                };
                out.push_str(&format!(
                    "    pub fn create(&mut self, mut record: {model_name}{parent_param}) -> Result<{model_name}, RuntimeError> {{\n"
                ));
                out.push_str(&format!(
                    "        if let Err(message) = {validate_name}(&record, &self.records) {{\n"
                ));
                out.push_str("            return Err(RuntimeError {\n                status: 422,\n                message,\n            });\n        }\n");
                if let Some(relation) = &model.belongs_to {
                    out.push_str(&format!(
                        "        if !parents.iter().any(|parent| parent.id == record.{}) {{\n            return Err(RuntimeError {{\n                status: 422,\n                message: {}.to_string(),\n            }});\n        }}\n",
                        relation.field,
                        quote_double(&belongs_to_message(&relation.model))
                    ));
                }
                out.push_str("        record.id = self.next_id;\n        self.next_id += 1;\n        self.records.push(record.clone());\n        Ok(record)\n    }\n");
            }
            ActionKind::Update(condition) => {
                let parent_param = match &model.belongs_to {
                    Some(relation) => format!(", parents: &[{}]", relation.model),
                    None => String::new(),
                };
                out.push_str(&format!(
                    "    pub fn update(&mut self, id: i64, mut record: {model_name}{parent_param}) -> Result<{model_name}, RuntimeError> {{\n"
                ));
                out.push_str("        let index = match self.records.iter().position(|record| record.id == id) {\n            Some(index) => index,\n");
                out.push_str(&format!(
                    "            None => {{\n                return Err(RuntimeError {{\n                    status: 404,\n                    message: {not_found}.to_string(),\n                }});\n            }}\n        }};\n"
                ));
                if let Some(condition) = condition {
                    out.push_str(&format!(
                        "        if self.records[index].{} == {} {{\n",
                        condition.field,
                        format_literal(&condition.value)
                    ));
                    out.push_str(&format!(
                        "            return Err(RuntimeError {{\n                status: {},\n                message: {}.to_string(),\n            }});\n        }}\n",
                        condition.reject_status,
                        quote_double(&condition.reject_message)
                    ));
                }
                out.push_str("        record.id = id;\n");
                out.push_str(&format!(
                    "        if let Err(message) = {validate_name}(&record, &self.records) {{\n            return Err(RuntimeError {{\n                status: 422,\n                message,\n            }});\n        }}\n"
                ));
                if let Some(relation) = &model.belongs_to {
                    out.push_str(&format!(
                        "        if !parents.iter().any(|parent| parent.id == record.{}) {{\n            return Err(RuntimeError {{\n                status: 422,\n                message: {}.to_string(),\n            }});\n        }}\n",
                        relation.field,
                        quote_double(&belongs_to_message(&relation.model))
                    ));
                }
                out.push_str(
                    "        self.records[index] = record.clone();\n        Ok(record)\n    }\n",
                );
            }
            ActionKind::Destroy(condition) => {
                out.push_str(
                    "    pub fn destroy(&mut self, id: i64) -> Result<(), RuntimeError> {\n",
                );
                out.push_str("        let index = match self.records.iter().position(|record| record.id == id) {\n            Some(index) => index,\n");
                out.push_str(&format!(
                    "            None => {{\n                return Err(RuntimeError {{\n                    status: 404,\n                    message: {not_found}.to_string(),\n                }});\n            }}\n        }};\n"
                ));
                out.push_str(&format!(
                    "        if self.records[index].{} == {} {{\n",
                    condition.field,
                    format_literal(&condition.value)
                ));
                out.push_str(&format!(
                    "            return Err(RuntimeError {{\n                status: {},\n                message: {}.to_string(),\n            }});\n        }}\n",
                    condition.reject_status,
                    quote_double(&condition.reject_message)
                ));
                out.push_str("        self.records.remove(index);\n        Ok(())\n    }\n");
            }
        }
    }
    out.push_str("}\n");
    if !model.has_many.is_empty() {
        let params: Vec<String> = model
            .has_many
            .iter()
            .map(|child| {
                let child_unit = program
                    .units
                    .iter()
                    .find(|unit| &unit.model.name == child)
                    .expect("validated has_many names a child model");
                format!(
                    "child_{}: &mut {}",
                    to_snake_case(child),
                    child_unit.controller.name
                )
            })
            .collect();
        let mut signature = format!(
            "fn destroy_{helper}(controller: &mut {controller_name}, id: i64",
            controller_name = controller.name
        );
        for param in &params {
            signature.push_str(&format!(", {param}"));
        }
        signature.push_str(") -> Result<(), RuntimeError> {\n");
        out.push('\n');
        out.push_str(&signature);
        out.push_str("    let position = match controller.records.iter().position(|record| record.id == id) {\n        Some(position) => position,\n        None => {\n            return Err(RuntimeError {\n                status: 404,\n                message: ");
        out.push_str(&format!(
            "{not_found}.to_string(),\n            }});\n        }}\n    }};\n"
        ));
        let condition = unit.destroy_condition();
        out.push_str(&format!(
            "    if controller.records[position].{} == {} {{\n        return Err(RuntimeError {{\n            status: {},\n            message: {}.to_string(),\n        }});\n    }}\n",
            condition.field,
            format_literal(&condition.value),
            condition.reject_status,
            quote_double(&condition.reject_message)
        ));
        let mut cascades: Vec<(String, String, String)> = Vec::new();
        for child in &model.has_many {
            let child_unit = program
                .units
                .iter()
                .find(|unit| &unit.model.name == child)
                .expect("validated has_many names a child model");
            let relation = child_unit
                .model
                .belongs_to
                .as_ref()
                .expect("validated has_many child has belongs_to");
            let child_param = format!("child_{}", to_snake_case(child));
            match relation.on_delete {
                crate::ast::DeleteRule::Restrict => {
                    out.push_str(&format!(
                        "    if {child_param}.records.iter().any(|child| child.{} == id) {{\n        return Err(RuntimeError {{\n            status: 409,\n            message: {}.to_string(),\n        }});\n    }}\n",
                        relation.field,
                        quote_double(&restrict_message(&model.name, child))
                    ));
                }
                crate::ast::DeleteRule::Cascade => {
                    cascades.push((child_param, relation.field.clone(), child.clone()));
                }
            }
        }
        for (child_param, field, _) in &cascades {
            out.push_str(&format!(
                "    {child_param}.records.retain(|child| child.{field} != id);\n"
            ));
        }
        out.push_str("    controller.records.remove(position);\n    Ok(())\n}\n");
    }
    out
}
