//! The small demo apps shown in all four forms, and their core coverage.

use crate::ast::{
    Action, ActionKind, BelongsTo, Condition, Controller, DeleteRule, Field, FieldType, Literal,
    Model, ParseError, Program, Resource, Unit, Validation, ValidationRule,
};
use crate::Language;

fn field(name: &str, ty: FieldType) -> Field {
    Field {
        comments: vec![],
        name: name.to_string(),
        ty,
    }
}

fn action(kind: ActionKind) -> Action {
    Action {
        comments: vec![],
        kind,
    }
}

/// The blog app in the report: one model, one presence rule, one route, five
/// actions, one destroy guard. Every form in `demo/` is printed from this
/// tree.
pub fn blog_program() -> Program {
    let program = Program {
        comments: vec![
            "Iron core v0 demo: a small blog.".to_string(),
            "One model, one resource, one controller; every form prints this tree.".to_string(),
        ],
        units: vec![Unit {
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
                validation: vec![Validation {
                    field: "title".to_string(),
                    rule: ValidationRule::Presence,
                    message: None,
                }],
                filters: vec![],
                sorts: vec![],
                belongs_to: None,
                has_many: vec![],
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
                html: false,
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
                        kind: ActionKind::Update(None),
                    },
                    Action {
                        comments: vec!["DELETE /posts/:id".to_string()],
                        kind: ActionKind::Destroy(Condition {
                            field: "published".to_string(),
                            value: Literal::Bool(true),
                            reject_status: 409,
                            reject_message: "Published posts cannot be deleted".to_string(),
                        }),
                    },
                ],
            },
        }],
    };
    program.validate().expect("the demo program must be valid");
    program
}

/// A second sample with a string condition and escaped quotes in the message.
pub fn order_program() -> Program {
    let program = Program {
        comments: vec!["A small order app with a paid-order guard.".to_string()],
        units: vec![Unit {
            model: Model {
                comments: vec!["One customer order.".to_string()],
                name: "Order".to_string(),
                fields: vec![
                    field("id", FieldType::Integer),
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
                validation: vec![Validation {
                    field: "customer".to_string(),
                    rule: ValidationRule::Presence,
                    message: None,
                }],
                filters: vec![],
                sorts: vec![],
                belongs_to: None,
                has_many: vec![],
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
                html: false,
                actions: vec![
                    action(ActionKind::Index),
                    action(ActionKind::Show),
                    action(ActionKind::Create),
                    action(ActionKind::Update(None)),
                    action(ActionKind::Destroy(Condition {
                        field: "status".to_string(),
                        value: Literal::String("paid".to_string()),
                        reject_status: 423,
                        reject_message: "A \"paid\" order can't be deleted".to_string(),
                    })),
                ],
            },
        }],
    };
    program.validate().expect("the order sample must be valid");
    program
}

/// A third sample with an integer condition and a negative literal.
pub fn booking_program() -> Program {
    let program = Program {
        comments: vec!["A small booking app with an integer guard.".to_string()],
        units: vec![Unit {
            model: Model {
                comments: vec!["One booking.".to_string()],
                name: "Booking".to_string(),
                fields: vec![
                    field("id", FieldType::Integer),
                    field("label", FieldType::String),
                    field("room", FieldType::Integer),
                    field("confirmed", FieldType::Boolean),
                ],
                validation: vec![Validation {
                    field: "label".to_string(),
                    rule: ValidationRule::Presence,
                    message: None,
                }],
                filters: vec![],
                sorts: vec![],
                belongs_to: None,
                has_many: vec![],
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
                html: false,
                actions: vec![
                    action(ActionKind::Index),
                    action(ActionKind::Show),
                    action(ActionKind::Create),
                    action(ActionKind::Update(None)),
                    action(ActionKind::Destroy(Condition {
                        field: "room".to_string(),
                        value: Literal::Integer(-1),
                        reject_status: 409,
                        reject_message: "Unassigned bookings cannot be deleted".to_string(),
                    })),
                ],
            },
        }],
    };
    program
        .validate()
        .expect("the booking sample must be valid");
    program
}

/// A sample with a length rule in front of a presence rule and an update
/// guard next to the destroy guard.
pub fn article_program() -> Program {
    let program = Program {
        comments: vec!["Article demo: two validation rules and an update guard.".to_string()],
        units: vec![Unit {
            model: Model {
                comments: vec!["One article.".to_string()],
                name: "Article".to_string(),
                fields: vec![
                    field("id", FieldType::Integer),
                    Field {
                        comments: vec!["Title with 3 to 40 characters.".to_string()],
                        name: "title".to_string(),
                        ty: FieldType::String,
                    },
                    Field {
                        comments: vec!["Published articles are locked.".to_string()],
                        name: "published".to_string(),
                        ty: FieldType::Boolean,
                    },
                ],
                validation: vec![
                    Validation {
                        field: "title".to_string(),
                        rule: ValidationRule::Length { min: 3, max: 40 },
                        message: None,
                    },
                    Validation {
                        field: "title".to_string(),
                        rule: ValidationRule::Presence,
                        message: None,
                    },
                ],
                filters: vec![],
                sorts: vec![],
                belongs_to: None,
                has_many: vec![],
            },
            resource: Resource {
                comments: vec!["Articles resource.".to_string()],
                segment: "articles".to_string(),
                controller: "ArticlesController".to_string(),
            },
            controller: Controller {
                comments: vec!["CRUD controller for Article.".to_string()],
                name: "ArticlesController".to_string(),
                model: "Article".to_string(),
                html: false,
                actions: vec![
                    action(ActionKind::Index),
                    action(ActionKind::Show),
                    action(ActionKind::Create),
                    action(ActionKind::Update(Some(Condition {
                        field: "published".to_string(),
                        value: Literal::Bool(true),
                        reject_status: 423,
                        reject_message: "Published articles are locked".to_string(),
                    }))),
                    action(ActionKind::Destroy(Condition {
                        field: "published".to_string(),
                        value: Literal::Bool(true),
                        reject_status: 409,
                        reject_message: "Published articles cannot be deleted".to_string(),
                    })),
                ],
            },
        }],
    };
    program
        .validate()
        .expect("the article sample must be valid");
    program
}

/// A two-resource sample: posts and comments, each with its own store,
/// next_id, validation rules and guards.
pub fn catalog_program() -> Program {
    let program = Program {
        comments: vec!["Catalog demo: two resources in one tree.".to_string()],
        units: vec![
            Unit {
                model: Model {
                    comments: vec!["A post.".to_string()],
                    name: "Post".to_string(),
                    fields: vec![
                        field("id", FieldType::Integer),
                        field("title", FieldType::String),
                        field("published", FieldType::Boolean),
                    ],
                    validation: vec![Validation {
                        field: "title".to_string(),
                        rule: ValidationRule::Presence,
                        message: None,
                    }],
                    filters: vec![],
                    sorts: vec![],
                    belongs_to: None,
                    has_many: vec![],
                },
                resource: Resource {
                    comments: vec!["Posts resource.".to_string()],
                    segment: "posts".to_string(),
                    controller: "PostsController".to_string(),
                },
                controller: Controller {
                    comments: vec!["CRUD controller for Post.".to_string()],
                    name: "PostsController".to_string(),
                    model: "Post".to_string(),
                    html: false,
                    actions: vec![
                        action(ActionKind::Index),
                        action(ActionKind::Show),
                        action(ActionKind::Create),
                        action(ActionKind::Update(None)),
                        action(ActionKind::Destroy(Condition {
                            field: "published".to_string(),
                            value: Literal::Bool(true),
                            reject_status: 409,
                            reject_message: "Published posts cannot be deleted".to_string(),
                        })),
                    ],
                },
            },
            Unit {
                model: Model {
                    comments: vec!["A comment on a post.".to_string()],
                    name: "Comment".to_string(),
                    fields: vec![
                        field("id", FieldType::Integer),
                        field("body", FieldType::String),
                        field("pinned", FieldType::Boolean),
                    ],
                    validation: vec![
                        Validation {
                            field: "body".to_string(),
                            rule: ValidationRule::Presence,
                            message: None,
                        },
                        Validation {
                            field: "body".to_string(),
                            rule: ValidationRule::Length { min: 2, max: 200 },
                            message: None,
                        },
                    ],
                    filters: vec![],
                    sorts: vec![],
                    belongs_to: None,
                    has_many: vec![],
                },
                resource: Resource {
                    comments: vec!["Comments resource.".to_string()],
                    segment: "comments".to_string(),
                    controller: "CommentsController".to_string(),
                },
                controller: Controller {
                    comments: vec!["CRUD controller for Comment.".to_string()],
                    name: "CommentsController".to_string(),
                    model: "Comment".to_string(),
                    html: false,
                    actions: vec![
                        action(ActionKind::Index),
                        action(ActionKind::Show),
                        action(ActionKind::Create),
                        action(ActionKind::Update(Some(Condition {
                            field: "pinned".to_string(),
                            value: Literal::Bool(true),
                            reject_status: 423,
                            reject_message: "Pinned comments are locked".to_string(),
                        }))),
                        action(ActionKind::Destroy(Condition {
                            field: "pinned".to_string(),
                            value: Literal::Bool(true),
                            reject_status: 409,
                            reject_message: "Pinned comments cannot be deleted".to_string(),
                        })),
                    ],
                },
            },
        ],
    };
    program
        .validate()
        .expect("the catalog sample must be valid");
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
/// The studio app: three related units with filters, sorts, unique and range
/// rules, custom messages, cascade and restrict deletes, and an opt-in HTML
/// controller.
pub fn studio_program() -> Program {
    let post_controller = Controller {
        comments: vec!["CRUD controller for Post.".to_string()],
        name: "PostsController".to_string(),
        model: "Post".to_string(),
        html: true,
        actions: vec![
            action(ActionKind::Index),
            action(ActionKind::Show),
            action(ActionKind::Create),
            action(ActionKind::Update(Some(Condition {
                field: "published".to_string(),
                value: Literal::Bool(true),
                reject_status: 423,
                reject_message: "Published posts are locked".to_string(),
            }))),
            action(ActionKind::Destroy(Condition {
                field: "published".to_string(),
                value: Literal::Bool(true),
                reject_status: 409,
                reject_message: "Published posts cannot be deleted".to_string(),
            })),
        ],
    };
    let comment_controller = Controller {
        comments: vec!["CRUD controller for Comment.".to_string()],
        name: "CommentsController".to_string(),
        model: "Comment".to_string(),
        html: false,
        actions: vec![
            action(ActionKind::Index),
            action(ActionKind::Show),
            action(ActionKind::Create),
            action(ActionKind::Update(Some(Condition {
                field: "pinned".to_string(),
                value: Literal::Bool(true),
                reject_status: 423,
                reject_message: "Pinned comments are locked".to_string(),
            }))),
            action(ActionKind::Destroy(Condition {
                field: "pinned".to_string(),
                value: Literal::Bool(true),
                reject_status: 409,
                reject_message: "Pinned comments cannot be deleted".to_string(),
            })),
        ],
    };
    let note_controller = Controller {
        comments: vec!["CRUD controller for Note.".to_string()],
        name: "NotesController".to_string(),
        model: "Note".to_string(),
        html: false,
        actions: vec![
            action(ActionKind::Index),
            action(ActionKind::Show),
            action(ActionKind::Create),
            action(ActionKind::Update(None)),
            action(ActionKind::Destroy(Condition {
                field: "text".to_string(),
                value: Literal::String("locked".to_string()),
                reject_status: 409,
                reject_message: "Locked notes cannot be deleted".to_string(),
            })),
        ],
    };
    let program = Program {
        comments: vec!["Iron core studio sample: related units.".to_string()],
        units: vec![
            Unit {
                model: Model {
                    comments: vec!["A studio post.".to_string()],
                    name: "Post".to_string(),
                    fields: vec![
                        field("id", FieldType::Integer),
                        field("title", FieldType::String),
                        field("published", FieldType::Boolean),
                        field("views", FieldType::Integer),
                    ],
                    validation: vec![
                        Validation {
                            field: "title".to_string(),
                            rule: ValidationRule::Presence,
                            message: None,
                        },
                        Validation {
                            field: "title".to_string(),
                            rule: ValidationRule::Length { min: 2, max: 80 },
                            message: None,
                        },
                        Validation {
                            field: "views".to_string(),
                            rule: ValidationRule::Range { min: 0, max: 10000 },
                            message: None,
                        },
                        Validation {
                            field: "title".to_string(),
                            rule: ValidationRule::Unique,
                            message: Some("A post with that title already exists".to_string()),
                        },
                    ],
                    filters: vec!["published".to_string(), "title".to_string()],
                    sorts: vec!["title".to_string(), "views".to_string()],
                    belongs_to: None,
                    has_many: vec!["Comment".to_string(), "Note".to_string()],
                },
                resource: Resource {
                    comments: vec!["One REST resource: /posts.".to_string()],
                    segment: "posts".to_string(),
                    controller: "PostsController".to_string(),
                },
                controller: post_controller,
            },
            Unit {
                model: Model {
                    comments: vec!["A comment on a post.".to_string()],
                    name: "Comment".to_string(),
                    fields: vec![
                        field("id", FieldType::Integer),
                        field("body", FieldType::String),
                        field("pinned", FieldType::Boolean),
                        field("post_id", FieldType::Integer),
                    ],
                    validation: vec![
                        Validation {
                            field: "body".to_string(),
                            rule: ValidationRule::Presence,
                            message: None,
                        },
                        Validation {
                            field: "body".to_string(),
                            rule: ValidationRule::Length { min: 2, max: 200 },
                            message: None,
                        },
                    ],
                    filters: vec!["post_id".to_string(), "pinned".to_string()],
                    sorts: vec!["id".to_string()],
                    belongs_to: Some(BelongsTo {
                        model: "Post".to_string(),
                        field: "post_id".to_string(),
                        on_delete: DeleteRule::Cascade,
                    }),
                    has_many: vec![],
                },
                resource: Resource {
                    comments: vec!["One REST resource: /comments.".to_string()],
                    segment: "comments".to_string(),
                    controller: "CommentsController".to_string(),
                },
                controller: comment_controller,
            },
            Unit {
                model: Model {
                    comments: vec!["A note on a post.".to_string()],
                    name: "Note".to_string(),
                    fields: vec![
                        field("id", FieldType::Integer),
                        field("text", FieldType::String),
                        field("archived", FieldType::Boolean),
                        field("post_id", FieldType::Integer),
                    ],
                    validation: vec![Validation {
                        field: "text".to_string(),
                        rule: ValidationRule::Presence,
                        message: None,
                    }],
                    filters: vec!["post_id".to_string()],
                    sorts: vec!["id".to_string()],
                    belongs_to: Some(BelongsTo {
                        model: "Post".to_string(),
                        field: "post_id".to_string(),
                        on_delete: DeleteRule::Restrict,
                    }),
                    has_many: vec![],
                },
                resource: Resource {
                    comments: vec!["One REST resource: /notes.".to_string()],
                    segment: "notes".to_string(),
                    controller: "NotesController".to_string(),
                },
                controller: note_controller,
            },
        ],
    };
    program
        .validate()
        .expect("the studio sample is a valid core tree");
    program
}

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
