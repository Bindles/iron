// Iron core studio sample: related units.

// A studio post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub published: bool,
    pub views: i64,
}

pub fn validate_post(post: &Post, records: &[Post]) -> Result<(), String> {
    if post.title.trim().is_empty() {
        return Err("Title can't be blank".to_string());
    }
    if post.title.chars().count() < 2 {
        return Err("Title is too short (minimum is 2 characters)".to_string());
    }
    if post.title.chars().count() > 80 {
        return Err("Title is too long (maximum is 80 characters)".to_string());
    }
    if post.views < 0 {
        return Err("Views is too small (minimum is 0)".to_string());
    }
    if post.views > 10000 {
        return Err("Views is too large (maximum is 10000)".to_string());
    }
    if unique_post_title(post, records) {
        return Err("A post with that title already exists".to_string());
    }
    Ok(())
}

fn unique_post_title(post: &Post, records: &[Post]) -> bool {
    records.iter().any(|item| item.title == post.title && item.id != post.id)
}

// One REST resource: /posts.
pub const POST_RESOURCE_SEGMENT: &str = "posts";
pub const POST_RESOURCE_CONTROLLER: &str = "PostsController";
pub const POST_FILTERS: &[&str] = &["published", "title"];
pub const POST_SORTS: &[&str] = &["title", "views"];
pub const POST_HAS_MANY: &[&str] = &["Comment", "Note"];
pub const POST_RESPOND_HTML: bool = true;

// CRUD controller for Post.
pub struct PostsController {
    records: Vec<Post>,
    next_id: i64,
}

impl PostsController {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            next_id: 1,
        }
    }

    pub fn query(&self, limit: u32, offset: u64, filters: &[(&str, String)], sort: Option<(&str, bool)>) -> Result<Vec<Post>, RuntimeError> {
        let mut active_filters: Vec<(&str, String)> = Vec::new();
        for (name, raw) in filters {
            let name = *name;
            match name {
                "published" => {
                    match raw.as_str() {
                        "true" | "false" => active_filters.push((name, raw.clone())),
                        _ => {
                            return Err(RuntimeError {
                                status: 400,
                                message: "invalid query: filter `published` needs a boolean value".to_string(),
                            });
                        }
                    }
                }
                "title" => active_filters.push((name, raw.clone())),
                _ => {
                    return Err(RuntimeError {
                        status: 400,
                        message: format!("invalid query: unknown filter `{name}`"),
                    });
                }
            }
        }
        let sorts: &[&str] = &["title", "views"];
        let sort_spec: Option<(&str, bool)> = match sort {
            Some((field, descending)) => match field {
                "title" => Some(("title", descending)),
                "views" => Some(("views", descending)),
                other => {
                    let message = if sorts.is_empty() {
                        "invalid query: sort is not supported".to_string()
                    } else {
                        format!("invalid query: `sort` must be one of: {}", sorts.join(", "))
                    };
                    let _ = other;
                    return Err(RuntimeError { status: 400, message });
                }
            },
            None => None,
        };
        let mut records: Vec<Post> = self.records.iter().filter(|record| {
            active_filters.iter().all(|(name, raw)| match *name {
                "published" => format!("{}", record.published) == *raw,
                "title" => record.title == *raw,
                _ => false,
            })
        }).cloned().collect();
        records.sort_by(|left, right| {
            let by_id = left.id.cmp(&right.id);
            match sort_spec {
                Some(("title", descending)) => {
                    let order = left.title.cmp(&right.title);
                    let order = if descending { order.reverse() } else { order };
                    order.then(by_id)
                }
                Some(("views", descending)) => {
                    let order = left.views.cmp(&right.views);
                    let order = if descending { order.reverse() } else { order };
                    order.then(by_id)
                }
                _ => by_id,
            }
        });
        Ok(records.into_iter().skip(offset as usize).take(limit as usize).collect())
    }

    pub fn index(&self, limit: u32, offset: u64) -> Vec<Post> {
        self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()
    }

    pub fn show(&self, id: i64) -> Result<Post, RuntimeError> {
        match self.records.iter().find(|record| record.id == id) {
            Some(record) => Ok(record.clone()),
            None => Err(RuntimeError {
                status: 404,
                message: "Post not found".to_string(),
            }),
        }
    }

    pub fn create(&mut self, mut record: Post) -> Result<Post, RuntimeError> {
        if let Err(message) = validate_post(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        record.id = self.next_id;
        self.next_id += 1;
        self.records.push(record.clone());
        Ok(record)
    }

    pub fn update(&mut self, id: i64, mut record: Post) -> Result<Post, RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Post not found".to_string(),
                });
            }
        };
        if self.records[index].published == true {
            return Err(RuntimeError {
                status: 423,
                message: "Published posts are locked".to_string(),
            });
        }
        record.id = id;
        if let Err(message) = validate_post(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        self.records[index] = record.clone();
        Ok(record)
    }

    pub fn destroy(&mut self, id: i64) -> Result<(), RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Post not found".to_string(),
                });
            }
        };
        if self.records[index].published == true {
            return Err(RuntimeError {
                status: 409,
                message: "Published posts cannot be deleted".to_string(),
            });
        }
        self.records.remove(index);
        Ok(())
    }
}

fn destroy_post(controller: &mut PostsController, id: i64, child_comment: &mut CommentsController, child_note: &mut NotesController) -> Result<(), RuntimeError> {
    let position = match controller.records.iter().position(|record| record.id == id) {
        Some(position) => position,
        None => {
            return Err(RuntimeError {
                status: 404,
                message: "Post not found".to_string(),
            });
        }
    };
    if controller.records[position].published == true {
        return Err(RuntimeError {
            status: 409,
            message: "Published posts cannot be deleted".to_string(),
        });
    }
    if child_note.records.iter().any(|child| child.post_id == id) {
        return Err(RuntimeError {
            status: 409,
            message: "Cannot delete Post while Note records reference it".to_string(),
        });
    }
    child_comment.records.retain(|child| child.post_id != id);
    controller.records.remove(position);
    Ok(())
}

// A comment on a post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: i64,
    pub body: String,
    pub pinned: bool,
    pub post_id: i64,
}

pub fn validate_comment(post: &Comment, records: &[Comment]) -> Result<(), String> {
    if post.body.trim().is_empty() {
        return Err("Body can't be blank".to_string());
    }
    if post.body.chars().count() < 2 {
        return Err("Body is too short (minimum is 2 characters)".to_string());
    }
    if post.body.chars().count() > 200 {
        return Err("Body is too long (maximum is 200 characters)".to_string());
    }
    Ok(())
}

// One REST resource: /comments.
pub const COMMENT_RESOURCE_SEGMENT: &str = "comments";
pub const COMMENT_RESOURCE_CONTROLLER: &str = "CommentsController";
pub const COMMENT_FILTERS: &[&str] = &["post_id", "pinned"];
pub const COMMENT_SORTS: &[&str] = &["id"];
pub const COMMENT_BELONGS_TO: (&str, &str, &str) = ("Post", "post_id", "cascade");

// CRUD controller for Comment.
pub struct CommentsController {
    records: Vec<Comment>,
    next_id: i64,
}

impl CommentsController {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            next_id: 1,
        }
    }

    pub fn query(&self, limit: u32, offset: u64, filters: &[(&str, String)], sort: Option<(&str, bool)>) -> Result<Vec<Comment>, RuntimeError> {
        let mut active_filters: Vec<(&str, String)> = Vec::new();
        for (name, raw) in filters {
            let name = *name;
            match name {
                "post_id" => {
                    match raw.parse::<i64>() {
                        Ok(value) => active_filters.push((name, value.to_string())),
                        Err(_) => {
                            return Err(RuntimeError {
                                status: 400,
                                message: "invalid query: filter `post_id` needs a integer value".to_string(),
                            });
                        }
                    }
                }
                "pinned" => {
                    match raw.as_str() {
                        "true" | "false" => active_filters.push((name, raw.clone())),
                        _ => {
                            return Err(RuntimeError {
                                status: 400,
                                message: "invalid query: filter `pinned` needs a boolean value".to_string(),
                            });
                        }
                    }
                }
                _ => {
                    return Err(RuntimeError {
                        status: 400,
                        message: format!("invalid query: unknown filter `{name}`"),
                    });
                }
            }
        }
        let sorts: &[&str] = &["id"];
        let sort_spec: Option<(&str, bool)> = match sort {
            Some((field, descending)) => match field {
                "id" => Some(("id", descending)),
                other => {
                    let message = if sorts.is_empty() {
                        "invalid query: sort is not supported".to_string()
                    } else {
                        format!("invalid query: `sort` must be one of: {}", sorts.join(", "))
                    };
                    let _ = other;
                    return Err(RuntimeError { status: 400, message });
                }
            },
            None => None,
        };
        let mut records: Vec<Comment> = self.records.iter().filter(|record| {
            active_filters.iter().all(|(name, raw)| match *name {
                "post_id" => record.post_id.to_string() == *raw,
                "pinned" => format!("{}", record.pinned) == *raw,
                _ => false,
            })
        }).cloned().collect();
        records.sort_by(|left, right| {
            let by_id = left.id.cmp(&right.id);
            match sort_spec {
                Some(("id", descending)) => {
                    let order = left.id.cmp(&right.id);
                    let order = if descending { order.reverse() } else { order };
                    order.then(by_id)
                }
                _ => by_id,
            }
        });
        Ok(records.into_iter().skip(offset as usize).take(limit as usize).collect())
    }

    pub fn index(&self, limit: u32, offset: u64) -> Vec<Comment> {
        self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()
    }

    pub fn show(&self, id: i64) -> Result<Comment, RuntimeError> {
        match self.records.iter().find(|record| record.id == id) {
            Some(record) => Ok(record.clone()),
            None => Err(RuntimeError {
                status: 404,
                message: "Comment not found".to_string(),
            }),
        }
    }

    pub fn create(&mut self, mut record: Comment, parents: &[Post]) -> Result<Comment, RuntimeError> {
        if let Err(message) = validate_comment(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        if !parents.iter().any(|parent| parent.id == record.post_id) {
            return Err(RuntimeError {
                status: 422,
                message: "Post must exist".to_string(),
            });
        }
        record.id = self.next_id;
        self.next_id += 1;
        self.records.push(record.clone());
        Ok(record)
    }

    pub fn update(&mut self, id: i64, mut record: Comment, parents: &[Post]) -> Result<Comment, RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Comment not found".to_string(),
                });
            }
        };
        if self.records[index].pinned == true {
            return Err(RuntimeError {
                status: 423,
                message: "Pinned comments are locked".to_string(),
            });
        }
        record.id = id;
        if let Err(message) = validate_comment(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        if !parents.iter().any(|parent| parent.id == record.post_id) {
            return Err(RuntimeError {
                status: 422,
                message: "Post must exist".to_string(),
            });
        }
        self.records[index] = record.clone();
        Ok(record)
    }

    pub fn destroy(&mut self, id: i64) -> Result<(), RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Comment not found".to_string(),
                });
            }
        };
        if self.records[index].pinned == true {
            return Err(RuntimeError {
                status: 409,
                message: "Pinned comments cannot be deleted".to_string(),
            });
        }
        self.records.remove(index);
        Ok(())
    }
}

// A note on a post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub text: String,
    pub archived: bool,
    pub post_id: i64,
}

pub fn validate_note(post: &Note, records: &[Note]) -> Result<(), String> {
    if post.text.trim().is_empty() {
        return Err("Text can't be blank".to_string());
    }
    Ok(())
}

// One REST resource: /notes.
pub const NOTE_RESOURCE_SEGMENT: &str = "notes";
pub const NOTE_RESOURCE_CONTROLLER: &str = "NotesController";
pub const NOTE_FILTERS: &[&str] = &["post_id"];
pub const NOTE_SORTS: &[&str] = &["id"];
pub const NOTE_BELONGS_TO: (&str, &str, &str) = ("Post", "post_id", "restrict");

// CRUD controller for Note.
pub struct NotesController {
    records: Vec<Note>,
    next_id: i64,
}

impl NotesController {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            next_id: 1,
        }
    }

    pub fn query(&self, limit: u32, offset: u64, filters: &[(&str, String)], sort: Option<(&str, bool)>) -> Result<Vec<Note>, RuntimeError> {
        let mut active_filters: Vec<(&str, String)> = Vec::new();
        for (name, raw) in filters {
            let name = *name;
            match name {
                "post_id" => {
                    match raw.parse::<i64>() {
                        Ok(value) => active_filters.push((name, value.to_string())),
                        Err(_) => {
                            return Err(RuntimeError {
                                status: 400,
                                message: "invalid query: filter `post_id` needs a integer value".to_string(),
                            });
                        }
                    }
                }
                _ => {
                    return Err(RuntimeError {
                        status: 400,
                        message: format!("invalid query: unknown filter `{name}`"),
                    });
                }
            }
        }
        let sorts: &[&str] = &["id"];
        let sort_spec: Option<(&str, bool)> = match sort {
            Some((field, descending)) => match field {
                "id" => Some(("id", descending)),
                other => {
                    let message = if sorts.is_empty() {
                        "invalid query: sort is not supported".to_string()
                    } else {
                        format!("invalid query: `sort` must be one of: {}", sorts.join(", "))
                    };
                    let _ = other;
                    return Err(RuntimeError { status: 400, message });
                }
            },
            None => None,
        };
        let mut records: Vec<Note> = self.records.iter().filter(|record| {
            active_filters.iter().all(|(name, raw)| match *name {
                "post_id" => record.post_id.to_string() == *raw,
                _ => false,
            })
        }).cloned().collect();
        records.sort_by(|left, right| {
            let by_id = left.id.cmp(&right.id);
            match sort_spec {
                Some(("id", descending)) => {
                    let order = left.id.cmp(&right.id);
                    let order = if descending { order.reverse() } else { order };
                    order.then(by_id)
                }
                _ => by_id,
            }
        });
        Ok(records.into_iter().skip(offset as usize).take(limit as usize).collect())
    }

    pub fn index(&self, limit: u32, offset: u64) -> Vec<Note> {
        self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()
    }

    pub fn show(&self, id: i64) -> Result<Note, RuntimeError> {
        match self.records.iter().find(|record| record.id == id) {
            Some(record) => Ok(record.clone()),
            None => Err(RuntimeError {
                status: 404,
                message: "Note not found".to_string(),
            }),
        }
    }

    pub fn create(&mut self, mut record: Note, parents: &[Post]) -> Result<Note, RuntimeError> {
        if let Err(message) = validate_note(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        if !parents.iter().any(|parent| parent.id == record.post_id) {
            return Err(RuntimeError {
                status: 422,
                message: "Post must exist".to_string(),
            });
        }
        record.id = self.next_id;
        self.next_id += 1;
        self.records.push(record.clone());
        Ok(record)
    }

    pub fn update(&mut self, id: i64, mut record: Note, parents: &[Post]) -> Result<Note, RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Note not found".to_string(),
                });
            }
        };
        record.id = id;
        if let Err(message) = validate_note(&record, &self.records) {
            return Err(RuntimeError {
                status: 422,
                message,
            });
        }
        if !parents.iter().any(|parent| parent.id == record.post_id) {
            return Err(RuntimeError {
                status: 422,
                message: "Post must exist".to_string(),
            });
        }
        self.records[index] = record.clone();
        Ok(record)
    }

    pub fn destroy(&mut self, id: i64) -> Result<(), RuntimeError> {
        let index = match self.records.iter().position(|record| record.id == id) {
            Some(index) => index,
            None => {
                return Err(RuntimeError {
                    status: 404,
                    message: "Note not found".to_string(),
                });
            }
        };
        if self.records[index].text == "locked" {
            return Err(RuntimeError {
                status: 409,
                message: "Locked notes cannot be deleted".to_string(),
            });
        }
        self.records.remove(index);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub status: u16,
    pub message: String,
}
