//! Deterministic random core programs for the round-trip property tests.

use crate::ast::{
    Action, ActionKind, Condition, Controller, Field, FieldType, Literal, Model, Program, Resource,
    Unit, Validation, ValidationRule,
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

const UPDATE_MESSAGES: &[&str] = &[
    "Published records are locked",
    "This record can't be changed",
    "A \"final\" record cannot be updated",
    "The record is read-only",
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

fn make_condition(
    rng: &mut Rng,
    fields: &[Field],
    model_name: &str,
    messages: &[&str],
    verb: &str,
) -> Condition {
    let candidates: Vec<&Field> = fields.iter().filter(|field| field.name != "id").collect();
    let field = candidates[rng.below(candidates.len())];
    let value = match field.ty {
        FieldType::Integer => Literal::Integer(*rng.pick(INTEGER_LITERALS)),
        FieldType::String => Literal::String((*rng.pick(STRING_LITERALS)).to_string()),
        FieldType::Boolean => Literal::Bool(rng.chance(2)),
    };
    let reject_message = if rng.chance(3) {
        format!("{model_name} cannot be {verb}")
    } else {
        (*rng.pick(messages)).to_string()
    };
    Condition {
        field: field.name.clone(),
        value,
        reject_status: *rng.pick(STATUSES),
        reject_message,
    }
}

fn make_unit(rng: &mut Rng, model_name: &str, segment: &str, controller_name: &str) -> Unit {
    let mut used = vec!["id".to_string()];
    let mut selected: Vec<Field> = Vec::new();
    let first_string = *rng.pick(STRING_FIELDS);
    used.push(first_string.to_string());
    selected.push(Field {
        comments: make_comments(rng, 1),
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
            comments: make_comments(rng, 1),
            name: name.to_string(),
            ty,
        });
    }

    let mut fields = vec![Field {
        comments: make_comments(rng, 1),
        name: "id".to_string(),
        ty: FieldType::Integer,
    }];
    fields.extend(selected);
    rng.shuffle(&mut fields);

    let string_fields: Vec<String> = fields
        .iter()
        .filter(|field| field.ty == FieldType::String)
        .map(|field| field.name.clone())
        .collect();
    let mode = rng.below(4);
    let mut validation: Vec<Validation> = Vec::new();
    if mode == 1 || mode == 3 {
        let field = string_fields[rng.below(string_fields.len())].clone();
        validation.push(Validation {
            field,
            rule: ValidationRule::Presence,
        });
    }
    if mode == 2 || mode == 3 {
        let field = string_fields[rng.below(string_fields.len())].clone();
        let min = 1 + rng.below(6) as u32;
        let max = min + rng.below(12) as u32;
        validation.push(Validation {
            field,
            rule: ValidationRule::Length { min, max },
        });
    }
    if mode == 3 && rng.chance(2) {
        validation.swap(0, 1);
    }

    let destroy = make_condition(rng, &fields, model_name, MESSAGES, "deleted");
    let update = if rng.chance(2) {
        Some(make_condition(
            rng,
            &fields,
            model_name,
            UPDATE_MESSAGES,
            "updated",
        ))
    } else {
        None
    };

    let mut actions = vec![
        Action {
            comments: make_comments(rng, 1),
            kind: ActionKind::Index,
        },
        Action {
            comments: make_comments(rng, 1),
            kind: ActionKind::Show,
        },
        Action {
            comments: make_comments(rng, 1),
            kind: ActionKind::Create,
        },
        Action {
            comments: make_comments(rng, 1),
            kind: ActionKind::Update(update),
        },
        Action {
            comments: make_comments(rng, 1),
            kind: ActionKind::Destroy(destroy),
        },
    ];
    rng.shuffle(&mut actions);

    Unit {
        model: Model {
            comments: make_comments(rng, 1),
            name: model_name.to_string(),
            fields,
            validation,
        },
        resource: Resource {
            comments: make_comments(rng, 1),
            segment: segment.to_string(),
            controller: controller_name.to_string(),
        },
        controller: Controller {
            comments: make_comments(rng, 1),
            name: controller_name.to_string(),
            model: model_name.to_string(),
            actions,
        },
    }
}

/// Generate one valid random Iron core v0 program. The same seed always gives
/// the same tree. Roughly half the programs hold one unit, a quarter two and
/// a quarter three.
pub fn generate_program(seed: u64) -> Program {
    let mut rng = Rng::new(seed);
    let unit_count = match rng.below(4) {
        0 => 2,
        1 => 3,
        _ => 1,
    };
    let mut indices: Vec<usize> = (0..MODELS.len()).collect();
    rng.shuffle(&mut indices);
    let suffix = *rng.pick(CONTROLLER_SUFFIXES);
    let mut units = Vec::new();
    for index in indices.into_iter().take(unit_count) {
        let (model_name, segment) = MODELS[index];
        let controller_name = format!("{model_name}{suffix}");
        units.push(make_unit(&mut rng, model_name, segment, &controller_name));
    }
    let program = Program {
        comments: make_comments(&mut rng, 2),
        units,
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
