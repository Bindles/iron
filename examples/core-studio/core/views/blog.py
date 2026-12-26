# Core Studio: a small blog in Iron core v0.
# core/app.up is the canonical app; files under core/views/ are editable views.

# A blog post.
class Post:
    # Identity assigned on insert.
    id: int = 0
    # Required title.
    title: str = ""
    # Published posts cannot be deleted.
    published: bool = False

    def validate(self, records=None):
        if not self.title.strip():
            return "Title can't be blank"
        return None

# One REST resource: /posts.
RESOURCE_POSTS = {"segment": "posts", "controller": "PostsController"}

# CRUD controller for Post.
class PostsController:
    MODEL = Post
    def __init__(self):
        self.records = []
        self.next_id = 1

    # GET /posts
    def index(self, limit=100, offset=0):
        return {"status": 200, "body": self.records[offset:offset + limit]}

    # GET /posts/:id
    def show(self, id):
        record = next((item for item in self.records if item.id == id), None)
        if record is None:
            return {"status": 404, "error": "Post not found"}
        return {"status": 200, "body": record}

    # POST /posts
    def create(self, record):
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        record.id = self.next_id
        self.next_id += 1
        self.records.append(record)
        return {"status": 201, "body": record}

    # PATCH /posts/:id
    def update(self, id, record):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Post not found"}
        record.id = id
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        self.records[index] = record
        return {"status": 200, "body": record}

    # DELETE /posts/:id
    def destroy(self, id):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Post not found"}
        if self.records[index].published == True:
            return {"status": 409, "error": "Published posts cannot be deleted"}
        self.records.pop(index)
        return {"status": 204}
