//! Deterministic random core programs for the round-trip property tests.

use crate::ast::{
    Action, ActionKind, Controller, DestroyCondition, Field, FieldType, Literal, Model, Program,
    Resource, Validation, ValidationRule,
};

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.state;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.state = value;
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let other = self.below(index + 1);
            items.swap(index, other);
        }
    }
}

const MODELS: &[(&str, &str)] = &[
    ("Post", "posts"),
    ("Order", "orders"),
    ("Note", "notes"),
    ("Task", "tasks"),
    ("Book", "books"),
    ("Invoice", "invoices"),
    ("Recipe", "recipes"),
    ("Ticket", "tickets"),
    ("BlogPost", "blog_posts"),
    ("Project", "projects"),
    ("Article", "articles"),
    ("Lesson", "lessons"),
];

const CONTROLLER_SUFFIXES: &[&str] = &[
    "Controller",
    "ApiController",
    "AdminController",
    "WebController",
];

const STRING_FIELDS: &[&str] = &[
    "title", "body", "name", "label", "note", "slug", "summary", "code", "category", "message",
];

const INTEGER_FIELDS: &[&str] = &[
    "views", "stock", "quantity", "score", "rank", "count", "position", "number", "total",
];

const BOOLEAN_FIELDS: &[&str] = &[
    "published",
    "active",
    "paid",
    "featured",
    "archived",
    "visible",
    "locked",
    "ready",
];

const COMMENT_POOL: &[&str] = &[
    "Keep this note.",
    "Names and order matter.",
    "Can't drop this note.",
    "Checked by round trip.",
    "Second note: edit me.",
    "One line only.",
];

const STRING_LITERALS: &[&str] = &["archived", "draft", "locked", "final", "open", "in review"];

const INTEGER_LITERALS: &[i64] = &[-5, -1, 0, 1, 2, 5, 7, 10];

const STATUSES: &[u16] = &[400, 403, 409, 422, 423];

const MESSAGES: &[&str] = &[
    "Published posts cannot be deleted",
    "This record can't be deleted",
    "A locked record is protected",
    "The record is still in use",
    "A \"final\" record cannot be deleted",
];

fn make_comments(rng: &mut Rng, max: usize) -> Vec<String> {
    let count = rng.below(max + 1);
    let mut comments = Vec::new();
    for index in 0..count {
        if rng.chance(12) {
            comments.push(String::new());
        } else {
            let base = *rng.pick(COMMENT_POOL);
            if index == 0 {
                comments.push(base.to_string());
            } else {
                comments.push(format!("{base} ({index})"));
            }
        }
    }
    comments
}

/// Generate one valid random Iron core v0 program. The same seed always gives
/// the same tree.
pub fn generate_program(seed: u64) -> Program {
    let mut rng = Rng::new(seed);
    let (model_name, segment) = *rng.pick(MODELS);
    let suffix = *rng.pick(CONTROLLER_SUFFIXES);
    let controller_name = format!("{model_name}{suffix}");

    let mut used = vec!["id".to_string()];
    let mut selected: Vec<Field> = Vec::new();
    let first_string = *rng.pick(STRING_FIELDS);
    used.push(first_string.to_string());
    selected.push(Field {
        comments: make_comments(&mut rng, 1),
        name: first_string.to_string(),
        ty: FieldType::String,
    });

    let extra_count = rng.below(4);
    while selected.len() < 1 + extra_count {
        let (name, ty) = match rng.below(3) {
            0 => (*rng.pick(STRING_FIELDS), FieldType::String),
            1 => (*rng.pick(INTEGER_FIELDS), FieldType::Integer),
            _ => (*rng.pick(BOOLEAN_FIELDS), FieldType::Boolean),
        };
        if used.iter().any(|existing| existing == name) {
            continue;
        }
        used.push(name.to_string());
        selected.push(Field {
            comments: make_comments(&mut rng, 1),
            name: name.to_string(),
            ty,
        });
    }

    let mut fields = vec![Field {
        comments: make_comments(&mut rng, 1),
        name: "id".to_string(),
        ty: FieldType::Integer,
    }];
    fields.extend(selected);
    rng.shuffle(&mut fields);

    let string_fields: Vec<&Field> = fields
        .iter()
        .filter(|field| field.ty == FieldType::String)
        .collect();
    let validation_index = rng.below(string_fields.len());
    let validation_field = string_fields[validation_index].name.clone();
    let condition_candidates: Vec<&Field> =
        fields.iter().filter(|field| field.name != "id").collect();
    let condition_index = rng.below(condition_candidates.len());
    let condition_field = condition_candidates[condition_index];
    let condition_value = match condition_field.ty {
        FieldType::Integer => Literal::Integer(*rng.pick(INTEGER_LITERALS)),
        FieldType::String => Literal::String((*rng.pick(STRING_LITERALS)).to_string()),
        FieldType::Boolean => Literal::Bool(rng.chance(2)),
    };
    let reject_message = if rng.chance(3) {
        format!("{model_name} cannot be deleted")
    } else {
        (*rng.pick(MESSAGES)).to_string()
    };
    let condition = DestroyCondition {
        field: condition_field.name.clone(),
        value: condition_value,
        reject_status: *rng.pick(STATUSES),
        reject_message,
    };

    let mut actions = vec![
        Action {
            comments: make_comments(&mut rng, 1),
            kind: ActionKind::Index,
        },
        Action {
            comments: make_comments(&mut rng, 1),
            kind: ActionKind::Show,
        },
        Action {
            comments: make_comments(&mut rng, 1),
            kind: ActionKind::Create,
        },
        Action {
            comments: make_comments(&mut rng, 1),
            kind: ActionKind::Update,
        },
        Action {
            comments: make_comments(&mut rng, 1),
            kind: ActionKind::Destroy(condition),
        },
    ];
    rng.shuffle(&mut actions);

    let program = Program {
        comments: make_comments(&mut rng, 2),
        model: Model {
            comments: make_comments(&mut rng, 1),
            name: model_name.to_string(),
            fields,
            validation: Validation {
                field: validation_field,
                rule: ValidationRule::Presence,
            },
        },
        resource: Resource {
            comments: make_comments(&mut rng, 1),
            segment: segment.to_string(),
            controller: controller_name.clone(),
        },
        controller: Controller {
            comments: make_comments(&mut rng, 1),
            name: controller_name,
            model: model_name.to_string(),
            actions,
        },
    };
    program
        .validate()
        .expect("the random generator must produce valid core programs");
    program
}

/// Generate `count` programs with seeds `1..=count`.
pub fn generate_programs(count: usize) -> Vec<Program> {
    (1..=count as u64).map(generate_program).collect()
}
