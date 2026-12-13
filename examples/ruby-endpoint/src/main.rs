//! Ruby is compiled before deployment. No interpreter or compiler on the request path.
mod generated;
use iron::prelude::*;

pub struct TotalController {
    ctx: Context,
}

#[iron::controller]
impl TotalController {
    async fn index(&mut self) -> Result<Response> {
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
    app.get::<TotalController>("/total", "index");
    app
}

#[tokio::main]
async fn main() -> Result<()> {
    application().run("127.0.0.1:8791").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron::Request;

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
