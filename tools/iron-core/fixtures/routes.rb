Iron.routes do
  controller :total do
    before_action :validate_parent
    middleware :trace
    get "/total", to: :index
    resources :orders, only: :index do
      resources :items, only: :index
    end
  end
end
