//! The small demo app shown in all four forms, and its core coverage.

use crate::ast::{
    Action, ActionKind, Controller, DestroyCondition, Field, FieldType, Literal, Model, ParseError,
    Program, Resource, Validation, ValidationRule,
};
use crate::Language;

/// The blog app in the report: model, validation, route, five actions, one
/// condition. Every form in `demo/` is printed from this tree.
pub fn blog_program() -> Program {
    let program = Program {
        comments: vec![
            "Iron core v0 demo: a small blog.".to_string(),
            "One model, one resource, one controller; every form prints this tree.".to_string(),
        ],
        model: Model {
            comments: vec!["A blog post.".to_string()],
            name: "Post".to_string(),
            fields: vec![
                Field {
                    comments: vec!["Identity assigned on insert.".to_string()],
                    name: "id".to_string(),
                    ty: FieldType::Integer,
                },
                Field {
                    comments: vec!["Required title.".to_string()],
                    name: "title".to_string(),
                    ty: FieldType::String,
                },
                Field {
                    comments: vec!["Published posts cannot be deleted.".to_string()],
                    name: "published".to_string(),
                    ty: FieldType::Boolean,
                },
            ],
            validation: Validation {
                field: "title".to_string(),
                rule: ValidationRule::Presence,
            },
        },
        resource: Resource {
            comments: vec!["One REST resource: /posts.".to_string()],
            segment: "posts".to_string(),
            controller: "PostsController".to_string(),
        },
        controller: Controller {
            comments: vec!["CRUD controller for Post.".to_string()],
            name: "PostsController".to_string(),
            model: "Post".to_string(),
            actions: vec![
                Action {
                    comments: vec!["GET /posts".to_string()],
                    kind: ActionKind::Index,
                },
                Action {
                    comments: vec!["GET /posts/:id".to_string()],
                    kind: ActionKind::Show,
                },
                Action {
                    comments: vec!["POST /posts".to_string()],
                    kind: ActionKind::Create,
                },
                Action {
                    comments: vec!["PATCH /posts/:id".to_string()],
                    kind: ActionKind::Update,
                },
                Action {
                    comments: vec!["DELETE /posts/:id".to_string()],
                    kind: ActionKind::Destroy(DestroyCondition {
                        field: "published".to_string(),
                        value: Literal::Bool(true),
                        reject_status: 409,
                        reject_message: "Published posts cannot be deleted".to_string(),
                    }),
                },
            ],
        },
    };
    program.validate().expect("the demo program must be valid");
    program
}

/// A second sample with a string condition and escaped quotes in the message.
pub fn order_program() -> Program {
    let program = Program {
        comments: vec!["A small order app with a paid-order guard.".to_string()],
        model: Model {
            comments: vec!["One customer order.".to_string()],
            name: "Order".to_string(),
            fields: vec![
                Field {
                    comments: vec![],
                    name: "id".to_string(),
                    ty: FieldType::Integer,
                },
                Field {
                    comments: vec!["Customer name; required.".to_string()],
                    name: "customer".to_string(),
                    ty: FieldType::String,
                },
                Field {
                    comments: vec!["Order status.".to_string()],
                    name: "status".to_string(),
                    ty: FieldType::String,
                },
                Field {
                    comments: vec!["Units ordered.".to_string()],
                    name: "quantity".to_string(),
                    ty: FieldType::Integer,
                },
                Field {
                    comments: vec!["Whether the order is paid.".to_string()],
                    name: "paid".to_string(),
                    ty: FieldType::Boolean,
                },
            ],
            validation: Validation {
                field: "customer".to_string(),
                rule: ValidationRule::Presence,
            },
        },
        resource: Resource {
            comments: vec!["Orders resource.".to_string()],
            segment: "orders".to_string(),
            controller: "OrdersController".to_string(),
        },
        controller: Controller {
            comments: vec!["CRUD controller for Order.".to_string()],
            name: "OrdersController".to_string(),
            model: "Order".to_string(),
            actions: vec![
                Action {
                    comments: vec![],
                    kind: ActionKind::Index,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Show,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Create,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Update,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Destroy(DestroyCondition {
                        field: "status".to_string(),
                        value: Literal::String("paid".to_string()),
                        reject_status: 423,
                        reject_message: "A \"paid\" order can't be deleted".to_string(),
                    }),
                },
            ],
        },
    };
    program.validate().expect("the order sample must be valid");
    program
}

/// A third sample with an integer condition and a negative literal.
pub fn booking_program() -> Program {
    let program = Program {
        comments: vec!["A small booking app with an integer guard.".to_string()],
        model: Model {
            comments: vec!["One booking.".to_string()],
            name: "Booking".to_string(),
            fields: vec![
                Field {
                    comments: vec![],
                    name: "id".to_string(),
                    ty: FieldType::Integer,
                },
                Field {
                    comments: vec![],
                    name: "label".to_string(),
                    ty: FieldType::String,
                },
                Field {
                    comments: vec![],
                    name: "room".to_string(),
                    ty: FieldType::Integer,
                },
                Field {
                    comments: vec![],
                    name: "confirmed".to_string(),
                    ty: FieldType::Boolean,
                },
            ],
            validation: Validation {
                field: "label".to_string(),
                rule: ValidationRule::Presence,
            },
        },
        resource: Resource {
            comments: vec![],
            segment: "bookings".to_string(),
            controller: "BookingController".to_string(),
        },
        controller: Controller {
            comments: vec![],
            name: "BookingController".to_string(),
            model: "Booking".to_string(),
            actions: vec![
                Action {
                    comments: vec![],
                    kind: ActionKind::Index,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Show,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Create,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Update,
                },
                Action {
                    comments: vec![],
                    kind: ActionKind::Destroy(DestroyCondition {
                        field: "room".to_string(),
                        value: Literal::Integer(-1),
                        reject_status: 409,
                        reject_message: "Unassigned bookings cannot be deleted".to_string(),
                    }),
                },
            ],
        },
    };
    program
        .validate()
        .expect("the booking sample must be valid");
    program
}

/// Demo file names in the crate's `demo/` folder.
pub const DEMO_FILES: &[(Language, &str)] = &[
    (Language::Up, "demo/blog.up"),
    (Language::Ruby, "demo/blog.rb"),
    (Language::Python, "demo/blog.py"),
    (Language::Rust, "demo/blog.rs"),
];

/// Line coverage of a canonical UP app. An app line is a non-blank,
/// non-comment UP line. A source line is covered when it matches a code line
/// printed from the parsed core tree. Source outside the core is refused by
/// the parser, not scored as partial coverage. Infrastructure (interpreter,
/// parsers, printers) is not counted as app code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub covered_lines: usize,
    pub total_lines: usize,
}

impl Coverage {
    pub fn percent(&self) -> f64 {
        if self.total_lines == 0 {
            0.0
        } else {
            self.covered_lines as f64 * 100.0 / self.total_lines as f64
        }
    }
}

fn app_lines(source: &str) -> Vec<&str> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// Measure the core coverage of a canonical UP source. The source must parse
/// into the core tree; each app line is then checked against the canonical
/// core lines printed from that tree.
pub fn coverage_of_up(source: &str) -> Result<Coverage, ParseError> {
    let program = crate::up::parse(source)?;
    let canonical = crate::up::print(&program)?;
    let core_lines = app_lines(&canonical);
    let source_lines = app_lines(source);
    let covered_lines = source_lines
        .iter()
        .filter(|line| core_lines.contains(line))
        .count();
    Ok(Coverage {
        covered_lines,
        total_lines: source_lines.len(),
    })
}

pub fn coverage() -> Coverage {
    let program = blog_program();
    let source = crate::up::print(&program).expect("demo program is valid");
    coverage_of_up(&source).expect("the demo program is inside the core")
}
