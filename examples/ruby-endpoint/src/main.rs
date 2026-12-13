//! Ruby is compiled before deployment. No interpreter or compiler on the request path.
mod generated;
mod routes;
use iron::prelude::*;

pub struct TotalController {
    ctx: Context,
}

#[iron::controller]
impl TotalController {
    fn filters(&self) -> Vec<Filter> {
        routes::FILTERS
            .iter()
            .map(|name| Filter::new(name))
            .collect()
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "validate_parent" {
            for key in routes::PARENTS {
                if let Some(value) = self.ctx.param(key) {
                    if value.parse::<u64>().unwrap_or(0) == 0 {
                        return Err(Error::bad_request("Expected a positive parent id"));
                    }
                }
            }
            self.ctx.assign("filter", json!(name));
        }
        Ok(())
    }

    fn around_filters(&self) -> Vec<AroundFilter> {
        routes::MIDDLEWARE
            .iter()
            .map(|name| AroundFilter::new(name))
            .collect()
    }

    async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
        let filter = self
            .ctx
            .assigned("filter")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        self.ctx
            .assign("pipeline", json!(format!("{filter}/{name}")));
        Ok(AroundDecision::Continue)
    }

    async fn after_around_filter(&mut self, name: &'static str, result: &mut Result<Response>) {
        if let Ok(response) = result {
            let before = self
                .ctx
                .assigned("pipeline")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            response
                .headers
                .insert("x-iron-pipeline", format!("{before}/{name}"));
        }
    }

    async fn index(&mut self) -> Result<Response> {
        if let Some(before) = self.ctx.assigned("pipeline").and_then(|v| v.as_str()) {
            self.ctx
                .assign("pipeline", json!(format!("{before}/index")));
        }
        let raw = self.ctx.param("nums").unwrap_or("");
        let values = serde_json::from_str::<Vec<i32>>(raw).ok();
        let Some(nums) = values.filter(|xs| xs.len() <= 1024) else {
            return self.ctx.render_json_status(
                &json!({"error":"Expected nums to be a JSON array of at most 1024 signed 32-bit integers"}),
                Status::BAD_REQUEST,
            );
        };
        match generated::solve(&nums) {
            Some(total) => self.ctx.render_json(&json!({"result":total})),
            None => self.ctx.render_json_status(
                &json!({"error":"The total exceeds the signed 32-bit range"}),
                Status::BAD_REQUEST,
            ),
        }
    }
}

fn application() -> Application {
    let mut app = Application::new("Ruby service");
    routes::draw(&mut app);
    app
}

#[tokio::main]
async fn main() -> Result<()> {
    let port = std::env::var("IRON_RUBY_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(8791);
    application().run(&format!("127.0.0.1:{port}")).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron::Request;

    #[tokio::test]
    async fn generated_resource_checks_parent_before_entering_middleware() {
        let app = application();
        let response = app
            .call(Request::get("/orders/42/items?nums=%5B2,-3,5%5D"))
            .await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(
            response.headers.get("x-iron-pipeline"),
            Some("validate_parent/trace/index/trace")
        );
        assert_eq!(response.body_string(), r#"{"result":7}"#);
        let bad = app
            .call(Request::get("/orders/bad/items?nums=%5B2%5D"))
            .await;
        assert_eq!(bad.status, Status::BAD_REQUEST);
        assert_eq!(bad.headers.get("x-iron-pipeline"), None);
    }

    #[tokio::test]
    async fn checks_real_iron_route() {
        let app = application();
        for (query, expected) in [("%5B2,-3,5%5D", 7), ("%5B%5D", 0)] {
            let res = app.call(Request::get(format!("/total?nums={query}"))).await;
            assert_eq!(res.status, Status::OK);
            assert_eq!(res.body_string(), json!({"result":expected}).to_string());
        }
        for query in ["invalid", "%5B2147483647,1%5D", "%5B1.2%5D"] {
            let res = app.call(Request::get(format!("/total?nums={query}"))).await;
            assert_eq!(res.status, Status::BAD_REQUEST);
        }
    }
}
