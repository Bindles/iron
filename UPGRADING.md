# Upgrading

This guide covers source-compatibility changes since 0.1.0, up to the 1.0.0
release on 2026-12-18. The sections are the actions a 0.1 application must
take when it moves to 1.0.0. The versioning rules are in
[`VERSIONING.md`](VERSIONING.md) and the full change list is in
[`CHANGELOG.md`](CHANGELOG.md).

Adding a defaulted trait method or a new item is marked **additive**. A change
that stops existing code compiling, or changes an observable default, is
marked **breaking** or **behaviour**. Every entry names the action.

## Package requirements

### Crate versions are now 1.0.0 — breaking for pinned 0.1 requirements

The workspace version and every workspace crate moved from `0.1.0` to
`1.0.0`. A dependency that says `iron = "0.1"` (or `version = "0.1.0"` in a
path dependency) no longer matches the new release.

**Action:** change the requirement to `"1"` or `"1.0.0"` for every iron crate
you depend on.

## Additive in 1.0.0

The following are new and do not change existing signatures; no action is
needed unless you use them. Auth scopes: `AuthConfig::scope` and
`table_prefix`, `AuthRegistry`, the `auth.v2` session envelope, per-scope
cookie helpers and the auth generator scope argument. Auth mail, TOTP,
API-token management, passkey routes (optional `passkey` feature), account
deletion and OAuth behind the `OAuthApi` seam. The Go port adds
`Scope`, `DefaultConfigForScope`, `Registry`, `NewRegistry` and `auth.v2`
session handling in `go/auth`. Details are under 1.0.0 in
[`CHANGELOG.md`](CHANGELOG.md).

## Toolchain

### `rust-version` is now 1.89 — breaking

The workspace claimed 1.75, but the resolved dependency tree already required
newer: the PostgreSQL driver needs 1.85 and `uuid` needs 1.89. The claim now
matches what the tree actually builds with.

**Action:** build with Rust 1.89 or newer.

## Services

### `AppState` carries the audit and host stores — breaking

`AppState` has two new fields: `audit` and `host`. `audit` is the
`MemoryAuditStore` returned by `Application::audit`. `host` is the grouped
`HostServices` returned by `Application::host`; it holds flags, the tenant
store and resolver, webhook deliveries, media, search, slug history,
state-machine records and the guard. Code that builds `AppState`
with a struct literal must add both fields.

**Action:** add `audit: MemoryAuditStore::new()` and
`host: HostServices::default()`, or build the state through `Application`.

## Routes and controllers

### `Action` fields are shared strings — breaking

`Action.controller` and `Action.action` changed from `String` to `Arc<str>`,
and `Action::new` accepts `impl Into<Arc<str>>`. This removes two allocations
from every routed request. `Action::new("posts", "show")` and
`Action::new(String::from("posts"), ...)` still compile.

**Action:** replace `action.controller == "posts"` with
`action.controller.as_ref() == "posts"`; call `.to_string()` where an owned
`String` is required. Code that only formats or passes the fields as `&str`
needs no change.

### `Application` route shortcuts — additive

`app.root::<C>(action)`, `app.resources::<C>(name)`, `app.resources_only`,
`app.resources_except`, `app.nested::<C>(parent, name)`, `app.member::<C>(...)`,
`app.collection::<C>(...)`, `app.get`/`post`/`put`/`patch`/`delete`,
`app.get_named::<C>(...)` and `app.redirect(from, to)` forward to the router and
return `&mut Application`, so the common routes read as one chain without
`.routes()`:

```rust
app.root::<HomeController>("index")
    .resources::<PostsController>("posts")
    .nested::<CommentsController>("posts", "comments");
```

The full router DSL remains on `app.routes()`.

**Action:** none; `app.routes().resources::<C>("posts")` still compiles.

### Streaming request bodies — additive for router users

`Router::stream_bodies` registers the routes in its block with an unread
request body. The action takes `ctx.take_body_stream()` and reads
`RequestBodyStream` chunks with `next_chunk().await`; the route's cap (from
`limits` or the application) is enforced per chunk. Query and path params still
parse. A form, JSON or multipart body does not reach `Params`, and a POST
should carry `X-CSRF-Token` when CSRF is on. Routes outside the block keep
buffering and their params are unchanged.

**Breaking for hand-built routes:** `Route` gained a public
`stream_request_body` field. A `Route { ... }` literal must set it (usually
`false`); routes built through `Router` are unaffected.

**Action:** router users need none; a hand-built `Route` literal adds the field.

### `#[iron::controller]` — additive

Put the attribute on a controller's inherent `impl` and it writes the
`Controller` trait implementation, including the async-trait wrapper:

```rust
#[iron::controller]
impl PostsController {
    async fn index(&mut self) -> Result<Response> {
        self.ctx.render()
    }
}
```

The struct still needs its `ctx: Context` field. The attribute only accepts
methods; helper methods belong in a separate, unannotated `impl`. The existing
`#[iron::async_trait] impl Controller` and `controller_context!()` forms remain
valid.

**Action:** none; the new form is optional.

### `strong_params!` and `nested_params!` — additive

`strong_params!(self.ctx, post: title, body)` is
`self.ctx.permit("post", &["title", "body"])?` with the names written once.
`nested_params!(params, comments_attributes: id, body)` is
`params.rows("comments_attributes", &["id", "body"])`; `Params::rows` is the
short alias for `Params::nested_rows`. Both macro forms keep the same filtering:
unknown keys are dropped.

**Action:** none; the method forms remain available.

## Server and responses

### `Response.body` is now `Bytes` — breaking

The buffered response body is an `axum::body::Bytes`, so a static file can
share the cache's allocation and the server can hand it to axum without a copy.
Code that read the field as a `Vec<u8>` or assigned a `Vec` to it needs one
conversion:

```rust
let bytes: Vec<u8> = response.body.to_vec();
response.body = vec.into();
```

`Response::bytes` and `Response::with_body` accept `impl Into<Bytes>`, so
`Response::bytes(vec![...])` still compiles. `Response::body_string()` is
unchanged.

**Action:** call `.to_vec()` when you need an owned `Vec`; assign `Bytes` or use
`.into()`.

### Production request logging defaults to one line — behaviour

`Config::log_verbose_requests` is false in production and true in development.
A terse logger writes one `Completed GET /posts 200 OK in 4.2ms` line per
successful request; a 5xx adds one `Error in ...` line to the same write. The
verbose setting restores `Started`, `Processing`, `Parameters` and
`Completed`. The lines are buffered and written with one stdout lock in
either mode.

**Action:** set `Config::with_log_verbose(true)` (or
`config.log_verbose_requests = true`) to keep the three-line log in production.

### A zero `request_timeout` disables the deadline — behaviour

`Duration::ZERO` previously armed a deadline that expired immediately; it now
means no deadline, and the server skips the per-request timer. The 30-second
default is unchanged.

**Action:** use a positive duration for a deadline; use zero only to disable it.

### Session storage is sharded and shares its data until a mutation — behaviour

The store now uses 16 locks and a copy-on-write `Arc<BTreeMap>`; the public
`Session` methods, cookie format and CSRF token format are unchanged. A clean
load or commit no longer deep-clones the data. No source change is needed.

**Action:** none.

### SQLite updates use `RETURNING` — behaviour

An update returns its row from the `UPDATE` statement instead of running a
second `SELECT`. The returned row and the missing-row error are unchanged. The
bundled SQLite supports `RETURNING`.

**Action:** none.

### Static responses share cached bytes — behaviour

A full static response shares the cache's `Arc<[u8]>` through `Bytes`; a range
is a slice of the same allocation. ETag, `Last-Modified`, 304, HEAD,
`Content-Length`, compression and range semantics are unchanged.

**Action:** none.

## Storage

### `Database::postgres` — additive

`Database::postgres(url).await` opens a `PostgresAdapter` behind the existing
`Adapter` contract. The memory, JSON-file and SQLite constructors and every
`Adapter` method are unchanged. The adapter uses `NoTls`; a deployment that
needs transport security terminates it in front of the server.

**Action:** none for existing applications.

### `Database::mysql` — additive

`Database::mysql(url).await` opens a `MysqlAdapter` behind the existing
`Adapter` contract; MySQL and MariaDB are both supported. The memory, JSON-file,
SQLite and PostgreSQL constructors and every `Adapter` method are unchanged.
The driver is compiled without TLS, one connection serves the adapter behind a
mutex, and JSON is read back from MariaDB's checked `LONGTEXT` representation.
The contract test is ignored by default; `IRON_MYSQL_URL` enables it.

**Action:** none for existing applications.

## Nested attributes

### `NestedAttributes::Child` now requires `Default` — breaking

Posted nested rows may name only the fields a form shows, so a new child is
built from `Child::default()` and the posted attributes are written over it.
An existing `impl NestedAttributes` whose child has no `Default` no longer
compiles.

**Action:** derive or implement `Default` for the child and make the default
the values a new form would start with. In the blog, `Comment` derives
`Default` and no longer uses `#[serde(default)]` as a workaround.

### `NestedAttributes::validate_child` — additive, defaulted

`Database::save_with_nested` now calls `validate_child` before each child
write. The default returns an empty `Validation`, so an existing impl behaves
as before.

**Action:** override it when the nested path must enforce what the child's own
route enforces; return the child's `validate()` result. A non-empty result is a
422 that rolls the parent and earlier children back. The blog's
`impl NestedAttributes for Post` does this, and
`an_invalid_nested_comment_rolls_the_post_back` covers it.

### `Params::nested_rows` — additive

`params.nested_rows("comments_attributes", &["id", "body"])` filters each row,
drops non-object rows and returns numeric index order, ready for
`save_with_nested`. `permit_nested` remains the tree-shaped filter.

**Action:** replace hand-written row extraction and sorting with it if you
were copying the blog's old helper.

## Jobs

### `Job::discard_on` — additive, defaulted

Called after a failed attempt; returning `true` removes the job instead of
retrying. The default is `false`.

### `Outcome::Discarded` — breaking for exhaustive matches

A discarded job reports `Outcome::Discarded { queue, attempts, error }`.
`is_failure()` includes it; `is_discarded()` identifies it.

**Action:** add the variant to every exhaustive `match` on `Outcome`.

### `JobCodec`, `Queue::enqueue_serialized`, `Adapter::enqueue_serialized` — additive

A persisted job implements `JobCodec` (`kind`, `encode`, `decode`) and is
enqueued with `enqueue_serialized`. `Adapter::enqueue_serialized` has a default
that returns a clear error on the in-process adapters, so existing adapters
still compile.

### `FileAdapter` — additive

`FileAdapter::open(path)`, `register::<J>()` and `path()`. The adapter writes
the queue to an atomically renamed JSON file and reloads it after a restart.
It is single-host and at-least-once: a crash after `perform` and before the
record is removed can run the job again. Attempt counts are persisted.

### `MemoryAdapter::with_jitter` — additive

Jitter applies to the retry delay, not the first attempt, and is deterministic
for a fixed input so tests do not sleep. `retry_delay_for(attempt)` is the
pure function.

## Request handling

### `Route` has new public fields — breaking for struct literals

`Route` gained `request_timeout: Option<Duration>` and
`max_body_bytes: Option<usize>`. Code that constructs a `Route` by listing
every field no longer compiles.

**Action:** add the two fields (`None` keeps the config defaults), or build
routes through `Router`.

### `Router::limits` — additive

```rust
app.routes().limits(Duration::from_secs(2), 64 * 1024, |routes| {
    routes.resources::<UploadsController>("uploads");
});
```

The block applies to every route registered inside it, nests and restores like
`scope`/`constrain`, and overrides `Config::request_timeout` and
`Config::max_body_bytes` for matched routes. The static/404 fallback still uses
the application-wide cap; it has no route to name.

### Strong ETag and `content-length` — behaviour

Static files now carry a strong ETag (`"len-hash"`) instead of a weak
`W/"..."` tag, because a weak validator can never satisfy `If-Range`.
`If-Range` is now honoured: a matching ETag or `Last-Modified` serves the
range, a stale one serves the whole file. Buffered responses (including
`HEAD`) now set `content-length`.

**Action:** if a client compared the exact ETag string, update it. Cache
revalidation and `If-None-Match` keep working.

### Multiple ranges — behaviour

A `Range` with two to eight satisfiable ranges now answers
`206 multipart/byteranges`; more than eight ranges fall back to the whole
file. Previously every multi-range request was ignored. Single-range behaviour
is unchanged.

### Body reading — behaviour

The request body is read chunk by chunk and the cap is checked before a chunk
is kept, so an oversized body stops at the first chunk over the limit. The body
is still assembled in memory; there is no disk spool. See the not-promised
list.

### Multipart bodies and `Context::multipart` — additive, one signature change

`MultipartForm` parses `multipart/form-data`; `Params` takes its text parts and
an upload is read as bytes (`MultipartForm::file`), never as a filename param.
`Request::is_multipart`, `Context::attach_multipart` and
`Params::from_request_parts` are additive.

**Source change:** `Context::multipart()` returns `Result<&MultipartForm>`
rather than `Result<MultipartForm>`. The dispatcher parses the body once and
attaches the form, so an action reads it instead of causing a second scan of
the same bytes. Callers that need an owned value clone it; a context built by
hand (mostly tests) supplies one with `attach_multipart`.

## Mail

### `SmtpTransport::with_credentials` — additive

Enables `AUTH PLAIN`. The server must advertise it in the `EHLO` reply; the
transport sends `AUTH PLAIN base64(\0user\0pass)` and requires `235`. Plain SMTP
remains the default, so credentials cross the connection in cleartext unless
`starttls()` is called or TLS is terminated in front of it.
`SmtpTransport::new` is unchanged.

### `Mail::attach` — additive

`attach(filename, content_type, bytes)` builds a `multipart/mixed` message with
base64 parts (76-column lines) and RFC 2231 filenames for non-ASCII names. A
message without attachments is byte-identical to before.

### Non-ASCII headers — behaviour

Non-ASCII subjects and display names are encoded as RFC 2047 encoded words.
ASCII headers are unchanged. `validate()` still rejects CR/LF.

### `Mailer::deliver_later` — additive

```rust
fn deliver_later(
    &self,
    views: &ViewEngine,
    queue: &iron_jobs::Queue,
    transport: &SmtpTransport,
) -> Result<()>;
```

The message is rendered at the call site, then enqueued on the `"mail"` queue
with one attempt (no retry: an SMTP failure is ambiguous). `iron-mail` now
depends on `iron-jobs`; the job is **not** `JobCodec`-serialisable, so a
`FileAdapter` cannot store it, and each delivery uses a dedicated OS thread to
await the async transport. Both limits are documented in the crate.

## Cable

### `Server::authenticate` and `Handshake` — additive

The builder consumes the server and takes a closure over the upgrade request's
headers, query and cookies; returning `false` answers 401 before the WebSocket
upgrades. The default accepts everything.

### `Server::with_ping_interval` — additive

Sends ActionCable's `{"type":"ping","message":<unix seconds>}` per connection
while it has subscriptions. Off by default.

### `Server::with_bus` / `with_bus_interval` / `FileBus` — additive

A `Bus` publishes broadcasts across server instances. `FileBus` is a shared
JSON-lines file that is polled; it is single-host, at-least-once, never
compacted, and not a broker. A publisher's own subscribers are served locally
once, and the poller skips its own records.

## ORM

### `SchemaOp::RemoveIndex` — breaking for exhaustive matches

`SchemaOp` gained a `RemoveIndex { table, name }` variant, so
`Schema::remove_index` and `remove_named_index` can drop a declared index on
every adapter. A `match` over `SchemaOp` must add the arm or a wildcard.

**Action:** add the variant arm, or keep a wildcard arm.

`Schema::remove_index`, `Schema::remove_named_index`, `Adapter::drop_index`,
`Adapter::update_where`, `QueryBuilder::find_each`,
`Database::preload_has_one` and `ViewEngine::with_embedded` are additive.

`QueryBuilder::update_all` keeps its signature and result, but now uses one
`UPDATE` statement on SQL when the query has no limit or offset. With a limit
or offset it still updates the selected rows one by one, so paging keeps its
meaning. An adapter that does not override `update_where` keeps the row loop.

## Storage

### `SignedUrl`, `DirectUpload`, `Signer` — additive

`SignedUrl` signs `key\nexpires\nmethod`; `DirectUpload` adds `PUT`, content
type and maximum length. Both are strings the application routes; no upload
endpoint ships. `Signer` is application-supplied (an HMAC in production).
`KeyedFnvSigner` is a hidden test double (`iron_storage::signed::testing`), not
a crate-root export, and is **not** cryptographic — do not use it to protect
anything.

### `Attachment` and `has_one_attached`/`has_many_attached` — additive

`Attachment` is a hand-written `Model` over the `attachments` table;
`Attachment::migration()` creates it. `attach_one`, `replace`, `attach_many`,
`one`, `many` and `detach` take the database and service explicitly. There is
no association proxy, as before. An object is uploaded before its row; a failed
row write removes the object. Replace deletes the old object only after the row
transaction commits.

**Action:** add `attachments::migration()` to the application's migrations
before calling the helpers. There is no cross-store transaction.

### `Config::storage_path` — additive

`Config` gained `storage_path` (default `storage`) and
`Config::with_storage_path`. The framework only *names* the directory: the
application builds the service (`DiskService::new(&config.storage_path)`), so
no storage type enters `iron` and the choice between disk, memory and a
service the application writes stays where Rails keeps
`config.active_storage.service`. A `Config` struct literal built by hand would
need the new field; `Config::new`/`from_env` and every builder set it.

### Checksum — unchanged decision

FNV-1a remains the cache fingerprint; it is not a signature and is not used for
signed URLs. The signer is the application's.

## Assets

### `view::assets::compile` / `compile_default` / `clobber` — additive

`compile` expands `//= require` / `*= require` directives recursively and
writes the expanded bytes unchanged, plus fingerprinted files and
`public/assets/manifest.json`; it does not minify. `compile_default` does the same for a sibling
`app/assets` directory. `clobber` removes only the compiled output.

**Behaviour:** in a non-development environment, `Application` now compiles
`app/assets` at startup when that directory exists. A broken directive is a
startup error rather than a later 500. An application without `app/assets` is
unchanged; development keeps on-demand fingerprinting.

### `iron assets:clobber` — additive

Removes `public/assets` (never the sources). `iron assets clobber` is the same
command.

## CLI

### `iron dev` — additive

`iron dev` builds the application, runs the binary, and watches `src/`,
`views/`, `public/`, `config/`, `.env` and `Cargo.toml`. It loads `.env`
into the child process (an existing environment variable wins). A `.rs`,
config, `.env` or manifest change stops the child, waits and rebuilds; a view
or compiled-asset change is reported and does not restart (the view engine
hot-reloads templates and static files come from disk). `iron dev --refresh`
adds an opt-in loopback proxy: the app uses a private `PORT`, the proxy keeps
the public address, and HTML gets the live-reload client. A page with a
Content-Security-Policy is refreshed too: a policy that already allows the
client and both host connections is unchanged, and otherwise it gains only a
hash for the exact client and narrow paths for the push stream and fallback
poll. A stylesheet edit swaps styles without reloading. The flag
is additive: no existing command changes, and without it no proxy or injection
runs. Limits: no signal handler (the child shares the console's process group;
Ctrl+C reaches it), a custom `[[bin]]` name is refused, a target directory
configured only in `.cargo/config.toml` is not honoured, and `--refresh` needs
the app to bind `HOST`/`PORT` from the environment (generated iron apps do).

## Stage 3 form and i18n additions (for completeness)

These are additive and have no action for an application that does not use
them: `form_with_resource`, `fields_for`, `form.select`, `form.file_field`,
`form.rich_text_area`, the fifth options object (`{"remote": true}`), the
fourth locale argument and fifth default argument to `t`, and `translate_in`.
Remote is a `data-remote="true"` marker with no client script; rich text is a
`<textarea data-rich-text="true">` with no editor. Both are documented
divergences, not silent fallbacks.

## The subtraction wave

### `generate model` no longer diffs an existing model — behaviour

A second `iron generate model` used to parse the existing struct and write an
`update_<table>` migration while leaving the struct untouched. Removing or
retyping a field then produced a migration the model could not read. It now
refuses, writes nothing, and names `generate migration`.

**Action:** edit the model by hand and use `iron generate migration
add_body_to_posts body:text` (or `remove_body_from_posts`). A typed migration is
reversible; a name with fields that is neither `add_…_to_…` nor
`remove_…_from_…` is refused.

### Asset compilation no longer minifies — behaviour

`view::assets::compile` expands directives and copies the expanded bytes
unchanged. The old JavaScript/CSS minifier was a lexer, not a parser, and could
change semantics (`return\n42` became `return 42`).

**Action:** minify in the application's build tool (esbuild, lightningcss or
similar), not in the framework. The manifest, fingerprint, boot compile and
`assets:clobber` are unchanged.

### `KeyedFnvSigner` moved behind `signed::testing` — breaking

It is no longer a crate-root export, so `use iron_storage::KeyedFnvSigner`
stops compiling. The hidden path is `iron_storage::signed::testing::KeyedFnvSigner`.
It remains a test double, not a MAC.

**Action:** supply a real `Signer` (an HMAC) in production; update tests to the
hidden path.

### `SmtpTransport::starttls` — additive

`starttls()` upgrades the SMTP connection before credentials or the message,
fails if the server does not advertise STARTTLS, and verifies the certificate
against the public webpki roots by default. `with_tls_config(Arc<ClientConfig>)`
supplies a private CA or a test configuration. Plain SMTP stays the default.

### `SmtpTransport::implicit_tls` — additive

`implicit_tls()` speaks TLS from the first byte (SMTPS, usually port 465),
handshaking before any SMTP command and failing rather than falling back to
plaintext. It uses the same `server_name` and `with_tls_config` path as
STARTTLS, and the two modes clear each other, so a transport cannot be both.
No existing call site changes: plain SMTP remains the default.
