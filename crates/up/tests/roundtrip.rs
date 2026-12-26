use iron_up::ast::ActionKind;
use iron_up::demo::{
    self, article_program, blog_program, booking_program, catalog_program, order_program,
    studio_program,
};
use iron_up::random::{generate_program, generate_programs};
use iron_up::{parse, print, Language, Program};

fn assert_all_directions(program: &Program, label: &str) {
    for source_language in Language::ALL {
        let source = print(program, source_language)
            .unwrap_or_else(|error| panic!("{label}: print {source_language:?}: {error}"));
        let parsed = parse(source_language, &source).unwrap_or_else(|error| {
            panic!("{label}: parse {source_language:?}: {error}\n{source}")
        });
        assert_eq!(
            &parsed, program,
            "{label}: direct round trip through {:?}",
            source_language
        );
        assert_eq!(
            print(&parsed, source_language).unwrap(),
            source,
            "{label}: canonical reprint through {:?}",
            source_language
        );
        for target_language in Language::ALL {
            let target = print(&parsed, target_language)
                .unwrap_or_else(|error| panic!("{label}: print {target_language:?}: {error}"));
            let target_tree = parse(target_language, &target).unwrap_or_else(|error| {
                panic!("{label}: {source_language:?} -> {target_language:?}: {error}\n{target}")
            });
            assert_eq!(
                &target_tree, program,
                "{label}: {source_language:?} -> {target_language:?} changed the tree"
            );
            assert_eq!(
                print(&target_tree, target_language).unwrap(),
                target,
                "{label}: {source_language:?} -> {target_language:?} reprint"
            );
        }
    }
}

#[test]
fn demo_and_samples_roundtrip_in_every_direction() {
    assert_all_directions(&blog_program(), "blog");
    assert_all_directions(&order_program(), "order");
    assert_all_directions(&booking_program(), "booking");
    assert_all_directions(&article_program(), "article");
    assert_all_directions(&catalog_program(), "catalog");
    assert_all_directions(&studio_program(), "studio");
}

#[test]
fn random_programs_roundtrip_in_every_direction() {
    let programs = generate_programs(100);
    assert_eq!(programs.len(), 100);
    for (index, program) in programs.iter().enumerate() {
        let seed = index + 1;
        for source_language in Language::ALL {
            let source = print(program, source_language)
                .unwrap_or_else(|error| panic!("seed {seed}: print {source_language:?}: {error}"));
            let parsed = parse(source_language, &source).unwrap_or_else(|error| {
                panic!("seed {seed}: parse {source_language:?}: {error}\n{source}")
            });
            assert_eq!(
                &parsed, program,
                "seed {seed}: direct round trip through {source_language:?}"
            );
            for target_language in Language::ALL {
                let target = print(&parsed, target_language).unwrap();
                let target_tree = parse(target_language, &target).unwrap_or_else(|error| {
                    panic!(
                        "seed {seed}: {source_language:?} -> {target_language:?}: {error}\n{target}"
                    )
                });
                assert_eq!(
                    &target_tree, program,
                    "seed {seed}: {source_language:?} -> {target_language:?}"
                );
            }
        }
    }
}

#[test]
fn random_programs_survive_a_four_form_cycle() {
    for seed in 1..=25 {
        let original = generate_program(seed);
        let mut tree = original.clone();
        for language in [
            Language::Up,
            Language::Ruby,
            Language::Python,
            Language::Rust,
            Language::Up,
        ] {
            let text = print(&tree, language).unwrap();
            tree = parse(language, &text).unwrap();
            assert_eq!(tree, original, "seed {seed}: cycle at {language:?}");
        }
    }
}

fn destroy_condition_mut(program: &mut Program) -> &mut iron_up::Condition {
    program.units[0]
        .controller
        .actions
        .iter_mut()
        .find_map(|action| match &mut action.kind {
            ActionKind::Destroy(condition) => Some(condition),
            _ => None,
        })
        .expect("a destroy action")
}

#[test]
fn editing_the_reject_message_in_each_form_roundtrips() {
    let original = blog_program();
    let old = "\"Published posts cannot be deleted\"";
    let new = "\"Edited: published posts are locked\"";
    let mut expected = original.clone();
    destroy_condition_mut(&mut expected).reject_message =
        "Edited: published posts are locked".to_string();

    for language in Language::ALL {
        let source = print(&original, language).unwrap();
        assert!(
            source.contains(old),
            "{} source has the message",
            language.name()
        );
        let edited = source.replace(old, new);
        let parsed = parse(language, &edited)
            .unwrap_or_else(|error| panic!("{} edit failed: {error}\n{edited}", language.name()));
        assert_eq!(parsed, expected, "{} message edit", language.name());
        for target in Language::ALL {
            let target_text = print(&parsed, target).unwrap();
            assert_eq!(parse(target, &target_text).unwrap(), expected);
        }
    }
}

#[test]
fn editing_the_condition_status_and_literal_in_each_form_roundtrips() {
    let original = blog_program();

    let mut expected_status = original.clone();
    destroy_condition_mut(&mut expected_status).reject_status = 423;
    for language in Language::ALL {
        let source = print(&original, language).unwrap();
        let edited = source.replacen("409", "423", 1);
        let parsed = parse(language, &edited).unwrap_or_else(|error| {
            panic!("{} status edit failed: {error}\n{edited}", language.name())
        });
        assert_eq!(parsed, expected_status, "{} status edit", language.name());
    }

    let mut expected_literal = original.clone();
    destroy_condition_mut(&mut expected_literal).value = iron_up::Literal::Bool(false);
    for language in Language::ALL {
        let source = print(&original, language).unwrap();
        let (from, to) = match language {
            Language::Up => ("if published is true", "if published is false"),
            Language::Python => ("published == True", "published == False"),
            Language::Ruby | Language::Rust => ("published == true", "published == false"),
        };
        assert!(source.contains(from), "{} has `{from}`", language.name());
        let edited = source.replacen(from, to, 1);
        let parsed = parse(language, &edited).unwrap_or_else(|error| {
            panic!("{} literal edit failed: {error}\n{edited}", language.name())
        });
        assert_eq!(parsed, expected_literal, "{} literal edit", language.name());
    }
}

#[test]
fn renaming_a_field_in_each_form_roundtrips() {
    let original = blog_program();
    let mut expected = original.clone();
    expected.units[0]
        .model
        .fields
        .iter_mut()
        .find(|field| field.name == "published")
        .unwrap()
        .name = "archived".to_string();
    destroy_condition_mut(&mut expected).field = "archived".to_string();

    for language in Language::ALL {
        let source = print(&original, language).unwrap();
        let edited = source.replace("published", "archived");
        let parsed = parse(language, &edited)
            .unwrap_or_else(|error| panic!("{} rename failed: {error}\n{edited}", language.name()));
        assert_eq!(parsed, expected, "{} field rename", language.name());
    }
}

#[test]
fn crlf_line_endings_normalize_to_the_same_tree() {
    let program = blog_program();
    for language in Language::ALL {
        let source = print(&program, language).unwrap();
        let crlf = source.replace('\n', "\r\n");
        let parsed = parse(language, &crlf)
            .unwrap_or_else(|error| panic!("{} CRLF failed: {error}", language.name()));
        assert_eq!(parsed, program, "{} CRLF", language.name());
        assert_eq!(
            print(&parsed, language).unwrap(),
            source,
            "{} CRLF reprint",
            language.name()
        );
    }
}

#[test]
fn language_names_cover_the_four_forms() {
    let program = blog_program();
    for language in Language::ALL {
        let text = print(&program, language).unwrap();
        assert!(!text.is_empty());
        assert_eq!(parse(language, &text).unwrap(), program);
        let extension = language.extension();
        assert!(demo::DEMO_FILES
            .iter()
            .any(|(candidate, path)| *candidate == language && path.ends_with(extension)));
    }
}
