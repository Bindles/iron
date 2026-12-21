# Core Studio: a small blog in Iron core v0.
# core/app.up is the canonical app; files under core/views/ are editable views.

# A blog post.
class Post
  FIELDS = {
    # Identity assigned on insert.
    id: :integer,
    # Required title.
    title: :string,
    # Published posts cannot be deleted.
    published: :boolean,
  }.freeze

  attr_accessor :id, :title, :published

  def validate(records = [])
    return "Title can't be blank" if title.to_s.strip.empty?
    nil
  end
end

# One REST resource: /posts.
RESOURCE_POSTS = { segment: "posts", controller: "PostsController" }.freeze

# CRUD controller for Post.
class PostsController
  MODEL = Post
  def initialize
    @records = []
    @next_id = 1
  end

  # GET /posts
  def index(limit = 100, offset = 0)
    { status: 200, body: @records.drop(offset).first(limit) }
  end

  # GET /posts/:id
  def show(id)
    record = @records.find { |item| item.id == id }
    return { status: 404, error: "Post not found" } unless record
    { status: 200, body: record }
  end

  # POST /posts
  def create(record)
    error = record.validate(@records)
    return { status: 422, error: error } if error
    record.id = @next_id
    @next_id += 1
    @records << record
    { status: 201, body: record }
  end

  # PATCH /posts/:id
  def update(id, record)
    index = @records.index { |item| item.id == id }
    return { status: 404, error: "Post not found" } unless index
    record.id = id
    error = record.validate(@records)
    return { status: 422, error: error } if error
    @records[index] = record
    { status: 200, body: record }
  end

  # DELETE /posts/:id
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
