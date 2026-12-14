//! Rails' inflector: the pluralisation and naming conventions that make
//! "convention over configuration" possible.
//!
//! `Post` → `posts`, `posts` → `Post`, `LineItem` → `line_item`,
//! `people` → `Person`. iron uses these rules to derive table names from
//! model types, controller names from route names, and template paths from
//! controller/action pairs.

/// Words whose plural cannot be produced by suffix rules.
const IRREGULAR: &[(&str, &str)] = &[
    ("person", "people"),
    ("man", "men"),
    ("woman", "women"),
    ("child", "children"),
    ("sex", "sexes"),
    ("move", "moves"),
    ("zombie", "zombies"),
    ("mouse", "mice"),
    ("goose", "geese"),
    ("foot", "feet"),
    ("tooth", "teeth"),
    ("ox", "oxen"),
    ("datum", "data"),
    ("medium", "media"),
    ("criterion", "criteria"),
    ("analysis", "analyses"),
    ("basis", "bases"),
    ("crisis", "crises"),
    ("thesis", "theses"),
    ("diagnosis", "diagnoses"),
];

/// Words that are already plural (or uncountable) and must not be touched.
const UNCOUNTABLE: &[&str] = &[
    "equipment",
    "information",
    "rice",
    "money",
    "species",
    "series",
    "fish",
    "sheep",
    "deer",
    "news",
    "metadata",
    "data",
];

fn is_vowel(ch: char) -> bool {
    matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// Pluralise a single English word.
///
/// This implements the common cases Rails' inflector handles out of the box.
/// It deliberately works on the *last word* only, so `post_comment` becomes
/// `post_comments` rather than `posts_comment`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::pluralize;
/// assert_eq!(pluralize("post"), "posts");
/// assert_eq!(pluralize("person"), "people");
/// assert_eq!(pluralize("category"), "categories");
/// ```
pub fn pluralize(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let lower = word.to_ascii_lowercase();

    if UNCOUNTABLE.contains(&lower.as_str()) {
        return word.to_string();
    }
    for (singular, plural) in IRREGULAR {
        if lower == *singular {
            return match_plural_case(word, plural);
        }
    }

    let chars: Vec<char> = word.chars().collect();
    let len = chars.len();
    let last = chars[len - 1].to_ascii_lowercase();
    let ends_with = |suffix: &str| lower.ends_with(suffix);

    if ends_with("s") && !ends_with("ss") && !ends_with("us") && !ends_with("is") {
        // Already plural: "posts", "categories".
        return word.to_string();
    }
    if ends_with("us") {
        return format!("{word}es"); // status -> statuses
    }
    if ends_with("is") {
        return format!("{}es", &word[..word.len() - 2]); // analysis -> analyses
    }
    if ends_with("ch") || ends_with("sh") || ends_with("ss") || ends_with("x") || ends_with("z") {
        return format!("{word}es");
    }
    if last == 'y' && len >= 2 && !is_vowel(chars[len - 2].to_ascii_lowercase()) {
        return format!("{}ies", &word[..word.len() - 1]);
    }
    if ends_with("fe") {
        return format!("{}ves", &word[..word.len() - 2]);
    }
    if last == 'f' && len >= 2 && !ends_with("ff") {
        return format!("{}ves", &word[..word.len() - 1]);
    }
    if ends_with("o") && len >= 2 && !is_vowel(chars[len - 2].to_ascii_lowercase()) {
        // potato -> potatoes, but photo -> photos: only the classic set.
        if matches!(
            &lower[..],
            "potato" | "tomato" | "hero" | "echo" | "veto" | "torpedo"
        ) {
            return format!("{word}es");
        }
        return format!("{word}s");
    }
    format!("{word}s")
}

fn match_plural_case(original: &str, replacement: &str) -> String {
    if original
        .chars()
        .next()
        .map(|c| c.is_ascii_uppercase())
        .unwrap_or(false)
    {
        let mut chars = replacement.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
            None => String::new(),
        }
    } else {
        replacement.to_string()
    }
}

/// Singularise a single English word.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::singularize;
/// assert_eq!(singularize("posts"), "post");
/// assert_eq!(singularize("people"), "person");
/// assert_eq!(singularize("categories"), "category");
/// ```
pub fn singularize(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let lower = word.to_ascii_lowercase();

    if UNCOUNTABLE.contains(&lower.as_str()) {
        return word.to_string();
    }
    for (singular, plural) in IRREGULAR {
        if lower == *plural {
            return singular.to_string();
        }
    }
    if lower.ends_with("ies") && word.len() > 3 {
        return format!("{}y", &word[..word.len() - 3]);
    }
    // knives -> knife, wives -> wife, lives -> life; but wolves -> wolf.
    if lower.ends_with("ives") && word.len() > 4 {
        return format!("{}ife", &word[..word.len() - 4]);
    }
    if lower.ends_with("ves") && word.len() > 3 {
        return format!("{}f", &word[..word.len() - 3]);
    }
    if lower.ends_with("ses") || lower.ends_with("xes") || lower.ends_with("zes") {
        return word[..word.len() - 2].to_string();
    }
    if lower.ends_with("ches") || lower.ends_with("shes") {
        return word[..word.len() - 2].to_string();
    }
    if lower.ends_with("sses") {
        return word[..word.len() - 2].to_string();
    }
    if lower.ends_with("s") && !lower.ends_with("ss") && !lower.ends_with("us") {
        return word[..word.len() - 1].to_string();
    }
    word.to_string()
}

/// Pluralise the final word of an underscore-separated name:
/// `post_comment` → `post_comments`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::pluralize_last;
/// assert_eq!(pluralize_last("post_comment"), "post_comments");
/// ```
pub fn pluralize_last(word: &str) -> String {
    match word.rfind('_') {
        Some(index) => {
            let (head, tail) = word.split_at(index + 1);
            format!("{head}{}", pluralize(tail))
        }
        None => pluralize(word),
    }
}

/// Singularise the final word: `post_comments` → `post_comment`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::singularize_last;
/// assert_eq!(singularize_last("post_comments"), "post_comment");
/// ```
pub fn singularize_last(word: &str) -> String {
    match word.rfind('_') {
        Some(index) => {
            let (head, tail) = word.split_at(index + 1);
            format!("{head}{}", singularize(tail))
        }
        None => singularize(word),
    }
}

/// `PostsController` / `posts` → `posts`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::underscore;
/// assert_eq!(underscore("PostsController"), "posts_controller");
/// assert_eq!(underscore("HTMLRenderer"), "html_renderer");
/// ```
pub fn underscore(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let chars: Vec<char> = input.chars().collect();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let previous_is_lower = index > 0
                && (chars[index - 1].is_ascii_lowercase() || chars[index - 1].is_ascii_digit());
            let next_is_lower = index + 1 < chars.len() && chars[index + 1].is_ascii_lowercase();
            if index > 0 && (previous_is_lower || next_is_lower) && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if *ch == ':' || *ch == '-' || *ch == ' ' {
            if !out.ends_with('_') {
                out.push('_');
            }
        } else {
            out.push(*ch);
        }
    }
    out
}

/// `posts` / `posts_controller` → `Posts` / `PostsController`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::camelize;
/// assert_eq!(camelize("posts_controller"), "PostsController");
/// assert_eq!(camelize("post"), "Post");
/// ```
pub fn camelize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut capitalise = true;
    for ch in input.chars() {
        if ch == '_' || ch == '-' || ch == ' ' || ch == '/' {
            capitalise = true;
        } else if capitalise {
            out.extend(ch.to_uppercase());
            capitalise = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// `post_comment` → `Post comment`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::humanize;
/// assert_eq!(humanize("post_comment"), "Post comment");
/// assert_eq!(humanize("user_id"), "User");
/// ```
pub fn humanize(input: &str) -> String {
    let stripped = input.trim_end_matches("_id");
    let spaced = stripped.replace(['_', '-'], " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// `post_comment` → `Post Comment`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::titleize;
/// assert_eq!(titleize("post_comment"), "Post Comment");
/// ```
pub fn titleize(input: &str) -> String {
    input
        .replace(['_', '-'], " ")
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `PostComment` → `post_comment`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::demodulize;
/// assert_eq!(demodulize("blog::models::Post"), "Post");
/// assert_eq!(demodulize("Post"), "Post");
/// ```
pub fn demodulize(path: &str) -> &str {
    match path.rsplit("::").next() {
        Some(last) => last,
        None => path,
    }
}

/// The table name for a model type, from `std::any::type_name`:
/// `blog::models::post::Post` → `posts`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::table_name_for_type;
/// assert_eq!(table_name_for_type("blog::models::post::Post"), "posts");
/// assert_eq!(
///     table_name_for_type("blog::models::post_comment::PostComment"),
///     "post_comments"
/// );
/// ```
pub fn table_name_for_type(type_name: &str) -> String {
    let base = demodulize(type_name);
    // Strip generic parameters such as `Post<T>`.
    let base = base.split('<').next().unwrap_or(base);
    pluralize_last(&underscore(base))
}

/// The route/controller name for a controller type:
/// `PostsController` → `posts`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::controller_name_for_type;
/// assert_eq!(
///     controller_name_for_type("blog::controllers::PostsController"),
///     "posts"
/// );
/// ```
pub fn controller_name_for_type(type_name: &str) -> String {
    let base = demodulize(type_name).split('<').next().unwrap_or(type_name);
    let underscored = underscore(base);
    underscored
        .strip_suffix("_controller")
        .unwrap_or(&underscored)
        .to_string()
}

/// `posts` → `PostsController`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::controller_struct_name;
/// assert_eq!(controller_struct_name("posts"), "PostsController");
/// ```
pub fn controller_struct_name(route_name: &str) -> String {
    format!("{}Controller", camelize(route_name))
}

/// `post` → `Post`, used by generators.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::model_struct_name;
/// assert_eq!(model_struct_name("posts"), "Post");
/// ```
pub fn model_struct_name(table: &str) -> String {
    camelize(&singularize_last(table))
}

/// A URL-safe slug: lowercase, alphanumerics and single hyphens.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::inflect::slugify;
/// assert_eq!(slugify("Hello, World!"), "hello-world");
/// assert_eq!(slugify("  ---  "), "");
/// ```
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pluralizes_regular_and_irregular_nouns() {
        assert_eq!(pluralize("post"), "posts");
        assert_eq!(pluralize("comment"), "comments");
        assert_eq!(pluralize("category"), "categories");
        assert_eq!(pluralize("status"), "statuses");
        assert_eq!(pluralize("box"), "boxes");
        assert_eq!(pluralize("match"), "matches");
        assert_eq!(pluralize("person"), "people");
        assert_eq!(pluralize("child"), "children");
        assert_eq!(pluralize("knife"), "knives");
        assert_eq!(pluralize("analysis"), "analyses");
        assert_eq!(pluralize("sheep"), "sheep");
    }

    #[test]
    fn pluralizing_a_plural_is_stable() {
        assert_eq!(pluralize("posts"), "posts");
        assert_eq!(pluralize("categories"), "categories");
    }

    #[test]
    fn singularizes_back() {
        for word in [
            "post", "comment", "category", "status", "box", "match", "person", "child", "knife",
        ] {
            let plural = pluralize(word);
            assert_eq!(singularize(&plural), word, "{word} -> {plural}");
        }
    }

    #[test]
    fn compound_names_only_inflect_the_last_word() {
        assert_eq!(pluralize_last("post_comment"), "post_comments");
        assert_eq!(pluralize_last("comment"), "comments");
        assert_eq!(singularize_last("post_comments"), "post_comment");
    }

    #[test]
    fn underscores_camel_case_and_acronyms() {
        assert_eq!(underscore("PostsController"), "posts_controller");
        assert_eq!(underscore("Post"), "post");
        assert_eq!(underscore("HTMLRenderer"), "html_renderer");
        assert_eq!(camelize("posts_controller"), "PostsController");
        assert_eq!(camelize("post"), "Post");
    }

    #[test]
    fn humanizes_and_titleizes() {
        assert_eq!(humanize("post_comment"), "Post comment");
        assert_eq!(humanize("user_id"), "User");
        assert_eq!(titleize("post_comment"), "Post Comment");
    }

    #[test]
    fn derives_table_and_controller_names_from_types() {
        assert_eq!(table_name_for_type("blog::models::post::Post"), "posts");
        assert_eq!(
            table_name_for_type("blog::models::post_comment::PostComment"),
            "post_comments"
        );
        assert_eq!(
            controller_name_for_type("blog::controllers::posts_controller::PostsController"),
            "posts"
        );
        assert_eq!(controller_struct_name("posts"), "PostsController");
        assert_eq!(model_struct_name("posts"), "Post");
    }

    #[test]
    fn slugifies() {
        assert_eq!(slugify("Hello, World!"), "hello-world");
        assert_eq!(slugify("  ---  "), "");
    }
}
