//! ERB-style views.
//!
//! Templates live under `views/` and are named by controller and action:
//!
//! ```text
//! views/layouts/application.html.erb
//! views/posts/index.html.erb
//! views/posts/show.html.erb
//! views/posts/_form.html.erb      <- partial
//! ```
//!
//! A controller action renders `posts/index` by convention. [`ViewEngine`]
//! resolves the name, parses the template once (in production) and hands it to
//! the template engine, which fills in expressions, blocks and partials.
//!
//! # Examples
//!
//! ```
//! # use iron::view::{assigns, ViewEngine};
//! let engine = ViewEngine::new("views", false);
//! let mut assigns = assigns();
//! assigns.insert("title".to_string(), serde_json::json!("Posts"));
//! assert_eq!(
//!     engine.render_source("<h1><%= @title %></h1>", &assigns).unwrap(),
//!     "<h1>Posts</h1>"
//! );
//! ```

/// # Examples
///
/// ```
/// # use iron::view::assets::{asset_path, with_root};
/// let path = with_root(std::env::temp_dir(), || asset_path("app.css"));
/// assert_eq!(path.as_deref(), Some("/app.css"));
/// ```
pub mod assets;
/// # Examples
///
/// ```
/// # use iron::view::engine::Template;
/// let template = Template::parse("<p>Hello</p>", "inline").unwrap();
/// assert_eq!(template.name(), "inline");
/// ```
pub mod engine;
/// # Examples
///
/// ```
/// # use iron::view::form::call_method;
/// # use serde_json::json;
/// // An ordinary value is not a form builder.
/// assert!(call_method(&json!({}), "text_field", &[json!("title")])
///     .unwrap()
///     .is_none());
/// ```
pub mod form;
/// # Examples
///
/// ```
/// # use iron::view::helpers::call;
/// # use serde_json::json;
/// assert_eq!(call("upcase", &[json!("rust")]).unwrap(), json!("RUST"));
/// ```
pub mod helpers;
/// # Examples
///
/// ```
/// # use iron::view::i18n::Translations;
/// assert_eq!(Translations::new("en").default_locale(), "en");
/// ```
pub mod i18n;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use engine::{Template, TemplateLoader};
use i18n::Translations;

/// The variables a template can see: `@post.title` reads `assigns["post"]["title"]`.
///
/// # Examples
///
/// ```
/// # use iron::view::Assigns;
/// # use serde_json::json;
/// let mut assigns = Assigns::new();
/// assigns.insert("title".to_string(), json!("Posts"));
/// assert_eq!(assigns["title"], json!("Posts"));
/// ```
pub type Assigns = JsonMap<String, Json>;

/// Loads, caches and renders templates from a directory.
///
/// # Examples
///
/// ```
/// # use iron::view::ViewEngine;
/// let engine = ViewEngine::new("app/views", false);
/// assert_eq!(engine.root(), std::path::Path::new("app/views"));
/// ```
#[derive(Debug)]
pub struct ViewEngine {
    root: PathBuf,
    assets_root: PathBuf,
    i18n: Arc<Translations>,
    locale: String,
    /// Templates a crate ships with `include_str!`, by logical name. A disk
    /// file with the same name wins, so an application can override one.
    embedded: HashMap<String, &'static str>,
    /// The resolved file name mapped to its parsed template. A page, layout
    /// and partial that resolve to the same file share one parse.
    cache: Mutex<HashMap<String, Arc<Template>>>,
    /// The requested name mapped to the same `Arc` as its resolved file. A
    /// warm render pays one lookup; preloading `posts/_form` still serves a
    /// later `render "form"` without probing the filesystem or parsing again.
    aliases: Mutex<HashMap<String, Arc<Template>>>,
    eager: bool,
}

impl ViewEngine {
    /// `root` is the directory containing `layouts/`, `posts/`, and so on.
    ///
    /// When `eager` is true every rendered template is cached; in development
    /// templates are re-read from disk on each request so edits appear without
    /// a restart. An eager cache keeps the parsed template until
    /// [`clear_cache`](ViewEngine::clear_cache) or a restart, so edits, renames
    /// and deletions need one of those in that mode.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// let cached = ViewEngine::new("app/views", true);
    /// assert_eq!(cached.cached_count(), 0);
    /// ```
    pub fn new(root: impl Into<PathBuf>, eager: bool) -> ViewEngine {
        let root = root.into();
        // The conventional layout is a sibling: `views/` and `public/` sit
        // side by side in an iron application, so `asset_path` needs no
        // configuration for the normal case. An application with another
        // layout overrides it with `with_assets_root`.
        let assets_root = root
            .parent()
            .map(|parent| parent.join("public"))
            .unwrap_or_else(|| PathBuf::from("public"));
        let i18n = Arc::new(Translations::new("en"));
        let locale = i18n.default_locale().to_string();
        ViewEngine {
            root,
            assets_root,
            i18n,
            locale,
            embedded: HashMap::new(),
            cache: Mutex::new(HashMap::new()),
            aliases: Mutex::new(HashMap::new()),
            eager,
        }
    }

    /// The template root this engine reads from.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// assert_eq!(
    ///     ViewEngine::new("app/views", false).root(),
    ///     std::path::Path::new("app/views")
    /// );
    /// ```
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The `public/` directory `asset_path` reads its manifest from.
    ///
    /// Defaults to the sibling of [`root`](ViewEngine::root), as
    /// `app/views` and `public` are laid out in Rails. A render sets it
    /// for [`crate::view::assets::asset_path`], so a helper sees the
    /// same directory in a page, a partial and a layout.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// // `app/views` and `app/public` sit side by side.
    /// let engine = ViewEngine::new("app/views", false);
    /// assert_eq!(engine.assets_root(), std::path::Path::new("app/public"));
    /// ```
    pub fn assets_root(&self) -> &Path {
        &self.assets_root
    }

    /// Use `root` as the public directory for `asset_path`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("app/views", false).with_assets_root("static");
    /// assert_eq!(engine.assets_root(), std::path::Path::new("static"));
    /// ```
    pub fn with_assets_root(mut self, root: impl Into<PathBuf>) -> ViewEngine {
        self.assets_root = root.into();
        self
    }

    /// Use `templates` when no file on disk has the same name.
    ///
    /// Each entry is a template name without its extension and its source, as
    /// `include_str!` gives it. The lookup tries the disk first, so an
    /// application can override a template a crate shipped without forking
    /// the crate. [`template_path`](ViewEngine::template_path) returns `None`
    /// for an embedded template: there is no path to name.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// const PAGE: &[(&str, &str)] = &[("home/index", "<h1>Home</h1>")];
    /// let engine = ViewEngine::new("views", false).with_embedded(PAGE);
    /// assert!(engine.exists("home/index"));
    /// ```
    pub fn with_embedded(
        mut self,
        templates: &'static [(&'static str, &'static str)],
    ) -> ViewEngine {
        for (name, source) in templates {
            self.embedded.insert(logical_name(name), *source);
        }
        self
    }

    /// The translations `t` reads during a render.
    ///
    /// A fresh engine has an empty set whose default locale is `en`, so
    /// `t` reports the visible missing-translation marker until an
    /// application supplies its locale files.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", false);
    /// assert_eq!(engine.i18n().default_locale(), "en");
    /// ```
    pub fn i18n(&self) -> &Translations {
        &self.i18n
    }

    /// The locale `t` uses during a render; `en` by default.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// assert_eq!(ViewEngine::new("views", false).locale(), "en");
    /// ```
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Use `translations` for `t`, with its default locale current.
    ///
    /// Set a different current locale afterwards with
    /// [`with_locale`](ViewEngine::with_locale).
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// # use iron::view::ViewEngine;
    /// let mut translations = Translations::new("fr");
    /// translations.insert("fr", "greeting", "Bonjour");
    /// let engine = ViewEngine::new("views", false).with_i18n(translations);
    /// assert_eq!(engine.locale(), "fr");
    /// ```
    pub fn with_i18n(mut self, translations: Translations) -> ViewEngine {
        self.locale = translations.default_locale().to_string();
        self.i18n = Arc::new(translations);
        self
    }

    /// Use `locale` for `t` during this engine's renders.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", false).with_locale("fr");
    /// assert_eq!(engine.locale(), "fr");
    /// ```
    pub fn with_locale(mut self, locale: impl Into<String>) -> ViewEngine {
        self.locale = locale.into();
        self
    }

    /// Render a template without a layout.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::{assigns, ViewEngine};
    /// # fn main() -> iron::Result<()> {
    /// let engine = ViewEngine::new("views", true);
    /// let html = engine.render("posts/index", &assigns())?;
    /// # let _ = html;
    /// # Ok(())
    /// # }
    /// ```
    pub fn render(&self, name: &str, assigns: &Assigns) -> Result<String> {
        let trace = crate::middleware::trace::start_render();
        let result = self.with_render_context(|| {
            let template = self.load(name)?;
            template.render(assigns, None, self)
        });
        crate::middleware::trace::finish_render(trace, name);
        result
    }

    /// Render a template inside a layout, which receives the body as `yield`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::{assigns, ViewEngine};
    /// # fn main() -> iron::Result<()> {
    /// let engine = ViewEngine::new("views", true);
    /// let html = engine.render_layout("posts/index", Some("application"), &assigns())?;
    /// # let _ = html;
    /// # Ok(())
    /// # }
    /// ```
    pub fn render_layout(
        &self,
        name: &str,
        layout: Option<&str>,
        assigns: &Assigns,
    ) -> Result<String> {
        // One context for the page and the layout: the layout's `yield` and
        // its `content_for` blocks belong to the same render, and a nested
        // `render` call would restore the context too early.
        let trace = crate::middleware::trace::start_render();
        let result = self.with_render_context(|| {
            let template = self.load(name)?;
            let content = template.render(assigns, None, self)?;
            match layout {
                None => Ok(content),
                Some(layout) => {
                    let layout_name = if layout.contains('/') {
                        layout.to_string()
                    } else {
                        format!("layouts/{layout}")
                    };
                    let template = self.load(&layout_name)?;
                    template.render(assigns, Some(&content), self)
                }
            }
        });
        crate::middleware::trace::finish_render(trace, name);
        result
    }

    /// Render an in-memory template. Used by tests and by error pages.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::{assigns, ViewEngine};
    /// let mut assigns = assigns();
    /// assigns.insert("title".to_string(), serde_json::json!("Posts"));
    /// let engine = ViewEngine::new("views", false);
    /// assert_eq!(
    ///     engine.render_source("<h1><%= @title %></h1>", &assigns).unwrap(),
    ///     "<h1>Posts</h1>"
    /// );
    /// ```
    pub fn render_source(&self, source: &str, assigns: &Assigns) -> Result<String> {
        // Source without a tag cannot call a helper, read a translation or
        // use an asset path, so it needs no render context and no template.
        if !engine::has_tags(source) {
            return Ok(engine::render_plain(source));
        }
        self.with_render_context(|| {
            let template = Template::parse(source, "<inline>")?;
            template.render(assigns, None, self)
        })
    }

    /// Set the public root and the translations for one render.
    ///
    /// Both guards restore the previous value, so a partial or a layout
    /// rendered inside this one sees the same roots and a failed render
    /// cannot leak them into the next request.
    fn with_render_context<R>(&self, work: impl FnOnce() -> R) -> R {
        assets::with_root(self.assets_root.clone(), || {
            i18n::with_context(self.i18n.clone(), self.locale.clone(), work)
        })
    }

    /// Does a template exist on disk or among the embedded templates?
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", false).with_embedded(&[("home/index", "<h1>Home</h1>")]);
    /// assert!(engine.exists("home/index"));
    /// assert!(!engine.exists("posts/missing"));
    /// ```
    pub fn exists(&self, name: &str) -> bool {
        self.find_template(name).is_some() || self.find_embedded(name).is_some()
    }

    /// The on-disk path iron would use for a template name.
    ///
    /// `None` when the template is embedded or missing: an embedded template
    /// has no path.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", false);
    /// assert_eq!(
    ///     engine.template_path("posts/index"),
    ///     Some(std::path::PathBuf::from("views/posts/index.html.erb"))
    /// );
    /// ```
    pub fn template_path(&self, name: &str) -> Option<PathBuf> {
        self.find_template(name).map(|name| self.root.join(name))
    }

    /// Resolve a template name to a file relative to the views root.
    ///
    /// Tries `name.html.erb`, `name.erb`, `name.html`, and the `_name` partial
    /// form when `name` is not already a partial.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", false);
    /// assert_eq!(
    ///     engine.find_template("posts/index").as_deref(),
    ///     Some("posts/index.html.erb")
    /// );
    /// ```
    pub fn find_template(&self, name: &str) -> Option<String> {
        candidates(name)
            .into_iter()
            .find(|candidate| self.root.join(candidate).is_file())
    }

    /// Resolve a template name to an embedded source, if it has one.
    ///
    /// The partial rule matches the disk lookup: `render "form"` inside
    /// `posts/index` asks for `posts/form`, and the embedded key is
    /// `posts/_form`.
    fn find_embedded(&self, name: &str) -> Option<&'static str> {
        let name = logical_name(name);
        if let Some(source) = self.embedded.get(&name) {
            return Some(*source);
        }
        let (directory, file) = match name.rsplit_once('/') {
            Some((directory, file)) => (Some(directory), file),
            None => (None, name.as_str()),
        };
        if file.starts_with('_') {
            return None;
        }
        let partial = match directory {
            Some(directory) => format!("{directory}/_{file}"),
            None => format!("_{file}"),
        };
        self.embedded.get(&partial).copied()
    }

    /// Parse every template under the root, reporting the first failure.
    ///
    /// This is what makes a typo in a template a boot error in production
    /// rather than a 500 on the page a user happens to visit.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::ViewEngine;
    /// # fn main() -> iron::Result<()> {
    /// let engine = ViewEngine::new("views", true);
    /// let count = engine.preload()?;
    /// # let _ = count;
    /// # Ok(())
    /// # }
    /// ```
    pub fn preload(&self) -> Result<usize> {
        assets::with_root(self.assets_root.clone(), || {
            let mut names: BTreeSet<String> = self.list_templates()?.into_iter().collect();
            names.extend(self.embedded.keys().cloned());
            let mut loaded = 0;
            for name in names {
                self.load(&name)?;
                loaded += 1;
            }
            Ok(loaded)
        })
    }

    /// Every template file, named relative to the root without its extension.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::ViewEngine;
    /// # fn main() -> iron::Result<()> {
    /// let engine = ViewEngine::new("views", false);
    /// let names = engine.list_templates()?;
    /// assert!(names.contains(&"posts/index".to_string()));
    /// # Ok(())
    /// # }
    /// ```
    pub fn list_templates(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        collect_templates(&self.root, &self.root, &mut found)?;
        found.sort();
        Ok(found)
    }

    fn load(&self, name: &str) -> Result<Arc<Template>> {
        // In production a page, layout or partial pays one alias lookup and
        // no filesystem probe after the first render. Development still
        // probes, because a new file must win without a restart.
        if self.eager {
            if let Some(cached) = self
                .aliases
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(name)
                .cloned()
            {
                return Ok(cached);
            }
        }

        if let Some(resolved) = self.find_template(name) {
            return self.load_disk(name, resolved);
        }
        if let Some(source) = self.find_embedded(name) {
            return self.load_embedded(name, source);
        }
        Err(Error::template(format!(
            "missing template `{name}` under {} and no embedded template has that name",
            self.root.display()
        )))
    }

    fn load_disk(&self, name: &str, resolved: String) -> Result<Arc<Template>> {
        // A different name for the same file (`posts/_form` from preload,
        // `form` from a render) shares the parsed template.
        if self.eager {
            if let Some(cached) = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&resolved)
                .cloned()
            {
                self.aliases
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(name.to_string(), cached.clone());
                return Ok(cached);
            }
        }

        let path = self.root.join(&resolved);
        let source = std::fs::read_to_string(&path)
            .map_err(|err| Error::template(format!("could not read {}: {err}", path.display())))?;
        // Strip the template name back to `posts/index` for nicer errors and
        // for resolving partials relative to this file.
        let stem = logical_name(&resolved);
        let template = Arc::new(Template::parse(&source, &stem)?);

        if self.eager {
            self.cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(resolved, template.clone());
            self.aliases
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(name.to_string(), template.clone());
        }
        Ok(template)
    }

    fn load_embedded(&self, name: &str, source: &'static str) -> Result<Arc<Template>> {
        let logical = logical_name(name);
        // The prefix keeps an embedded key from matching a disk path that a
        // template name could happen to spell.
        let key = format!("embedded:{logical}");
        if self.eager {
            if let Some(cached) = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&key)
                .cloned()
            {
                self.aliases
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(name.to_string(), cached.clone());
                return Ok(cached);
            }
        }

        let template = Arc::new(Template::parse(source, &logical)?);
        if self.eager {
            self.cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(key, template.clone());
            self.aliases
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(name.to_string(), template.clone());
        }
        Ok(template)
    }

    /// Drop cached templates (development reload, and tests).
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// let engine = ViewEngine::new("views", true);
    /// engine.clear_cache();
    /// assert_eq!(engine.cached_count(), 0);
    /// ```
    pub fn clear_cache(&self) {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.aliases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// How many compiled templates are cached.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::ViewEngine;
    /// // Nothing has been rendered yet, so the cache is empty.
    /// assert_eq!(ViewEngine::new("views", true).cached_count(), 0);
    /// ```
    pub fn cached_count(&self) -> usize {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

impl TemplateLoader for ViewEngine {
    fn load(&self, name: &str) -> Result<Arc<Template>> {
        ViewEngine::load(self, name)
    }
}

fn logical_name(name: &str) -> String {
    name.trim_start_matches('/')
        .trim_end_matches(".html.erb")
        .trim_end_matches(".erb")
        .trim_end_matches(".html")
        .to_string()
}

fn candidates(name: &str) -> Vec<String> {
    let trimmed = name.trim_start_matches('/');
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    let mut out = Vec::new();
    for extension in ["html.erb", "erb", "html"] {
        out.push(format!("{trimmed}.{extension}"));
    }
    // `render "form"` inside `posts/new` asks for `posts/_form`.
    let (directory, file) = match trimmed.rsplit_once('/') {
        Some((directory, file)) => (Some(directory), file),
        None => (None, trimmed),
    };
    if !file.starts_with('_') {
        let partial = match directory {
            Some(directory) => format!("{directory}/_{file}"),
            None => format!("_{file}"),
        };
        for extension in ["html.erb", "erb", "html"] {
            out.push(format!("{partial}.{extension}"));
        }
    }
    out
}

fn collect_templates(root: &Path, directory: &Path, found: &mut Vec<String>) -> Result<()> {
    if !directory.is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(directory)
        .map_err(|err| Error::template(format!("could not read {}: {err}", directory.display())))?;
    for entry in entries {
        let entry =
            entry.map_err(|err| Error::template(format!("could not read directory: {err}")))?;
        let path = entry.path();
        if path.is_dir() {
            collect_templates(root, &path, found)?;
        } else if path.is_file() {
            if let Ok(relative) = path.strip_prefix(root) {
                let relative = relative.to_string_lossy().replace('\\', "/");
                for suffix in [".html.erb", ".erb", ".html"] {
                    if let Some(stem) = relative.strip_suffix(suffix) {
                        found.push(stem.to_string());
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Build an empty assign set.
///
/// # Examples
///
/// ```
/// # use iron::view::assigns;
/// assert!(assigns().is_empty());
/// ```
pub fn assigns() -> Assigns {
    JsonMap::new()
}

#[cfg(test)]
mod stage_three;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HOME: &[(&str, &str)] = &[("home/index", "<h1>Embedded</h1>")];

    fn fixture(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-views-{}-{name}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("layouts")).unwrap();
        std::fs::create_dir_all(root.join("posts")).unwrap();
        root
    }

    #[test]
    fn resolves_template_names_and_partials() {
        let root = fixture("resolve");
        std::fs::write(root.join("posts/index.html.erb"), "index").unwrap();
        std::fs::write(root.join("posts/_form.html.erb"), "form").unwrap();
        let engine = ViewEngine::new(&root, true);

        assert_eq!(
            engine.find_template("posts/index").as_deref(),
            Some("posts/index.html.erb")
        );
        assert_eq!(
            engine.find_template("posts/form").as_deref(),
            Some("posts/_form.html.erb")
        );
        assert!(engine.exists("posts/index"));
        assert!(!engine.exists("posts/missing"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn renders_with_layout_and_yield() {
        let root = fixture("layout");
        std::fs::write(root.join("posts/index.html.erb"), "<h1><%= @title %></h1>").unwrap();
        std::fs::write(
            root.join("layouts/application.html.erb"),
            "<body><%= yield %></body>",
        )
        .unwrap();
        let engine = ViewEngine::new(&root, true);
        let mut assigns = Assigns::new();
        assigns.insert("title".to_string(), json!("Posts"));

        let html = engine
            .render_layout("posts/index", Some("application"), &assigns)
            .unwrap();
        assert_eq!(html, "<body><h1>Posts</h1></body>");
        assert_eq!(engine.cached_count(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_preloaded_partial_is_reused_by_another_name() {
        let root = fixture("preload_alias");
        std::fs::create_dir_all(root.join("posts")).unwrap();
        std::fs::write(root.join("posts/index.html.erb"), "index").unwrap();
        std::fs::write(root.join("posts/_form.html.erb"), "old form").unwrap();
        let engine = ViewEngine::new(&root, true);
        assert_eq!(engine.preload().unwrap(), 2);

        // `render "form"` inside `posts/` resolves to `posts/_form.html.erb`,
        // which preload already parsed under the name `posts/_form`.
        std::fs::write(root.join("posts/_form.html.erb"), "new form").unwrap();
        let html = engine.render("posts/form", &Assigns::new()).unwrap();
        assert_eq!(html, "old form");
        assert_eq!(engine.cached_count(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn missing_templates_name_the_directory() {
        let root = fixture("missing");
        let engine = ViewEngine::new(&root, false);
        let error = engine.render("posts/nope", &Assigns::new()).unwrap_err();
        assert!(error.message().contains("posts/nope"));
        assert!(error.message().contains(&root.display().to_string()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_disk_template_wins_over_an_embedded_one() {
        let root = fixture("embedded-disk-wins");
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::write(root.join("home/index.html.erb"), "disk").unwrap();

        let engine = ViewEngine::new(&root, true).with_embedded(HOME);
        assert_eq!(
            engine.render("home/index", &Assigns::new()).unwrap(),
            "disk"
        );
        assert_eq!(
            engine.template_path("home/index"),
            Some(root.join("home/index.html.erb"))
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_embedded_template_renders_without_a_file() {
        let root = fixture("embedded-only");
        let engine = ViewEngine::new(&root, true).with_embedded(HOME);

        assert!(engine.exists("home/index"));
        assert_eq!(engine.template_path("home/index"), None);
        assert_eq!(
            engine.render("home/index", &Assigns::new()).unwrap(),
            "<h1>Embedded</h1>"
        );
        assert_eq!(engine.cached_count(), 1, "the embedded template is cached");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_template_names_the_disk_root_and_the_embedded_set() {
        let root = fixture("embedded-missing");
        let engine = ViewEngine::new(&root, false).with_embedded(HOME);
        let error = engine.render("home/nope", &Assigns::new()).unwrap_err();

        assert!(error.message().contains("home/nope"));
        assert!(error.message().contains(&root.display().to_string()));
        assert!(error.message().contains("embedded"), "{}", error.message());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preload_parses_embedded_templates() {
        const PAGES: &[(&str, &str)] = &[("home/index", "index"), ("home/about", "about")];
        let root = fixture("embedded-preload");
        let engine = ViewEngine::new(&root, true).with_embedded(PAGES);

        assert_eq!(engine.preload().unwrap(), 2);
        assert_eq!(engine.cached_count(), 2);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preload_counts_an_overridden_template_once() {
        const PAGES: &[(&str, &str)] = &[("home/index", "embedded"), ("home/about", "about")];
        let root = fixture("embedded-preload-override");
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::write(root.join("home/index.html.erb"), "disk").unwrap();
        let engine = ViewEngine::new(&root, true).with_embedded(PAGES);

        assert_eq!(engine.preload().unwrap(), 2);
        assert_eq!(
            engine.render("home/index", &Assigns::new()).unwrap(),
            "disk"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_partial_and_a_layout_can_be_embedded() {
        const TEMPLATES: &[(&str, &str)] = &[
            ("posts/index", "<main><%= render \"form\" %></main>"),
            ("posts/_form", "<article>form</article>"),
            ("layouts/application", "<body><%= yield %></body>"),
        ];
        let root = fixture("embedded-partial-layout");
        let engine = ViewEngine::new(&root, true).with_embedded(TEMPLATES);

        assert_eq!(
            engine
                .render_layout("posts/index", Some("application"), &Assigns::new())
                .unwrap(),
            "<body><main><article>form</article></main></body>"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn eager_engine_caches_and_uncached_engine_reloads() {
        let root = fixture("cache");
        std::fs::write(root.join("posts/index.html.erb"), "one").unwrap();

        let eager = ViewEngine::new(&root, true);
        assert_eq!(eager.render("posts/index", &Assigns::new()).unwrap(), "one");
        std::fs::write(root.join("posts/index.html.erb"), "two").unwrap();
        assert_eq!(eager.render("posts/index", &Assigns::new()).unwrap(), "one");

        let lazy = ViewEngine::new(&root, false);
        assert_eq!(lazy.render("posts/index", &Assigns::new()).unwrap(), "two");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preload_surfaces_template_errors() {
        let root = fixture("preload");
        std::fs::write(root.join("posts/index.html.erb"), "<%= @title %>").unwrap();
        std::fs::write(root.join("posts/broken.html.erb"), "<%= %>").unwrap();
        let engine = ViewEngine::new(&root, true);
        let error = engine.preload().unwrap_err();
        assert_eq!(error.kind(), "template");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lists_templates_recursively() {
        let root = fixture("list");
        std::fs::write(root.join("posts/index.html.erb"), "x").unwrap();
        std::fs::write(root.join("layouts/application.html.erb"), "y").unwrap();
        let engine = ViewEngine::new(&root, false);
        let templates = engine.list_templates().unwrap();
        assert_eq!(
            templates,
            vec!["layouts/application".to_string(), "posts/index".to_string()]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn translated_engine(locale: &str) -> ViewEngine {
        let mut translations = Translations::new("en");
        translations
            .load_str(
                "en",
                r#"{
                    "greeting": "Hello",
                    "escaping": "<b>%{name}</b>",
                    "posts": { "count": { "one": "1 post", "other": "%{count} posts" } }
                }"#,
            )
            .unwrap();
        translations.insert("fr", "greeting", "Bonjour");
        ViewEngine::new(std::env::temp_dir(), false)
            .with_i18n(translations)
            .with_locale(locale)
    }

    #[test]
    fn a_static_source_render_returns_the_text_and_leaves_no_captures() {
        let engine = ViewEngine::new("views", false);
        // A tagged page captures a block for its layout.
        assert_eq!(
            engine
                .render_source(
                    "<% content_for :head do %><meta><% end %>body",
                    &Assigns::new()
                )
                .unwrap(),
            "body"
        );
        // A static render leaves no captures from the page before it.
        assert_eq!(
            engine
                .render_source("plain < text & more", &Assigns::new())
                .unwrap(),
            "plain < text & more"
        );
        let layout = Template::parse(
            "<head><%= yield :head %></head><body><%= yield %></body>",
            "layouts/application",
        )
        .unwrap();
        assert_eq!(
            layout
                .render(&Assigns::new(), Some("content"), &engine)
                .unwrap(),
            "<head></head><body>content</body>"
        );
    }

    #[test]
    fn renders_translations_with_counts_and_escapes_them() {
        let engine = translated_engine("en");
        let mut assigns = Assigns::new();
        assigns.insert("vars".to_string(), json!({ "name": "Grace" }));

        assert_eq!(
            engine
                .render_source("<%= t(\"posts.count\", 3) %>", &assigns)
                .unwrap(),
            "3 posts"
        );
        // A translation is escaped by `<%= %>` like any other value; the
        // helper does not return trusted markup.
        assert_eq!(
            engine
                .render_source("<%= t(\"escaping\", 0, @vars) %>", &assigns)
                .unwrap(),
            "&lt;b&gt;Grace&lt;/b&gt;"
        );
    }

    #[test]
    fn the_configured_locale_is_used_by_the_helper() {
        let engine = translated_engine("fr");
        assert_eq!(engine.locale(), "fr");
        assert_eq!(
            engine
                .render_source("<%= t(\"greeting\") %>", &Assigns::new())
                .unwrap(),
            "Bonjour"
        );
        // French has no plural forms here, so the lookup falls back to the
        // English default locale.
        assert_eq!(
            engine
                .render_source("<%= t(\"posts.count\", 2) %>", &Assigns::new())
                .unwrap(),
            "2 posts"
        );
    }

    #[test]
    fn a_layout_sees_the_page_locale_and_capture_context() {
        let root = fixture("i18n-layout");
        std::fs::write(
            root.join("posts/index.html.erb"),
            "<h1><%= t(\"greeting\") %></h1>",
        )
        .unwrap();
        std::fs::write(
            root.join("layouts/application.html.erb"),
            "<body><%= yield %></body>",
        )
        .unwrap();
        let engine = ViewEngine::new(&root, false)
            .with_i18n({
                let mut translations = Translations::new("en");
                translations.insert("en", "greeting", "Hello");
                translations.insert("fr", "greeting", "Bonjour");
                translations
            })
            .with_locale("fr");

        assert_eq!(
            engine
                .render_layout("posts/index", Some("application"), &Assigns::new())
                .unwrap(),
            "<body><h1>Bonjour</h1></body>"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
