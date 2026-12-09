use iron_policy::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Post {
    owner_id: i64,
    published: bool,
}

struct PostPolicy {
    user_id: i64,
    admin: bool,
}

impl Policy for PostPolicy {
    type Resource = Post;

    fn authorize(&self, action: Action, post: &Post) -> bool {
        match action {
            Action::Index | Action::Show | Action::New | Action::Create => true,
            Action::Edit | Action::Update | Action::Destroy => {
                self.admin || post.owner_id == self.user_id
            }
            Action::Custom("publish") => self.admin || post.owner_id == self.user_id,
            Action::Custom(_) => false,
        }
    }

    fn scope(&self, posts: Vec<Post>) -> Vec<Post> {
        posts
            .into_iter()
            .filter(|post| self.admin || post.published || post.owner_id == self.user_id)
            .collect()
    }
}

fn posts() -> Vec<Post> {
    vec![
        Post {
            owner_id: 7,
            published: false,
        },
        Post {
            owner_id: 8,
            published: true,
        },
        Post {
            owner_id: 8,
            published: false,
        },
    ]
}

#[test]
fn owner_can_change_and_other_users_cannot() {
    let policy = PostPolicy {
        user_id: 7,
        admin: false,
    };
    assert!(authorize(&policy, Action::Update, &posts()[0]).is_ok());
    let denied = authorize(&policy, Action::Destroy, &posts()[1]).unwrap_err();
    assert_eq!(denied.action(), Action::Destroy);
}

#[test]
fn admin_can_change_anything() {
    let policy = PostPolicy {
        user_id: 1,
        admin: true,
    };
    for action in [
        Action::Edit,
        Action::Update,
        Action::Destroy,
        Action::Custom("publish"),
    ] {
        assert!(authorize(&policy, action, &posts()[2]).is_ok());
    }
}

#[test]
fn unknown_custom_actions_are_denied_by_default() {
    let policy = PostPolicy {
        user_id: 7,
        admin: false,
    };
    assert!(authorize(&policy, Action::Custom("archive"), &posts()[0]).is_err());
}

#[test]
fn scope_hides_unpublished_posts_from_other_users() {
    let policy = PostPolicy {
        user_id: 7,
        admin: false,
    };
    let visible = policy.scope(posts());
    assert_eq!(visible.len(), 2);
    assert_eq!(
        visible.iter().map(|post| post.owner_id).collect::<Vec<_>>(),
        vec![7, 8]
    );

    let admin = PostPolicy {
        user_id: 1,
        admin: true,
    };
    assert_eq!(admin.scope(posts()).len(), 3);
}

#[test]
fn default_scope_fails_closed() {
    struct ReadOnly;
    impl Policy for ReadOnly {
        type Resource = Post;
        fn authorize(&self, _: Action, _: &Post) -> bool {
            true
        }
    }
    assert!(ReadOnly.scope(posts()).is_empty());
}

#[test]
fn actions_round_trip_and_unknowns_do_not() {
    for action in [
        Action::Index,
        Action::Show,
        Action::New,
        Action::Create,
        Action::Edit,
        Action::Update,
        Action::Destroy,
    ] {
        assert_eq!(action.as_str().parse::<Action>(), Ok(action));
        assert_eq!(action.to_string(), action.as_str());
    }
    assert_eq!(Action::Custom("publish").as_str(), "publish");

    let error = "publish".parse::<Action>().unwrap_err();
    assert_eq!(error.action(), "publish");
    assert!(error.to_string().contains("publish"));
    assert_eq!("  update  ".parse::<Action>(), Ok(Action::Update));
}

#[test]
fn denial_converts_to_a_403() {
    let denied = Denied::new(Action::Update);
    assert_eq!(denied.to_string(), "not authorized to update");
    let error: iron::Error = denied.into();
    assert_eq!(error.status().code(), 403);
    assert_eq!(error.kind(), "forbidden");
}
