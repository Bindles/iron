# iron-view

The ERB-style template engine Iron uses, as a crate of its own. It depends on
`iron-foundation` and `serde_json` only: no tokio, no axum, no tower.

```toml
iron-view = "0.1"
```

```rust
use iron_view::{assigns, ViewEngine};

let engine = ViewEngine::new("views", true);
let mut data = assigns();
data.insert("title".to_string(), serde_json::json!("Posts"));
let html = engine.render_layout("posts/index", Some("application"), &data)?;
```

## Template subset

| Tag | Meaning |
|---|---|
| `<%= expression %>` | evaluate and escape |
| `<%- expression %>` | evaluate and print raw |
| `<%# comment %>` | comment |
| `<% if %> / <% elsif %> / <% else %> / <% end %>` | conditional |
| `<% unless %>` | negated conditional |
| `<% item in collection do %> … <% end %>` | loop |
| `<%= render "partial", key: value %>` | partial |
| `<% helper(...) do \|value\| %> … <% end %>` | block helper: the form builder and `fields_for` |
| `<% content_for :name do %> … <% end %>` | capture a block for the layout |
| `<%= yield %>` | the page inside a layout |

## Escaping

`<%= %>` escapes every value with the foundation's HTML escaper. `<%- %>`
prints the value raw, so a helper that builds markup and the layout's `yield`
use that form. A template that prints raw user input owns the risk; the engine
does not sanitise it.

## Embedded templates

A crate can ship templates with `include_str!` and still let an application
override any file on disk:

```rust
const ADMIN: &[(&str, &str)] = &[
    ("admin/index", include_str!("../templates/admin/index.html.erb")),
    ("layouts/admin", include_str!("../templates/layouts/admin.html.erb")),
];

let engine = ViewEngine::new("views", true).with_embedded(ADMIN);
```

The disk is tried first. `with_embedded` costs no dependency, and
`template_path` returns `None` for an embedded template because there is no
path to name.

## Example

[`examples/axum-view`](../../examples/axum-view) renders `views/home/index`
inside `layouts/application` from a plain Axum handler. Its dependency tree
has no `iron` package.
