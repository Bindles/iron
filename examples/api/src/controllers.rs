//! API controllers. Each mutation authenticates a scoped token, applies the
//! route's throttle where documented, and returns JSON.

use iron::prelude::*;
use iron_notifications::{ListOptions, Store, StoredNotification};
use iron_search::{Filter, Hit, SearchAdapter, SearchQuery};
use serde_json::{json, Value};

use crate::models::ApiDocument;
use crate::services::{
    authenticate, check_write_limit, deliver_document_created, index_document, reindex_document,
    remove_search_document, runtime_for_context, search_document_id, Identity, MAX_BODY_CHARS,
    MAX_TITLE_CHARS,
};
use crate::{APP_NAME, SCOPE_READ, SCOPE_WRITE};

/// `GET /` and `GET /health`: an unauthenticated liveness response.
pub struct HealthController {
    ctx: Context,
}

#[iron::controller]
impl HealthController {
    async fn index(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        Response::json(&json!({
            "status": "ok",
            "app": APP_NAME,
            "version": env!("CARGO_PKG_VERSION"),
        }))
    }
}

/// `GET /me`: the account behind a valid bearer token.
pub struct MeController {
    ctx: Context,
}

#[iron::controller]
impl MeController {
    async fn index(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_READ).await?;
        Response::json(&json!({
            "user": {
                "id": identity.user_id,
                "email": identity.email,
            }
        }))
    }
}

/// `/documents`: owner-scoped CRUD with search indexing and notification
/// fan-out on creation.
pub struct DocumentsController {
    ctx: Context,
}

#[iron::controller]
impl DocumentsController {
    /// `GET /documents`: newest first, only the caller's documents.
    async fn index(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_READ).await?;
        let documents = ApiDocument::query(self.ctx.db())
            .where_eq("owner_id", identity.user_id)
            .order_desc("id")
            .all()
            .await?;
        let documents: Vec<Value> = documents.iter().map(ApiDocument::to_json).collect();
        Response::json(&json!({ "documents": documents }))
    }

    /// `GET /documents/:id`: 404 for missing documents or another owner's.
    async fn show(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_READ).await?;
        let id = self.ctx.id()?;
        let document = self.owned_document(&identity, id).await?;
        Response::json(&json!({ "document": document.to_json() }))
    }

    /// `POST /documents`: throttled per token, stored, indexed and announced.
    async fn create(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_WRITE).await?;
        let rate = check_write_limit(&self.ctx, &identity, "POST /documents").await?;
        if let Some(response) = rate.denial_response()? {
            return Ok(response);
        }

        let payload = json_body(&self.ctx)?;
        let title = text_value(required_field(&payload, "title")?, "title", MAX_TITLE_CHARS)?;
        let body = text_value(required_field(&payload, "body")?, "body", MAX_BODY_CHARS)?;
        let visibility = match payload.get("visibility") {
            Some(value) => visibility_value(value)?,
            None => "private".to_string(),
        };

        let document = ApiDocument {
            id: None,
            owner_id: identity.user_id,
            title,
            body,
            visibility,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let document = document.create(self.ctx.db()).await?;
        let id = document
            .id
            .ok_or_else(|| Error::internal("the created document has no id"))?;

        if let Err(error) = index_document(self.ctx.search(), &document) {
            let mut cleanup = document.clone();
            let _ = cleanup.destroy(self.ctx.db()).await;
            return Err(error);
        }

        let notification = match deliver_document_created(&self.ctx, &identity, &document).await {
            Ok(summary) => summary,
            Err(error) => {
                remove_search_document(self.ctx.search(), id);
                let mut cleanup = document.clone();
                let _ = cleanup.destroy(self.ctx.db()).await;
                return Err(error);
            }
        };

        let response = Response::json(&json!({
            "document": document.to_json(),
            "search_id": search_document_id(id),
            "notification": notification.to_json(),
        }))?
        .with_status(Status::CREATED);
        Ok(rate.apply_headers(response))
    }

    /// `PUT`/`PATCH /documents/:id`: update supplied fields and reindex.
    async fn update(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_WRITE).await?;
        let id = self.ctx.id()?;
        let mut document = self.owned_document(&identity, id).await?;
        let payload = json_body(&self.ctx)?;
        let object = payload
            .as_object()
            .ok_or_else(|| Error::bad_request("the JSON body must be an object"))?;

        let mut changed = false;
        if let Some(value) = object.get("title") {
            document.title = text_value(value, "title", MAX_TITLE_CHARS)?;
            changed = true;
        }
        if let Some(value) = object.get("body") {
            document.body = text_value(value, "body", MAX_BODY_CHARS)?;
            changed = true;
        }
        if let Some(value) = object.get("visibility") {
            document.visibility = visibility_value(value)?;
            changed = true;
        }
        if !changed {
            return Err(Error::unprocessable(
                "at least one of `title`, `body` or `visibility` is required",
            ));
        }

        document.save(self.ctx.db()).await?;
        reindex_document(self.ctx.search(), &document)?;
        Response::json(&json!({
            "document": document.to_json(),
            "search_id": search_document_id(id),
        }))
    }

    /// `DELETE /documents/:id`: delete the row and remove its search entry.
    async fn destroy(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_WRITE).await?;
        let id = self.ctx.id()?;
        let mut document = self.owned_document(&identity, id).await?;
        document.destroy(self.ctx.db()).await?;
        remove_search_document(self.ctx.search(), id);
        Ok(Response::no_content())
    }
}

impl DocumentsController {
    async fn owned_document(&self, identity: &Identity, id: i64) -> Result<ApiDocument> {
        let document = ApiDocument::find_optional(self.ctx.db(), id)
            .await?
            .ok_or_else(|| Error::not_found("document not found"))?;
        if document.owner_id != identity.user_id {
            return Err(Error::not_found("document not found"));
        }
        Ok(document)
    }
}

/// `GET /search?q=...&visibility=...&limit=...`: the caller's indexed
/// documents only, with ranked hits and highlighted snippets.
pub struct SearchController {
    ctx: Context,
}

#[iron::controller]
impl SearchController {
    async fn index(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_READ).await?;
        let text = self.ctx.param("q").unwrap_or_default().trim().to_string();
        let mut query = SearchQuery::new().filter(Filter::equals("owner_id", identity.user_id));
        if !text.is_empty() {
            query = query.matching(text.clone());
        }
        if let Some(visibility) = self.ctx.param("visibility") {
            match visibility {
                "private" | "public" => {
                    query = query.filter(Filter::equals("visibility", visibility.to_string()));
                }
                _ => {
                    return Err(Error::bad_request(
                        "`visibility` must be `private` or `public`",
                    ))
                }
            }
        }
        let limit = match self.ctx.param("limit") {
            Some(raw) => raw
                .parse::<usize>()
                .ok()
                .filter(|limit| (1..=50).contains(limit))
                .ok_or_else(|| Error::bad_request("`limit` must be an integer between 1 and 50"))?,
            None => 20,
        };

        // `iron-search` ranks every filter-matching document and gives a
        // non-matching document score 0. An API text query should return only
        // matching documents, so non-empty text drops zero-score hits here; an
        // empty query keeps the adapter's "match everything" semantics.
        let (hits, total) = if text.is_empty() {
            let results = self
                .ctx
                .search()
                .search(&query.limit(limit))
                .map_err(|error| Error::internal(format!("the search index failed: {error}")))?;
            let hits: Vec<Value> = results.hits.iter().map(hit_json).collect();
            (hits, results.total)
        } else {
            let results =
                self.ctx.search().search(&query).map_err(|error| {
                    Error::internal(format!("the search index failed: {error}"))
                })?;
            let matching: Vec<&Hit> = results.hits.iter().filter(|hit| hit.score > 0).collect();
            let total = matching.len();
            let hits: Vec<Value> = matching.into_iter().take(limit).map(hit_json).collect();
            (hits, total)
        };
        Response::json(&json!({
            "query": text,
            "total": total,
            "hits": hits,
        }))
    }
}

fn hit_json(hit: &Hit) -> Value {
    json!({
        "id": hit.id,
        "score": hit.score,
        "title": hit.document.field("title").cloned().unwrap_or(Value::Null),
        "body": hit.document.field("body").cloned().unwrap_or(Value::Null),
        "visibility": hit.document.field("visibility").cloned().unwrap_or(Value::Null),
        "highlights": hit.highlights,
    })
}

/// `/inbox`: the caller's in-app notifications from the shared notification
/// store.
pub struct InboxController {
    ctx: Context,
}

#[iron::controller]
impl InboxController {
    /// `GET /inbox`: newest first with the unread count.
    async fn index(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_READ).await?;
        let runtime = runtime_for_context(&self.ctx);
        let notifications = runtime.inbox().list(&identity.email, ListOptions::all())?;
        let unread = runtime.inbox().unread_count(&identity.email)?;
        let notifications: Vec<Value> = notifications.iter().map(stored_json).collect();
        Response::json(&json!({
            "unread": unread,
            "notifications": notifications,
        }))
    }

    /// `POST /inbox/:id/read`: mark one notification read. Another account's
    /// notification behaves as missing, and marking twice keeps the first
    /// read time.
    async fn update(&mut self) -> Result<Response> {
        let identity = authenticate(&self.ctx, SCOPE_WRITE).await?;
        let id = self.ctx.param("id").unwrap_or_default().to_string();
        if id.is_empty() {
            return Err(Error::bad_request("a notification id is required"));
        }
        let now = iron::time::now_unix();
        let notification = runtime_for_context(&self.ctx)
            .inbox()
            .mark_read(&identity.email, &id, now)?
            .ok_or_else(|| Error::not_found("notification not found"))?;
        Response::json(&json!({ "notification": stored_json(&notification) }))
    }
}

fn stored_json(notification: &StoredNotification) -> Value {
    json!({
        "id": notification.id(),
        "sequence": notification.sequence(),
        "kind": notification.kind(),
        "title": notification.title(),
        "body": notification.body(),
        "data": notification.data(),
        "created_at": notification.created_at(),
        "read_at": notification.read_at(),
        "is_read": notification.is_read(),
    })
}

fn json_body(ctx: &Context) -> Result<Value> {
    let body = &ctx.request().body;
    if body.is_empty() {
        return Err(Error::bad_request("a JSON request body is required"));
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|error| Error::bad_request(format!("invalid JSON body: {error}")))?;
    if !value.is_object() {
        return Err(Error::bad_request("the JSON body must be an object"));
    }
    Ok(value)
}

fn required_field<'a>(payload: &'a Value, field: &str) -> Result<&'a Value> {
    payload
        .get(field)
        .ok_or_else(|| Error::unprocessable(format!("`{field}` is required")))
}

fn text_value(value: &Value, field: &str, max_chars: usize) -> Result<String> {
    let text = value
        .as_str()
        .ok_or_else(|| Error::unprocessable(format!("`{field}` must be a string")))?;
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::unprocessable(format!("`{field}` must not be empty")));
    }
    if text.chars().count() > max_chars {
        return Err(Error::unprocessable(format!(
            "`{field}` must be at most {max_chars} characters"
        )));
    }
    Ok(text.to_string())
}

fn visibility_value(value: &Value) -> Result<String> {
    match value.as_str() {
        Some("private") => Ok("private".to_string()),
        Some("public") => Ok("public".to_string()),
        _ => Err(Error::unprocessable(
            "`visibility` must be `private` or `public`",
        )),
    }
}
