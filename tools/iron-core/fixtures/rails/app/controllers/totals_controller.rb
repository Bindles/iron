class TotalsController < (API_MODE ? ActionController::API : ActionController::Base)
  before_action :load_values
  rescue_from ArgumentError, RangeError, with: :invalid

  def show
    Trace.event("handler")
    @total = MIGRATION.call("/total", @values)
    render json: { total: @total } if API_MODE
  end

  def preview
    Trace.event("handler")
    render json: { total: MIGRATION.call("/preview", @values) }
  end

  private

  def load_values
    Trace.event("callback")
    @values = Contribution.for_batch(params.fetch(:batch))
  end

  def invalid(error)
    render json: { error: error.message }, status: :unprocessable_content
  end
end
