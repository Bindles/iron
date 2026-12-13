//! Iron helpers for exact money values.
//!
//! The `iron-money` core is value-only. This module is the host edge: it
//! parses a form or query value, exposes the JSON shape a client reads, and
//! maps the amount to the integer minor-unit column a database stores.

use iron_money::{Currency, Money};

use crate::{Context, Error, Result};

impl Context {
    /// Parse a form, query or path parameter as money.
    ///
    /// A missing value and a malformed value are both 422 errors. The currency
    /// is explicit because the request does not carry one.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::money::Currency;
    ///
    /// fn price(context: &Context) -> iron::Result<iron::money::Money> {
    ///     context.money_param("price", Currency::USD)
    /// }
    /// ```
    pub fn money_param(&self, name: &str, currency: Currency) -> Result<Money> {
        let value = self
            .params
            .get(name)
            .and_then(|value| value.as_str())
            .ok_or_else(|| Error::unprocessable(format!("missing money parameter `{name}`")))?;
        Money::from_decimal(value, currency)
            .map_err(|error| Error::unprocessable(error.to_string()))
    }
}

/// The JSON shape a client reads for one amount.
///
/// `minor` is exact and does not round. `display` is the same text as
/// [`iron_money::Money`]'s `Display` output.
///
/// ```
/// use iron::money::{Currency, Money};
///
/// let value = iron::host_money::money_json(Money::from_minor(1_234, Currency::USD));
/// assert_eq!(value["minor"], 1_234);
/// assert_eq!(value["currency"], "USD");
/// assert_eq!(value["display"], "12.34 USD");
/// ```
pub fn money_json(money: Money) -> serde_json::Value {
    serde_json::json!({
        "minor": money.minor(),
        "currency": money.currency().code(),
        "display": money.to_string(),
    })
}

/// The integer a database column stores for an amount.
///
/// Store the currency code beside the column; the minor units alone do not
/// say which currency they belong to.
///
/// ```
/// use iron::money::{Currency, Money};
///
/// let money = Money::from_decimal("12.34", Currency::USD).unwrap();
/// assert_eq!(iron::host_money::money_column(money), 1_234);
/// ```
pub const fn money_column(money: Money) -> i64 {
    money.minor()
}

/// Rebuild an amount from its stored minor units and currency.
///
/// ```
/// use iron::money::Currency;
///
/// let money = iron::host_money::money_from_column(1_234, Currency::USD);
/// assert_eq!(money.to_string(), "12.34 USD");
/// ```
pub const fn money_from_column(minor: i64, currency: Currency) -> Money {
    Money::from_minor(minor, currency)
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_money::{Currency, Money};

    use crate::config::Environment;
    use crate::http::Status;
    use crate::prelude::*;

    struct Invoice {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Invoice {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let price = self.ctx.money_param("price", Currency::USD)?;
            Ok(Response::json(&super::money_json(price))?)
        }
    }

    fn app() -> Application {
        let config = Config::new("money-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<Invoice>("/invoices", "create");
        app
    }

    #[tokio::test]
    async fn a_form_money_value_reaches_json_and_a_column() {
        let app = app();
        let response = app
            .call(Request::post("/invoices").form("price=12.34"))
            .await;
        assert_eq!(response.status, Status::OK);

        let body: serde_json::Value = serde_json::from_str(&response.body_string()).unwrap();
        assert_eq!(body["minor"], 1_234);
        assert_eq!(body["currency"], "USD");
        assert_eq!(body["display"], "12.34 USD");

        let invalid = app
            .call(Request::post("/invoices").form("price=12.345"))
            .await;
        assert_eq!(invalid.status, Status::UNPROCESSABLE_ENTITY);

        let money = Money::from_decimal("12.34", Currency::USD).unwrap();
        assert_eq!(super::money_column(money), 1_234);
        assert_eq!(super::money_from_column(1_234, Currency::USD), money);
    }
}
