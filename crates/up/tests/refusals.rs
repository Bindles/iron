use iron_up::demo::{blog_program, order_program};
use iron_up::{parse, print, ActionKind, Language};

fn refuse(language: Language, source: &str, label: &str, needle: &str) {
    let error = parse(language, source).expect_err(&format!("{label} must be refused"));
    let message = error.to_string();
    assert!(!message.is_empty(), "{label}: error message");
    assert!(
        message.starts_with("Rust-only"),
        "{label}: `{message}` should start with the Rust-only label"
    );
    assert!(
        message.contains(needle),
        "{label}: `{message}` should contain `{needle}`"
    );
}

fn mutate(language: Language, program: &iron_up::Program, from: &str, to: &str) -> String {
    let source = print(program, language).unwrap();
    assert!(
        source.contains(from),
        "test mutation source must contain `{from}`"
    );
    source.replacen(from, to, 1)
}

#[test]
fn rust_refuses_constructs_with_the_rust_only_label() {
    let program = blog_program();
    let rust = Language::Rust;

    let index_signature = "pub fn index(&self, limit: u32, offset: u64)";
    let async_method = mutate(
        rust,
        &program,
        index_signature,
        "pub async fn index(&self, limit: u32, offset: u64)",
    );
    refuse(rust, &async_method, "async fn", "Rust-only");
    refuse(rust, &async_method, "async fn names construct", "async");

    let generic_method = mutate(
        rust,
        &program,
        index_signature,
        "pub fn index<T>(&self, limit: u32, offset: u64)",
    );
    refuse(rust, &generic_method, "generic fn", "Rust-only");
    refuse(
        rust,
        &generic_method,
        "generic fn names construct",
        "generic",
    );

    let vec_field = mutate(
        rust,
        &program,
        "pub title: String,",
        "pub title: Vec<String>,",
    );
    refuse(rust, &vec_field, "Vec field", "Rust-only");
    refuse(rust, &vec_field, "Vec field names type", "Vec");

    let index_body =
        "self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()";
    let match_body = mutate(
        rust,
        &program,
        index_body,
        "match true { _ => self.records.clone() }",
    );
    refuse(rust, &match_body, "match body", "Rust-only");

    let macro_body = mutate(
        rust,
        &program,
        index_body,
        "{ println!(\"x\"); self.records.clone() }",
    );
    refuse(rust, &macro_body, "macro body", "Rust-only");

    let changed_status = mutate(rust, &program, "status: 404,", "status: 400,");
    refuse(rust, &changed_status, "changed fixed status", "Rust-only");

    let extra_method = mutate(
        rust,
        &program,
        "    pub fn destroy",
        "    pub fn preview(&self) -> Vec<Post> {\n        self.records.clone()\n    }\n\n    pub fn destroy",
    );
    refuse(rust, &extra_method, "extra method", "Rust-only");
    refuse(rust, &extra_method, "extra method names method", "preview");

    let source = print(&program, rust).unwrap();
    let with_use = format!("use std::collections::HashMap;\n\n{source}");
    refuse(rust, &with_use, "use declaration", "Rust-only");

    let with_trait = format!(
        "{source}\nimpl Clone for PostsController {{\n    fn clone(&self) -> Self {{ todo!() }}\n}}\n"
    );
    refuse(rust, &with_trait, "trait impl", "Rust-only");

    let with_doc = format!("/// document the demo\n{source}");
    refuse(rust, &with_doc, "doc comment", "Rust-only");

    let with_block = format!("/* block comment */\n{source}");
    refuse(rust, &with_block, "block comment", "Rust-only");

    let trailing = mutate(
        rust,
        &program,
        index_body,
        "self.records.clone() // trailing",
    );
    refuse(rust, &trailing, "trailing comment", "Rust-only");

    let stray_comment = mutate(
        rust,
        &program,
        "pub fn validate_post",
        "// stray comment\npub fn validate_post",
    );
    refuse(rust, &stray_comment, "unowned comment", "Rust-only");
}

#[test]
fn ruby_refuses_constructs_outside_the_canonical_subset() {
    let program = blog_program();
    let source = print(&program, Language::Ruby).unwrap();

    let ruby_index = "  def index(limit = 100, offset = 0)\n";
    let eval_line = source.replacen(
        ruby_index,
        "  eval \"1 + 1\"\n\n  def index(limit = 100, offset = 0)\n",
        1,
    );
    refuse(
        Language::Ruby,
        &eval_line,
        "eval in Ruby",
        "outside Iron core v0",
    );

    let extra_method = source.replacen(
        ruby_index,
        "  def preview\n    1\n  end\n\n  def index(limit = 100, offset = 0)\n",
        1,
    );
    refuse(
        Language::Ruby,
        &extra_method,
        "extra Ruby method",
        "preview",
    );

    let reopened_class = format!("{source}\nclass Post\n  def extra\n  end\nend\n");
    refuse(
        Language::Ruby,
        &reopened_class,
        "reopened Ruby class",
        "`FIELDS = {`",
    );

    let single_quotes = source.replace("segment: \"posts\"", "segment: 'posts'");
    refuse(
        Language::Ruby,
        &single_quotes,
        "Ruby single-quoted string",
        "double-quoted",
    );

    let delete_line = source.replace(
        "@records.delete_at(index)",
        "eval \"@records.delete_at(index)\"",
    );
    refuse(
        Language::Ruby,
        &delete_line,
        "eval replacing core body",
        "Iron core v0",
    );
}

#[test]
fn python_refuses_constructs_outside_the_canonical_subset() {
    let program = blog_program();
    let source = print(&program, Language::Python).unwrap();

    let index_signature = "    def index(self, limit=100, offset=0):\n";
    let decorator = source.replacen(
        index_signature,
        "    @staticmethod\n    def index(self, limit=100, offset=0):\n",
        1,
    );
    refuse(
        Language::Python,
        &decorator,
        "Python decorator",
        "outside Iron core v0",
    );

    let eval_line = source.replacen(
        index_signature,
        "    eval(\"1 + 1\")\n\n    def index(self, limit=100, offset=0):\n",
        1,
    );
    refuse(
        Language::Python,
        &eval_line,
        "eval in Python",
        "outside Iron core v0",
    );

    let extra_method = source.replacen(
        index_signature,
        "    def preview(self):\n        return 1\n\n    def index(self, limit=100, offset=0):\n",
        1,
    );
    refuse(
        Language::Python,
        &extra_method,
        "extra Python method",
        "preview",
    );

    let trailing_import = format!("{source}import os\n");
    refuse(
        Language::Python,
        &trailing_import,
        "Python import",
        "outside Iron core v0",
    );

    let wrong_default = source.replacen("title: str = \"\"", "title: str = \"x\"", 1);
    refuse(
        Language::Python,
        &wrong_default,
        "non-default field value",
        "default",
    );
}

#[test]
fn python_refuses_non_canonical_indentation() {
    let program = blog_program();
    let source = print(&program, Language::Python).unwrap();

    let stripped: String = source
        .lines()
        .map(|line| format!("{}\n", line.trim_start()))
        .collect();
    refuse(
        Language::Python,
        &stripped,
        "Python stripped indentation",
        "indentation",
    );

    let over_indented: String = source
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                format!("{line}\n")
            } else {
                format!("    {line}\n")
            }
        })
        .collect();
    refuse(
        Language::Python,
        &over_indented,
        "Python over-indented source",
        "indentation",
    );

    let bad_body = source.replacen("        self.records = []", "      self.records = []", 1);
    refuse(
        Language::Python,
        &bad_body,
        "Python mixed indentation",
        "indentation",
    );
}

#[test]
fn tree_validation_refusals_use_the_rust_only_label() {
    let mut program = blog_program();
    for action in &mut program.units[0].controller.actions {
        if let ActionKind::Destroy(condition) = &mut action.kind {
            condition.reject_status = 200;
        }
    }
    let error = print(&program, Language::Up).expect_err("status 200 must be refused");
    let message = error.to_string();
    assert!(message.starts_with("Rust-only"), "{message}");
    assert!(message.contains("400 to 599"), "{message}");
}

#[test]
fn up_refuses_constructs_outside_the_declared_core() {
    let program = order_program();
    let source = print(&program, Language::Up).unwrap();

    let unknown_type = source.replacen("field customer: string", "field customer: text", 1);
    refuse(
        Language::Up,
        &unknown_type,
        "unknown UP type",
        "not supported",
    );

    let unknown_action = source.replacen(
        "  action index\n",
        "  action new\n    form\n  end\n  action index\n",
        1,
    );
    refuse(
        Language::Up,
        &unknown_action,
        "UP new action",
        "outside Iron core v0",
    );

    let unknown_rule = source.replacen("validate customer present", "validate customer length", 1);
    refuse(
        Language::Up,
        &unknown_rule,
        "unknown UP validation rule",
        "present",
    );

    let wrong_body = source.replacen("    list\n", "    all\n", 1);
    refuse(
        Language::Up,
        &wrong_body,
        "wrong UP action body",
        "expected `list`",
    );

    let stray_comment = format!("{source}\n# not attached\n");
    refuse(Language::Up, &stray_comment, "UP stray comment", "comment");

    let extra_attribute = source.replacen(
        "controller OrdersController for Order\n",
        "controller OrdersController for Order\n  before_action require_login\n",
        1,
    );
    refuse(
        Language::Up,
        &extra_attribute,
        "UP before_action",
        "outside Iron core v0",
    );

    let bad_status = source.replacen("reject 423", "reject 200", 1);
    refuse(
        Language::Up,
        &bad_status,
        "UP out-of-range reject status",
        "400 to 599",
    );
}
