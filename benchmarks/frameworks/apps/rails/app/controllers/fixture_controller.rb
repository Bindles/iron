# frozen_string_literal: true

require "digest"
require "fileutils"
require "securerandom"

class FixtureController < ActionController::Base
  protect_from_forgery with: :exception

  before_action :require_user, only: %i[create_post upload]

  def health
    render plain: "ok"
  end

  def index
    @posts = Post.order(:id).limit(20).to_a
    @token = form_authenticity_token
    render inline: <<~ERB, content_type: "text/html"
      <!doctype html>
      <html lang="en"><head><meta charset="utf-8"><title>Fixture posts</title></head><body>
      <h1>Fixture posts</h1>
      <form method="post" action="/posts">
        <input type="hidden" name="authenticity_token" value="<%= ERB::Util.html_escape(@token) %>">
        <input name="title" required>
        <textarea name="body" required></textarea>
        <label><input type="checkbox" name="published" value="1"> published</label>
        <button type="submit">Create</button>
      </form>
      <ul>
      <% @posts.each do |post| %>
        <li><a href="/posts/<%= post.id %>"><%= ERB::Util.html_escape(post.title) %></a></li>
      <% end %>
      </ul>
      </body></html>
    ERB
  end

  def show
    @post = Post.find(params[:id])
    render inline: <<~ERB, content_type: "text/html"
      <!doctype html>
      <html lang="en"><head><meta charset="utf-8"><title><%= ERB::Util.html_escape(@post.title) %></title></head><body>
      <h1><%= ERB::Util.html_escape(@post.title) %></h1>
      <p><%= ERB::Util.html_escape(@post.body) %></p>
      <p>published: <%= @post.published == 1 ? "yes" : "no" %></p>
      <p><a href="/posts">Back to posts</a></p>
      </body></html>
    ERB
  end

  def sign_in
    @token = form_authenticity_token
    render inline: <<~ERB, content_type: "text/html"
      <!doctype html>
      <html lang="en"><head><meta charset="utf-8"><title>Sign in</title></head><body>
      <h1>Sign in</h1>
      <form method="post" action="/sign-in">
        <input type="hidden" name="authenticity_token" value="<%= ERB::Util.html_escape(@token) %>">
        <input name="email" type="email" required>
        <input name="password" type="password" required>
        <button type="submit">Sign in</button>
      </form>
      </body></html>
    ERB
  end

  def create_session
    user = User.find_by(email: params[:email].to_s)
    digest = Digest::SHA256.hexdigest(params[:password].to_s)
    valid = user && ActiveSupport::SecurityUtils.secure_compare(user.password_hash, digest)
    unless valid
      return render plain: "invalid credentials", status: :unprocessable_entity
    end

    reset_session
    session[:user_id] = user.id
    redirect_to "/posts", status: :see_other
  end

  def create_post
    title = params[:title].to_s.strip
    body = params[:body].to_s.strip
    if title.empty? || body.empty?
      return render plain: "title and body are required", status: :unprocessable_entity
    end

    now = Time.now.utc.iso8601
    Post.create!(
      title: title,
      body: body,
      published: params[:published].to_s == "1" ? 1 : 0,
      created_at: now,
      updated_at: now
    )
    redirect_to "/posts", status: :see_other
  end

  def upload
    file = params[:file]
    unless file.respond_to?(:read)
      return render plain: "a file is required", status: :unprocessable_entity
    end

    directory = ENV.fetch("UPLOAD_DIR")
    FileUtils.mkdir_p(directory)
    original = file.respond_to?(:original_filename) ? file.original_filename.to_s : "upload.bin"
    filename = "#{SecureRandom.hex(8)}-#{File.basename(original)}"
    bytes = file.read
    File.binwrite(File.join(directory, filename), bytes)
    Upload.create!(filename: filename, byte_size: bytes.bytesize, created_at: Time.now.utc.iso8601)
    redirect_to "/posts", status: :see_other
  end

  private

  def require_user
    return if session[:user_id] && User.exists?(id: session[:user_id])

    redirect_to "/sign-in", status: :see_other
  end
end
