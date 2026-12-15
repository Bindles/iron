#![deny(missing_docs)]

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
//! A crate can ship templates with [`ViewEngine::with_embedded`]. A file on
//! disk with the same name wins, so an application can override one without
//! forking the crate.
//!
//! # Examples
//!
//! ```
//! # use iron_view::{assigns, ViewEngine};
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
/// # use iron_view::assets::{asset_path, with_root};
/// let path = with_root(std::env::temp_dir(), || asset_path("app.css"));
/// assert_eq!(path.as_deref(), Some("/app.css"));
/// ```
pub mod assets;
/// # Examples
///
/// ```
/// # use iron_view::engine::Template;
/// let template = Template::parse("<p>Hello</p>", "inline").unwrap();
/// assert_eq!(template.name(), "inline");
/// ```
pub mod engine;
/// # Examples
///
/// ```
/// # use iron_view::form::call_method;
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
/// # use iron_view::helpers::call;
/// # use serde_json::json;
/// assert_eq!(call("upcase", &[json!("rust")]).unwrap(), json!("RUST"));
/// ```
pub mod helpers;
/// # Examples
///
/// ```
/// # use iron_view::i18n::Translations;
/// assert_eq!(Translations::new("en").default_locale(), "en");
/// ```
pub mod i18n;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Map as JsonMap, Value as Json};

use engine::{Template, TemplateLoader};
use i18n::Translations;
pub use iron_foundation::error::{Error, Result};

/// The variables a template can see: `@post.title` reads `assigns["post"]["title"]`.
///
/// # Examples
///
/// ```
/// # use iron_view::Assigns;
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
/// # use iron_view::ViewEngine;
/// let engine = ViewEngine::new("app/views", false);
/// assert_eq!(engine.root(), std::path::Path::new("app/views"));
/// ```
#[derive(Debug)]
pub struct ViewEngine {
    root: PathBuf,
    assets_root: PathBuf,
    i18n: Arc<Translations>,
    locale: String,
    embedded: HashMap<String, &'static str>,
    cache: Mutex<HashMap<String, Arc<Template>>>,
    eager: bool,
}

impl ViewEngine {
    /// `root` is the directory containing `layouts/`, `posts/`, and so on.
    ///
    /// When `eager` is true every rendered template is cached; in development
    /// templates are re-read from disk on each request so edits appear without
    /// a restart.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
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
            eager,
        }
    }

    /// The template root this engine reads from.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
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
    /// for [`crate::assets::asset_path`], so a helper sees the
    /// same directory in a page, a partial and a layout.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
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
    /// the crate. `template_path` returns `None` for an embedded template:
    /// there is no path to name.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::i18n::Translations;
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::{assigns, ViewEngine};
    /// # fn main() -> iron_view::Result<()> {
    /// let engine = ViewEngine::new("views", true);
    /// let html = engine.render("posts/index", &assigns())?;
    /// # let _ = html;
    /// # Ok(())
    /// # }
    /// ```
    pub fn render(&self, name: &str, assigns: &Assigns) -> Result<String> {
        self.with_render_context(|| {
            let template = self.load(name)?;
            template.render(assigns, None, self)
        })
    }

    /// Render a template inside a layout, which receives the body as `yield`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron_view::{assigns, ViewEngine};
    /// # fn main() -> iron_view::Result<()> {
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
        self.render_layout_in(None, name, layout, assigns)
    }

    /// Render a page and a layout in `locale` instead of the engine's.
    ///
    /// `None`, or an empty locale, uses [`locale`](ViewEngine::locale). A
    /// controller sets one per request on its context, so the page, its
    /// partials and its layout all translate the same way.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron_view::{assigns, ViewEngine};
    /// # fn main() -> iron_view::Result<()> {
    /// let engine = ViewEngine::new("views", true);
    /// let html = engine.render_layout_in(Some("pl"), "posts/index", Some("application"), &assigns())?;
    /// # let _ = html;
    /// # Ok(())
    /// # }
    /// ```
    pub fn render_layout_in(
        &self,
        locale: Option<&str>,
        name: &str,
        layout: Option<&str>,
        assigns: &Assigns,
    ) -> Result<String> {
        // One context for the page and the layout: the layout's `yield` and
        // its `content_for` blocks belong to the same render, and a nested
        // `render` call would restore the context too early.
        self.with_render_context_in(locale, || {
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
        })
    }

    /// Render an in-memory template. Used by tests and by error pages.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::{assigns, ViewEngine};
    /// let mut assigns = assigns();
    /// assigns.insert("title".to_string(), serde_json::json!("Posts"));
    /// let engine = ViewEngine::new("views", false);
    /// assert_eq!(
    ///     engine.render_source("<h1><%= @title %></h1>", &assigns).unwrap(),
    ///     "<h1>Posts</h1>"
    /// );
    /// ```
    pub fn render_source(&self, source: &str, assigns: &Assigns) -> Result<String> {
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
        self.with_render_context_in(None, work)
    }

    /// [`with_render_context`] with an optional locale for this render.
    fn with_render_context_in<R>(&self, locale: Option<&str>, work: impl FnOnce() -> R) -> R {
        let locale = locale
            .filter(|locale| !locale.is_empty())
            .unwrap_or(&self.locale)
            .to_string();
        assets::with_root(self.assets_root.clone(), || {
            i18n::with_context(self.i18n.clone(), locale, work)
        })
    }

    /// Does a template exist on disk or among the embedded templates?
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron_view::ViewEngine;
    /// let engine = ViewEngine::new("views", false);
    /// assert!(engine.exists("posts/index"));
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
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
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
    /// # use iron_view::ViewEngine;
    /// # fn main() -> iron_view::Result<()> {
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
    /// # use iron_view::ViewEngine;
    /// # fn main() -> iron_view::Result<()> {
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
        if let Some(resolved) = self.find_template(name) {
            return self.load_disk(resolved);
        }
        if let Some(source) = self.find_embedded(name) {
            return self.load_embedded(name, source);
        }
        Err(Error::template(format!(
            "missing template `{name}` under {} and no embedded template has that name",
            self.root.display()
        )))
    }

    fn load_disk(&self, resolved: String) -> Result<Arc<Template>> {
        if self.eager {
            if let Some(cached) = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&resolved)
                .cloned()
            {
                return Ok(cached);
            }
        }

        let path = self.root.join(&resolved);
        let source = std::fs::read_to_string(&path)
            .map_err(|err| Error::template(format!("could not read {}: {err}", path.display())))?;
        // Strip the template name back to `posts/index` for nicer errors and
        // for resolving partials relative to this file.
        let name = logical_name(&resolved);
        let template = Arc::new(Template::parse(&source, &name)?);

        if self.eager {
            self.cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(resolved, template.clone());
        }
        Ok(template)
    }

    fn load_embedded(&self, name: &str, source: &'static str) -> Result<Arc<Template>> {
        let name = logical_name(name);
        // The prefix keeps an embedded key from matching a disk path that a
        // template name could happen to spell.
        let key = format!("embedded:{name}");
        if self.eager {
            if let Some(cached) = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&key)
                .cloned()
            {
                return Ok(cached);
            }
        }

        let template = Arc::new(Template::parse(source, &name)?);
        if self.eager {
            self.cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(key, template.clone());
        }
        Ok(template)
    }

    /// Drop cached templates (development reload, and tests).
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
    /// let engine = ViewEngine::new("views", true);
    /// engine.clear_cache();
    /// assert_eq!(engine.cached_count(), 0);
    /// ```
    pub fn clear_cache(&self) {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// How many compiled templates are cached.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_view::ViewEngine;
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

/// A template name without its leading slash or extension.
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
/// # use iron_view::assigns;
/// assert!(assigns().is_empty());
/// ```
pub fn assigns() -> Assigns {
    JsonMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn missing_templates_name_the_directory() {
        let root = fixture("missing");
        let engine = ViewEngine::new(&root, false);
        let error = engine.render("posts/nope", &Assigns::new()).unwrap_err();
        assert!(error.message().contains("posts/nope"));
        assert!(error.message().contains(&root.display().to_string()));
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
        // A render can pick another locale without rebuilding the engine; the
        // page and the layout both use it.
        assert_eq!(
            engine
                .render_layout_in(
                    Some("en"),
                    "posts/index",
                    Some("application"),
                    &Assigns::new()
                )
                .unwrap(),
            "<body><h1>Hello</h1></body>"
        );
        // `None` keeps the engine's locale.
        assert_eq!(
            engine
                .render_layout_in(None, "posts/index", Some("application"), &Assigns::new())
                .unwrap(),
            "<body><h1>Bonjour</h1></body>"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
#[path = "tests/embedded.rs"]
mod embedded_tests;
#[cfg(test)]
#[path = "tests/form.rs"]
mod form_tests;
#[cfg(test)]
#[path = "tests/helpers.rs"]
mod helper_tests;
