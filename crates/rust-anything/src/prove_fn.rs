//! Exhaustive proofs for one pure function.
//!
//! `prove` proves things about a crate by running its own checks. This module
//! proves something different: for one function, over a declared integer
//! domain, it checks *every input* — that no call panics, that two calls agree
//! (determinism, which is what "pure" means for a function that only sees its
//! arguments), and that every invariant the caller declares holds.
//!
//! It works by copying the file into a generated harness crate and running it.
//! That is deliberately not magic: the invariants are ordinary Rust
//! expressions in which `x` and `result` are in scope. A refuted one prints
//! the first input that broke it; one that does not compile is an error,
//! because nothing was proved and the code is not to blame.
//!
//! ```text
//! rust-anything prove-fn src/math.rs --fn abs --domain -10..=10 --invariant "result >= x"
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use proc_macro2::Span;
use syn::spanned::Spanned;

use crate::process;
use crate::stage::Verdict;

/// How long building and running the harness may take.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// What to prove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub file: PathBuf,
    /// The name of a top-level `fn` in `file`.
    pub function: String,
    /// The inclusive domain, `A..=B`.
    pub domain: (i64, i64),
    /// Rust expressions over `x` and `result`, checked for every input.
    pub invariants: Vec<String>,
    /// Keep the generated harness crate instead of deleting it.
    pub keep: bool,
    pub timeout: Duration,
}

impl Options {
    pub fn new(
        file: impl Into<PathBuf>,
        function: impl Into<String>,
        domain: (i64, i64),
    ) -> Options {
        Options {
            file: file.into(),
            function: function.into(),
            domain,
            invariants: Vec::new(),
            keep: false,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// The result of one exhaustive attempt.
#[derive(Debug, Clone)]
pub struct Proof {
    pub file: PathBuf,
    pub function: String,
    pub domain: (i64, i64),
    /// How many inputs were actually checked; set only when the proof holds.
    pub inputs: u64,
    pub invariants: Vec<String>,
    /// The generated harness, always available for inspection.
    pub harness: String,
    pub verdict: Verdict,
    /// One line: what held, or the first counterexample.
    pub summary: String,
    /// The compiler's output when the harness did not build.
    pub detail: String,
    /// Where the harness crate was kept, with `--keep`.
    pub kept_at: Option<PathBuf>,
}

impl Proof {
    pub fn is_success(&self) -> bool {
        self.verdict.is_proved()
    }

    pub fn exit_code(&self) -> u8 {
        if self.is_success() {
            0
        } else {
            1
        }
    }
}

/// Prove `options` over every input in its domain.
///
/// An unreadable file, a name that is not there, and a function this tool
/// cannot call are all reported as errors: they mean the proof was never
/// attempted, which is different from an attempted proof that failed.
pub fn prove(options: &Options) -> Result<Proof, String> {
    if options.domain.0 > options.domain.1 {
        return Err(format!(
            "the domain `{}..={}` is empty; A must not exceed B",
            options.domain.0, options.domain.1
        ));
    }

    let text = std::fs::read_to_string(&options.file)
        .map_err(|error| format!("could not read `{}`: {error}", options.file.display()))?;
    let file = syn::parse_file(&text).map_err(|error| {
        format!(
            "`{}` does not parse, so nothing can be proved about it: {error}",
            options.file.display()
        )
    })?;

    let Some(function) = find_function(&file, &options.function) else {
        let names = function_names(&file);
        return Err(if names.is_empty() {
            format!(
                "`{}` has no top-level `fn` to prove",
                options.file.display()
            )
        } else {
            format!(
                "no `fn {}` in `{}`; it has: {}",
                options.function,
                options.file.display(),
                names.join(", ")
            )
        });
    };
    check_signature(function)?;

    let items = items_to_copy(&file, &text);
    let harness = harness_source(
        &items,
        &options.function,
        options.domain,
        &options.invariants,
    );

    let Some(cargo) = crate::prove::cargo() else {
        return Err("`cargo` is not on PATH, so the generated harness cannot be built".to_string());
    };

    let directory = temp_directory();
    // The guard deletes the harness when it leaves scope, unless `--keep`.
    let _guard = Harness {
        directory: directory.clone(),
        keep: options.keep,
    };
    prepare(&directory, &harness)?;

    let started = Instant::now();
    let mut command = harness_command(&cargo, &directory);
    let outcome = process::run(&mut command, options.timeout);
    let _ = started.elapsed();

    let mut output = outcome.stdout.clone();
    output.push('\n');
    output.push_str(&outcome.stderr);

    if !outcome.success() && did_not_compile(&output) {
        // A harness that does not compile proved nothing: the copied source
        // or an invariant is what is invalid. Reporting `failed` here would
        // blame the function for a claim it never got to check.
        return Err(format!(
            "the generated harness did not compile, so nothing was proved; the copied source or an \
             invariant is invalid\n{}",
            process::last_lines(&output, 40)
        ));
    }

    let (verdict, inputs, summary, detail) = if outcome.success() {
        match inputs_checked(&outcome.stdout) {
            Some(inputs) => (
                Verdict::Proved,
                inputs,
                format!(
                    "{inputs} inputs, {} invariants, no panic, deterministic",
                    options.invariants.len()
                ),
                String::new(),
            ),
            None => (
                Verdict::Failed,
                domain_len(options.domain),
                "the harness finished without reporting what it checked".to_string(),
                process::last_lines(&output, 40),
            ),
        }
    } else {
        let summary = match counterexample(&output) {
            Some(found) => format!("counterexample: {found}"),
            None if outcome.timed_out => {
                format!("timed out after {}s", options.timeout.as_secs())
            }
            None => "the harness did not finish".to_string(),
        };
        (
            Verdict::Failed,
            domain_len(options.domain),
            summary,
            process::last_lines(&output, 40),
        )
    };

    let kept_at = if options.keep {
        Some(directory.clone())
    } else {
        None
    };

    Ok(Proof {
        file: options.file.clone(),
        function: options.function.clone(),
        domain: options.domain,
        inputs,
        invariants: options.invariants.clone(),
        harness,
        verdict,
        summary,
        detail,
        kept_at,
    })
}

/// Whether the harness failed to build rather than failing a proof.
///
/// A build failure means the proof never ran, which is an invalid input and
/// not a refuted claim; the two must not be reported as the same verdict.
fn did_not_compile(output: &str) -> bool {
    output.contains("error[E") || output.contains("error: could not compile")
}

/// A harness crate that deletes itself unless it was asked to stay.
struct Harness {
    directory: PathBuf,
    keep: bool,
}

impl Drop for Harness {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}

/// A directory nobody else is using, even inside this process.
///
/// The clock alone is not enough: two harnesses started on two threads can
/// read the same nanosecond, and then one would write `src/main.rs` over the
/// other's and prove the wrong function. The counter cannot collide.
fn temp_directory() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "rust-anything-{}-{nanos}-{sequence}",
        std::process::id()
    ))
}

/// The `cargo run` that builds and runs one generated harness.
///
/// The harness builds in its own directory. Inheriting the caller's
/// `CARGO_TARGET_DIR` lets two concurrent proofs overwrite each other's
/// binary; `the_harness_builds_in_its_own_target_dir` pins this.
fn harness_command(cargo: &str, directory: &Path) -> Command {
    let mut command = Command::new(cargo);
    command
        .current_dir(directory)
        .env("CARGO_TARGET_DIR", directory.join("target"))
        .args(["run", "--quiet"])
        .arg("--manifest-path")
        .arg(directory.join("Cargo.toml"));
    command
}

fn prepare(directory: &Path, harness: &str) -> Result<(), String> {
    std::fs::create_dir_all(directory.join("src"))
        .map_err(|error| format!("could not create `{}`: {error}", directory.display()))?;
    std::fs::write(
        directory.join("Cargo.toml"),
        "[package]\nname = \"rust-anything-harness\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(|error| format!("could not write the harness manifest: {error}"))?;
    std::fs::write(directory.join("src/main.rs"), harness)
        .map_err(|error| format!("could not write the harness: {error}"))?;
    Ok(())
}

/// The top-level function named `name`.
pub fn find_function<'a>(file: &'a syn::File, name: &str) -> Option<&'a syn::ItemFn> {
    file.items.iter().find_map(|item| match item {
        syn::Item::Fn(function) if function.sig.ident == name => Some(function),
        _ => None,
    })
}

/// The names of every top-level function, for a helpful "not found" message.
pub fn function_names(file: &syn::File) -> Vec<String> {
    file.items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Fn(function) => Some(function.sig.ident.to_string()),
            _ => None,
        })
        .collect()
}

/// Reject shapes this harness cannot call, with the reason rather than a
/// compiler error about generated code.
pub fn check_signature(function: &syn::ItemFn) -> Result<(), String> {
    let name = function.sig.ident.to_string();
    if function.sig.asyncness.is_some() {
        return Err(format!(
            "`{name}` is async; `prove-fn` runs plain functions"
        ));
    }
    if !function.sig.generics.params.is_empty() {
        return Err(format!(
            "`{name}` is generic; `prove-fn` needs a concrete function"
        ));
    }
    for argument in &function.sig.inputs {
        if matches!(argument, syn::FnArg::Receiver(_)) {
            return Err(format!(
                "`{name}` is a method; `prove-fn` proves free functions"
            ));
        }
    }
    if function.sig.inputs.len() != 1 {
        return Err(format!(
            "`{name}` takes {} arguments; `prove-fn` passes exactly one, the domain value",
            function.sig.inputs.len()
        ));
    }
    Ok(())
}

/// The source of every item the harness needs, verbatim.
///
/// `fn main` is dropped (it would collide with the harness's own), and so are
/// `mod tests` and anything behind `#[cfg(test)]`: tests are not part of the
/// function under proof and may name dev-dependencies the harness does not
/// have. Doc comments stay, because they are part of the item's span.
pub fn items_to_copy(file: &syn::File, source: &str) -> Vec<String> {
    file.items
        .iter()
        .filter(|item| should_copy(item))
        .filter_map(|item| item_text(source, item.span()))
        .collect()
}

fn should_copy(item: &syn::Item) -> bool {
    match item {
        syn::Item::Fn(function) if function.sig.ident == "main" => false,
        syn::Item::Mod(module) if module.ident == "tests" => false,
        _ => !has_cfg_test(item_attributes(item)),
    }
}

fn item_attributes(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::ExternCrate(item) => &item.attrs,
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::ForeignMod(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Macro(item) => &item.attrs,
        syn::Item::Mod(item) => &item.attrs,
        syn::Item::Static(item) => &item.attrs,
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Trait(item) => &item.attrs,
        syn::Item::TraitAlias(item) => &item.attrs,
        syn::Item::Type(item) => &item.attrs,
        syn::Item::Union(item) => &item.attrs,
        syn::Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

fn has_cfg_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .meta
                .require_list()
                .map(|list| list.tokens.to_string().contains("test"))
                .unwrap_or(false)
    })
}

/// The exact text of `span` in `source`.
///
/// `proc-macro2` reports lines 1-based and columns in characters, so slicing
/// by line and then by characters keeps multi-line items and non-ASCII source
/// intact.
pub fn item_text(source: &str, span: Span) -> Option<String> {
    let start = span.start();
    let end = span.end();
    if start.line == 0 || end.line == 0 || end.line < start.line {
        return None;
    }

    let lines: Vec<&str> = source.split('\n').collect();
    if start.line > lines.len() || end.line > lines.len() {
        return None;
    }
    if start.line == end.line {
        let line = lines[start.line - 1];
        let text: String = line
            .chars()
            .skip(start.column)
            .take(end.column.saturating_sub(start.column))
            .collect();
        return Some(text);
    }

    let mut text: String = lines[start.line - 1].chars().skip(start.column).collect();
    for line in &lines[start.line..end.line - 1] {
        text.push('\n');
        text.push_str(line);
    }
    text.push('\n');
    text.extend(lines[end.line - 1].chars().take(end.column));
    Some(text)
}

/// The generated harness.
///
/// Everything sits in one crate root, so a private function is still callable;
/// determinism is checked with `PartialEq` alone, because requiring `Debug` on
/// an arbitrary return type would reject functions that are perfectly provable.
pub fn harness_source(
    items: &[String],
    function: &str,
    domain: (i64, i64),
    invariants: &[String],
) -> String {
    let mut text = String::new();
    text.push_str(
        "// Generated by `rust-anything prove-fn`; do not edit.\n\
         //\n\
         // Every item of the source file is copied here except `fn main`,\n\
         // `mod tests` and anything behind `#[cfg(test)]`.\n\
         #![allow(dead_code, unused_imports, unused_variables, unused_mut)]\n\n",
    );
    for item in items {
        text.push_str(item);
        text.push_str("\n\n");
    }

    text.push_str(
        "/// Compare two calls without requiring `Debug` on the return type.\n\
         fn proof_same<T: PartialEq>(first: T, second: T, x: i64) {\n\
         \x20   assert!(first == second, \"not deterministic at x = {x}\");\n\
         }\n\n",
    );

    text.push_str(
        "/// Call the function and name the first input that panicked it.\n\
         ///\n\
         /// Without this the harness dies of the panic and the report cannot say\n\
         /// which input did it, which is the one thing the reader needs.\n\
         fn proof_call(function: fn(i64) -> i64, x: i64) -> i64 {\n\
         \x20   match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| function(x))) {\n\
         \x20       Ok(value) => value,\n\
         \x20       Err(_) => {\n\
         \x20           println!(\"panic at x = {x}\");\n\
         \x20           std::process::exit(1);\n\
         \x20       }\n\
         \x20   }\n\
         }\n\n",
    );
    text.push_str("fn main() {\n    let mut proof_inputs: u64 = 0;\n");
    text.push_str(&format!(
        "    for x in {}i64..={}i64 {{\n",
        domain.0, domain.1
    ));
    text.push_str(&format!(
        "        let proof_first = proof_call({function}, x);\n        let result = proof_call({function}, x);\n"
    ));
    for (index, invariant) in invariants.iter().enumerate() {
        text.push_str(&format!(
            "        assert!({invariant}, \"invariant {} failed at x = {{x}}\");\n",
            index + 1
        ));
    }
    text.push_str(
        "        proof_same(proof_first, result, x);\n        proof_inputs += 1;\n    }\n",
    );
    text.push_str(&format!(
        "    println!(\n        \"prove-fn: {{proof_inputs}} inputs, {} invariants, no panic, deterministic, all invariants held\"\n    );\n}}\n",
        invariants.len()
    ));
    text
}

fn inputs_checked(stdout: &str) -> Option<u64> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("prove-fn:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|count| count.parse::<u64>().ok())
}

/// The first counterexample the harness printed, if it got that far.
fn counterexample(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let line = line.trim();
        ["invariant ", "not deterministic", "panic at x = "]
            .iter()
            .find_map(|needle| line.find(needle).map(|index| line[index..].to_string()))
    })
}

/// How many inputs a domain covers, saturating at `u64::MAX`.
pub fn domain_len(domain: (i64, i64)) -> u64 {
    let length = (domain.1 as i128) - (domain.0 as i128) + 1;
    u64::try_from(length).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\
use std::fmt;

/// The absolute value, with a doc comment that must be copied.
fn abs(x: i64) -> i64 {
    if x < 0 {
        -x
    } else {
        x
    }
}

fn main() {
    println!(\"{}\", abs(-1));
}

#[cfg(test)]
mod tests {
    #[test]
    fn abs_works() {
        assert_eq!(super::abs(-1), 1);
    }
}
";

    fn parsed() -> syn::File {
        syn::parse_file(SOURCE).unwrap()
    }

    #[test]
    fn finds_a_function_and_lists_the_others() {
        let file = parsed();
        assert!(find_function(&file, "abs").is_some());
        assert!(find_function(&file, "nope").is_none());
        assert_eq!(function_names(&file), vec!["abs", "main"]);
    }

    #[test]
    fn copies_items_but_not_main_or_tests() {
        let items = items_to_copy(&parsed(), SOURCE);
        let copied = items.join("\n");
        assert!(copied.contains("use std::fmt;"));
        assert!(copied.contains("/// The absolute value"));
        assert!(copied.contains("fn abs(x: i64) -> i64"));
        assert!(!copied.contains("fn main"));
        assert!(!copied.contains("mod tests"));
    }

    #[test]
    fn slices_multi_line_items_exactly() {
        let file = parsed();
        let items = items_to_copy(&file, SOURCE);
        let abs = items
            .iter()
            .find(|item| item.contains("fn abs"))
            .expect("abs is copied");
        assert!(abs.starts_with("/// The absolute value"));
        assert!(abs.ends_with("}"));
        assert_eq!(abs.matches("fn abs").count(), 1);
    }

    #[test]
    fn the_harness_builds_in_its_own_target_dir() {
        let directory = std::env::temp_dir().join("rust-anything-harness-target");
        let command = harness_command("cargo", &directory);
        let value = command
            .get_envs()
            .find(|(key, _)| key.to_string_lossy() == "CARGO_TARGET_DIR")
            .and_then(|(_, value)| value);
        let expected = directory.join("target");
        assert_eq!(value, Some(expected.as_os_str()));
    }

    #[test]
    fn rejects_functions_the_harness_cannot_call() {
        let file = syn::parse_file("async fn a(x: i64) -> i64 { x }").unwrap();
        assert!(check_signature(find_function(&file, "a").unwrap()).is_err());

        let file = syn::parse_file("fn b<T>(x: T) -> T { x }").unwrap();
        let error = check_signature(find_function(&file, "b").unwrap()).unwrap_err();
        assert!(error.contains("generic"));

        let file = syn::parse_file("fn c(x: i64, y: i64) -> i64 { x + y }").unwrap();
        let error = check_signature(find_function(&file, "c").unwrap()).unwrap_err();
        assert!(error.contains("takes 2 arguments"));
    }

    #[test]
    fn a_harness_that_does_not_compile_is_not_a_refutation() {
        assert!(did_not_compile(
            "error[E0308]: mismatched types\n  --> src/main.rs:24:9"
        ));
        assert!(did_not_compile(
            "error: could not compile `prove` (bin \"prove\")"
        ));
        // A refutation is a run, and its output never mentions a compiler.
        assert!(!did_not_compile(
            "invariant 1 failed at x = -100\nnote: run with `RUST_BACKTRACE=1`"
        ));
        assert!(!did_not_compile(
            "prove-fn: 201 inputs, 2 invariants, no panic, deterministic, all invariants held"
        ));
    }

    #[test]
    fn generates_every_input_and_every_invariant() {
        let items = items_to_copy(&parsed(), SOURCE);
        let harness = harness_source(
            &items,
            "abs",
            (-2, 2),
            &["result >= x".to_string(), "result >= 0".to_string()],
        );
        assert!(harness.contains("for x in -2i64..=2i64 {"));
        assert!(harness.contains("let proof_first = proof_call(abs, x);"));
        assert!(harness.contains("let result = proof_call(abs, x);"));
        // A panic names its input instead of ending the harness silently.
        assert!(harness.contains("println!(\"panic at x = {x}\");"));
        assert!(harness.contains("std::panic::catch_unwind"));
        assert!(harness.contains("assert!(result >= x, \"invariant 1 failed at x = {x}\");"));
        assert!(harness.contains("assert!(result >= 0, \"invariant 2 failed at x = {x}\");"));
        assert!(harness.contains("proof_same(proof_first, result, x);"));
        assert!(harness.contains("2 invariants"));
        assert!(harness.contains("fn proof_same<T: PartialEq>"));
        assert!(!harness.contains("fn main() {\n    println!(\"{}\", abs(-1));"));
    }

    #[test]
    fn a_harness_without_invariants_still_proves_determinism() {
        let items = items_to_copy(&parsed(), SOURCE);
        let harness = harness_source(&items, "abs", (0, 0), &[]);
        assert!(harness.contains("for x in 0i64..=0i64 {"));
        assert!(harness.contains("0 invariants"));
        assert!(harness.contains("proof_same(proof_first, result, x);"));
        assert!(!harness.contains("assert!(result"));
    }

    #[test]
    fn domains_are_counted_without_overflow() {
        assert_eq!(domain_len((-2, 2)), 5);
        assert_eq!(domain_len((0, 0)), 1);
        assert_eq!(domain_len((i64::MIN, i64::MAX)), u64::MAX);
    }

    #[test]
    fn counterexamples_are_recognised() {
        let output = "thread 'main' panicked at src/main.rs:9:9:\ninvariant 1 failed at x = 3\nnote: run with `RUST_BACKTRACE=1`";
        assert_eq!(
            counterexample(output).as_deref(),
            Some("invariant 1 failed at x = 3")
        );
        assert_eq!(
            counterexample("error[E0425]: cannot find function").as_deref(),
            None
        );
        // A panic in the proved function names its input, and the panic's own
        // "panicked at src/main.rs" line is not mistaken for one.
        assert_eq!(
            counterexample("panic at x = 0").as_deref(),
            Some("panic at x = 0")
        );
        assert_eq!(
            counterexample("thread 'main' panicked at src\\main.rs:9:5").as_deref(),
            None
        );
        assert_eq!(
            inputs_checked("prove-fn: 21 inputs, 1 invariants"),
            Some(21)
        );
        assert_eq!(inputs_checked("error: could not compile"), None);
    }

    #[test]
    fn a_missing_function_is_an_error_that_lists_what_is_there() {
        let error = prove(&Options::new("no-such-file.rs", "abs", (0, 1))).unwrap_err();
        assert!(error.contains("could not read"));

        let file =
            std::env::temp_dir().join(format!("rust-anything-missing-{}.rs", std::process::id()));
        std::fs::write(&file, "fn alpha(x: i64) -> i64 { x }\n").unwrap();
        let error = prove(&Options::new(&file, "beta", (0, 1))).unwrap_err();
        assert!(error.contains("no `fn beta`"));
        assert!(error.contains("alpha"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn an_empty_domain_is_an_error_not_a_vacuous_proof() {
        let file =
            std::env::temp_dir().join(format!("rust-anything-empty-{}.rs", std::process::id()));
        std::fs::write(&file, "fn abs(x: i64) -> i64 { x }\n").unwrap();
        let error = prove(&Options::new(&file, "abs", (2, 1))).unwrap_err();
        assert!(error.contains("is empty"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn proves_a_real_function_and_finds_a_counterexample() {
        let file =
            std::env::temp_dir().join(format!("rust-anything-abs-{}.rs", std::process::id()));
        std::fs::write(
            &file,
            "fn abs(x: i64) -> i64 {\n    if x < 0 { -x } else { x }\n}\n\nfn main() {}\n",
        )
        .unwrap();

        let mut options = Options::new(&file, "abs", (-5, 5));
        options.invariants.push("result >= 0".to_string());
        let proof = prove(&options).expect("the harness should build and run");
        assert!(proof.is_success(), "{}", proof.detail);
        assert_eq!(proof.inputs, 11);
        assert_eq!(proof.verdict, Verdict::Proved);
        assert!(proof.summary.contains("no panic"));

        // `abs(x) < 0` is false everywhere, so the first input fails it.
        let mut options = Options::new(&file, "abs", (-2, 2));
        options.invariants.push("result < 0".to_string());
        let proof = prove(&options).expect("the harness should build and run");
        assert!(!proof.is_success());
        assert_eq!(proof.verdict, Verdict::Failed);
        assert!(
            proof.summary.contains("invariant 1 failed at x = -2"),
            "{}",
            proof.summary
        );

        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn names_the_input_that_panicked() {
        let file =
            std::env::temp_dir().join(format!("rust-anything-panic-{}.rs", std::process::id()));
        std::fs::write(
            &file,
            "fn divide(x: i64) -> i64 {\n    100 / x\n}\n\nfn main() {}\n",
        )
        .unwrap();

        let proof = prove(&Options::new(&file, "divide", (-2, 2)))
            .expect("the harness should build and run");
        assert!(!proof.is_success());
        assert_eq!(proof.verdict, Verdict::Failed);
        // `100 / 0` panics, and the report must name that input rather than
        // say the harness did not finish.
        assert!(
            proof.summary.contains("panic at x = 0"),
            "{}",
            proof.summary
        );

        let _ = std::fs::remove_file(file);
    }
}
