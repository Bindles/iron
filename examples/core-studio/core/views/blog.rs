// Core Studio: a small blog in Iron core v0.
// core/app.up is the canonical app; files under core/views/ are editable views.

// A blog post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    // Identity assigned on insert.
    pub id: i64,
    // Required title.
    pub title: String,
    // Published posts cannot be deleted.
    pub published: bool,
}

pub fn validate_post(post: &Post, records: &[Post]) -> Result<(), String> {
    if post.title.trim().is_empty() {
        return Err("Title can't be blank".to_string());
    }
    Ok(())
}

// One REST resource: /posts.
pub const POST_RESOURCE_SEGMENT: &str = "posts";
pub const POST_RESOURCE_CONTROLLER: &str = "PostsController";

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

    // GET /posts
    pub fn index(&self, limit: u32, offset: u64) -> Vec<Post> {
        self.records.iter().skip(offset as usize).take(limit as usize).cloned().collect()
    }

    // GET /posts/:id
    pub fn show(&self, id: i64) -> Result<Post, RuntimeError> {
        match self.records.iter().find(|record| record.id == id) {
            Some(record) => Ok(record.clone()),
            None => Err(RuntimeError {
                status: 404,
                message: "Post not found".to_string(),
            }),
        }
    }

    // POST /posts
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

    // PATCH /posts/:id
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

    // DELETE /posts/:id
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub status: u16,
    pub message: String,
}
