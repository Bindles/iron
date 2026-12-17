//! Tenant-scoped authorization for the SaaS proof app.
//!
//! The app uses `iron_policy::Policy` directly: every project action passes
//! through `authorize`, and list queries pass through `Policy::scope`. A policy
//! is built from the request's actor and tenant, so a mismatched tenant is
//! never authorized even if a row was loaded by mistake.

use iron_policy::{Action, Policy};
use serde::{Deserialize, Serialize};

/// The two roles the proof app recognizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Administrators can read and change every project in their tenant.
    Admin,
    /// Members can read and create projects, and change only their own.
    Member,
}

impl Role {
    /// Parse the `x-role` header value.
    ///
    /// # Examples
    ///
    /// ```
    /// use saas::policy::Role;
    ///
    /// assert_eq!(Role::parse("admin"), Some(Role::Admin));
    /// assert_eq!(Role::parse("member"), Some(Role::Member));
    /// assert_eq!(Role::parse("owner"), None);
    /// ```
    pub fn parse(value: &str) -> Option<Role> {
        match value.trim().to_ascii_lowercase().as_str() {
            "admin" => Some(Role::Admin),
            "member" => Some(Role::Member),
            _ => None,
        }
    }

    /// The lowercase label used in JSON and request headers.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Member => "member",
        }
    }
}

/// The caller identity for one request.
///
/// The proof app does not install the auth battery; an upstream gateway sends
/// these two headers. A real deployment replaces this with the authenticated
/// user from `iron::auth` and keeps the same policy type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    /// Stable actor id, from `x-user`.
    pub id: String,
    /// Role, from `x-role`.
    pub role: Role,
    /// Active tenant resolved from the request host.
    pub tenant: String,
}

/// A tenant-owned project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Server-assigned numeric id, unique across tenants.
    pub id: i64,
    /// Owning tenant id.
    pub tenant: String,
    /// Display name.
    pub name: String,
    /// Actor id that created the project.
    pub owner: String,
    /// Job-driven status: `provisioning` when created.
    pub status: String,
}

/// The project policy for one actor in one tenant.
///
/// Rules:
/// * every action requires the project's tenant to equal the actor's tenant;
/// * an admin may perform every action;
/// * a member may list, view and create projects in their tenant, and may
///   update a project they own; a member cannot destroy any project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPolicy {
    actor_id: String,
    role: Role,
    tenant: String,
}

impl ProjectPolicy {
    /// Build the policy for `actor`.
    pub fn new(actor: &Actor) -> ProjectPolicy {
        ProjectPolicy {
            actor_id: actor.id.clone(),
            role: actor.role,
            tenant: actor.tenant.clone(),
        }
    }

    /// Build a policy from explicit fields, for unit tests and job workers.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_policy::{Action, Policy};
    /// use saas::policy::{Project, ProjectPolicy, Role};
    ///
    /// let policy = ProjectPolicy::for_actor("ada", Role::Member, "acme");
    /// let own = Project {
    ///     id: 1,
    ///     tenant: "acme".into(),
    ///     name: "Apollo".into(),
    ///     owner: "ada".into(),
    ///     status: "provisioning".into(),
    /// };
    /// assert!(policy.authorize(Action::Update, &own));
    /// ```
    pub fn for_actor(
        actor_id: impl Into<String>,
        role: Role,
        tenant: impl Into<String>,
    ) -> ProjectPolicy {
        ProjectPolicy {
            actor_id: actor_id.into(),
            role,
            tenant: tenant.into(),
        }
    }

    /// The tenant this policy is bound to.
    pub fn tenant(&self) -> &str {
        &self.tenant
    }

    /// The actor this policy is bound to.
    pub fn actor_id(&self) -> &str {
        &self.actor_id
    }

    /// The role this policy is bound to.
    pub fn role(&self) -> Role {
        self.role
    }
}

impl Policy for ProjectPolicy {
    type Resource = Project;

    fn authorize(&self, action: Action, project: &Project) -> bool {
        if project.tenant != self.tenant {
            return false;
        }
        match self.role {
            Role::Admin => true,
            Role::Member => match action {
                Action::Index | Action::Show | Action::Create => true,
                Action::Update | Action::Edit => project.owner == self.actor_id,
                Action::Destroy | Action::New => false,
                Action::Custom(name) => name == "archive" && project.owner == self.actor_id,
            },
        }
    }

    fn scope(&self, resources: Vec<Project>) -> Vec<Project> {
        resources
            .into_iter()
            .filter(|project| project.tenant == self.tenant)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tenant: &str, owner: &str) -> Project {
        Project {
            id: 1,
            tenant: tenant.to_string(),
            name: "Apollo".to_string(),
            owner: owner.to_string(),
            status: "provisioning".to_string(),
        }
    }

    #[test]
    fn admin_can_do_every_action_in_the_tenant_only() {
        let policy = ProjectPolicy::for_actor("root", Role::Admin, "acme");
        let own = project("acme", "someone");
        for action in [
            Action::Index,
            Action::Show,
            Action::Create,
            Action::Update,
            Action::Destroy,
        ] {
            assert!(policy.authorize(action, &own), "{action:?}");
        }
        assert!(!policy.authorize(Action::Show, &project("globex", "someone")));
    }

    #[test]
    fn member_updates_own_projects_and_cannot_destroy() {
        let policy = ProjectPolicy::for_actor("ada", Role::Member, "acme");
        assert!(policy.authorize(Action::Create, &project("acme", "ada")));
        assert!(policy.authorize(Action::Update, &project("acme", "ada")));
        assert!(!policy.authorize(Action::Update, &project("acme", "grace")));
        assert!(!policy.authorize(Action::Destroy, &project("acme", "ada")));
        assert!(!policy.authorize(Action::Show, &project("globex", "ada")));
    }

    #[test]
    fn scope_keeps_only_the_policy_tenant() {
        let policy = ProjectPolicy::for_actor("ada", Role::Member, "acme");
        let kept = policy.scope(vec![
            project("acme", "ada"),
            project("globex", "ada"),
            project("acme", "grace"),
        ]);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|item| item.tenant == "acme"));
    }
}
