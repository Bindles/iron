class OrdersController < ActionController::API
  def create
    amount = ROUTES.call("create", params.require(:items))
    order = Order.create!(total: amount)
    render json: { id: order.id, total: order.total }, status: :created
  rescue ArgumentError, RangeError => e
    render json: { error: e.message }, status: :unprocessable_content
  end

  def show
    render json: { total: Order.find(params[:id]).total }
  end
end
