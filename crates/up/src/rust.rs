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
    format_literal, not_found_message, to_snake_case, validation_message, Action, ActionKind,
    Controller, DestroyCondition, Field, FieldType, Literal, Model, ParseError, Program, Resource,
    Validation, ValidationRule,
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

fn type_last_ident(ty: &Type) -> Option<String> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return None;
    };
    path.segments
        .last()
        .map(|segment| segment.ident.to_string())
}

fn validation_field(function: &ItemFn) -> Result<String, ParseError> {
    check_fn_supported(&function.sig, "function")?;
    let Some(first) = function.block.stmts.first() else {
        return Err(rust_only("a validation function without a body"));
    };
    let Stmt::Expr(Expr::If(if_expr), _) = first else {
        return Err(rust_only(
            "a validation function without the supported presence check",
        ));
    };
    let Expr::MethodCall(is_empty) = &*if_expr.cond else {
        return Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        ));
    };
    if is_empty.method != "is_empty" || !is_empty.args.is_empty() {
        return Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        ));
    }
    let Expr::MethodCall(trim) = &*is_empty.receiver else {
        return Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        ));
    };
    if trim.method != "trim" || !trim.args.is_empty() {
        return Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        ));
    }
    let Expr::Field(field) = &*trim.receiver else {
        return Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        ));
    };
    match &field.member {
        Member::Named(ident) => Ok(ident.to_string()),
        Member::Unnamed(_) => Err(rust_only(
            "a validation condition other than `.trim().is_empty()`",
        )),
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

fn extract_destroy_condition(method: &ImplItemFn) -> Result<DestroyCondition, ParseError> {
    let mut found: Option<&ExprIf> = None;
    for statement in &method.block.stmts {
        if let Stmt::Expr(Expr::If(if_expr), _) = statement {
            if found.is_some() {
                return Err(rust_only("more than one condition in destroy"));
            }
            found = Some(if_expr);
        }
    }
    let Some(if_expr) = found else {
        return Err(rust_only(
            "a destroy action without its supported condition",
        ));
    };
    let Expr::Binary(binary) = &*if_expr.cond else {
        return Err(rust_only(
            "a destroy condition other than `field == literal`",
        ));
    };
    if !matches!(binary.op, BinOp::Eq(_)) {
        return Err(rust_only("a destroy condition operator other than `==`"));
    }
    let Expr::Field(field_expr) = &*binary.left else {
        return Err(rust_only("a destroy condition field access"));
    };
    let Member::Named(ident) = &field_expr.member else {
        return Err(rust_only("a tuple field in the destroy condition"));
    };
    let field = ident.to_string();
    let value = expr_to_literal(&binary.right)?;
    let Some(Stmt::Expr(Expr::Return(ret), _)) = if_expr.then_branch.stmts.first() else {
        return Err(rust_only("a destroy condition without a reject return"));
    };
    let Some(returned) = &ret.expr else {
        return Err(rust_only("a destroy condition with a bare return"));
    };
    let (reject_status, reject_message) = parse_err_runtime_error(returned)?;
    Ok(DestroyCondition {
        field,
        value,
        reject_status,
        reject_message,
    })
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

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let comment_lines = scan_comments(source)?;
    let file = syn::parse_file(source).map_err(|error| {
        ParseError::new(format!(
            "Rust-only: syntax error outside Iron core v0: {error}"
        ))
        .at_line(error.span().start().line)
    })?;

    let mut structs: Vec<ItemStruct> = Vec::new();
    let mut functions: Vec<ItemFn> = Vec::new();
    let mut segment_const: Option<ItemConst> = None;
    let mut controller_const: Option<ItemConst> = None;
    let mut controller_impl: Option<ItemImpl> = None;
    let mut runtime_struct: Option<ItemStruct> = None;

    for item in file.items {
        match item {
            Item::Struct(structure) => {
                if structure.ident == "RuntimeError" {
                    if runtime_struct.is_some() {
                        return Err(rust_only("a second `RuntimeError` struct"));
                    }
                    runtime_struct = Some(structure);
                } else {
                    structs.push(structure);
                }
            }
            Item::Fn(function) => functions.push(function),
            Item::Const(constant) => {
                if constant.ident == "RESOURCE_SEGMENT" {
                    if segment_const.is_some() {
                        return Err(rust_only("a second `RESOURCE_SEGMENT` const"));
                    }
                    segment_const = Some(constant);
                } else if constant.ident == "RESOURCE_CONTROLLER" {
                    if controller_const.is_some() {
                        return Err(rust_only("a second `RESOURCE_CONTROLLER` const"));
                    }
                    controller_const = Some(constant);
                } else {
                    return Err(rust_only(format!("a const `{}`", constant.ident)));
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
                if controller_impl.is_some() {
                    return Err(rust_only("an extra implementation block"));
                }
                controller_impl = Some(implementation);
            }
            other => return Err(rust_only(describe_item(&other))),
        }
    }

    if runtime_struct.is_none() {
        return Err(rust_only("a missing fixed `RuntimeError` helper struct"));
    }
    let segment_const =
        segment_const.ok_or_else(|| rust_only("a missing `RESOURCE_SEGMENT` const"))?;
    let controller_const =
        controller_const.ok_or_else(|| rust_only("a missing `RESOURCE_CONTROLLER` const"))?;
    let segment = parse_str_const(&segment_const)?;
    let controller_name = parse_str_const(&controller_const)?;

    let controller_index = structs
        .iter()
        .position(|structure| structure.ident == controller_name)
        .ok_or_else(|| rust_only(format!("a controller struct `{controller_name}`")))?;
    let controller_struct = structs.remove(controller_index);
    if structs.len() != 1 {
        if structs.is_empty() {
            return Err(rust_only("a model struct"));
        }
        return Err(rust_only(format!("an extra struct `{}`", structs[1].ident)));
    }
    let model_struct = structs.remove(0);
    if !model_struct.generics.params.is_empty() || model_struct.generics.where_clause.is_some() {
        return Err(rust_only("a generic model struct"));
    }
    if !controller_struct.generics.params.is_empty()
        || controller_struct.generics.where_clause.is_some()
    {
        return Err(rust_only("a generic controller struct"));
    }
    let model_name = model_struct.ident.to_string();

    let validate_name = format!("validate_{}", to_snake_case(&model_name));
    if functions.len() != 1 || functions[0].sig.ident != validate_name {
        if let Some(other) = functions.iter().find(|f| f.sig.ident != validate_name) {
            return Err(rust_only(format!("a function `{}`", other.sig.ident)));
        }
        if functions.len() > 1 {
            return Err(rust_only("more than one top-level function"));
        }
        return Err(rust_only(format!("a `{validate_name}` function")));
    }
    let validate_fn = &functions[0];
    let validation_field = validation_field(validate_fn)?;

    let Fields::Named(named_fields) = &model_struct.fields else {
        return Err(rust_only("a tuple or unit model struct"));
    };

    let mut bank = CommentBank::new(comment_lines);
    let model_start = item_start_line(model_struct.span(), &model_struct.attrs);
    let model_comments = bank.take_above(model_start);
    let model_block_start = model_start.saturating_sub(model_comments.len());
    let program_comments = if model_block_start >= 3 && line_is_blank(source, model_block_start - 1)
    {
        bank.take_above(model_block_start - 1)
    } else {
        Vec::new()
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

    let route_comments =
        bank.take_above(item_start_line(segment_const.span(), &segment_const.attrs));

    let controller_comments = bank.take_above(item_start_line(
        controller_struct.span(),
        &controller_struct.attrs,
    ));

    let implementation =
        controller_impl.ok_or_else(|| rust_only("a missing controller implementation"))?;
    if type_last_ident(&implementation.self_ty).as_deref() != Some(controller_name.as_str()) {
        return Err(rust_only("an implementation for another type"));
    }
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
        if !saw_new {
            return Err(rust_only("a missing `new` constructor"));
        }
        check_fn_supported(&method.sig, "method")?;
        let comments = bank.take_above(item_start_line(method.span(), &method.attrs));
        let kind = match method_name.as_str() {
            "index" => ActionKind::Index,
            "show" => ActionKind::Show,
            "create" => ActionKind::Create,
            "update" => ActionKind::Update,
            "destroy" => ActionKind::Destroy(extract_destroy_condition(method)?),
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

    bank.finish()?;

    let program = Program {
        comments: program_comments,
        model: Model {
            comments: model_comments,
            name: model_name.clone(),
            fields,
            validation: Validation {
                field: validation_field,
                rule: ValidationRule::Presence,
            },
        },
        resource: Resource {
            comments: route_comments,
            segment,
            controller: controller_name.clone(),
        },
        controller: Controller {
            comments: controller_comments,
            name: controller_name,
            model: model_name,
            actions,
        },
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
    push_comments(&mut out, "", &program.model.comments, "//");
    out.push_str("#[derive(Clone, Debug, PartialEq, Eq)]\n");
    out.push_str(&format!("pub struct {} {{\n", program.model.name));
    for field in &program.model.fields {
        push_comments(&mut out, "    ", &field.comments, "//");
        out.push_str(&format!(
            "    pub {}: {},\n",
            field.name,
            field.ty.rust_name()
        ));
    }
    out.push_str("}\n\n");

    let validate_name = format!("validate_{}", to_snake_case(&program.model.name));
    out.push_str(&format!(
        "pub fn {validate_name}(post: &{}) -> Result<(), String> {{\n",
        program.model.name
    ));
    out.push_str(&format!(
        "    if post.{}.trim().is_empty() {{\n",
        program.model.validation.field
    ));
    out.push_str(&format!(
        "        return Err({}.to_string());\n",
        quote_double(&validation_message(&program.model.validation.field))
    ));
    out.push_str("    }\n    Ok(())\n}\n\n");

    push_comments(&mut out, "", &program.resource.comments, "//");
    out.push_str(&format!(
        "pub const RESOURCE_SEGMENT: &str = {};\n",
        quote_double(&program.resource.segment)
    ));
    out.push_str(&format!(
        "pub const RESOURCE_CONTROLLER: &str = {};\n\n",
        quote_double(&program.resource.controller)
    ));

    push_comments(&mut out, "", &program.controller.comments, "//");
    out.push_str(&format!(
        "pub struct {} {{\n    records: Vec<{}>,\n    next_id: i64,\n}}\n\n",
        program.controller.name, program.model.name
    ));
    out.push_str(&format!("impl {} {{\n", program.controller.name));
    out.push_str(
        "    pub fn new() -> Self {\n        Self {\n            records: Vec::new(),\n            next_id: 1,\n        }\n    }\n",
    );

    let model = &program.model.name;
    let not_found = quote_double(&not_found_message(model));
    for action in &program.controller.actions {
        out.push('\n');
        push_comments(&mut out, "    ", &action.comments, "//");
        match &action.kind {
            ActionKind::Index => {
                out.push_str(&format!(
                    "    pub fn index(&self) -> Vec<{model}> {{\n        self.records.clone()\n    }}\n"
                ));
            }
            ActionKind::Show => {
                out.push_str(&format!(
                    "    pub fn show(&self, id: i64) -> Result<{model}, RuntimeError> {{\n"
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
                out.push_str(&format!(
                    "    pub fn create(&mut self, mut record: {model}) -> Result<{model}, RuntimeError> {{\n"
                ));
                out.push_str(&format!(
                    "        if let Err(message) = {validate_name}(&record) {{\n"
                ));
                out.push_str("            return Err(RuntimeError {\n                status: 422,\n                message,\n            });\n        }\n");
                out.push_str("        record.id = self.next_id;\n        self.next_id += 1;\n        self.records.push(record.clone());\n        Ok(record)\n    }\n");
            }
            ActionKind::Update => {
                out.push_str(&format!(
                    "    pub fn update(&mut self, id: i64, mut record: {model}) -> Result<{model}, RuntimeError> {{\n"
                ));
                out.push_str("        let slot = match self.records.iter_mut().find(|record| record.id == id) {\n            Some(slot) => slot,\n");
                out.push_str(&format!(
                    "            None => {{\n                return Err(RuntimeError {{\n                    status: 404,\n                    message: {not_found}.to_string(),\n                }});\n            }}\n        }};\n"
                ));
                out.push_str(&format!(
                    "        if let Err(message) = {validate_name}(&record) {{\n            return Err(RuntimeError {{\n                status: 422,\n                message,\n            }});\n        }}\n"
                ));
                out.push_str("        record.id = id;\n        *slot = record.clone();\n        Ok(record)\n    }\n");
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
    out.push_str("}\n\n");
    out.push_str("#[derive(Clone, Debug, PartialEq, Eq)]\npub struct RuntimeError {\n    pub status: u16,\n    pub message: String,\n}\n");
    Ok(out)
}
