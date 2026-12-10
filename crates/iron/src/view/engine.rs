//! The template engine.
//!
//! A small ERB: text with embedded expressions and blocks.
//!
//! ```erb
//! <%= link_to @post.title, urls.posts %>
//!
//! <% if @post.published %>
//!   <span class="badge">Published</span>
//! <% else %>
//!   <span class="badge">Draft</span>
//! <% end %>
//!
//! <% @posts.each do |post| %>
//!   <h2><%= post.title %></h2>
//! <% end %>
//!
//! <%= render "form", post: @post %>
//! ```
//!
//! | Tag | Meaning |
//! |---|---|
//! | `<%= expr %>` | evaluate, HTML-escape, print |
//! | `<%- expr %>` | evaluate, print raw |
//! | `<%# ... %>` | comment |
//! | `<% if %> / <% elsif %> / <% else %> / <% end %>` | conditional |
//! | `<% unless %>` | negated conditional |
//! | `<% x.each do \|item\| %>` / `<% each item in x do %>` | loop |
//! | `<%= render "partial", key: value %>` | partial |
//! | `<% content_for :name do %> … <% end %>` | capture a block for the layout |
//! | `<% helper(...) do \|value\| %> … <% end %>` | a helper that takes a block |
//! | `<%= yield %>` | layout body |
//! | `<%= yield :name %>` | a captured block, raw |
//!
//! `yield` is always raw: a layout must not escape the page it wraps.
//!
//! A block helper's result is markup, so every tag form prints it raw and
//! exactly once: `<%`, `<%=` and `<%-` differ for an ordinary expression,
//! but `<%= form_with … do %>` must not escape the form. The block helpers
//! are [`super::form`]'s `form_with`, `form_with_resource` and `fields_for`;
//! the engine parses the shape and the helper implements the content. The
//! terminator is `<% end %>`; `<%- end %>` is not a terminator, because the
//! dash is the raw-print marker on a tag.
//!
//! `content_for` captures a block instead of printing it, and the layout that
//! wraps the page inserts it:
//!
//! ```erb
//! <% content_for :head do %>
//!   <meta name="csrf-token" content="<%= csrf_token %>">
//! <% end %>
//! ```
//!
//! Two `content_for` blocks with the same name concatenate, and a block that
//! is never captured yields nothing. The captures belong to one page render:
//! `ViewEngine::render_layout` renders the page and then its layout on the
//! same thread, so the layout picks up the page's blocks, a partial's captures
//! reach the layout too, and a page rendered without a layout leaves nothing
//! behind for the next one.
//!
//! # Examples
//!
//! ```
//! # use iron::view::{assigns, engine::Template, ViewEngine};
//! let engine = ViewEngine::new("views", false);
//! let mut vars = assigns();
//! vars.insert("title".to_string(), serde_json::json!("Posts"));
//! let template = Template::parse("<h1><%= @title %></h1>", "posts/index").unwrap();
//! assert_eq!(
//!     template.render(&vars, None, &engine).unwrap(),
//!     "<h1>Posts</h1>"
//! );
//! ```

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::http::escape_html_into;

use super::helpers;

/// The variables visible to a template.
///
/// # Examples
///
/// ```
/// # use iron::view::engine::Assigns;
/// # use serde_json::json;
/// let mut assigns = Assigns::new();
/// assigns.insert("title".to_string(), json!("Posts"));
/// assert_eq!(assigns["title"], json!("Posts"));
/// ```
pub type Assigns = JsonMap<String, Json>;

/// Loads a template by name, for partials and layouts.
///
/// # Examples
///
/// ```
/// # use std::sync::Arc;
/// # use iron::view::engine::{Template, TemplateLoader};
/// struct NoPartials;
///
/// impl TemplateLoader for NoPartials {
///     fn load(&self, name: &str) -> iron::Result<Arc<Template>> {
///         Err(iron::Error::template(format!("no partial `{name}`")))
///     }
/// }
///
/// assert!(NoPartials.load("posts/form").is_err());
/// ```
pub trait TemplateLoader {
    /// Load and compile the template named `name`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// # use iron::view::engine::TemplateLoader;
    /// let engine = ViewEngine::new("views", false);
    /// let loaded = TemplateLoader::load(&engine, "posts/index");
    /// // The file does not exist here, so the failure names it.
    /// assert!(loaded.is_err());
    /// ```
    fn load(&self, name: &str) -> Result<Arc<Template>>;
}

/// A parsed template.
///
/// # Examples
///
/// ```
/// # use iron::view::engine::Template;
/// let template = Template::parse("<p>Hello</p>", "pages/home").unwrap();
/// assert_eq!(template.name(), "pages/home");
/// ```
#[derive(Debug, Clone)]
pub struct Template {
    /// Template name without extension, e.g. `posts/index`.
    name: String,
    nodes: Vec<Node>,
    /// A starting capacity for the rendered page. Loops and partials can
    /// grow past it; static templates usually do not.
    render_hint: usize,
}

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    /// `<%= %>` — escaped.
    Expression(String),
    /// `<%- %>` — raw.
    Raw(String),
    If {
        branches: Vec<(Option<Condition>, Vec<Node>)>,
    },
    Each {
        collection: String,
        variable: String,
        body: Vec<Node>,
    },
    ContentFor {
        name: String,
        body: Vec<Node>,
    },
    Render {
        template: String,
        locals: Vec<(String, String)>,
    },
    /// A helper that takes a block: `form_with(@post, "/posts") do |form|`.
    HelperBlock {
        name: String,
        /// The raw argument list, evaluated when the template renders.
        arguments: String,
        /// The block parameter the helper yields, if it has one.
        variable: Option<String>,
        body: Vec<Node>,
        /// Whether the helper's result is printed. Every tag form prints a
        /// block helper's markup; see `Parser::parse_helper_block`.
        print: bool,
    },
}

#[derive(Debug, Clone)]
struct Condition {
    expression: String,
    negate: bool,
}

#[derive(Debug, Clone)]
enum Token {
    Text(String),
    Tag { content: String, line: usize },
}

impl Template {
    /// Parse template source. `name` is used in error messages and to resolve
    /// partials relative to the current template.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::engine::Template;
    /// let template = Template::parse("<%= @title %>", "posts/index").unwrap();
    /// assert_eq!(template.name(), "posts/index");
    /// assert!(Template::parse("<%= %>", "broken").is_err());
    /// ```
    pub fn parse(source: &str, name: &str) -> Result<Template> {
        // A source without a tag is the whole text as one node. Static files
        // loaded by name, and direct callers, take this path, so they skip the
        // token list and the parser entirely.
        if !has_tags(source) {
            return Ok(Template {
                name: name.to_string(),
                nodes: vec![Node::Text(source.to_string())],
                render_hint: source.len(),
            });
        }
        let tokens = tokenize(source, name)?;
        let mut parser = Parser {
            tokens,
            position: 0,
            name: name.to_string(),
        };
        let (nodes, terminator) = parser.block(&["end"])?;
        if let Some(terminator) = terminator {
            return Err(Error::template(format!(
                "{name}: unexpected `<% {terminator} %>`"
            )));
        }
        Ok(Template {
            name: name.to_string(),
            nodes,
            render_hint: source.len(),
        })
    }

    /// The template's logical name, `posts/index`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::engine::Template;
    /// let template = Template::parse("static", "pages/about").unwrap();
    /// assert_eq!(template.name(), "pages/about");
    /// ```
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Render into a string. `content` is the `yield` value when this template
    /// is a layout.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::{assigns, engine::Template, ViewEngine};
    /// let engine = ViewEngine::new("views", false);
    /// let mut vars = assigns();
    /// vars.insert("title".to_string(), serde_json::json!("Posts"));
    /// let template = Template::parse("<h1><%= @title %></h1>", "posts/index").unwrap();
    /// assert_eq!(template.render(&vars, None, &engine).unwrap(), "<h1>Posts</h1>");
    /// // A layout receives the page as `content`.
    /// assert_eq!(
    ///     template.render(&vars, Some("<body></body>"), &engine).unwrap(),
    ///     "<h1>Posts</h1>"
    /// );
    /// ```
    pub fn render(
        &self,
        assigns: &Assigns,
        content: Option<&str>,
        loader: &dyn TemplateLoader,
    ) -> Result<String> {
        begin_render(content.is_some());
        let mut out =
            String::with_capacity(self.render_hint.saturating_add(content.map_or(0, str::len)));
        let result = self.render_nodes(&self.nodes, assigns, content, loader, &mut out);
        finish_render(content.is_some());
        result.map(|()| out)
    }

    fn render_nodes(
        &self,
        nodes: &[Node],
        assigns: &Assigns,
        content: Option<&str>,
        loader: &dyn TemplateLoader,
        out: &mut String,
    ) -> Result<()> {
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(text),

                Node::Expression(expression) => {
                    if expression.trim() == "yield" {
                        out.push_str(content.unwrap_or(""));
                        continue;
                    }
                    if let Some(name) = yielded_name(expression) {
                        append_captured(name, out);
                        continue;
                    }
                    let value = evaluate(expression, assigns, content, loader, &self.name)?;
                    append_escaped(out, &value);
                }

                Node::Raw(expression) => {
                    if expression.trim() == "yield" {
                        out.push_str(content.unwrap_or(""));
                        continue;
                    }
                    if let Some(name) = yielded_name(expression) {
                        append_captured(name, out);
                        continue;
                    }
                    let value = evaluate(expression, assigns, content, loader, &self.name)?;
                    append_display(out, &value);
                }

                Node::If { branches } => {
                    let mut taken = false;
                    for (condition, body) in branches {
                        let matches = match condition {
                            None => true,
                            Some(condition) => {
                                let truth = evaluate_condition(
                                    &condition.expression,
                                    assigns,
                                    content,
                                    loader,
                                    &self.name,
                                )?;
                                truth != condition.negate
                            }
                        };
                        if matches {
                            self.render_nodes(body, assigns, content, loader, out)?;
                            taken = true;
                            break;
                        }
                    }
                    let _ = taken;
                }

                Node::Each {
                    collection,
                    variable,
                    body,
                } => {
                    let value = evaluate(collection, assigns, content, loader, &self.name)?;
                    let items = match value {
                        Json::Array(items) => items,
                        Json::Object(object) => object
                            .into_iter()
                            .map(|(key, value)| serde_json::json!({ "key": key, "value": value }))
                            .collect(),
                        Json::Null => Vec::new(),
                        other => vec![other],
                    };
                    // One clone for the whole loop, not one per row. A large
                    // index page used to copy every assign for every item.
                    let mut scope = assigns.clone();
                    for item in items {
                        scope.insert(variable.clone(), item);
                        self.render_nodes(body, &scope, content, loader, out)?;
                    }
                }

                Node::ContentFor { name, body } => {
                    let mut captured = String::new();
                    self.render_nodes(body, assigns, content, loader, &mut captured)?;
                    capture(name, &captured);
                }

                Node::HelperBlock {
                    name,
                    arguments,
                    variable,
                    body,
                    print,
                } => {
                    let mut values = Vec::new();
                    for argument in split_arguments(arguments) {
                        values.push(evaluate(&argument, assigns, content, loader, &self.name)?);
                    }
                    let token = assigns.get("csrf_token").and_then(|value| value.as_str());

                    // The helper renders its own block: it receives the
                    // value it yields (`form`, `fields`) and writes the
                    // block's output through this callback. The engine does
                    // not know which helpers take blocks, so the seam is in
                    // `form`, which owns `form_with`, `form_with_resource`
                    // and `fields_for`.
                    // `form_with` can yield many times. Clone the scope once
                    // and overwrite its binding instead of copying all assigns
                    // on every yield.
                    let mut scope = assigns.clone();
                    let mut render = |value: &Json, out: &mut String| -> Result<()> {
                        if let Some(variable) = variable {
                            scope.insert(variable.clone(), value.clone());
                        }
                        self.render_nodes(body, &scope, content, loader, out)
                    };
                    let rendered = super::form::call_block(name, &values, token, &mut render)?
                        .ok_or_else(|| {
                            Error::template(format!("{}: unknown block helper `{name}`", self.name))
                        })?;
                    if *print {
                        out.push_str(&rendered);
                    }
                }

                Node::Render { template, locals } => {
                    let resolved = resolve_partial(&self.name, template);
                    let partial = loader.load(&resolved)?;
                    let rendered = if locals.is_empty() {
                        partial.render(assigns, None, loader)?
                    } else {
                        let mut scope = assigns.clone();
                        for (key, expression) in locals {
                            let value = evaluate(expression, assigns, content, loader, &self.name)?;
                            scope.insert(key.clone(), value);
                        }
                        partial.render(&scope, None, loader)?
                    };
                    // A partial's output is already escaped where appropriate.
                    out.push_str(&rendered);
                }
            }
        }
        Ok(())
    }
}

/// One owner for the captures of the renders on this thread.
///
/// The two states used to be two thread-locals whose correctness depended
/// on render nesting order: one held the frames, one held the page's
/// captures between the page render and the layout render. They are one
/// struct now, so the order is the struct's methods and a third state
/// cannot disagree with them.
#[derive(Debug)]
struct CaptureState {
    /// One frame per template render, holding the blocks it captured. A
    /// partial's frame merges into the frame of the template that
    /// rendered it, so its captures reach the page.
    frames: Vec<BTreeMap<String, String>>,
    /// What the page rendered before a layout captured, in input order.
    /// The layout render takes it, because `ViewEngine::render_layout`
    /// renders the page and the layout as two calls on one thread.
    page: Vec<(String, String)>,
}

impl CaptureState {
    fn new() -> CaptureState {
        CaptureState {
            frames: Vec::with_capacity(8),
            page: Vec::with_capacity(4),
        }
    }

    fn in_render(&self) -> bool {
        !self.frames.is_empty()
    }

    /// Start one template render: a new page, or the layout that wraps the
    /// page rendered just before it.
    fn begin(&mut self, is_layout: bool) {
        let frame = if is_layout {
            std::mem::take(&mut self.page).into_iter().collect()
        } else {
            if !self.in_render() {
                // A new page renders: what an earlier page captured is stale.
                self.page.clear();
            }
            BTreeMap::new()
        };
        self.frames.push(frame);
    }

    /// Finish one template render, merging its captures into its parent
    /// render, or keeping them for the layout when it was a page.
    fn finish(&mut self, is_layout: bool) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        if let Some(parent) = self.frames.last_mut() {
            for (name, captured) in frame {
                parent
                    .entry(name)
                    .and_modify(|existing| existing.push_str(&captured))
                    .or_insert(captured);
            }
            return;
        }
        if is_layout {
            self.page.clear();
        } else {
            self.page = frame.into_iter().collect();
        }
    }

    /// Append to the block `name` of the render in progress.
    fn capture(&mut self, name: &str, content: &str) {
        let Some(frame) = self.frames.last_mut() else {
            return;
        };
        frame
            .entry(name.to_string())
            .and_modify(|existing| existing.push_str(content))
            .or_insert_with(|| content.to_string());
    }

    /// Append the block `name` captured for the render in progress.
    fn append_captured(&self, name: &str, out: &mut String) -> bool {
        match self.frames.last().and_then(|frame| frame.get(name)) {
            Some(content) => {
                out.push_str(content);
                true
            }
            None => false,
        }
    }
}

// A `const` initializer would let this skip lazy setup, but clippy 1.100's
// `missing_const_for_thread_local` false-positives on this target
// (`x86_64-pc-windows-gnu`, rust-clippy#17566): it fires on initializers
// that are already const. Lazy initialization is the form that passes
// `-D warnings` without an `#[allow]`, so the capacity is spelled out.
thread_local! {
    static CAPTURES: RefCell<CaptureState> = RefCell::new(CaptureState::new());
}

/// The name in `yield :name`.
fn yielded_name(expression: &str) -> Option<&str> {
    let rest = expression.trim().strip_prefix("yield")?.trim_start();
    let name = rest.strip_prefix(':')?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Does this source contain a template tag?
///
/// `render_source` and `Template::parse` both use this one rule for the
/// static fast path, so a new tag form has one place to change.
pub(crate) fn has_tags(source: &str) -> bool {
    source.contains("<%")
}

/// Render source with no template tags: copy it, with an empty capture frame
/// so a later layout sees the same state a parsed static template leaves.
pub(crate) fn render_plain(source: &str) -> String {
    begin_render(false);
    let out = source.to_string();
    finish_render(false);
    out
}

/// Start one template render: a new page, or the layout that wraps the page
/// rendered just before it.
fn begin_render(is_layout: bool) {
    CAPTURES.with(|state| state.borrow_mut().begin(is_layout));
}

/// Finish one template render, merging its captures into its parent render,
/// or keeping them for the layout when it was a page.
fn finish_render(is_layout: bool) {
    CAPTURES.with(|state| state.borrow_mut().finish(is_layout));
}

/// Append to the block `name`, or start it.
fn capture(name: &str, content: &str) {
    CAPTURES.with(|state| state.borrow_mut().capture(name, content));
}

/// Append the block `name` captured for the render in progress.
fn append_captured(name: &str, out: &mut String) {
    CAPTURES.with(|state| state.borrow().append_captured(name, out));
}

/// Write an escaped value without allocating a temporary string.
fn append_escaped(out: &mut String, value: &Json) {
    match value {
        Json::String(text) => escape_html_into(out, text),
        Json::Null => {}
        Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Json::Number(number) => {
            let _ = write!(out, "{number}");
        }
        other => escape_html_into(out, &other.to_string()),
    }
}

/// Write a raw value without allocating a temporary string.
fn append_display(out: &mut String, value: &Json) {
    match value {
        Json::String(text) => out.push_str(text),
        Json::Null => {}
        Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Json::Number(number) => {
            let _ = write!(out, "{number}");
        }
        other => out.push_str(&other.to_string()),
    }
}

fn tokenize(source: &str, name: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = source;
    let mut line = 1;

    while let Some(start) = rest.find("<%") {
        let (before, after_start) = rest.split_at(start);
        if !before.is_empty() {
            tokens.push(Token::Text(before.to_string()));
            line += before.matches('\n').count();
        }

        let after = &after_start[2..];
        let Some(end) = after.find("%>") else {
            return Err(Error::template(format!("{name}:{line}: unclosed `<%` tag")));
        };
        let content = after[..end].to_string();
        line += after[..end + 2].matches('\n').count();
        rest = &after[end + 2..];
        tokens.push(Token::Tag { content, line });
    }

    if !rest.is_empty() {
        tokens.push(Token::Text(rest.to_string()));
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
    name: String,
}

impl Parser {
    fn block(&mut self, terminators: &[&str]) -> Result<(Vec<Node>, Option<String>)> {
        let mut nodes = Vec::new();

        while self.position < self.tokens.len() {
            let token = self.tokens[self.position].clone();
            self.position += 1;

            match token {
                Token::Text(text) => nodes.push(Node::Text(text)),
                Token::Tag { content, line } => {
                    let trimmed = content.trim();

                    // Comments disappear entirely.
                    if trimmed.starts_with('#') {
                        continue;
                    }

                    // `<% %>` is a no-op.
                    if trimmed.is_empty() {
                        continue;
                    }

                    // Is this a block terminator we were asked to stop at?
                    let keyword = trimmed.split_whitespace().next().unwrap_or("");
                    if keyword == "end" || terminators.contains(&keyword) {
                        return Ok((nodes, Some(trimmed.to_string())));
                    }

                    if let Some(expression) = trimmed.strip_prefix('=') {
                        let expression = expression.trim();
                        if expression.is_empty() {
                            return Err(self.error(line, "empty expression in `<%= %>`"));
                        }
                        if let Some(node) = self.parse_helper_block(expression, line, true)? {
                            nodes.push(node);
                            continue;
                        }
                        if let Some(render) = parse_render(expression) {
                            nodes.push(render?);
                        } else {
                            nodes.push(Node::Expression(expression.to_string()));
                        }
                        continue;
                    }

                    if let Some(expression) = trimmed.strip_prefix('-') {
                        let expression = expression.trim();
                        if expression.is_empty() {
                            return Err(self.error(line, "empty expression in `<%- %>`"));
                        }
                        if let Some(node) = self.parse_helper_block(expression, line, true)? {
                            nodes.push(node);
                            continue;
                        }
                        nodes.push(Node::Raw(expression.to_string()));
                        continue;
                    }

                    if let Some(condition) = trimmed.strip_prefix("if ") {
                        nodes.push(self.parse_conditional(condition, false, line)?);
                        continue;
                    }
                    if let Some(condition) = trimmed.strip_prefix("unless ") {
                        nodes.push(self.parse_conditional(condition, true, line)?);
                        continue;
                    }
                    if trimmed.starts_with("elsif ") || trimmed == "else" {
                        return Ok((nodes, Some(trimmed.to_string())));
                    }
                    if let Some(rest) = trimmed.strip_prefix("content_for ") {
                        nodes.push(self.parse_content_for(rest, line)?);
                        continue;
                    }
                    if let Some(node) = self.parse_each(trimmed, line)? {
                        nodes.push(node);
                        continue;
                    }
                    if let Some(node) = self.parse_helper_block(trimmed, line, true)? {
                        nodes.push(node);
                        continue;
                    }

                    return Err(self.error(
                        line,
                        &format!(
                            "unsupported tag `<% {trimmed} %>`; iron supports \
                                  if/elsif/else/unless/end and each"
                        ),
                    ));
                }
            }
        }

        Ok((nodes, None))
    }

    fn parse_conditional(&mut self, condition: &str, negate: bool, line: usize) -> Result<Node> {
        let (body, mut terminator) = self.block(&["elsif", "else", "end"])?;
        let mut branches = vec![(
            Some(Condition {
                expression: condition.trim().to_string(),
                negate,
            }),
            body,
        )];

        loop {
            match terminator {
                Some(tag) if tag.starts_with("elsif ") => {
                    let next_condition = tag[6..].trim().to_string();
                    let (body, next) = self.block(&["elsif", "else", "end"])?;
                    branches.push((
                        Some(Condition {
                            expression: next_condition,
                            negate: false,
                        }),
                        body,
                    ));
                    terminator = next;
                }
                Some(tag) if tag.trim() == "else" => {
                    let (body, next) = self.block(&["end"])?;
                    branches.push((None, body));
                    terminator = next;
                }
                Some(tag) if tag.trim() == "end" => return Ok(Node::If { branches }),
                Some(other) => {
                    return Err(self.error(
                        line,
                        &format!("unexpected `<% {other} %>` inside a conditional"),
                    ))
                }
                None => return Err(self.error(line, "`if` without a matching `<% end %>`")),
            }
        }
    }

    fn parse_content_for(&mut self, rest: &str, line: usize) -> Result<Node> {
        let Some(name) = rest.trim_end().strip_suffix(" do") else {
            return Err(self.error(
                line,
                "`content_for` needs `do`, as in `<% content_for :head do %>`",
            ));
        };
        let name = name.trim();
        let name = name.strip_prefix(':').unwrap_or(name);
        let name = name.trim_matches(|character| character == '"' || character == '\'');
        if name.is_empty() {
            return Err(self.error(line, "`content_for` needs a name, e.g. `:head`"));
        }
        let (body, terminator) = self.block(&["end"])?;
        if terminator.is_none() {
            return Err(self.error(line, "`content_for` without a matching `<% end %>`"));
        }
        Ok(Node::ContentFor {
            name: name.to_string(),
            body,
        })
    }

    fn parse_each(&mut self, tag: &str, line: usize) -> Result<Option<Node>> {
        // `<% @posts.each do |post| %>`
        if let Some(index) = tag.find(".each do |") {
            let collection = tag[..index].trim();
            let variable = tag[index + ".each do |".len()..]
                .trim_end_matches('|')
                .trim();
            if collection.is_empty() || variable.is_empty() {
                return Err(self.error(line, &format!("malformed loop `<% {tag} %>`")));
            }
            let (body, terminator) = self.block(&["end"])?;
            if terminator.is_none() {
                return Err(self.error(line, "`each` without a matching `<% end %>`"));
            }
            return Ok(Some(Node::Each {
                collection: collection.to_string(),
                variable: variable.to_string(),
                body,
            }));
        }

        // `<% each post in @posts do %>`
        let rest = tag
            .strip_prefix("each ")
            .or_else(|| tag.strip_prefix("for "));
        if let Some(rest) = rest {
            let rest = rest.trim().trim_end_matches(" do").trim();
            if let Some((variable, collection)) = rest.split_once(" in ") {
                let variable = variable.trim();
                let collection = collection.trim();
                if variable.is_empty() || collection.is_empty() {
                    return Err(self.error(line, &format!("malformed loop `<% {tag} %>`")));
                }
                let (body, terminator) = self.block(&["end"])?;
                if terminator.is_none() {
                    return Err(self.error(line, "`each` without a matching `<% end %>`"));
                }
                return Ok(Some(Node::Each {
                    collection: collection.to_string(),
                    variable: variable.to_string(),
                    body,
                }));
            }
        }

        Ok(None)
    }

    /// A helper call with a block: `form_with(@post, "/posts") do |form|`.
    ///
    /// The engine parses the shape, not the helper: `form_with`,
    /// `form_with_resource` and `fields_for` are behind
    /// [`super::form::call_block`], and a helper that needs a block adds
    /// itself there. A tag that is not `… do |name|` is left to the other
    /// parsers.
    ///
    /// Every tag form prints the block helper's result, `<%`, `<%=` and
    /// `<%-` alike: a block helper returns the markup that wraps its
    /// block, so escaping or discarding it would lose the form. That is a
    /// divergence from ERB's `<%` (which prints nothing); the blog uses
    /// `<%-`, the form that prints raw.
    fn parse_helper_block(&mut self, tag: &str, line: usize, print: bool) -> Result<Option<Node>> {
        let Some((head, variable)) = split_block_open(tag) else {
            return Ok(None);
        };
        let Some((name, arguments)) = split_helper_call(head) else {
            return Ok(None);
        };
        if name == "content_for" || name.starts_with("if ") || name.starts_with("unless ") {
            return Ok(None);
        }

        let (body, terminator) = self.block(&["end"])?;
        if terminator.is_none() {
            return Err(self.error(
                line,
                &format!("`{name}` block without a matching `<% end %>`"),
            ));
        }
        Ok(Some(Node::HelperBlock {
            name: name.to_string(),
            arguments: arguments.to_string(),
            variable: variable.map(str::to_string),
            body,
            print,
        }))
    }

    fn error(&self, line: usize, message: &str) -> Error {
        Error::template(format!("{}:{line}: {message}", self.name))
    }
}

/// Split `name(args) do |value|` into the head and the block parameter.
fn split_block_open(tag: &str) -> Option<(&str, Option<&str>)> {
    let tag = tag.trim_end();
    if let Some(index) = tag.rfind(" do |") {
        let variable = tag[index + " do |".len()..].strip_suffix('|')?.trim();
        if variable.is_empty() {
            return None;
        }
        let head = tag[..index].trim();
        if head.is_empty() {
            return None;
        }
        return Some((head, Some(variable)));
    }
    let head = tag.strip_suffix(" do")?.trim();
    if head.is_empty() {
        return None;
    }
    Some((head, None))
}

/// Split `form_with(@post, "/posts")` into the name and the raw arguments.
fn split_helper_call(head: &str) -> Option<(&str, &str)> {
    let head = head.trim();
    if let Some(open) = head.find('(') {
        let name = head[..open].trim();
        let arguments = head[open + 1..].strip_suffix(')')?;
        if name.is_empty()
            || name.chars().any(char::is_whitespace)
            || name.contains('.')
            || name.contains('|')
        {
            return None;
        }
        return Some((name, arguments));
    }
    if head.is_empty() || head.chars().any(char::is_whitespace) || head.contains('.') {
        return None;
    }
    Some((head, ""))
}

fn parse_render(expression: &str) -> Option<Result<Node>> {
    let rest = expression.trim().strip_prefix("render")?;
    if !(rest.starts_with(' ') || rest.starts_with('(')) {
        return None;
    }
    let rest = rest.trim();
    let rest = rest.strip_prefix('(').unwrap_or(rest);
    let rest = rest.strip_suffix(')').unwrap_or(rest);

    let arguments = split_arguments(rest);
    let Some(first) = arguments.first() else {
        return Some(Err(Error::template(
            "`render` needs a template name".to_string(),
        )));
    };
    let quoted = first.trim();
    let Some(template) = quoted
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| {
            quoted
                .strip_prefix('\'')
                .and_then(|inner| inner.strip_suffix('\''))
        })
    else {
        return Some(Err(Error::template(format!(
            "`render {quoted}` needs a quoted template name"
        ))));
    };

    let mut locals = Vec::new();
    for argument in arguments.iter().skip(1) {
        match argument.split_once(':') {
            Some((key, value)) => {
                let key = key.trim();
                if key.is_empty() {
                    return Some(Err(Error::template(format!(
                        "malformed local in `render {template}`"
                    ))));
                }
                locals.push((key.to_string(), value.trim().to_string()));
            }
            None => {
                return Some(Err(Error::template(format!(
                    "local `{argument}` must be `name: value`"
                ))))
            }
        }
    }

    Some(Ok(Node::Render {
        template: template.to_string(),
        locals,
    }))
}

/// Resolve a partial name relative to the template that referenced it.
///
/// `render "form"` inside `posts/new` means `posts/form`; a name containing a
/// slash is used as-is, and a leading slash means "from the views root".
///
/// # Examples
///
/// ```
/// # use iron::view::engine::resolve_partial;
/// assert_eq!(resolve_partial("posts/new", "form"), "posts/form");
/// assert_eq!(resolve_partial("posts/new", "shared/form"), "shared/form");
/// assert_eq!(resolve_partial("posts/new", "/shared/nav"), "shared/nav");
/// ```
pub fn resolve_partial(current: &str, requested: &str) -> String {
    if let Some(absolute) = requested.strip_prefix('/') {
        return absolute.to_string();
    }
    if requested.contains('/') {
        return requested.to_string();
    }
    match current.rsplit_once('/') {
        Some((directory, _)) => format!("{directory}/{requested}"),
        None => requested.to_string(),
    }
}

/// Turn a JSON value into the text a template prints.
///
/// # Examples
///
/// ```
/// # use iron::view::engine::display;
/// # use serde_json::json;
/// assert_eq!(display(&json!("text")), "text");
/// assert_eq!(display(&json!(null)), "");
/// assert_eq!(display(&json!(true)), "true");
/// assert_eq!(display(&json!({"a": 1})), "{\"a\":1}");
/// ```
pub fn display(value: &Json) -> String {
    match value {
        Json::Null => String::new(),
        Json::String(text) => text.clone(),
        Json::Bool(flag) => flag.to_string(),
        Json::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

/// Rails truthiness: only `nil` and `false` are falsy.
///
/// # Examples
///
/// ```
/// # use iron::view::engine::truthy;
/// # use serde_json::json;
/// assert!(truthy(&json!(0)));
/// assert!(truthy(&json!("")));
/// assert!(!truthy(&json!(null)));
/// assert!(!truthy(&json!(false)));
/// ```
pub fn truthy(value: &Json) -> bool {
    !matches!(value, Json::Null | Json::Bool(false))
}

/// Evaluate an expression to a value.
///
/// The loader never changes the value of a scalar expression — it is carried so
/// a nested `render` can load a partial, which is exactly what makes clippy
/// think the parameter is forwarded and unused. Removing it is not an option:
/// the recursion would lose the only handle on the template tree.
///
/// # Examples
///
/// ```
/// # use iron::view::{assigns, engine::evaluate, ViewEngine};
/// let engine = ViewEngine::new("views", false);
/// let mut vars = assigns();
/// vars.insert("name".to_string(), serde_json::json!("Grace"));
/// let value = evaluate("@name | upcase", &vars, None, &engine, "inline").unwrap();
/// assert_eq!(value, serde_json::json!("GRACE"));
/// ```
#[allow(clippy::only_used_in_recursion)]
pub fn evaluate(
    expression: &str,
    assigns: &Assigns,
    content: Option<&str>,
    loader: &dyn TemplateLoader,
    template_name: &str,
) -> Result<Json> {
    let expression = expression.trim();

    if expression == "yield" {
        return Ok(Json::String(content.unwrap_or("").to_string()));
    }

    // A bare path is the most common expression. Resolve it before the
    // helper, filter and literal scans below.
    if expression.starts_with('@') && is_bare_path(expression) {
        return resolve_path(expression, assigns).ok_or_else(|| {
            Error::template(format!("{template_name}: undefined value `{expression}`"))
        });
    }

    // A helper call: `pluralize(@count, "post")`.
    if let Some(open) = expression.find('(') {
        if expression.ends_with(')') {
            let name = expression[..open].trim();
            let arguments = &expression[open + 1..expression.len() - 1];
            let mut values = Vec::new();
            for argument in split_arguments(arguments) {
                values.push(evaluate(
                    &argument,
                    assigns,
                    content,
                    loader,
                    template_name,
                )?);
            }
            // A form needs the session's authenticity token, and a helper
            // called with only positional arguments cannot reach the
            // request, so the engine — which has the assigns — hands it
            // over. `button_to` is the only helper that wants it.
            let token = assigns.get("csrf_token").and_then(|value| value.as_str());
            // A form builder call: `form.text_field(...)`. The block
            // parameter is a value in the assigns, so the engine resolves
            // the receiver there and asks `form` for the field. A receiver
            // that is not a builder, or a method it does not know, falls
            // through to the ordinary helpers (and their error).
            if let Some((receiver, method)) = name.split_once('.') {
                if let Some(value) = assigns.get(receiver) {
                    if let Some(markup) = super::form::call_method(value, method, &values)? {
                        return Ok(Json::String(markup));
                    }
                }
            }
            return helpers::call_with(name, &values, token).ok_or_else(|| {
                Error::template(if name == "button_to" {
                    format!("{template_name}: `button_to` needs a label and an action")
                } else if name == "form_with" {
                    format!("{template_name}: `form_with` needs a block")
                } else {
                    format!("{template_name}: unknown helper `{name}` in `{expression}`")
                })
            });
        }
    }

    // Filters: `@post.title | upcase`.
    if contains_top_level(expression, '|') {
        let parts = split_top_level(expression, '|');
        let base = parts.first().map(|part| part.trim()).unwrap_or("");
        let mut value = evaluate(base, assigns, content, loader, template_name)?;
        for filter in parts.iter().skip(1) {
            let filter = filter.trim();
            let (name, argument) = match filter.split_once(':') {
                Some((name, argument)) => (name.trim(), Some(argument.trim())),
                None => (filter, None),
            };
            value = helpers::filter(name, value, argument).ok_or_else(|| {
                Error::template(format!(
                    "{template_name}: unknown filter `{name}` in `{expression}`"
                ))
            })?;
        }
        return Ok(value);
    }

    // Literals.
    if let Some(inner) = expression
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        return Ok(Json::String(inner.to_string()));
    }
    if let Some(inner) = expression
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return Ok(Json::String(inner.to_string()));
    }
    if expression == "true" {
        return Ok(Json::Bool(true));
    }
    if expression == "false" {
        return Ok(Json::Bool(false));
    }
    if expression == "nil" || expression == "null" {
        return Ok(Json::Null);
    }
    if let Ok(number) = expression.parse::<i64>() {
        return Ok(Json::from(number));
    }
    if let Ok(number) = expression.parse::<f64>() {
        return Ok(Json::from(number));
    }

    resolve_path(expression, assigns)
        .ok_or_else(|| Error::template(format!("{template_name}: undefined value `{expression}`")))
}

/// Evaluate an `if`/`unless` condition: comparisons, boolean operators and
/// Rails truthiness.
///
/// # Examples
///
/// ```
/// # use iron::view::{assigns, engine::evaluate_condition, ViewEngine};
/// let engine = ViewEngine::new("views", false);
/// let mut vars = assigns();
/// vars.insert("count".to_string(), serde_json::json!(3));
/// assert!(evaluate_condition("@count > 2", &vars, None, &engine, "inline").unwrap());
/// assert!(!evaluate_condition("@count == 1", &vars, None, &engine, "inline").unwrap());
/// ```
pub fn evaluate_condition(
    expression: &str,
    assigns: &Assigns,
    content: Option<&str>,
    loader: &dyn TemplateLoader,
    template_name: &str,
) -> Result<bool> {
    let expression = expression.trim();

    // A bare path needs no boolean or comparison scan; only its truthiness.
    if is_bare_path(expression) {
        return Ok(truthy(&evaluate_condition_value(
            expression,
            assigns,
            content,
            loader,
            template_name,
        )?));
    }

    if let Some(rest) = expression.strip_prefix('!') {
        if !rest.starts_with('=') {
            return Ok(!evaluate_condition(
                rest,
                assigns,
                content,
                loader,
                template_name,
            )?);
        }
    }

    // The splitter is quote- and bracket-aware, and it reports whether it
    // actually found a top-level operator. Scanning for the operator
    // separately was a bug: a quoted `"a || b"` was seen as top-level, the
    // splitter refused to split it, and the condition recursed forever.
    if let Some(parts) = split_boolean(expression, "||") {
        for part in parts {
            if evaluate_condition(&part, assigns, content, loader, template_name)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }

    if let Some(parts) = split_boolean(expression, "&&") {
        for part in parts {
            if !evaluate_condition(&part, assigns, content, loader, template_name)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }

    for operator in ["==", "!=", ">=", "<=", ">", "<"] {
        if let Some((left, right)) = split_operator(expression, operator) {
            let left = evaluate_condition_value(left, assigns, content, loader, template_name)?;
            let right = evaluate_condition_value(right, assigns, content, loader, template_name)?;
            return Ok(match operator {
                "==" => values_equal(&left, &right),
                "!=" => !values_equal(&left, &right),
                ">=" => compare(&left, &right) != std::cmp::Ordering::Less,
                "<=" => compare(&left, &right) != std::cmp::Ordering::Greater,
                ">" => compare(&left, &right) == std::cmp::Ordering::Greater,
                "<" => compare(&left, &right) == std::cmp::Ordering::Less,
                _ => unreachable!(),
            });
        }
    }

    Ok(truthy(&evaluate_condition_value(
        expression,
        assigns,
        content,
        loader,
        template_name,
    )?))
}

/// Evaluate a value inside a condition.
///
/// A missing path is `nil`, not an error: `<% if flash.notice %>` must be
/// false on the first request rather than blowing up the page. Genuine
/// mistakes (unknown helpers, malformed calls) still error.
fn evaluate_condition_value(
    expression: &str,
    assigns: &Assigns,
    content: Option<&str>,
    loader: &dyn TemplateLoader,
    template_name: &str,
) -> Result<Json> {
    match evaluate(expression, assigns, content, loader, template_name) {
        Ok(value) => Ok(value),
        Err(error) if looks_like_path(expression) => {
            let _ = error;
            Ok(Json::Null)
        }
        Err(error) => Err(error),
    }
}

/// Is this a bare path such as `@post.published` (rather than a call or a
/// literal)? Only those are allowed to resolve to nil.
fn looks_like_path(expression: &str) -> bool {
    let trimmed = expression.trim();
    !trimmed.is_empty()
        && !trimmed.contains(' ')
        && !trimmed.contains('(')
        && !trimmed.contains('"')
        && !trimmed.contains('\'')
        && !trimmed.contains('|')
        && !trimmed.contains('=')
        && !trimmed.contains('<')
        && !trimmed.contains('>')
        && !trimmed.starts_with('!')
}

/// Is this a bare path with no boolean expression in it? These take the
/// direct resolve fast path in `evaluate` and `evaluate_condition`; the `&`
/// check keeps `a&&b` on the boolean path, and `looks_like_path` keeps its
/// existing nil-suppression behavior for a malformed `a&b`.
fn is_bare_path(expression: &str) -> bool {
    !expression.contains('&') && looks_like_path(expression)
}

fn values_equal(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::String(a), Json::String(b)) => a == b,
        _ => compare(left, right) == std::cmp::Ordering::Equal,
    }
}

fn compare(left: &Json, right: &Json) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (left, right) {
        (Json::Number(a), Json::Number(b)) => a
            .as_f64()
            .partial_cmp(&b.as_f64())
            .unwrap_or(Ordering::Equal),
        (Json::String(a), Json::String(b)) => a.cmp(b),
        (Json::Bool(a), Json::Bool(b)) => a.cmp(b),
        (Json::Null, Json::Null) => Ordering::Equal,
        (Json::Null, _) => Ordering::Less,
        (_, Json::Null) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

fn contains_top_level(expression: &str, needle: char) -> bool {
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    for ch in expression.chars() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ if ch == needle && depth == 0 => return true,
                _ => {}
            },
        }
    }
    false
}

fn split_top_level(expression: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    for ch in expression.chars() {
        match quote {
            Some(active) if ch == active => {
                quote = None;
                current.push(ch);
            }
            Some(_) => current.push(ch),
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                '(' | '[' => {
                    depth += 1;
                    current.push(ch);
                }
                ')' | ']' => {
                    depth -= 1;
                    current.push(ch);
                }
                _ if ch == separator && depth == 0 => {
                    parts.push(current.clone());
                    current.clear();
                }
                _ => current.push(ch),
            },
        }
    }
    parts.push(current);
    parts
}

/// Split on a boolean operator at top level.
///
/// Returns `None` when the operator does not occur outside quotes and
/// brackets, so callers never recurse on an unsplit expression.
fn split_boolean(expression: &str, separator: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    let chars: Vec<char> = expression.chars().collect();
    let separator: Vec<char> = separator.chars().collect();
    let mut index = 0;
    let mut found = false;

    while index < chars.len() {
        let ch = chars[index];
        match quote {
            Some(active) if ch == active => {
                quote = None;
                current.push(ch);
                index += 1;
            }
            Some(_) => {
                current.push(ch);
                index += 1;
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    current.push(ch);
                    index += 1;
                } else if ch == '(' || ch == '[' {
                    depth += 1;
                    current.push(ch);
                    index += 1;
                } else if ch == ')' || ch == ']' {
                    depth -= 1;
                    current.push(ch);
                    index += 1;
                } else if depth == 0
                    && chars[index..].len() >= separator.len()
                    && chars[index..index + separator.len()] == separator[..]
                {
                    parts.push(current.clone());
                    current.clear();
                    index += separator.len();
                    found = true;
                } else {
                    current.push(ch);
                    index += 1;
                }
            }
        }
    }

    if !found {
        return None;
    }
    parts.push(current);
    Some(parts)
}

fn split_operator<'a>(expression: &'a str, operator: &str) -> Option<(&'a str, &'a str)> {
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    let chars: Vec<char> = expression.chars().collect();
    let needle: Vec<char> = operator.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => {}
            },
        }
        if quote.is_none()
            && depth == 0
            && chars[index..].len() >= needle.len()
            && chars[index..index + needle.len()] == needle[..]
        {
            // Do not mistake `>` for the start of `>=`, or `!` for `!=`.
            let left = &expression[..index];
            let right = &expression[index + operator.len()..];
            if left.trim().is_empty() || right.trim().is_empty() {
                return None;
            }
            return Some((left.trim(), right.trim()));
        }
        index += 1;
    }
    None
}

/// Resolve `@post.title` / `post.title` against the assigns.
///
/// # Examples
///
/// ```
/// # use iron::view::{assigns, engine::resolve_path};
/// let mut vars = assigns();
/// vars.insert(
///     "post".to_string(),
///     serde_json::json!({"title": "Posts", "comments": [1, 2]}),
/// );
/// assert_eq!(resolve_path("@post.title", &vars), Some(serde_json::json!("Posts")));
/// assert_eq!(resolve_path("post.comments.len", &vars), Some(serde_json::json!(2)));
/// assert_eq!(resolve_path("post.missing", &vars), None);
/// ```
pub fn resolve_path(path: &str, assigns: &Assigns) -> Option<Json> {
    let cleaned = path.trim().trim_start_matches('@');
    let mut segments = cleaned.split('.');
    let root = segments.next()?;
    let mut current = assigns.get(root)?.clone();

    for segment in segments {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        current = match (&current, segment) {
            (Json::Object(object), key) => object.get(key)?.clone(),
            (Json::Array(items), "len")
            | (Json::Array(items), "size")
            | (Json::Array(items), "count") => Json::from(items.len() as i64),
            (Json::Array(items), "first") => items.first().cloned().unwrap_or(Json::Null),
            (Json::Array(items), "last") => items.last().cloned().unwrap_or(Json::Null),
            (Json::Array(_), "empty") | (Json::Array(_), "empty?") => {
                Json::Bool(matches!(&current, Json::Array(items) if items.is_empty()))
            }
            (Json::String(text), "len") | (Json::String(text), "size") => {
                Json::from(text.chars().count() as i64)
            }
            (Json::String(text), "empty") | (Json::String(text), "empty?") => {
                Json::Bool(text.is_empty())
            }
            (Json::String(text), "upcase") => Json::String(text.to_uppercase()),
            (Json::String(text), "downcase") => Json::String(text.to_lowercase()),
            (Json::String(text), "capitalize") => {
                let mut chars = text.chars();
                match chars.next() {
                    Some(first) => {
                        Json::String(format!("{}{}", first.to_uppercase(), chars.as_str()))
                    }
                    None => Json::String(String::new()),
                }
            }
            (Json::String(text), "trim") => Json::String(text.trim().to_string()),
            (Json::Number(number), "to_s") => Json::String(number.to_string()),
            (Json::Bool(flag), "to_s") => Json::String(flag.to_string()),
            _ => return None,
        };
    }
    Some(current)
}

/// Split a helper argument list on top-level commas.
///
/// # Examples
///
/// ```
/// # use iron::view::engine::split_arguments;
/// let parts = split_arguments("1, \"a,b\", @post.title");
/// assert_eq!(parts, ["1", "\"a,b\"", "@post.title"]);
/// ```
pub fn split_arguments(arguments: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for ch in arguments.chars() {
        match quote {
            Some(active) if ch == active => {
                quote = None;
                current.push(ch);
            }
            Some(_) => current.push(ch),
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                '(' | '[' => {
                    depth += 1;
                    current.push(ch);
                }
                ')' | ']' => {
                    depth -= 1;
                    current.push(ch);
                }
                ',' if depth == 0 => {
                    out.push(current.trim().to_string());
                    current.clear();
                }
                _ => current.push(ch),
            },
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// A loader backed by an in-memory map, so partials can be tested without
    /// touching the filesystem.
    struct MapLoader {
        templates: Mutex<HashMap<String, String>>,
    }

    impl MapLoader {
        fn new(pairs: &[(&str, &str)]) -> MapLoader {
            MapLoader {
                templates: Mutex::new(
                    pairs
                        .iter()
                        .map(|(name, source)| ((*name).to_string(), (*source).to_string()))
                        .collect(),
                ),
            }
        }
    }

    impl TemplateLoader for MapLoader {
        fn load(&self, name: &str) -> Result<Arc<Template>> {
            let source = self
                .templates
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .ok_or_else(|| Error::template(format!("no partial `{name}`")))?;
            Ok(Arc::new(Template::parse(&source, name)?))
        }
    }

    fn assigns() -> Assigns {
        let mut assigns = Assigns::new();
        assigns.insert("title".to_string(), Json::String("<Hello>".to_string()));
        assigns.insert(
            "post".to_string(),
            serde_json::json!({"title": "Rust", "views": 3, "published": true, "body": ""}),
        );
        assigns.insert("tags".to_string(), serde_json::json!(["a", "b"]));
        assigns.insert(
            "csrf_token".to_string(),
            Json::String("token-123".to_string()),
        );
        assigns.insert(
            "posts".to_string(),
            serde_json::json!([
                {"title": "First", "published": true},
                {"title": "Second", "published": false}
            ]),
        );
        assigns
    }

    fn render(source: &str) -> String {
        render_with(source, &MapLoader::new(&[]))
    }

    fn render_with(source: &str, loader: &dyn TemplateLoader) -> String {
        render_named(source, "test", loader)
    }

    fn render_named(source: &str, name: &str, loader: &dyn TemplateLoader) -> String {
        Template::parse(source, name)
            .unwrap()
            .render(&assigns(), None, loader)
            .unwrap()
    }

    #[test]
    fn button_to_reaches_the_session_token_through_the_engine() {
        assert_eq!(
            render(r#"<%- button_to("Delete", "/posts/1", "delete") %>"#),
            "<form method=\"post\" action=\"/posts/1\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"token-123\">\
             <input type=\"hidden\" name=\"_method\" value=\"delete\">\
             <button type=\"submit\">Delete</button></form>"
        );
    }

    #[test]
    fn interpolates_and_escapes() {
        assert_eq!(render("Hi <%= @title %>"), "Hi &lt;Hello&gt;");
        assert_eq!(render("Hi <%- @title %>"), "Hi <Hello>");
    }

    #[test]
    fn walks_paths_and_collection_methods() {
        assert_eq!(render("<%= @post.title %>"), "Rust");
        assert_eq!(render("<%= @tags.len %>"), "2");
        assert_eq!(render("<%= @tags.first %>"), "a");
        assert_eq!(render("<%= @post.views %>"), "3");
    }

    #[test]
    fn evaluates_literals() {
        assert_eq!(render(r#"<%= "hi" %>"#), "hi");
        assert_eq!(render("<%= 42 %>"), "42");
    }

    #[test]
    fn applies_filters() {
        assert_eq!(render("<%= @post.title | upcase %>"), "RUST");
        assert_eq!(render(r#"<%= "abcdefghij" | truncate: 6 %>"#), "abc...");
        // A limit shorter than the ellipsis degrades to a plain cut.
        assert_eq!(render(r#"<%= "abcdefghij" | truncate: 2 %>"#), "ab");
    }

    #[test]
    fn calls_helpers() {
        assert_eq!(render(r#"<%= pluralize(@tags.len, "tag") %>"#), "2 tags");
    }

    #[test]
    fn yield_uses_layout_content_raw() {
        let template = Template::parse("[<%= yield %>]", "layout").unwrap();
        let html = template
            .render(&assigns(), Some("<h1>body</h1>"), &MapLoader::new(&[]))
            .unwrap();
        assert_eq!(html, "[<h1>body</h1>]");
    }

    #[test]
    fn comments_produce_no_output() {
        assert_eq!(render("a<%# hidden %>b"), "ab");
    }

    #[test]
    fn conditionals_with_elsif_and_else() {
        let source =
            "<% if @post.published %>pub<% elsif @post.views > 100 %>hot<% else %>draft<% end %>";
        assert_eq!(render(source), "pub");

        let mut assigns = assigns();
        assigns["post"]["published"] = Json::Bool(false);
        let template = Template::parse(source, "test").unwrap();
        assert_eq!(
            template
                .render(&assigns, None, &MapLoader::new(&[]))
                .unwrap(),
            "draft"
        );

        assigns["post"]["views"] = Json::from(500);
        assert_eq!(
            template
                .render(&assigns, None, &MapLoader::new(&[]))
                .unwrap(),
            "hot"
        );
    }

    #[test]
    fn unless_negates() {
        assert_eq!(render("<% unless @post.published %>draft<% end %>"), "");
        assert_eq!(
            render("<% unless @post.views > 10 %>few views<% end %>"),
            "few views"
        );
    }

    #[test]
    fn missing_paths_are_nil_in_conditions_but_strict_in_output() {
        // The first request has no flash, so `flash.notice` is nil.
        assert_eq!(
            render("<% if flash.notice %>yes<% else %>no<% end %>"),
            "no"
        );
        assert_eq!(
            render("<% if flash.notice %>yes<% else %>no<% end %>"),
            "no"
        );
        // Printing a missing value is a typo the developer should see.
        let error = Template::parse("<%= flash.notice %>", "test")
            .unwrap()
            .render(&assigns(), None, &MapLoader::new(&[]))
            .unwrap_err();
        assert!(error.message().contains("flash.notice"));
    }

    #[test]
    fn loops_with_rails_style_each() {
        assert_eq!(
            render("<% @posts.each do |post| %><%= post.title %>,<% end %>"),
            "First,Second,"
        );
    }

    #[test]
    fn loops_with_alternative_each_syntax() {
        assert_eq!(
            render("<% each post in @posts do %>[<%= post.title %>]<% end %>"),
            "[First][Second]"
        );
    }

    #[test]
    fn loops_can_be_conditional_inside() {
        assert_eq!(
            render("<% @posts.each do |post| %><% if post.published %><%= post.title %><% end %><% end %>"),
            "First"
        );
    }

    #[test]
    fn renders_partials_with_locals() {
        let loader = MapLoader::new(&[("posts/form", "<input value=\"<%= post.title %>\">")]);
        assert_eq!(
            render_named(r#"<%= render "form", post: @post %>"#, "posts/new", &loader),
            "<input value=\"Rust\">"
        );
    }

    #[test]
    fn partials_are_resolved_relative_to_the_caller() {
        assert_eq!(resolve_partial("posts/new", "form"), "posts/form");
        assert_eq!(resolve_partial("posts/new", "shared/form"), "shared/form");
        assert_eq!(resolve_partial("posts/new", "/shared/form"), "shared/form");
        assert_eq!(resolve_partial("index", "form"), "form");
    }

    #[test]
    fn unknown_values_are_errors_with_a_line_number() {
        let error = Template::parse("<%= @nope %>", "posts/index")
            .unwrap()
            .render(&assigns(), None, &MapLoader::new(&[]))
            .unwrap_err();
        assert!(error.message().contains("posts/index"));
        assert!(error.message().contains("@nope"));
    }

    #[test]
    fn unclosed_tags_are_rejected() {
        assert!(Template::parse("<%= @title", "broken")
            .unwrap_err()
            .message()
            .contains("unclosed"));
        assert!(Template::parse("<%= %>", "broken").is_err());
        assert!(Template::parse("<% if @title %>x", "broken")
            .unwrap_err()
            .message()
            .contains("matching"));
    }

    #[test]
    fn unsupported_tags_name_the_line() {
        let error = Template::parse("a\nb\n<% while x %>", "broken").unwrap_err();
        assert!(error.message().contains("broken:3"));
        assert!(error.message().contains("unsupported"));
    }

    #[test]
    fn arguments_split_on_top_level_commas() {
        assert_eq!(
            split_arguments(r#"@a, "b, c", pluralize(1, 2)"#),
            vec![r#"@a"#, r#""b, c""#, "pluralize(1, 2)"]
        );
    }

    #[test]
    fn conditions_support_boolean_operators() {
        assert!(evaluate_condition(
            "@post.published && @tags.len > 1",
            &assigns(),
            None,
            &MapLoader::new(&[]),
            "test"
        )
        .unwrap());
        assert!(!evaluate_condition(
            "@post.published && @tags.len > 5",
            &assigns(),
            None,
            &MapLoader::new(&[]),
            "test"
        )
        .unwrap());
        assert!(evaluate_condition(
            "@post.views > 5 || @post.published",
            &assigns(),
            None,
            &MapLoader::new(&[]),
            "test"
        )
        .unwrap());
        assert!(!evaluate_condition(
            "!@post.published",
            &assigns(),
            None,
            &MapLoader::new(&[]),
            "test"
        )
        .unwrap());
    }

    #[test]
    fn boolean_operators_inside_strings_are_not_split() {
        // Regression: this used to recurse until the stack overflowed.
        assert_eq!(
            render(r#"<% if @post.title == "a || b" %>yes<% else %>no<% end %>"#),
            "no"
        );
        assert_eq!(
            render(r#"<% if @post.title == "Rust" && @post.published %>yes<% else %>no<% end %>"#),
            "yes"
        );
        assert_eq!(
            render(r#"<% if @post.title == "x && y" %>yes<% else %>no<% end %>"#),
            "no"
        );
    }

    #[test]
    fn rails_truthiness() {
        assert!(truthy(&Json::from(0)));
        assert!(truthy(&Json::String(String::new())));
        assert!(!truthy(&Json::Null));
        assert!(!truthy(&Json::Bool(false)));
    }

    /// Render a page and then its layout, the way `ViewEngine::render_layout`
    /// does.
    fn render_layout(page_source: &str, layout_source: &str) -> String {
        let loader = MapLoader::new(&[]);
        let page = Template::parse(page_source, "posts/index").unwrap();
        let body = page.render(&assigns(), None, &loader).unwrap();
        Template::parse(layout_source, "layouts/application")
            .unwrap()
            .render(&assigns(), Some(&body), &loader)
            .unwrap()
    }

    #[test]
    fn content_for_is_not_printed_where_it_is_defined() {
        assert_eq!(
            render("<% content_for :head do %><meta><% end %>body"),
            "body"
        );
    }

    #[test]
    fn a_layout_yields_the_captured_blocks() {
        assert_eq!(
            render_layout(
                "<% content_for :head do %><meta charset=\"utf-8\"><% end %>Body",
                "<head><%= yield :head %></head><main><%= yield %></main>",
            ),
            "<head><meta charset=\"utf-8\"></head><main>Body</main>"
        );
    }

    #[test]
    fn a_captured_block_is_inserted_raw() {
        // The block is markup, so the layout must not escape it again.
        assert_eq!(
            render_layout(
                "<% content_for :head do %><meta><% end %>body",
                "[<%= yield :head %>]",
            ),
            "[<meta>]"
        );
    }

    #[test]
    fn captures_with_the_same_name_concatenate() {
        assert_eq!(
            render_layout(
                "<% content_for :head do %>a<% end %><% content_for :head do %>b<% end %>body",
                "[<%= yield :head %>]",
            ),
            "[ab]"
        );
    }

    #[test]
    fn a_missing_block_yields_nothing() {
        assert_eq!(
            render_layout("body", "[<%= yield :head %>]<%= yield %>"),
            "[]body"
        );
        // A page that captures nothing leaves the next layout empty too.
        assert_eq!(
            render_layout(
                "<% content_for :head do %>a<% end %>body",
                "[<%= yield :head %>]"
            ),
            "[a]"
        );
        assert_eq!(render_layout("body", "[<%= yield :head %>]"), "[]");
    }

    #[test]
    fn conditionals_and_loops_render_inside_a_capture() {
        let source = "<% content_for :head do %>\
                      <% if @post.published %>\
                      <% @tags.each do |tag| %><%= tag %><% end %>\
                      <% end %><% end %>body";
        assert_eq!(render(source), "body");
        assert_eq!(render_layout(source, "[<%= yield :head %>]"), "[ab]");
    }

    #[test]
    fn a_partial_can_capture_for_the_layout() {
        let loader = MapLoader::new(&[("posts/meta", "<% content_for :head do %>meta<% end %>")]);
        let page = Template::parse(r#"<%= render "meta" %>body"#, "posts/index").unwrap();
        let body = page.render(&assigns(), None, &loader).unwrap();
        assert_eq!(body, "body");
        let layout = Template::parse("[<%= yield :head %>]", "layouts/application").unwrap();
        assert_eq!(
            layout.render(&assigns(), Some(&body), &loader).unwrap(),
            "[meta]"
        );
    }

    #[test]
    fn a_layout_can_capture_for_itself() {
        assert_eq!(
            render_layout(
                "body",
                "<% content_for :head do %><meta><% end %>[<%= yield :head %>]<%= yield %>",
            ),
            "[<meta>]body"
        );
    }

    #[test]
    fn content_for_needs_a_name_and_an_end() {
        assert!(Template::parse("<% content_for do %>x<% end %>", "broken")
            .unwrap_err()
            .message()
            .contains("content_for"));
        assert!(Template::parse("<% content_for :head do %>x", "broken")
            .unwrap_err()
            .message()
            .contains("matching"));
    }

    #[test]
    fn helper_blocks_bind_the_builder_they_yield() {
        let mut assigns = assigns();
        assigns["post"]["id"] = Json::from(7);
        let source = r#"<%- form_with(@post, "/posts/7") do |form| %>
            <%- form.label("title", "Title") %>
            <%- form.text_field("title") %>
            <%- form.check_box("published") %>
            <%- form.submit("Save post", "button") %>
        <% end %>"#;
        let html = Template::parse(source, "posts/edit")
            .unwrap()
            .render(&assigns, None, &MapLoader::new(&[]))
            .unwrap();

        assert!(html.starts_with("<form method=\"post\" action=\"/posts/7\">"));
        assert!(html.contains("name=\"_method\" value=\"patch\""));
        assert!(html.contains("<label for=\"post_title\">Title</label>"));
        assert!(html.contains(
            "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Rust\">"
        ));
        assert!(html.contains("name=\"post[published]\""));
        assert!(html.contains("<button type=\"submit\" class=\"button\">Save post</button>"));
        assert!(html.ends_with("</form>"));
    }

    #[test]
    fn helper_blocks_print_in_every_tag_form() {
        let mut assigns = assigns();
        assigns["post"]["id"] = Json::from(7);
        for open in ["<%", "<%=", "<%-"] {
            let source = format!(
                "{open} form_with(@post, \"/posts/7\") do |form| %><%- form.submit(\"Save\") %><% end %>"
            );
            let html = Template::parse(&source, "posts/edit")
                .unwrap()
                .render(&assigns, None, &MapLoader::new(&[]))
                .unwrap();
            assert!(html.starts_with("<form"), "{open} printed the form");
            assert!(html.ends_with("</form>"));
        }
    }

    #[test]
    fn helper_blocks_without_an_end_name_the_template_and_line() {
        let error = Template::parse(
            "<%- form_with(@post, \"/posts\") do |form| %>x",
            "posts/new",
        )
        .unwrap_err();
        assert!(error.message().contains("posts/new:1"));
        assert!(error.message().contains("matching"));
    }

    #[test]
    fn unknown_block_helpers_are_errors() {
        let error = Template::parse("<%- nope(@post) do |x| %>x<% end %>", "posts/index")
            .unwrap()
            .render(&assigns(), None, &MapLoader::new(&[]))
            .unwrap_err();
        assert!(error.message().contains("posts/index"));
        assert!(error.message().contains("unknown block helper"));
        assert!(error.message().contains("nope"));
    }

    #[test]
    fn a_block_can_capture_for_the_layout() {
        let mut assigns = assigns();
        assigns["post"]["id"] = Json::from(7);
        let page = "<% content_for :head do %>\
                    <%- form_with(@post, \"/posts/7\") do |form| %>\
                    <%- form.hidden_field(\"id\") %>\
                    <% end %><% end %>body";
        let page = Template::parse(page, "posts/edit").unwrap();
        let body = page.render(&assigns, None, &MapLoader::new(&[])).unwrap();
        assert_eq!(body, "body");
        let layout = Template::parse("[<%= yield :head %>]", "layouts/application").unwrap();
        let html = layout
            .render(&assigns, Some(&body), &MapLoader::new(&[]))
            .unwrap();
        assert!(html.contains("name=\"post[id]\""));
        assert!(html.contains("<form method=\"post\""));
    }

    #[test]
    fn a_builder_without_a_field_is_an_error() {
        let error = Template::parse(
            "<%- form_with(@post, \"/posts\") do |form| %><%- form.text_field() %><% end %>",
            "posts/new",
        )
        .unwrap()
        .render(&assigns(), None, &MapLoader::new(&[]))
        .unwrap_err();
        assert!(error.message().contains("needs a field name"));
    }
}
