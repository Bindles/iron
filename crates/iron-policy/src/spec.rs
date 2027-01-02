//! Executable specification views for [`crate`].
//!
//! These functions are total, panic-free and side-effect free. They give the
//! contract docs, unit tests and contract-mutation tests one plain vocabulary
//! for action names, decision mapping and denial attributes.

use crate::{Action, Denied};

/// The seven RESTful actions with their lowercase names, in Rails order.
pub const RESTFUL: [(&str, Action); 7] = [
    ("index", Action::Index),
    ("show", Action::Show),
    ("new", Action::New),
    ("create", Action::Create),
    ("edit", Action::Edit),
    ("update", Action::Update),
    ("destroy", Action::Destroy),
];

/// The HTTP status a [`Denied`] conversion must carry.
pub const DENIED_STATUS: u16 = 403;

/// The HTTP error kind a [`Denied`] conversion must carry.
pub const DENIED_KIND: &str = "forbidden";

/// The canonical lowercase name for `action`.
pub fn action_name(action: Action) -> &'static str {
    match action {
        Action::Index => "index",
        Action::Show => "show",
        Action::New => "new",
        Action::Create => "create",
        Action::Edit => "edit",
        Action::Update => "update",
        Action::Destroy => "destroy",
        Action::Custom(name) => name,
    }
}

/// Parse one of the seven RESTful action names, ignoring surrounding
/// whitespace.
///
/// A custom name is never parsed as a RESTful action. On failure the trimmed
/// input is returned unchanged.
pub fn parse_restful(text: &str) -> Result<Action, &str> {
    let trimmed = text.trim();
    RESTFUL
        .iter()
        .find(|(name, _)| *name == trimmed)
        .map(|(_, action)| *action)
        .ok_or(trimmed)
}

/// The reference result of an authorization decision.
///
/// An allow is `Ok(())`; a denial is `Err(action)` with the refused action
/// preserved.
pub fn authorize_result(allow: bool, action: Action) -> Result<(), Action> {
    if allow {
        Ok(())
    } else {
        Err(action)
    }
}

/// The visible denial message for `action`.
pub fn denied_message(action: Action) -> String {
    format!("not authorized to {}", action_name(action))
}

/// The visible denial message carried by `denied`.
pub fn denial_message(denied: &Denied) -> String {
    denied_message(denied.action())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{authorize, Policy};

    struct Allow;
    impl Policy for Allow {
        type Resource = ();
        fn authorize(&self, _: Action, _: &()) -> bool {
            true
        }
    }

    struct Deny;
    impl Policy for Deny {
        type Resource = ();
        fn authorize(&self, _: Action, _: &()) -> bool {
            false
        }
    }

    #[test]
    fn action_names_match_the_public_names() {
        for (name, action) in RESTFUL {
            assert_eq!(action_name(action), name);
            assert_eq!(action.as_str(), name);
        }
        let custom = Action::Custom("publish");
        assert_eq!(action_name(custom), "publish");
        assert_eq!(custom.as_str(), "publish");
    }

    #[test]
    fn parse_restful_accepts_exact_and_trimmed_names_only() {
        for (name, action) in RESTFUL {
            assert_eq!(parse_restful(name), Ok(action));
            assert_eq!(parse_restful(&format!("  {name}  ")), Ok(action));
            assert_eq!(format!(" {name} ").parse::<Action>(), Ok(action));
        }
        assert_eq!(parse_restful("publish"), Err("publish"));
        assert_eq!(parse_restful("  publish  "), Err("publish"));
        assert_eq!(parse_restful("UPDATE"), Err("UPDATE"));
        assert_eq!(parse_restful(""), Err(""));
        let error = "  publish  ".parse::<Action>().unwrap_err();
        assert_eq!(error.action(), "publish");
    }

    #[test]
    fn decision_mapping_matches_the_reference() {
        for (_, action) in RESTFUL
            .into_iter()
            .chain([("publish", Action::Custom("publish"))])
        {
            assert_eq!(authorize_result(true, action), Ok(()));
            assert_eq!(authorize_result(false, action), Err(action));
            assert_eq!(
                authorize(&Allow, action, &()).map_err(|denied| denied.action()),
                authorize_result(true, action)
            );
            assert_eq!(
                authorize(&Deny, action, &()).map_err(|denied| denied.action()),
                authorize_result(false, action)
            );
        }
    }

    #[test]
    fn denial_helpers_carry_the_action_and_message() {
        for (_, action) in RESTFUL
            .into_iter()
            .chain([("publish", Action::Custom("publish"))])
        {
            let denied = Denied::new(action);
            assert_eq!(denied.action(), action);
            assert_eq!(denied.to_string(), denied_message(action));
            assert_eq!(denial_message(&denied), denied_message(action));
            assert!(denied.to_string().contains(action_name(action)));
        }
    }
}
