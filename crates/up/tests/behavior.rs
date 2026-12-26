use iron_up::compiled::{
    behavior_json, behavior_script, compare_interpreter_with_compiled, interpreter_lines,
};
use iron_up::demo::{
    article_program, blog_program, booking_program, catalog_program, order_program, studio_program,
};
use iron_up::random::{generate_program, generate_programs};
use iron_up::{Interpreter, Record, Request, Value};

fn post(title: &str, published: bool) -> Record {
    let program = blog_program();
    Record::from_pairs(
        &program,
        "posts",
        &[
            ("title", Value::String(title.to_string())),
            ("published", Value::Bool(published)),
        ],
    )
    .unwrap()
}

fn index(resource: &str, limit: u32, offset: u64) -> Request {
    Request::Index {
        resource: resource.to_string(),
        limit,
        offset,
        filters: Vec::new(),
        sort: None,
    }
}

#[test]
fn interpreter_runs_crud_validation_and_the_condition() {
    let mut interpreter = Interpreter::new(blog_program()).unwrap();

    let response = interpreter.handle(&index("posts", 100, 0));
    assert_eq!(response.canonical(interpreter.program().model()), "200 []");

    let invalid = interpreter.handle(&Request::Create {
        resource: "posts".to_string(),
        record: post("   ", false),
    });
    assert_eq!(
        invalid.canonical(interpreter.program().model()),
        "422 error=\"Title can't be blank\""
    );

    let created = interpreter.handle(&Request::Create {
        resource: "posts".to_string(),
        record: post("Hello", true),
    });
    assert_eq!(
        created.canonical(interpreter.program().model()),
        "201 {id=1, title=\"Hello\", published=true}"
    );

    let destroyed = interpreter.handle(&Request::Destroy {
        resource: "posts".to_string(),
        id: 1,
    });
    assert_eq!(
        destroyed.canonical(interpreter.program().model()),
        "409 error=\"Published posts cannot be deleted\""
    );
    let shown = interpreter.handle(&Request::Show {
        resource: "posts".to_string(),
        id: 1,
    });
    assert_eq!(
        shown.canonical(interpreter.program().model()),
        "200 {id=1, title=\"Hello\", published=true}"
    );

    // The failed create did not consume id 1; the second create gets id 2.
    let draft = interpreter.handle(&Request::Create {
        resource: "posts".to_string(),
        record: post("Draft", false),
    });
    assert_eq!(
        draft.canonical(interpreter.program().model()),
        "201 {id=2, title=\"Draft\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Destroy {
                resource: "posts".to_string(),
                id: 2,
            })
            .canonical(interpreter.program().model()),
        "204"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show {
                resource: "posts".to_string(),
                id: 2,
            })
            .canonical(interpreter.program().model()),
        "404 error=\"Post not found\""
    );

    let invalid_update = interpreter.handle(&Request::Update {
        resource: "posts".to_string(),
        id: 1,
        record: post("  ", false),
    });
    assert_eq!(
        invalid_update.canonical(interpreter.program().model()),
        "422 error=\"Title can't be blank\""
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show {
                resource: "posts".to_string(),
                id: 1,
            })
            .canonical(interpreter.program().model()),
        "200 {id=1, title=\"Hello\", published=true}"
    );

    let updated = interpreter.handle(&Request::Update {
        resource: "posts".to_string(),
        id: 1,
        record: post("Updated", false),
    });
    assert_eq!(
        updated.canonical(interpreter.program().model()),
        "200 {id=1, title=\"Updated\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Destroy {
                resource: "posts".to_string(),
                id: 1,
            })
            .canonical(interpreter.program().model()),
        "204"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show {
                resource: "posts".to_string(),
                id: 1,
            })
            .canonical(interpreter.program().model()),
        "404 error=\"Post not found\""
    );
    assert_eq!(
        interpreter
            .handle(&Request::Update {
                resource: "posts".to_string(),
                id: 99,
                record: post("Missing", false),
            })
            .canonical(interpreter.program().model()),
        "404 error=\"Post not found\""
    );

    // ids do not repeat after deletion.
    let third = interpreter.handle(&Request::Create {
        resource: "posts".to_string(),
        record: post("Third", false),
    });
    assert_eq!(
        third.canonical(interpreter.program().model()),
        "201 {id=3, title=\"Third\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&index("posts", 100, 0))
            .canonical(interpreter.program().model()),
        "200 [{id=3, title=\"Third\", published=false}]"
    );
}

#[test]
fn interpreter_lists_in_id_order_with_limit_and_offset() {
    let mut interpreter = Interpreter::new(blog_program()).unwrap();
    for name in ["One", "Two", "Three"] {
        let response = interpreter.handle(&Request::Create {
            resource: "posts".to_string(),
            record: post(name, false),
        });
        assert_eq!(response.status, 201);
    }
    let page = interpreter.handle(&index("posts", 2, 0));
    assert_eq!(
        page.canonical(interpreter.program().model()),
        "200 [{id=1, title=\"One\", published=false}, {id=2, title=\"Two\", published=false}]"
    );
    let page = interpreter.handle(&index("posts", 2, 1));
    assert_eq!(
        page.canonical(interpreter.program().model()),
        "200 [{id=2, title=\"Two\", published=false}, {id=3, title=\"Three\", published=false}]"
    );
    let page = interpreter.handle(&index("posts", 100, 10));
    assert_eq!(page.canonical(interpreter.program().model()), "200 []");
}

#[test]
fn interpreter_checks_length_rules_in_declared_order() {
    let mut interpreter = Interpreter::new(article_program()).unwrap();
    let program = interpreter.program().clone();
    let article = |title: &str, published: bool| {
        Record::from_pairs(
            &program,
            "articles",
            &[
                ("title", Value::String(title.to_string())),
                ("published", Value::Bool(published)),
            ],
        )
        .unwrap()
    };
    // The article sample declares length before presence.
    let too_short = interpreter.handle(&Request::Create {
        resource: "articles".to_string(),
        record: article("ab", false),
    });
    assert_eq!(
        too_short.canonical(interpreter.program().model()),
        "422 error=\"Title is too short (minimum is 3 characters)\""
    );
    let blank = interpreter.handle(&Request::Create {
        resource: "articles".to_string(),
        record: article("", false),
    });
    assert_eq!(
        blank.canonical(interpreter.program().model()),
        "422 error=\"Title is too short (minimum is 3 characters)\""
    );
    let too_long = interpreter.handle(&Request::Create {
        resource: "articles".to_string(),
        record: article(&"A".repeat(41), false),
    });
    assert_eq!(
        too_long.canonical(interpreter.program().model()),
        "422 error=\"Title is too long (maximum is 40 characters)\""
    );
    // Unicode scalar count, untrimmed: 3 emoji are 3 characters.
    let emoji = interpreter.handle(&Request::Create {
        resource: "articles".to_string(),
        record: article("😀😀😀", true),
    });
    assert_eq!(emoji.status, 201);
    // The update guard runs after the record is found and before validation.
    let guarded = interpreter.handle(&Request::Update {
        resource: "articles".to_string(),
        id: 1,
        record: article("", false),
    });
    assert_eq!(
        guarded.canonical(interpreter.program().model()),
        "423 error=\"Published articles are locked\""
    );
    let missing = interpreter.handle(&Request::Update {
        resource: "articles".to_string(),
        id: 99,
        record: article("", false),
    });
    assert_eq!(
        missing.canonical(interpreter.program().model()),
        "404 error=\"Article not found\""
    );
    let draft = interpreter.handle(&Request::Create {
        resource: "articles".to_string(),
        record: article("Hello", false),
    });
    assert_eq!(draft.status, 201);
    let updated = interpreter.handle(&Request::Update {
        resource: "articles".to_string(),
        id: 2,
        record: article("Updated title", false),
    });
    assert_eq!(updated.status, 200);
}

#[test]
fn interpreter_keeps_separate_stores_per_resource() {
    let mut interpreter = Interpreter::new(catalog_program()).unwrap();
    let post = Record::from_pairs(
        interpreter.program(),
        "posts",
        &[
            ("title", Value::String("Hello".to_string())),
            ("published", Value::Bool(false)),
        ],
    )
    .unwrap();
    let comment = Record::from_pairs(
        interpreter.program(),
        "comments",
        &[
            ("body", Value::String("A comment".to_string())),
            ("pinned", Value::Bool(false)),
        ],
    )
    .unwrap();
    let created_post = interpreter.handle(&Request::Create {
        resource: "posts".to_string(),
        record: post,
    });
    assert_eq!(
        created_post.canonical(&interpreter.program().unit_for("posts").unwrap().model),
        "201 {id=1, title=\"Hello\", published=false}"
    );
    let created_comment = interpreter.handle(&Request::Create {
        resource: "comments".to_string(),
        record: comment,
    });
    assert_eq!(
        created_comment.canonical(&interpreter.program().unit_for("comments").unwrap().model),
        "201 {id=1, body=\"A comment\", pinned=false}"
    );
    let listed_posts = interpreter.handle(&index("posts", 100, 0));
    assert_eq!(
        listed_posts.canonical(&interpreter.program().unit_for("posts").unwrap().model),
        "200 [{id=1, title=\"Hello\", published=false}]"
    );
    let listed_comments = interpreter.handle(&index("comments", 100, 0));
    assert_eq!(
        listed_comments.canonical(&interpreter.program().unit_for("comments").unwrap().model),
        "200 [{id=1, body=\"A comment\", pinned=false}]"
    );
    assert_eq!(interpreter.records_for("posts").len(), 1);
    assert_eq!(interpreter.records_for("comments").len(), 1);
}

#[test]
fn sample_scripts_cover_validation_conditions_and_missing_records() {
    let programs = [
        blog_program(),
        order_program(),
        booking_program(),
        article_program(),
        catalog_program(),
        studio_program(),
    ];
    for program in &programs {
        let script = behavior_script(program).unwrap();
        let lines = interpreter_lines(program, &script).unwrap();
        assert_eq!(lines.len(), script.len());
        assert!(lines.first().unwrap().starts_with("200 []"));
        assert!(
            lines.iter().any(|line| line.starts_with("422 error=")),
            "{:?} script has a validation failure",
            program.model().name
        );
        assert!(
            lines.iter().any(|line| line.starts_with("404 error=")),
            "{:?} script has a missing record",
            program.model().name
        );
        assert!(
            lines.iter().any(|line| line == "204"),
            "{:?} script deletes a record",
            program.model().name
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("409 error=") || line.starts_with("423 error=")),
            "{:?} script exercises a guard",
            program.model().name
        );
    }

    let order_lines = interpreter_lines(
        &order_program(),
        &behavior_script(&order_program()).unwrap(),
    )
    .unwrap();
    assert!(
        order_lines
            .iter()
            .any(|line| line == "423 error=\"A \\\"paid\\\" order can't be deleted\""),
        "the order condition uses the escaped-quote message: {order_lines:?}"
    );

    let booking_lines = interpreter_lines(
        &booking_program(),
        &behavior_script(&booking_program()).unwrap(),
    )
    .unwrap();
    assert!(
        booking_lines
            .iter()
            .any(|line| line == "409 error=\"Unassigned bookings cannot be deleted\""),
        "the booking condition fires for room == -1: {booking_lines:?}"
    );

    let article_lines = interpreter_lines(
        &article_program(),
        &behavior_script(&article_program()).unwrap(),
    )
    .unwrap();
    assert!(
        article_lines
            .iter()
            .any(|line| line == "422 error=\"Title is too short (minimum is 3 characters)\""),
        "the article script exercises the short message: {article_lines:?}"
    );
    assert!(
        article_lines
            .iter()
            .any(|line| line == "422 error=\"Title is too long (maximum is 40 characters)\""),
        "the article script exercises the long message: {article_lines:?}"
    );
    assert!(
        article_lines
            .iter()
            .any(|line| line == "423 error=\"Published articles are locked\""),
        "the article script exercises the update guard: {article_lines:?}"
    );
    let guarded_update = behavior_script(&article_program()).unwrap();
    let position = guarded_update
        .iter()
        .position(|request| {
            matches!(request, Request::Update { resource, id, .. } if resource == "articles" && *id == 3)
        })
        .expect("the article script updates the guarded record");
    assert!(
        article_lines[position] == "423 error=\"Published articles are locked\"",
        "the update guard rejects before validation: {}",
        article_lines[position]
    );
}

#[test]
fn behavior_json_lists_method_path_and_body_per_step() {
    let program = blog_program();
    let text = behavior_json(&program).unwrap();
    let steps: serde_json::Value = serde_json::from_str(&text).unwrap();
    let steps = steps.as_array().unwrap();
    let script = behavior_script(&program).unwrap();
    assert_eq!(steps.len(), script.len());
    assert_eq!(steps[0]["method"], "GET");
    assert_eq!(steps[0]["path"], "/posts?limit=100&offset=0");
    assert!(steps[0]["body"].is_null());
    assert_eq!(steps[1]["method"], "POST");
    assert_eq!(steps[1]["path"], "/posts");
    assert_eq!(steps[1]["body"]["title"], "   ");
    assert!(steps[1]["body"].get("id").is_none());
    assert!(steps
        .iter()
        .any(|step| step["method"] == "PATCH" && step["path"] == "/posts/2"));
    assert!(steps
        .iter()
        .any(|step| step["method"] == "DELETE" && step["path"] == "/posts/2"));
    assert!(steps
        .iter()
        .any(|step| step["path"] == "/posts?limit=1&offset=1"));
}

#[test]
fn compiled_rust_matches_the_interpreter_for_sample_programs() {
    for program in [
        blog_program(),
        order_program(),
        booking_program(),
        article_program(),
        catalog_program(),
        studio_program(),
    ] {
        let script = behavior_script(&program).unwrap();
        let lines = compare_interpreter_with_compiled(&program, &script).unwrap_or_else(|error| {
            panic!(
                "compiled Rust mismatch for {:?}: {error}",
                program.model().name
            )
        });
        assert_eq!(lines.len(), script.len());
    }
}

#[test]
fn compiled_rust_matches_the_interpreter_for_random_programs() {
    let mut single = 0;
    let mut multi = 0;
    let mut guarded_updates = 0;
    let mut length_rules = 0;
    for seed in 1..=24u64 {
        let program = generate_program(seed);
        if program.units.len() == 1 {
            single += 1;
        } else {
            multi += 1;
        }
        if program
            .units
            .iter()
            .any(|unit| unit.update_condition().is_some())
        {
            guarded_updates += 1;
        }
        if program.units.iter().any(|unit| {
            unit.model
                .validation
                .iter()
                .any(|validation| matches!(validation.rule, iron_up::ValidationRule::Length { .. }))
        }) {
            length_rules += 1;
        }
        let script = behavior_script(&program).unwrap();
        let lines = compare_interpreter_with_compiled(&program, &script)
            .unwrap_or_else(|error| panic!("compiled Rust mismatch for seed {seed}: {error}"));
        assert_eq!(lines.len(), script.len());
    }
    assert!(single > 0, "random programs include single-unit trees");
    assert!(multi > 0, "random programs include multi-unit trees");
    assert!(guarded_updates > 0, "random programs include update guards");
    assert!(length_rules > 0, "random programs include length rules");
}

#[test]
fn studio_interpreter_runs_queries_validation_and_relations() {
    let program = studio_program();
    let post = |title: &str, published: bool, views: i64| {
        Record::from_pairs(
            &program,
            "posts",
            &[
                ("title", Value::String(title.to_string())),
                ("published", Value::Bool(published)),
                ("views", Value::Integer(views)),
            ],
        )
        .unwrap()
    };
    let mut interpreter = Interpreter::new(program.clone()).unwrap();
    let create_post = |interpreter: &mut Interpreter, record: Record| {
        interpreter.handle(&Request::Create {
            resource: "posts".to_string(),
            record,
        })
    };
    let canonical = |interpreter: &Interpreter, response: &iron_up::interp::Response| {
        let unit = interpreter.program().unit_for("posts").unwrap();
        response.canonical(&unit.model)
    };
    let first = create_post(&mut interpreter, post("", false, 5));
    assert_eq!(
        canonical(&interpreter, &first),
        "422 error=\"Title can't be blank\""
    );
    let short = create_post(&mut interpreter, post("A", false, 5));
    assert_eq!(
        canonical(&interpreter, &short),
        "422 error=\"Title is too short (minimum is 2 characters)\""
    );
    let low = create_post(&mut interpreter, post("Alpha", false, -1));
    assert_eq!(
        canonical(&interpreter, &low),
        "422 error=\"Views is too small (minimum is 0)\""
    );
    let high = create_post(&mut interpreter, post("Alpha", false, 10001));
    assert_eq!(
        canonical(&interpreter, &high),
        "422 error=\"Views is too large (maximum is 10000)\""
    );
    let alpha = create_post(&mut interpreter, post("Alpha", true, 5));
    assert_eq!(alpha.status, 201);
    let duplicate = create_post(&mut interpreter, post("Alpha", false, 7));
    assert_eq!(
        canonical(&interpreter, &duplicate),
        "422 error=\"A post with that title already exists\""
    );
    let beta = create_post(&mut interpreter, post("Beta", false, 20));
    assert_eq!(beta.status, 201);

    let published = interpreter.handle(&Request::Index {
        resource: "posts".to_string(),
        limit: 100,
        offset: 0,
        filters: vec![("published".to_string(), Value::Bool(true))],
        sort: None,
    });
    assert_eq!(
        canonical(&interpreter, &published),
        "200 [{id=1, title=\"Alpha\", published=true, views=5}]"
    );
    let sorted = interpreter.handle(&Request::Index {
        resource: "posts".to_string(),
        limit: 100,
        offset: 0,
        filters: Vec::new(),
        sort: Some(iron_up::interp::QuerySort {
            field: "views".to_string(),
            descending: true,
        }),
    });
    assert_eq!(
        canonical(&interpreter, &sorted),
        "200 [{id=2, title=\"Beta\", published=false, views=20}, {id=1, title=\"Alpha\", published=true, views=5}]"
    );
    let bad_filter = interpreter.handle(&Request::Index {
        resource: "posts".to_string(),
        limit: 100,
        offset: 0,
        filters: vec![("published".to_string(), Value::String("yes".to_string()))],
        sort: None,
    });
    assert_eq!(
        canonical(&interpreter, &bad_filter),
        "400 error=\"invalid query: filter `published` needs a boolean value\""
    );
    let unknown = interpreter.handle(&Request::Index {
        resource: "posts".to_string(),
        limit: 100,
        offset: 0,
        filters: vec![("views".to_string(), Value::Integer(5))],
        sort: None,
    });
    assert_eq!(
        canonical(&interpreter, &unknown),
        "400 error=\"invalid query: unknown filter `views`\""
    );

    let comment_program = program.clone();
    let comment = |body: &str, pinned: bool, post_id: i64| {
        Record::from_pairs(
            &comment_program,
            "comments",
            &[
                ("body", Value::String(body.to_string())),
                ("pinned", Value::Bool(pinned)),
                ("post_id", Value::Integer(post_id)),
            ],
        )
        .unwrap()
    };
    let missing_parent = interpreter.handle(&Request::Create {
        resource: "comments".to_string(),
        record: comment("Hello", false, 99),
    });
    assert_eq!(
        missing_parent.canonical(&interpreter.program().unit_for("comments").unwrap().model),
        "422 error=\"Post must exist\""
    );
    let created_comment = interpreter.handle(&Request::Create {
        resource: "comments".to_string(),
        record: comment("Hello", false, 2),
    });
    assert_eq!(created_comment.status, 201);
    let note = Record::from_pairs(
        &program,
        "notes",
        &[
            ("text", Value::String("Keep".to_string())),
            ("archived", Value::Bool(false)),
            ("post_id", Value::Integer(2)),
        ],
    )
    .unwrap();
    let created_note = interpreter.handle(&Request::Create {
        resource: "notes".to_string(),
        record: note,
    });
    assert_eq!(created_note.status, 201);

    // A restricted child blocks the delete and stays.
    let restricted = interpreter.handle(&Request::Destroy {
        resource: "posts".to_string(),
        id: 2,
    });
    assert_eq!(
        canonical(&interpreter, &restricted),
        "409 error=\"Cannot delete Post while Note records reference it\""
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show {
                resource: "posts".to_string(),
                id: 2,
            })
            .status,
        200
    );
    // Delete the restricting note, then the parent cascades to its comment.
    assert_eq!(
        interpreter
            .handle(&Request::Destroy {
                resource: "notes".to_string(),
                id: 1,
            })
            .status,
        204
    );
    assert_eq!(
        interpreter
            .handle(&Request::Destroy {
                resource: "posts".to_string(),
                id: 2,
            })
            .status,
        204
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show {
                resource: "comments".to_string(),
                id: 1,
            })
            .status,
        404
    );
}

#[test]
fn studio_script_covers_queries_unique_range_and_relations() {
    let program = studio_program();
    let script = behavior_script(&program).unwrap();
    let lines = interpreter_lines(&program, &script).unwrap();
    for needle in [
        "422 error=\"A post with that title already exists\"",
        "422 error=\"Views is too small (minimum is 0)\"",
        "422 error=\"Views is too large (maximum is 10000)\"",
        "400 error=\"invalid query: filter `published` needs a boolean value\"",
        "400 error=\"invalid query: unknown filter `__no_such_filter`\"",
        "400 error=\"invalid query: `sort` must be one of: title, views\"",
        "409 error=\"Cannot delete Post while Note records reference it\"",
        "422 error=\"Post must exist\"",
        "404 error=\"Comment not found\"",
    ] {
        assert!(
            lines.iter().any(|line| line == needle),
            "studio script is missing `{needle}`: {lines:?}"
        );
    }
    assert!(script.iter().any(|request| {
        matches!(request, Request::Index { filters, .. } if !filters.is_empty())
    }));
    assert!(script.iter().any(|request| {
        matches!(request, Request::Index { sort: Some(sort), .. } if sort.descending)
    }));
}

#[test]
fn random_programs_cover_every_construct() {
    let programs = generate_programs(100);
    assert!(programs.iter().any(|program| {
        program
            .units
            .iter()
            .any(|unit| !unit.model.filters.is_empty() && !unit.model.sorts.is_empty())
    }));
    assert!(programs.iter().any(|program| {
        program.units.iter().any(|unit| {
            unit.model
                .validation
                .iter()
                .any(|rule| matches!(rule.rule, iron_up::ValidationRule::Range { .. }))
        })
    }));
    assert!(programs.iter().any(|program| {
        program.units.iter().any(|unit| {
            unit.model
                .validation
                .iter()
                .any(|rule| rule.rule == iron_up::ValidationRule::Unique && rule.message.is_some())
        })
    }));
    assert!(programs.iter().any(|program| {
        program
            .units
            .iter()
            .any(|unit| unit.model.belongs_to.is_some())
            && program
                .units
                .iter()
                .any(|unit| !unit.model.has_many.is_empty())
    }));
    assert!(programs
        .iter()
        .any(|program| { program.units.iter().any(|unit| unit.controller.html) }));
    assert!(programs.iter().any(|program| program.units.len() == 1));
    assert!(programs.iter().any(|program| program.units.len() == 2));
    assert!(programs.iter().any(|program| program.units.len() == 3));
    assert!(programs.iter().any(|program| {
        program
            .units
            .iter()
            .any(|unit| unit.update_condition().is_some())
    }));
    assert!(programs.iter().any(|program| {
        program.units.iter().any(|unit| {
            unit.model
                .validation
                .iter()
                .any(|validation| matches!(validation.rule, iron_up::ValidationRule::Presence))
                && unit.model.validation.iter().any(|validation| {
                    matches!(validation.rule, iron_up::ValidationRule::Length { .. })
                })
        })
    }));
    assert!(programs.iter().any(|program| {
        program
            .units
            .iter()
            .all(|unit| unit.model.validation.is_empty())
    }));
}
