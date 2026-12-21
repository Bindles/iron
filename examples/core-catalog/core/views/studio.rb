# Iron core studio sample: related units.

# A studio post.
class Post
  FIELDS = {
    id: :integer,
    title: :string,
    published: :boolean,
    views: :integer,
  }.freeze

  attr_accessor :id, :title, :published, :views
  FILTERS = [:published, :title].freeze
  SORTS = [:title, :views].freeze
  HAS_MANY = ["Comment", "Note"].freeze

  def validate(records = [])
    return "Title can't be blank" if title.to_s.strip.empty?
    return "Title is too short (minimum is 2 characters)" if title.to_s.length < 2
    return "Title is too long (maximum is 80 characters)" if title.to_s.length > 80
    return "Views is too small (minimum is 0)" if views < 0
    return "Views is too large (maximum is 10000)" if views > 10000
    return "A post with that title already exists" if records.any? { |item| item.title == title && item.id != id }
    nil
  end
end

# One REST resource: /posts.
RESOURCE_POSTS = { segment: "posts", controller: "PostsController" }.freeze

# CRUD controller for Post.
class PostsController
  MODEL = Post
  RESPOND_HTML = true
  def initialize
    @records = []
    @next_id = 1
  end

  def index(limit = 100, offset = 0)
    { status: 200, body: @records.drop(offset).first(limit) }
  end

  def show(id)
    record = @records.find { |item| item.id == id }
    return { status: 404, error: "Post not found" } unless record
    { status: 200, body: record }
  end

  def create(record)
    error = record.validate(@records)
    return { status: 422, error: error } if error
    record.id = @next_id
    @next_id += 1
    @records << record
    { status: 201, body: record }
  end

  def update(id, record)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Post not found" } unless index
    if @records[index].published == true
      return { status: 423, error: "Published posts are locked" }
    end
    record.id = id
    error = record.validate(@records)
    return { status: 422, error: error } if error
    @records[index] = record
    { status: 200, body: record }
  end

  def destroy(id)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Post not found" } unless index
    if @records[index].published == true
      return { status: 409, error: "Published posts cannot be deleted" }
    end
    @records.delete_at(index)
    { status: 204 }
  end
end

# A comment on a post.
class Comment
  FIELDS = {
    id: :integer,
    body: :string,
    pinned: :boolean,
    post_id: :integer,
  }.freeze

  attr_accessor :id, :body, :pinned, :post_id
  FILTERS = [:post_id, :pinned].freeze
  SORTS = [:id].freeze
  BELONGS_TO = { model: "Post", field: :post_id, on_delete: :cascade }.freeze

  def validate(records = [])
    return "Body can't be blank" if body.to_s.strip.empty?
    return "Body is too short (minimum is 2 characters)" if body.to_s.length < 2
    return "Body is too long (maximum is 200 characters)" if body.to_s.length > 200
    nil
  end
end

# One REST resource: /comments.
RESOURCE_COMMENTS = { segment: "comments", controller: "CommentsController" }.freeze

# CRUD controller for Comment.
class CommentsController
  MODEL = Comment
  def initialize
    @records = []
    @next_id = 1
  end

  def index(limit = 100, offset = 0)
    { status: 200, body: @records.drop(offset).first(limit) }
  end

  def show(id)
    record = @records.find { |item| item.id == id }
    return { status: 404, error: "Comment not found" } unless record
    { status: 200, body: record }
  end

  def create(record)
    error = record.validate(@records)
    return { status: 422, error: error } if error
    record.id = @next_id
    @next_id += 1
    @records << record
    { status: 201, body: record }
  end

  def update(id, record)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Comment not found" } unless index
    if @records[index].pinned == true
      return { status: 423, error: "Pinned comments are locked" }
    end
    record.id = id
    error = record.validate(@records)
    return { status: 422, error: error } if error
    @records[index] = record
    { status: 200, body: record }
  end

  def destroy(id)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Comment not found" } unless index
    if @records[index].pinned == true
      return { status: 409, error: "Pinned comments cannot be deleted" }
    end
    @records.delete_at(index)
    { status: 204 }
  end
end

# A note on a post.
class Note
  FIELDS = {
    id: :integer,
    text: :string,
    archived: :boolean,
    post_id: :integer,
  }.freeze

  attr_accessor :id, :text, :archived, :post_id
  FILTERS = [:post_id].freeze
  SORTS = [:id].freeze
  BELONGS_TO = { model: "Post", field: :post_id, on_delete: :restrict }.freeze

  def validate(records = [])
    return "Text can't be blank" if text.to_s.strip.empty?
    nil
  end
end

# One REST resource: /notes.
RESOURCE_NOTES = { segment: "notes", controller: "NotesController" }.freeze

# CRUD controller for Note.
class NotesController
  MODEL = Note
  def initialize
    @records = []
    @next_id = 1
  end

  def index(limit = 100, offset = 0)
    { status: 200, body: @records.drop(offset).first(limit) }
  end

  def show(id)
    record = @records.find { |item| item.id == id }
    return { status: 404, error: "Note not found" } unless record
    { status: 200, body: record }
  end

  def create(record)
    error = record.validate(@records)
    return { status: 422, error: error } if error
    record.id = @next_id
    @next_id += 1
    @records << record
    { status: 201, body: record }
  end

  def update(id, record)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Note not found" } unless index
    record.id = id
    error = record.validate(@records)
    return { status: 422, error: error } if error
    @records[index] = record
    { status: 200, body: record }
  end

  def destroy(id)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Note not found" } unless index
    if @records[index].text == "locked"
      return { status: 409, error: "Locked notes cannot be deleted" }
    end
    @records.delete_at(index)
    { status: 204 }
  end
end
