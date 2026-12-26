# Iron core studio sample: related units.

# A studio post.
class Post:
    id: int = 0
    title: str = ""
    published: bool = False
    views: int = 0
    FILTERS = ["published", "title"]
    SORTS = ["title", "views"]
    HAS_MANY = ["Comment", "Note"]

    def validate(self, records=None):
        if not self.title.strip():
            return "Title can't be blank"
        if len(self.title) < 2:
            return "Title is too short (minimum is 2 characters)"
        if len(self.title) > 80:
            return "Title is too long (maximum is 80 characters)"
        if self.views < 0:
            return "Views is too small (minimum is 0)"
        if self.views > 10000:
            return "Views is too large (maximum is 10000)"
        if any(item.title == self.title and item.id != self.id for item in records or []):
            return "A post with that title already exists"
        return None

# One REST resource: /posts.
RESOURCE_POSTS = {"segment": "posts", "controller": "PostsController"}

# CRUD controller for Post.
class PostsController:
    MODEL = Post
    RESPOND_HTML = True
    def __init__(self):
        self.records = []
        self.next_id = 1

    def index(self, limit=100, offset=0):
        return {"status": 200, "body": self.records[offset:offset + limit]}

    def show(self, id):
        record = next((item for item in self.records if item.id == id), None)
        if record is None:
            return {"status": 404, "error": "Post not found"}
        return {"status": 200, "body": record}

    def create(self, record):
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        record.id = self.next_id
        self.next_id += 1
        self.records.append(record)
        return {"status": 201, "body": record}

    def update(self, id, record):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Post not found"}
        if self.records[index].published == True:
            return {"status": 423, "error": "Published posts are locked"}
        record.id = id
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        self.records[index] = record
        return {"status": 200, "body": record}

    def destroy(self, id):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Post not found"}
        if self.records[index].published == True:
            return {"status": 409, "error": "Published posts cannot be deleted"}
        self.records.pop(index)
        return {"status": 204}

# A comment on a post.
class Comment:
    id: int = 0
    body: str = ""
    pinned: bool = False
    post_id: int = 0
    FILTERS = ["post_id", "pinned"]
    SORTS = ["id"]
    BELONGS_TO = {"model": "Post", "field": "post_id", "on_delete": "cascade"}

    def validate(self, records=None):
        if not self.body.strip():
            return "Body can't be blank"
        if len(self.body) < 2:
            return "Body is too short (minimum is 2 characters)"
        if len(self.body) > 200:
            return "Body is too long (maximum is 200 characters)"
        return None

# One REST resource: /comments.
RESOURCE_COMMENTS = {"segment": "comments", "controller": "CommentsController"}

# CRUD controller for Comment.
class CommentsController:
    MODEL = Comment
    def __init__(self):
        self.records = []
        self.next_id = 1

    def index(self, limit=100, offset=0):
        return {"status": 200, "body": self.records[offset:offset + limit]}

    def show(self, id):
        record = next((item for item in self.records if item.id == id), None)
        if record is None:
            return {"status": 404, "error": "Comment not found"}
        return {"status": 200, "body": record}

    def create(self, record):
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        record.id = self.next_id
        self.next_id += 1
        self.records.append(record)
        return {"status": 201, "body": record}

    def update(self, id, record):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Comment not found"}
        if self.records[index].pinned == True:
            return {"status": 423, "error": "Pinned comments are locked"}
        record.id = id
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        self.records[index] = record
        return {"status": 200, "body": record}

    def destroy(self, id):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Comment not found"}
        if self.records[index].pinned == True:
            return {"status": 409, "error": "Pinned comments cannot be deleted"}
        self.records.pop(index)
        return {"status": 204}

# A note on a post.
class Note:
    id: int = 0
    text: str = ""
    archived: bool = False
    post_id: int = 0
    FILTERS = ["post_id"]
    SORTS = ["id"]
    BELONGS_TO = {"model": "Post", "field": "post_id", "on_delete": "restrict"}

    def validate(self, records=None):
        if not self.text.strip():
            return "Text can't be blank"
        return None

# One REST resource: /notes.
RESOURCE_NOTES = {"segment": "notes", "controller": "NotesController"}

# CRUD controller for Note.
class NotesController:
    MODEL = Note
    def __init__(self):
        self.records = []
        self.next_id = 1

    def index(self, limit=100, offset=0):
        return {"status": 200, "body": self.records[offset:offset + limit]}

    def show(self, id):
        record = next((item for item in self.records if item.id == id), None)
        if record is None:
            return {"status": 404, "error": "Note not found"}
        return {"status": 200, "body": record}

    def create(self, record):
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        record.id = self.next_id
        self.next_id += 1
        self.records.append(record)
        return {"status": 201, "body": record}

    def update(self, id, record):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Note not found"}
        record.id = id
        error = record.validate(self.records)
        if error is not None:
            return {"status": 422, "error": error}
        self.records[index] = record
        return {"status": 200, "body": record}

    def destroy(self, id):
        index = next((index for index, item in enumerate(self.records) if item.id == id), None)
        if index is None:
            return {"status": 404, "error": "Note not found"}
        if self.records[index].text == "locked":
            return {"status": 409, "error": "Locked notes cannot be deleted"}
        self.records.pop(index)
        return {"status": 204}
