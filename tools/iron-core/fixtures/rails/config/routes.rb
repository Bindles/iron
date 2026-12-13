Rails.application.routes.draw do
  get "/total" => "totals#show"
  get "/preview" => "totals#preview"
end
