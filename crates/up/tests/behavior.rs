use iron_up::compiled::{behavior_script, compare_interpreter_with_compiled, interpreter_lines};
use iron_up::demo::{blog_program, booking_program, order_program};
use iron_up::random::generate_program;
use iron_up::{Interpreter, Record, Request, Value};

fn post(title: &str, published: bool) -> Record {
    let program = blog_program();
    Record::from_pairs(
        &program,
        &[
            ("title", Value::String(title.to_string())),
            ("published", Value::Bool(published)),
        ],
    )
    .unwrap()
}

#[test]
fn interpreter_runs_crud_validation_and_the_condition() {
    let mut interpreter = Interpreter::new(blog_program()).unwrap();

    let response = interpreter.handle(&Request::Index);
    assert_eq!(response.canonical(interpreter.program()), "200 []");

    let invalid = interpreter.handle(&Request::Create {
        record: post("   ", false),
    });
    assert_eq!(
        invalid.canonical(interpreter.program()),
        "422 error=\"Title can't be blank\""
    );

    let created = interpreter.handle(&Request::Create {
        record: post("Hello", true),
    });
    assert_eq!(
        created.canonical(interpreter.program()),
        "201 {id=1, title=\"Hello\", published=true}"
    );

    let destroyed = interpreter.handle(&Request::Destroy { id: 1 });
    assert_eq!(
        destroyed.canonical(interpreter.program()),
        "409 error=\"Published posts cannot be deleted\""
    );
    let shown = interpreter.handle(&Request::Show { id: 1 });
    assert_eq!(
        shown.canonical(interpreter.program()),
        "200 {id=1, title=\"Hello\", published=true}"
    );

    // The failed create did not consume id 1; the second create gets id 2.
    let draft = interpreter.handle(&Request::Create {
        record: post("Draft", false),
    });
    assert_eq!(
        draft.canonical(interpreter.program()),
        "201 {id=2, title=\"Draft\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Destroy { id: 2 })
            .canonical(interpreter.program()),
        "204"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show { id: 2 })
            .canonical(interpreter.program()),
        "404 error=\"Post not found\""
    );

    let invalid_update = interpreter.handle(&Request::Update {
        id: 1,
        record: post("  ", false),
    });
    assert_eq!(
        invalid_update.canonical(interpreter.program()),
        "422 error=\"Title can't be blank\""
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show { id: 1 })
            .canonical(interpreter.program()),
        "200 {id=1, title=\"Hello\", published=true}"
    );

    let updated = interpreter.handle(&Request::Update {
        id: 1,
        record: post("Updated", false),
    });
    assert_eq!(
        updated.canonical(interpreter.program()),
        "200 {id=1, title=\"Updated\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Destroy { id: 1 })
            .canonical(interpreter.program()),
        "204"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Show { id: 1 })
            .canonical(interpreter.program()),
        "404 error=\"Post not found\""
    );
    assert_eq!(
        interpreter
            .handle(&Request::Update {
                id: 99,
                record: post("Missing", false),
            })
            .canonical(interpreter.program()),
        "404 error=\"Post not found\""
    );

    // ids do not repeat after deletion.
    let third = interpreter.handle(&Request::Create {
        record: post("Third", false),
    });
    assert_eq!(
        third.canonical(interpreter.program()),
        "201 {id=3, title=\"Third\", published=false}"
    );
    assert_eq!(
        interpreter
            .handle(&Request::Index)
            .canonical(interpreter.program()),
        "200 [{id=3, title=\"Third\", published=false}]"
    );
}

#[test]
fn sample_scripts_cover_validation_conditions_and_missing_records() {
    let programs = [blog_program(), order_program(), booking_program()];
    for program in &programs {
        let script = behavior_script(program).unwrap();
        let lines = interpreter_lines(program, &script).unwrap();
        assert_eq!(lines.len(), script.len());
        assert!(lines.first().unwrap().starts_with("200 []"));
        assert!(
            lines.iter().any(|line| line.starts_with("422 error=")),
            "{} script has a validation failure",
            program.model.name
        );
        assert!(
            lines.iter().any(|line| line.starts_with("404 error=")),
            "{} script has a missing record",
            program.model.name
        );
        assert!(
            lines.iter().any(|line| line == "204"),
            "{} script deletes a record",
            program.model.name
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("409 error=") || line.starts_with("423 error=")),
            "{} script exercises the destroy condition",
            program.model.name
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
}

#[test]
fn compiled_rust_matches_the_interpreter_for_sample_programs() {
    for program in [blog_program(), order_program(), booking_program()] {
        let script = behavior_script(&program).unwrap();
        let lines = compare_interpreter_with_compiled(&program, &script).unwrap_or_else(|error| {
            panic!("compiled Rust mismatch for {}: {error}", program.model.name)
        });
        assert_eq!(lines.len(), script.len());
    }
}

#[test]
fn compiled_rust_matches_the_interpreter_for_a_random_program() {
    let program = generate_program(42);
    let script = behavior_script(&program).unwrap();
    let lines = compare_interpreter_with_compiled(&program, &script)
        .unwrap_or_else(|error| panic!("compiled Rust mismatch for seed 42: {error}"));
    assert_eq!(lines.len(), script.len());
}
