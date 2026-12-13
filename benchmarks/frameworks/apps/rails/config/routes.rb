# frozen_string_literal: true

Rails.application.routes.draw do
  get "/health", to: "fixture#health"
  get "/posts", to: "fixture#index"
  get "/posts/:id", to: "fixture#show", constraints: { id: /\d+/ }
  get "/sign-in", to: "fixture#sign_in"
  post "/sign-in", to: "fixture#create_session"
  post "/posts", to: "fixture#create_post"
  post "/uploads", to: "fixture#upload"
end
