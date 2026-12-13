use iron::prelude::*;
use iron_pagination::{Page, Paginator};
use iron_storage::{attachments, Blob, DiskService, Service};
use serde_json::{json, Value};

use crate::admin;
use crate::models::{Comment, Post};

/// The attachment name a post's cover is stored under.
const COVER: &str = "cover";
/// The attachment's `record_type`: the model's class name, as Rails stores it.
const RECORD_TYPE: &str = "Post";
/// The form field the cover arrives on (`form.file_field("cover")`).
const COVER_FIELD: &str = "post[cover]";
/// The image types the demo accepts as a cover.
///
/// The stored type becomes a `content-type` on the way back out, so an
/// arbitrary one would let an upload choose how the browser renders it —
/// `text/html` served from this origin is stored XSS. `image/svg+xml` is out
/// for the same reason: an SVG is a document that can carry script.
const COVER_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

pub struct PostsController {
    ctx: Context,
}

#[iron::controller]
impl PostsController {
    /// `before_action :identify`, `:require_user`, `:set_post` and
    /// `:require_author`.
    fn filters(&self) -> Vec<Filter> {
        vec![
            Filter::new("identify"),
            Filter::new("require_user").only(&["new", "create", "edit", "update", "destroy"]),
            Filter::new("set_post")
                .only(&["show", "preview", "cover", "edit", "update", "destroy"]),
            Filter::new("require_author").only(&["edit", "update", "destroy"]),
        ]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        match name {
            "identify" => {
                let user = self.ctx.current_user().await?;
                self.ctx.assign("signed_in", json!(user.is_some()));
                self.ctx.assign(
                    "current_email",
                    json!(user
                        .as_ref()
                        .map(|user| user.email.clone())
                        .unwrap_or_default()),
                );
            }
            "require_user" => {
                if self.ctx.current_user().await?.is_none() {
                    return Err(Error::unauthorized("sign in to write a post"));
                }
            }
            "set_post" => {
                let id = self.ctx.id()?;
                let post = Post::find(self.ctx.db(), id).await?;
                self.ctx.assign_json("post", &post)?;
            }
            "require_author" => {
                let id = self.ctx.id()?;
                let post = Post::find(self.ctx.db(), id).await?;
                let user = self
                    .ctx
                    .current_user()
                    .await?
                    .ok_or_else(|| Error::unauthorized("sign in to edit this post"))?;
                if !post.managed_by(user.id, user.email == admin::admin_email()) {
                    return Err(Error::forbidden("only the author can change this post"));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Any action that is not one of the seven, for the member routes.
    async fn action(&mut self, name: &str) -> Result<Response> {
        match name {
            "cover" => self.cover().await,
            "preview" => self.preview().await,
            other => Err(self.unimplemented(other)),
        }
    }

    async fn index(&mut self) -> Result<Response> {
        let category = self.ctx.params.string("category");
        // Categories are a fixed picker, so an unknown query value means
        // "all" rather than a raw string in a pagination link.
        let category = if known_category(&category) {
            category
        } else {
            String::new()
        };
        let page = Page::from_params(&self.ctx.params);
        let mut query = Post::visible_query(self.ctx.db()).order_desc("published_on");
        if !category.is_empty() {
            query = query.where_eq("category", category.clone());
        }
        let posts = Paginator::load(query.order_desc("created_at"), page).await?;
        let per_page = posts.per_page();
        let pagination = if category.is_empty() {
            posts.render(|page| format!("/posts?page={page}&per={per_page}"))
        } else {
            posts.render(|page| format!("/posts?category={category}&page={page}&per={per_page}"))
        };
        self.ctx.assign_json("posts", posts.items())?;
        self.ctx.assign("post_count", json!(posts.total()));
        self.ctx.assign("pagination", json!(pagination));
        self.ctx.assign("category", json!(category));
        self.ctx.assign("category_options", category_options());
        self.ctx.render()
    }

    async fn show(&mut self) -> Result<Response> {
        let post = self.current_post().await?;
        let can_edit = self.can_edit(&post).await?;
        let token = self.ctx.params.str("token").unwrap_or_default();
        let token_ok = !token.is_empty() && post.preview_token.as_deref() == Some(token);
        if !post.publicly_visible() && !can_edit && !token_ok {
            return Err(Error::not_found(format!(
                "post {} is not public",
                post.id.unwrap_or_default()
            )));
        }
        let preview = token_ok || !post.publicly_visible();
        self.render_post(post, can_edit, preview).await
    }

    async fn new_form(&mut self) -> Result<Response> {
        self.assign_form(Post::default(), None, Validation::new());
        self.ctx.render()
    }

    async fn create(&mut self) -> Result<Response> {
        let fields = strong_params!(
            self.ctx,
            post: title, body, status, published, published_on, category, comments_attributes
        );
        let status = fields.string("status");
        let category = normalize_category(&fields.string("category"));
        let (published, published_on) = publish_state(
            &status,
            fields.bool("published"),
            non_empty(fields.string("published_on")),
        );
        let children = nested_params!(fields, comments_attributes: id, author, body);
        let user = self
            .ctx
            .current_user()
            .await?
            .ok_or_else(|| Error::unauthorized("sign in to write a post"))?;
        let mut post = Post {
            title: fields.string("title").trim().to_string(),
            body: fields.string("body").trim().to_string(),
            published,
            published_on,
            author: Some(user.email.clone()),
            user_id: Some(user.id),
            preview_token: Some(Post::new_preview_token()),
            category: Some(category.clone()),
            ..Post::default()
        };
        self.ctx.assign("post_status", json!(status));
        self.ctx.assign("post_category", json!(category));

        // Validate before reading the upload: an invalid date must re-render
        // the form as an error, not fail inside the date widget.
        let errors = post.validate();
        if !errors.is_empty() {
            post.clear_invalid_date();
            self.assign_form(post, children.into_iter().next(), errors);
            self.ctx.assign("post_status", json!(status));
            self.ctx.assign("post_category", json!(category));
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/new");
        }

        // The upload is read before the row is written, and a refused cover
        // re-renders the form rather than answering with a bare 422 page: the
        // title and body the user typed are still in the request, so throwing
        // them away would be the demo's own bug.
        let cover = match self.cover_upload() {
            Ok(cover) => cover,
            Err(error) => {
                self.assign_form(post, children.into_iter().next(), Validation::new());
                self.ctx
                    .assign("errors", json!({ "cover": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/new");
            }
        };

        // The nested rows are the form's `post[comments_attributes][0]`
        // object; a blank one is skipped by `reject_if_blank`, so the
        // optional block on the form writes nothing when it is left empty.
        // A child the model rejects is a 422 that rolled the parent back;
        // re-render the form with the message rather than the error page.
        let children_for_form = children.clone();
        if let Err(error) = self.ctx.db().save_with_nested(&mut post, children).await {
            if error.kind() == "unprocessable_entity" {
                self.assign_form(
                    post,
                    children_for_form.into_iter().next(),
                    Validation::new(),
                );
                self.ctx
                    .assign("errors", json!({ "base": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/new");
            }
            return Err(error);
        }
        let id = post.id.unwrap_or_default();
        // The row is written before the upload, so a failed upload leaves a
        // post without a cover rather than a cover without a post.
        self.store_cover(id, cover).await?;
        self.ctx
            .flash_mut()
            .notice("Post was successfully created.");
        Ok(self.ctx.redirect_to(format!("/posts/{id}")))
    }

    async fn edit(&mut self) -> Result<Response> {
        let post = self.current_post().await?;
        self.assign_form(post, None, Validation::new());
        self.ctx.render()
    }

    async fn update(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let fields = strong_params!(
            self.ctx,
            post: title, body, status, published, published_on, category, comments_attributes
        );
        let status = fields.string("status");
        let category = normalize_category(&fields.string("category"));
        let (published, published_on) = publish_state(
            &status,
            fields.bool("published"),
            non_empty(fields.string("published_on")),
        );
        let children = nested_params!(fields, comments_attributes: id, author, body);

        let mut post = Post::find(self.ctx.db(), id).await?;
        post.title = fields.string("title").trim().to_string();
        post.body = fields.string("body").trim().to_string();
        post.published = published;
        post.published_on = published_on;
        post.category = Some(category.clone());
        self.ctx.assign("post_status", json!(status));
        self.ctx.assign("post_category", json!(category));

        // Validate before reading the upload, as the create path does.
        let errors = post.validate();
        if !errors.is_empty() {
            post.clear_invalid_date();
            self.assign_form(post, None, errors);
            self.ctx.assign("post_status", json!(status));
            self.ctx.assign("post_category", json!(category));
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/edit");
        }

        // A refused cover keeps the edit form and its typed values, as the
        // create path does.
        let cover = match self.cover_upload() {
            Ok(cover) => cover,
            Err(error) => {
                self.assign_form(post, None, Validation::new());
                self.ctx
                    .assign("errors", json!({ "cover": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/edit");
            }
        };

        if let Err(error) = self.ctx.db().save_with_nested(&mut post, children).await {
            if error.kind() == "unprocessable_entity" {
                self.assign_form(post, None, Validation::new());
                self.ctx
                    .assign("errors", json!({ "base": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/edit");
            }
            return Err(error);
        }
        self.store_cover(id, cover).await?;
        self.ctx
            .flash_mut()
            .notice("Post was successfully updated.");
        Ok(self.ctx.redirect_to(format!("/posts/{id}")))
    }

    async fn destroy(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let mut post = Post::find(self.ctx.db(), id).await?;
        // Comments have no foreign-key cascade in this adapter, so remove them
        // explicitly — the same thing `dependent: :destroy` does in Rails.
        Comment::query(self.ctx.db())
            .where_eq("post_id", id)
            .delete_all()
            .await?;
        post.destroy(self.ctx.db()).await?;
        self.discard_cover(id).await;
        self.ctx.flash_mut().notice("Post was deleted.");
        Ok(self.ctx.redirect_to("/posts"))
    }
}

impl PostsController {
    /// A draft's shareable preview: a matching token, or the owner/admin.
    async fn preview(&mut self) -> Result<Response> {
        let post = self.current_post().await?;
        let can_edit = self.can_edit(&post).await?;
        let token = self.ctx.params.str("token").unwrap_or_default();
        let token_ok = !token.is_empty() && post.preview_token.as_deref() == Some(token);
        if !can_edit && !token_ok {
            return Err(Error::not_found("that preview link is not valid"));
        }
        self.render_post(post, can_edit, true).await
    }

    async fn current_post(&self) -> Result<Post> {
        Post::find(self.ctx.db(), self.ctx.id()?).await
    }

    async fn can_edit(&self, post: &Post) -> Result<bool> {
        let Some(user) = self.ctx.current_user().await? else {
            return Ok(false);
        };
        Ok(post.managed_by(user.id, user.email == admin::admin_email()))
    }

    /// `get :preview, on: :member` and the public show share this page.
    async fn render_post(&mut self, post: Post, can_edit: bool, preview: bool) -> Result<Response> {
        let id = post.id.unwrap_or_default();
        let comments: Vec<Comment> = self.ctx.db().has_many("post_id", id).await?;
        self.ctx.assign_json("comments", &comments)?;
        let cover = attachments::one(self.ctx.db(), RECORD_TYPE, id, COVER).await?;
        let cover = match cover {
            Some(attachment) => {
                let mut url = self.ctx.routes().path_for("cover_post", id)?;
                if preview {
                    if let Some(token) = post.preview_token.as_deref() {
                        url = format!("{url}?token={token}");
                    }
                }
                json!({
                    "url": url,
                    "filename": attachment.filename,
                    "byte_size": attachment.byte_size,
                })
            }
            None => Value::Null,
        };
        self.ctx.assign("cover", cover);
        self.ctx.assign_json("comment", &Comment::default())?;
        self.ctx
            .assign("comments_path", json!(format!("/posts/{id}/comments")));
        self.ctx.assign_json("post", &post)?;
        self.ctx.assign("post_status", json!(post.status_label()));
        self.ctx.assign(
            "post_author",
            json!(post.author.as_deref().unwrap_or("iron")),
        );
        self.ctx.assign("can_edit", json!(can_edit));
        self.ctx.assign("preview", json!(preview));
        self.ctx.assign(
            "preview_path",
            json!(post
                .preview_token
                .as_deref()
                .map(|token| format!("/posts/{id}/preview?token={token}"))),
        );
        self.ctx.assign(
            "comment_attrs",
            json!({
                "author": { "maxlength": 80, "autocomplete": "name" },
                "body": { "required": true, "maxlength": 2000 }
            }),
        );
        let response = self.ctx.render_template("posts/show")?;
        if preview {
            Ok(response
                .with_header("cache-control", "no-store")
                .with_header("x-robots-tag", "noindex"))
        } else {
            Ok(response)
        }
    }

    /// `get :cover, on: :member` — the stored image's bytes.
    ///
    /// The bytes are served by the action rather than linked out of
    /// `public/`: the object lives in the storage service, and a static URL
    /// would go around it. A draft cover needs the preview token or an editor.
    async fn cover(&mut self) -> Result<Response> {
        let post = self.current_post().await?;
        let can_edit = self.can_edit(&post).await?;
        let token = self.ctx.params.str("token").unwrap_or_default();
        let token_ok = !token.is_empty() && post.preview_token.as_deref() == Some(token);
        if !post.publicly_visible() && !can_edit && !token_ok {
            return Err(Error::not_found("that cover is not public"));
        }
        let id = self.ctx.id()?;
        let attachment = attachments::one(self.ctx.db(), RECORD_TYPE, id, COVER)
            .await?
            .ok_or_else(|| Error::not_found(format!("post {id} has no cover")))?;
        let bytes = self.storage()?.download(&attachment.key).await?;
        Ok(Response::bytes(bytes)
            .with_header("content-type", attachment.content_type)
            // The type is allow-listed on the way in; `nosniff` is the second
            // lock on the same door.
            .with_header("x-content-type-options", "nosniff")
            .with_header("cache-control", "private, max-age=0"))
    }

    /// The disk service rooted where the configuration says uploads live.
    ///
    /// Building it per call is cheap — it holds a canonical path — and the
    /// directory, not the value, is what requests share, so two of them cannot
    /// disagree about where a blob is.
    fn storage(&self) -> Result<DiskService> {
        DiskService::new(&self.ctx.config().storage_path)
    }

    /// Remove the post's cover after the post is gone, best-effort.
    ///
    /// The row is already deleted when this runs, so a storage failure is
    /// logged rather than answered: turning a successful delete into a 500
    /// would make the client retry a delete that already happened. The row is
    /// checked first so a post with no cover does no storage work at all —
    /// building the service would create the directory as a side effect.
    async fn discard_cover(&self, post_id: i64) {
        match attachments::one(self.ctx.db(), RECORD_TYPE, post_id, COVER).await {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                self.ctx.logger().error("posts", "destroy", error.message());
                return;
            }
        }
        let result = match self.storage() {
            Ok(service) => {
                attachments::detach(self.ctx.db(), &service, RECORD_TYPE, post_id, COVER)
                    .await
                    .map(|_| ())
            }
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            self.ctx.logger().error("posts", "destroy", error.message());
        }
    }

    /// Store the form's cover, when it carried one, under this post.
    ///
    /// A replacement keeps one row: `attach_one` writes the new bytes, updates
    /// the row and then deletes the old object, so `has_one_attached` means
    /// one row even after two uploads.
    async fn store_cover(&self, post_id: i64, upload: Option<CoverUpload>) -> Result<()> {
        let Some(upload) = upload else {
            return Ok(());
        };
        let blob = Blob::new(upload.filename, upload.content_type, &upload.bytes);
        attachments::attach_one(
            self.ctx.db(),
            &self.storage()?,
            RECORD_TYPE,
            post_id,
            COVER,
            &blob,
            &upload.bytes,
        )
        .await?;
        Ok(())
    }

    /// The uploaded cover, or `None` when the form left the input alone.
    ///
    /// A JSON or url-encoded client sends no parts, and that is not an error:
    /// the cover is optional. `filename=""` — an untouched file input — is
    /// already no file to `MultipartForm::file`. A type outside
    /// [`COVER_TYPES`] is a 422: the stored type is served back as a
    /// `content-type`, so it is not the client's to choose freely.
    fn cover_upload(&self) -> Result<Option<CoverUpload>> {
        if !self.ctx.request().is_multipart() {
            return Ok(None);
        }
        let form = self.ctx.multipart()?;
        let Some(part) = form.file(COVER_FIELD) else {
            return Ok(None);
        };
        let content_type = part
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        if !COVER_TYPES
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&content_type))
        {
            return Err(Error::unprocessable(format!(
                "cover must be a PNG, JPEG, GIF or WebP image, got `{content_type}`"
            )));
        }
        Ok(Some(CoverUpload {
            filename: part.filename().unwrap_or(COVER).to_string(),
            content_type,
            bytes: part.data().to_vec(),
        }))
    }

    /// The values the form partial reads. The URL is not one of them: the
    /// template names the resource and `form_with_resource` derives the
    /// collection or member action from the model's id.
    fn assign_form(&mut self, post: Post, nested_comment: Option<Value>, errors: Validation) {
        let attrs = form_attrs(&errors);
        let status = post.status_label().to_lowercase();
        let category = post.category_name().to_string();
        let _ = self.ctx.assign_json("post", &post);
        self.ctx.assign("post_status", json!(status));
        self.ctx.assign("post_category", json!(category));
        self.ctx.assign("status_options", status_options());
        self.ctx.assign("category_options", category_options());
        self.ctx.assign("form_attrs", attrs);
        // The partial reads both fields directly, so they are always present
        // strings; a page with no typed child gets two empty ones.
        let nested = nested_comment.unwrap_or(Value::Null);
        let author = nested
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let body = nested
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.ctx
            .assign("nested_comment", json!({ "author": author, "body": body }));
        self.ctx.assign("errors", errors.to_json());
        if let Some(id) = post.id {
            if let Some(token) = post.preview_token.as_deref() {
                self.ctx.assign(
                    "preview_path",
                    json!(format!("/posts/{id}/preview?token={token}")),
                );
            }
        }
    }
}

/// Map the three status choices onto the two publish columns.
///
/// `Draft` has no date. `Scheduled` and `Published` are both approved; a
/// future date is the schedule, and a today/past date is live. The fallback
/// keeps an old form that posts only `published` working.
fn publish_state(status: &str, published: bool, date: Option<String>) -> (bool, Option<String>) {
    match status {
        "draft" => (false, None),
        "scheduled" => (true, date),
        "published" => (true, date.or_else(|| Some(crate::models::today()))),
        _ if published => (true, date.or_else(|| Some(crate::models::today()))),
        _ => (false, None),
    }
}

fn status_options() -> Value {
    json!([
        ["draft", "Draft"],
        ["scheduled", "Scheduled"],
        ["published", "Published"]
    ])
}

fn known_category(value: &str) -> bool {
    matches!(value, "General" | "Rust" | "Web")
}

/// A direct POST cannot invent a category the filter cannot select.
fn normalize_category(value: &str) -> String {
    let value = value.trim();
    if known_category(value) {
        value.to_string()
    } else {
        "General".to_string()
    }
}

fn category_options() -> Value {
    json!([
        { "value": "General", "label": "General" },
        { "value": "Rust", "label": "Rust" },
        { "value": "Web", "label": "Web" }
    ])
}

/// The input attributes the form partial passes to each widget. An invalid
/// field gets `aria-invalid`; every field names its error paragraph.
fn form_attrs(errors: &Validation) -> Value {
    let mut attrs = json!({
        "title": {
            "required": true,
            "maxlength": 140,
            "aria-describedby": "post_title_error"
        },
        "body": {
            "required": true,
            "maxlength": 10000,
            "aria-describedby": "post_body_error"
        },
        "date": { "aria-describedby": "post_published_on_error" },
        "status": {
            "required": true,
            "aria-describedby": "post_status_error"
        },
        "category": { "required": true },
        "cover": { "aria-describedby": "post_cover_error" }
    });
    for (key, field) in [
        ("title", "title"),
        ("body", "body"),
        ("date", "published_on"),
        ("status", "status"),
    ] {
        if errors.on(field).is_some() {
            if let Some(object) = attrs.get_mut(key).and_then(Value::as_object_mut) {
                object.insert("aria-invalid".to_string(), json!("true"));
            }
        }
    }
    attrs
}

/// A trimmed form value, or `None` when the optional field was left blank.
fn non_empty(value: String) -> Option<String> {
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// One uploaded cover, detached from the request body.
struct CoverUpload {
    filename: String,
    content_type: String,
    bytes: Vec<u8>,
}
