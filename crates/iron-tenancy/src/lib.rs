//! Framework-neutral tenant identity and request-scoped tenant context.
//!
//! A tenant is a small, validated identifier plus a display name and an active
//! flag. The crate owns the identity rules, not storage or HTTP. A host can
//! back the [`TenantStore`] contract with a database, and resolve a tenant from
//! the request host or a path prefix.
//!
//! The context is explicit. A request, job or mail task receives a
//! [`TenantContext`] as a value. This crate has no thread-local state and no
//! global current tenant, so two concurrent requests cannot leak a tenant into
//! each other.
//!
//! ```rust
//! use iron_tenancy::{MemoryTenantStore, Tenant, TenantContext, TenantId, TenantResolver, TenantStore};
//!
//! let id = TenantId::new("Acme").unwrap();
//! assert_eq!(id.as_str(), "acme");
//!
//! let store = MemoryTenantStore::new();
//! store.insert(Tenant::new(id.clone(), "Acme Inc").unwrap()).unwrap();
//!
//! let resolver = TenantResolver::subdomain("example.com").unwrap();
//! let context = TenantContext::resolve(&store, &resolver, Some("acme.example.com"), "/").unwrap();
//! assert_eq!(context.id(), &id);
//! ```
//!
//! # Limits
//!
//! - The id is ASCII lowercase letters, digits and single hyphens. The maximum
//!   length is 63 bytes. A title in a non-Latin script does not become an id.
//! - The store is synchronous. A database adapter must make its own blocking
//!   or async bridge and timeout choice.
//! - The resolver understands one subdomain label and one path prefix. It does
//!   not use a public suffix list, wildcard DNS or custom-domain mapping.
//! - The in-memory store is per process. It is for tests and single-process
//!   tools, not a shared production registry.
//! - The active flag is checked when a [`TenantContext`] is built. A tenant
//!   disabled later does not revoke an already-built context.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// The maximum tenant-id length in bytes.
pub const MAX_TENANT_ID_LEN: usize = 63;
/// The maximum display-name length in bytes.
pub const MAX_TENANT_NAME_LEN: usize = 200;

/// A tenant identity error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The id was empty after trimming.
    EmptyTenantId,
    /// The id was longer than [`MAX_TENANT_ID_LEN`].
    TenantIdTooLong {
        /// The allowed maximum.
        max: usize,
    },
    /// The id had a character outside lowercase ASCII letters, digits and `-`.
    InvalidTenantIdCharacter(char),
    /// The id started or ended with a hyphen.
    TenantIdBoundaryHyphen,
    /// The id had two hyphens in a row.
    TenantIdDoubleHyphen,
    /// The display name was empty after trimming.
    EmptyTenantName,
    /// The display name was longer than [`MAX_TENANT_NAME_LEN`].
    TenantNameTooLong {
        /// The allowed maximum.
        max: usize,
    },
    /// No tenant was resolved and a context was required.
    MissingTenant,
    /// The store knows no tenant with this id.
    UnknownTenant(String),
    /// The tenant exists but is disabled.
    DisabledTenant(String),
    /// The store already holds a tenant with this id.
    DuplicateTenant(String),
    /// The in-memory store lock was poisoned.
    StoreUnavailable,
    /// A base domain was empty or malformed.
    InvalidBaseDomain,
    /// A path prefix was empty or malformed.
    InvalidPathPrefix,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyTenantId => formatter.write_str("a tenant id is required"),
            Error::TenantIdTooLong { max } => {
                write!(formatter, "a tenant id must be at most {max} bytes")
            }
            Error::InvalidTenantIdCharacter(character) => write!(
                formatter,
                "a tenant id cannot contain {character:?}; use lowercase letters, digits or a single hyphen"
            ),
            Error::TenantIdBoundaryHyphen => {
                formatter.write_str("a tenant id cannot start or end with a hyphen")
            }
            Error::TenantIdDoubleHyphen => {
                formatter.write_str("a tenant id cannot contain two hyphens in a row")
            }
            Error::EmptyTenantName => formatter.write_str("a tenant display name is required"),
            Error::TenantNameTooLong { max } => {
                write!(formatter, "a tenant display name must be at most {max} bytes")
            }
            Error::MissingTenant => formatter.write_str("a tenant is required"),
            Error::UnknownTenant(id) => write!(formatter, "tenant `{id}` does not exist"),
            Error::DisabledTenant(id) => write!(formatter, "tenant `{id}` is disabled"),
            Error::DuplicateTenant(id) => write!(formatter, "tenant `{id}` already exists"),
            Error::StoreUnavailable => formatter.write_str("the tenant store is unavailable"),
            Error::InvalidBaseDomain => formatter.write_str("a base domain is required"),
            Error::InvalidPathPrefix => formatter.write_str("a path prefix is required"),
        }
    }
}

impl std::error::Error for Error {}

/// A normalized tenant identifier.
///
/// Construction trims whitespace, folds ASCII letters to lowercase and checks
/// the id against the single-hyphen rule. A deserialized value goes through the
/// same check, so code that receives a `TenantId` can trust its text.
///
/// ```rust
/// use iron_tenancy::TenantId;
///
/// assert_eq!(TenantId::new("  ACME-Shop ").unwrap().as_str(), "acme-shop");
/// assert!(TenantId::new("acme_shop").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TenantId(String);

impl TenantId {
    /// Build a tenant id from untrusted text.
    ///
    /// The input is trimmed and ASCII-lowercased. It must have 1 to 63 bytes,
    /// only lowercase letters, digits and `-`, and no leading, trailing or
    /// doubled hyphen.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] that names the failed rule.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{Error, TenantId};
    ///
    /// assert_eq!(TenantId::new("team-42").unwrap().as_str(), "team-42");
    /// assert_eq!(TenantId::new("!!!"), Err(Error::InvalidTenantIdCharacter('!')));
    /// ```
    pub fn new(input: &str) -> Result<TenantId, Error> {
        let normalized = input.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Err(Error::EmptyTenantId);
        }
        if normalized.len() > MAX_TENANT_ID_LEN {
            return Err(Error::TenantIdTooLong {
                max: MAX_TENANT_ID_LEN,
            });
        }
        if normalized.starts_with('-') || normalized.ends_with('-') {
            return Err(Error::TenantIdBoundaryHyphen);
        }
        let mut previous_hyphen = false;
        for character in normalized.chars() {
            if character == '-' {
                if previous_hyphen {
                    return Err(Error::TenantIdDoubleHyphen);
                }
                previous_hyphen = true;
            } else if character.is_ascii_lowercase() || character.is_ascii_digit() {
                previous_hyphen = false;
            } else {
                return Err(Error::InvalidTenantIdCharacter(character));
            }
        }
        Ok(TenantId(normalized))
    }

    /// The normalized id.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantId::new("acme").unwrap().as_str(), "acme");
    /// ```
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Move the normalized text out of the id.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantId::new("acme").unwrap().into_string(), "acme");
    /// ```
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for TenantId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for TenantId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for TenantId {
    type Err = Error;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        TenantId::new(input)
    }
}

impl TryFrom<String> for TenantId {
    type Error = Error;

    fn try_from(input: String) -> Result<Self, Self::Error> {
        TenantId::new(&input)
    }
}

impl From<TenantId> for String {
    fn from(id: TenantId) -> Self {
        id.0
    }
}

/// A tenant record.
///
/// The display name is trimmed at construction. The active flag is a policy
/// input, not a replacement for a tenant-store deletion.
///
/// ```rust
/// use iron_tenancy::{Tenant, TenantId};
///
/// let tenant = Tenant::new(TenantId::new("acme").unwrap(), "Acme Inc").unwrap();
/// assert!(tenant.is_active());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "TenantRecord", into = "TenantRecord")]
pub struct Tenant {
    id: TenantId,
    name: String,
    active: bool,
}

impl Tenant {
    /// Build an active tenant from an id and a display name.
    ///
    /// The name is trimmed and must have 1 to 200 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyTenantName`] or [`Error::TenantNameTooLong`] when
    /// the name is not acceptable.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{Tenant, TenantId};
    ///
    /// let tenant = Tenant::new(TenantId::new("acme").unwrap(), "  Acme Inc  ").unwrap();
    /// assert_eq!(tenant.name(), "Acme Inc");
    /// ```
    pub fn new(id: TenantId, name: impl Into<String>) -> Result<Tenant, Error> {
        let name = name.into().trim().to_string();
        if name.is_empty() {
            return Err(Error::EmptyTenantName);
        }
        if name.len() > MAX_TENANT_NAME_LEN {
            return Err(Error::TenantNameTooLong {
                max: MAX_TENANT_NAME_LEN,
            });
        }
        Ok(Tenant {
            id,
            name,
            active: true,
        })
    }

    /// Set the active flag and return the record.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{Tenant, TenantId};
    ///
    /// let tenant = Tenant::new(TenantId::new("acme").unwrap(), "Acme")
    ///     .unwrap()
    ///     .with_active(false);
    /// assert!(!tenant.is_active());
    /// ```
    pub fn with_active(mut self, active: bool) -> Tenant {
        self.active = active;
        self
    }

    /// The tenant id.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap().id().as_str(), "acme");
    /// ```
    pub fn id(&self) -> &TenantId {
        &self.id
    }

    /// The display name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap().name(), "Acme");
    /// ```
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the tenant may build a context.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert!(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap().is_active());
    /// ```
    pub fn is_active(&self) -> bool {
        self.active
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TenantRecord {
    id: TenantId,
    name: String,
    active: bool,
}

impl TryFrom<TenantRecord> for Tenant {
    type Error = Error;

    fn try_from(record: TenantRecord) -> Result<Self, Self::Error> {
        let tenant = Tenant::new(record.id, record.name)?;
        Ok(tenant.with_active(record.active))
    }
}

impl From<Tenant> for TenantRecord {
    fn from(tenant: Tenant) -> Self {
        TenantRecord {
            id: tenant.id,
            name: tenant.name,
            active: tenant.active,
        }
    }
}

/// A tenant registry.
///
/// A database adapter implements this trait with its own error mapping. The
/// trait is object-safe, so a host can store `Arc<dyn TenantStore>`.
///
/// ```rust
/// use iron_tenancy::{MemoryTenantStore, Tenant, TenantId, TenantStore};
///
/// let store = MemoryTenantStore::new();
/// store.insert(Tenant::new(TenantId::new("acme").unwrap(), "Acme").unwrap()).unwrap();
/// assert!(store.get(&TenantId::new("acme").unwrap()).unwrap().is_some());
/// ```
pub trait TenantStore: Send + Sync + fmt::Debug {
    /// Read one tenant by id.
    ///
    /// # Errors
    ///
    /// The adapter returns its own error as an [`Error`].
    fn get(&self, id: &TenantId) -> Result<Option<Tenant>, Error>;

    /// Add a tenant. A duplicate id is an error, not an overwrite.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DuplicateTenant`] for a duplicate, or a store error.
    fn insert(&self, tenant: Tenant) -> Result<(), Error>;

    /// Remove a tenant and report whether one was present.
    ///
    /// # Errors
    ///
    /// The adapter returns its own error as an [`Error`].
    fn remove(&self, id: &TenantId) -> Result<bool, Error>;

    /// Every tenant, in stable id order.
    ///
    /// # Errors
    ///
    /// The adapter returns its own error as an [`Error`].
    fn list(&self) -> Result<Vec<Tenant>, Error>;

    /// Whether the store holds this id.
    ///
    /// # Errors
    ///
    /// The adapter returns its own error as an [`Error`].
    fn contains(&self, id: &TenantId) -> Result<bool, Error> {
        self.get(id).map(|tenant| tenant.is_some())
    }
}

/// A per-process tenant store for tests and single-process tools.
///
/// Clones share the same registry. The lock is held only for the duration of
/// one map operation.
#[derive(Debug, Clone, Default)]
pub struct MemoryTenantStore {
    tenants: Arc<Mutex<HashMap<TenantId, Tenant>>>,
}

impl MemoryTenantStore {
    /// Build an empty store.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{MemoryTenantStore, TenantStore};
    ///
    /// let store = MemoryTenantStore::new();
    /// assert!(store.list().unwrap().is_empty());
    /// ```
    pub fn new() -> MemoryTenantStore {
        MemoryTenantStore::default()
    }

    /// Build a store from existing tenants.
    ///
    /// # Errors
    ///
    /// Returns the first duplicate or invalid record error.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{MemoryTenantStore, Tenant, TenantId, TenantStore};
    ///
    /// let tenant = Tenant::new(TenantId::new("acme").unwrap(), "Acme").unwrap();
    /// let store = MemoryTenantStore::with_tenants([tenant]).unwrap();
    /// assert_eq!(store.list().unwrap().len(), 1);
    /// ```
    pub fn with_tenants(tenants: impl IntoIterator<Item = Tenant>) -> Result<Self, Error> {
        let store = MemoryTenantStore::new();
        for tenant in tenants {
            store.insert(tenant)?;
        }
        Ok(store)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<TenantId, Tenant>>, Error> {
        self.tenants.lock().map_err(|_| Error::StoreUnavailable)
    }
}

impl TenantStore for MemoryTenantStore {
    fn get(&self, id: &TenantId) -> Result<Option<Tenant>, Error> {
        Ok(self.lock()?.get(id).cloned())
    }

    fn insert(&self, tenant: Tenant) -> Result<(), Error> {
        let mut tenants = self.lock()?;
        if tenants.contains_key(tenant.id()) {
            return Err(Error::DuplicateTenant(tenant.id().to_string()));
        }
        tenants.insert(tenant.id().clone(), tenant);
        Ok(())
    }

    fn remove(&self, id: &TenantId) -> Result<bool, Error> {
        Ok(self.lock()?.remove(id).is_some())
    }

    fn list(&self) -> Result<Vec<Tenant>, Error> {
        let mut tenants: Vec<Tenant> = self.lock()?.values().cloned().collect();
        tenants.sort_by(|left, right| left.id().cmp(right.id()));
        Ok(tenants)
    }
}

/// A request-scoped tenant value.
///
/// The context is explicit and cheap to clone. Pass it to a controller, a job
/// or a mail task as data. Do not add a global current tenant; that would make
/// two concurrent requests share one identity.
///
/// ```rust
/// use iron_tenancy::{MemoryTenantStore, Tenant, TenantContext, TenantId, TenantStore};
///
/// let id = TenantId::new("acme").unwrap();
/// let store = MemoryTenantStore::new();
/// store.insert(Tenant::new(id.clone(), "Acme").unwrap()).unwrap();
/// let context = TenantContext::require(&store, &id).unwrap();
/// assert_eq!(context.id(), &id);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantContext {
    tenant: Tenant,
}

impl TenantContext {
    /// Build a context from an active tenant.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DisabledTenant`] for an inactive tenant.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{Tenant, TenantContext, TenantId};
    ///
    /// let tenant = Tenant::new(TenantId::new("acme").unwrap(), "Acme").unwrap();
    /// assert_eq!(TenantContext::new(tenant).unwrap().id().as_str(), "acme");
    /// ```
    pub fn new(tenant: Tenant) -> Result<TenantContext, Error> {
        if !tenant.is_active() {
            return Err(Error::DisabledTenant(tenant.id().to_string()));
        }
        Ok(TenantContext { tenant })
    }

    /// Read a tenant from a store and build its context.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownTenant`] or [`Error::DisabledTenant`] when the
    /// tenant cannot be used.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{MemoryTenantStore, Tenant, TenantContext, TenantId, TenantStore};
    ///
    /// let id = TenantId::new("acme").unwrap();
    /// let store = MemoryTenantStore::with_tenants([
    ///     Tenant::new(id.clone(), "Acme").unwrap(),
    /// ]).unwrap();
    /// assert!(TenantContext::require(&store, &id).is_ok());
    /// ```
    pub fn require(store: &dyn TenantStore, id: &TenantId) -> Result<TenantContext, Error> {
        let tenant = store
            .get(id)?
            .ok_or_else(|| Error::UnknownTenant(id.to_string()))?;
        TenantContext::new(tenant)
    }

    /// Resolve a host or path and build the context.
    ///
    /// This is the fail-closed request helper: no tenant is
    /// [`Error::MissingTenant`], not an empty or default tenant.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when resolution fails, the tenant is missing or the
    /// tenant is disabled.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_tenancy::{MemoryTenantStore, Tenant, TenantContext, TenantId, TenantResolver, TenantStore};
    ///
    /// let id = TenantId::new("acme").unwrap();
    /// let store = MemoryTenantStore::with_tenants([
    ///     Tenant::new(id.clone(), "Acme").unwrap(),
    /// ]).unwrap();
    /// let resolver = TenantResolver::subdomain("example.com").unwrap();
    /// let context = TenantContext::resolve(
    ///     &store,
    ///     &resolver,
    ///     Some("acme.example.com"),
    ///     "/",
    /// ).unwrap();
    /// assert_eq!(context.id(), &id);
    /// ```
    pub fn resolve(
        store: &dyn TenantStore,
        resolver: &TenantResolver,
        host: Option<&str>,
        path: &str,
    ) -> Result<TenantContext, Error> {
        let id = resolver.resolve(host, path)?.ok_or(Error::MissingTenant)?;
        TenantContext::require(store, &id)
    }

    /// The tenant id.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantContext::new(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap()).unwrap().id().as_str(), "acme");
    /// ```
    pub fn id(&self) -> &TenantId {
        self.tenant.id()
    }

    /// The tenant record.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantContext::new(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap()).unwrap().tenant().name(), "Acme");
    /// ```
    pub fn tenant(&self) -> &Tenant {
        &self.tenant
    }

    /// Move the tenant record out of the context.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let context = iron_tenancy::TenantContext::new(iron_tenancy::Tenant::new(iron_tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap()).unwrap();
    /// assert_eq!(context.into_tenant().name(), "Acme");
    /// ```
    pub fn into_tenant(self) -> Tenant {
        self.tenant
    }
}

/// Resolve a tenant from one host label or one path prefix.
///
/// A subdomain resolver uses the label immediately before the base domain:
/// `acme.example.com` becomes `acme`. A path resolver uses the segment after
/// its prefix: `/t/acme/posts` becomes `acme`. The resolver returns `None` when
/// there is no tenant to resolve; [`TenantContext::resolve`] turns that into a
/// fail-closed missing-tenant error.
///
/// ```rust
/// use iron_tenancy::TenantResolver;
///
/// let by_host = TenantResolver::subdomain("example.com").unwrap();
/// assert_eq!(by_host.resolve_host("acme.example.com").unwrap().unwrap().as_str(), "acme");
///
/// let by_path = TenantResolver::path("t").unwrap();
/// assert_eq!(by_path.resolve_path("/t/acme/posts").unwrap().unwrap().as_str(), "acme");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TenantResolver {
    base_domain: Option<String>,
    path_prefix: Option<String>,
}

impl TenantResolver {
    /// Build a resolver with no sources. It always returns `None`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert!(iron_tenancy::TenantResolver::new().resolve(None, "/").unwrap().is_none());
    /// ```
    pub fn new() -> TenantResolver {
        TenantResolver::default()
    }

    /// Build a resolver for one-label subdomains of a base domain.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidBaseDomain`] for an empty or malformed domain.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert!(iron_tenancy::TenantResolver::subdomain("example.com").is_ok());
    /// assert!(iron_tenancy::TenantResolver::subdomain(" ").is_err());
    /// ```
    pub fn subdomain(base_domain: impl Into<String>) -> Result<TenantResolver, Error> {
        Ok(TenantResolver {
            base_domain: Some(normalize_domain(&base_domain.into())?),
            path_prefix: None,
        })
    }

    /// Build a resolver for a path prefix such as `t` in `/t/acme`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidPathPrefix`] for an empty or malformed prefix.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert!(iron_tenancy::TenantResolver::path("t").is_ok());
    /// assert!(iron_tenancy::TenantResolver::path(" ").is_err());
    /// ```
    pub fn path(prefix: impl Into<String>) -> Result<TenantResolver, Error> {
        Ok(TenantResolver {
            base_domain: None,
            path_prefix: Some(normalize_prefix(&prefix.into())?),
        })
    }

    /// Add a path prefix to this resolver.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidPathPrefix`] for an empty or malformed prefix.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let resolver = iron_tenancy::TenantResolver::subdomain("example.com")
    ///     .unwrap()
    ///     .with_path_prefix("t")
    ///     .unwrap();
    /// assert!(resolver.resolve(None, "/t/acme").unwrap().is_some());
    /// ```
    pub fn with_path_prefix(mut self, prefix: impl Into<String>) -> Result<Self, Error> {
        self.path_prefix = Some(normalize_prefix(&prefix.into())?);
        Ok(self)
    }

    /// Add a base domain to this resolver.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidBaseDomain`] for an empty or malformed domain.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let resolver = iron_tenancy::TenantResolver::path("t")
    ///     .unwrap()
    ///     .with_subdomain("example.com")
    ///     .unwrap();
    /// assert!(resolver.resolve(Some("acme.example.com"), "/").unwrap().is_some());
    /// ```
    pub fn with_subdomain(mut self, base_domain: impl Into<String>) -> Result<Self, Error> {
        self.base_domain = Some(normalize_domain(&base_domain.into())?);
        Ok(self)
    }

    /// The configured base domain.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantResolver::subdomain("example.com").unwrap().base_domain(), Some("example.com"));
    /// ```
    pub fn base_domain(&self) -> Option<&str> {
        self.base_domain.as_deref()
    }

    /// The configured path prefix.
    ///
    /// # Examples
    ///
    /// ```rust
    /// assert_eq!(iron_tenancy::TenantResolver::path("t").unwrap().path_prefix(), Some("t"));
    /// ```
    pub fn path_prefix(&self) -> Option<&str> {
        self.path_prefix.as_deref()
    }

    /// Resolve a tenant from the host first, then from the path.
    ///
    /// A matching subdomain wins. The path is used when the host has no tenant
    /// label. A missing source returns `None`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidTenantIdCharacter`] and the other id errors when
    /// the selected label is not a valid tenant id.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let resolver = iron_tenancy::TenantResolver::subdomain("example.com")
    ///     .unwrap()
    ///     .with_path_prefix("t")
    ///     .unwrap();
    /// assert_eq!(resolver.resolve(Some("acme.example.com"), "/t/other").unwrap().unwrap().as_str(), "acme");
    /// assert_eq!(resolver.resolve(Some("example.com"), "/t/other").unwrap().unwrap().as_str(), "other");
    /// ```
    pub fn resolve(&self, host: Option<&str>, path: &str) -> Result<Option<TenantId>, Error> {
        if let Some(host) = host {
            if let Some(id) = self.resolve_host(host)? {
                return Ok(Some(id));
            }
        }
        self.resolve_path(path)
    }

    /// Resolve the tenant label from a host name and configured base domain.
    ///
    /// `None` means the host is the base domain or is outside it. An invalid
    /// label is an error, not a default tenant.
    ///
    /// # Errors
    ///
    /// Returns the id validation error for a non-empty label.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let resolver = iron_tenancy::TenantResolver::subdomain("example.com").unwrap();
    /// assert!(resolver.resolve_host("example.com").unwrap().is_none());
    /// assert!(resolver.resolve_host("acme.example.net").unwrap().is_none());
    /// ```
    pub fn resolve_host(&self, host: &str) -> Result<Option<TenantId>, Error> {
        let Some(base_domain) = self.base_domain.as_deref() else {
            return Ok(None);
        };
        let Some(host) = strip_port(host) else {
            return Ok(None);
        };
        if host.eq_ignore_ascii_case(base_domain) {
            return Ok(None);
        }
        let Some(dot) = host.len().checked_sub(base_domain.len() + 1) else {
            return Ok(None);
        };
        if dot == 0
            || host.as_bytes()[dot] != b'.'
            || !host[dot + 1..].eq_ignore_ascii_case(base_domain)
        {
            return Ok(None);
        }
        let label = &host[..dot];
        if label.contains('.') {
            return Ok(None);
        }
        TenantId::new(label).map(Some)
    }

    /// Resolve the tenant segment after a configured path prefix.
    ///
    /// `None` means the path does not start with the prefix, or has no segment
    /// after it.
    ///
    /// # Errors
    ///
    /// Returns the id validation error for a segment after the prefix.
    ///
    /// # Examples
    ///
    /// ```rust
    /// let resolver = iron_tenancy::TenantResolver::path("t").unwrap();
    /// assert!(resolver.resolve_path("/t").unwrap().is_none());
    /// assert!(resolver.resolve_path("/other/acme").unwrap().is_none());
    /// ```
    pub fn resolve_path(&self, path: &str) -> Result<Option<TenantId>, Error> {
        let Some(prefix) = self.path_prefix.as_deref() else {
            return Ok(None);
        };
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let mut segments = path.split('/').filter(|segment| !segment.is_empty());
        if segments.next() != Some(prefix) {
            return Ok(None);
        }
        let Some(label) = segments.next() else {
            return Ok(None);
        };
        TenantId::new(label).map(Some)
    }
}

fn normalize_domain(input: &str) -> Result<String, Error> {
    let domain = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || domain.contains('/')
        || domain.contains(':')
        || domain.contains('@')
        || domain.contains(' ')
    {
        return Err(Error::InvalidBaseDomain);
    }
    for label in domain.split('.') {
        if label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Error::InvalidBaseDomain);
        }
    }
    Ok(domain)
}

fn normalize_prefix(input: &str) -> Result<String, Error> {
    let prefix = input.trim().trim_matches('/').to_ascii_lowercase();
    if prefix.is_empty()
        || prefix.len() > MAX_TENANT_ID_LEN
        || prefix.contains('/')
        || !prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::InvalidPathPrefix);
    }
    Ok(prefix)
}

/// Strip a numeric port and a trailing dot from a host.
fn strip_port(host: &str) -> Option<&str> {
    let host = host.trim();
    if host.is_empty() || host.starts_with('[') {
        return None;
    }
    let host = match host.rsplit_once(':') {
        Some((name, port))
            if !name.is_empty()
                && !port.is_empty()
                && port.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            name
        }
        _ => host,
    };
    let host = host.trim_end_matches('.');
    if host.is_empty() {
        return None;
    }
    Some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> TenantId {
        TenantId::new(value).unwrap()
    }

    fn tenant(value: &str) -> Tenant {
        Tenant::new(id(value), format!("{value} Inc")).unwrap()
    }

    #[test]
    fn ids_are_normalized_and_validated() {
        assert_eq!(TenantId::new("  ACME-42 ").unwrap().as_str(), "acme-42");
        assert_eq!(TenantId::new("team").unwrap(), id("team"));
        assert_eq!(
            TenantId::new("!!!"),
            Err(Error::InvalidTenantIdCharacter('!'))
        );
        assert_eq!(TenantId::new("-acme"), Err(Error::TenantIdBoundaryHyphen));
        assert_eq!(TenantId::new("acme-"), Err(Error::TenantIdBoundaryHyphen));
        assert_eq!(
            TenantId::new("acme--shop"),
            Err(Error::TenantIdDoubleHyphen)
        );
        assert_eq!(TenantId::new("   "), Err(Error::EmptyTenantId));
        assert_eq!(
            TenantId::new("acme_shop"),
            Err(Error::InvalidTenantIdCharacter('_'))
        );
        assert_eq!(
            TenantId::new("café"),
            Err(Error::InvalidTenantIdCharacter('é'))
        );
        assert_eq!(
            TenantId::new(&"a".repeat(MAX_TENANT_ID_LEN + 1)),
            Err(Error::TenantIdTooLong {
                max: MAX_TENANT_ID_LEN
            })
        );
    }

    #[test]
    fn ids_round_trip_through_serde_and_reject_bad_input() {
        let value = id("acme");
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(json, "\"acme\"");
        assert_eq!(serde_json::from_str::<TenantId>("\"ACME\"").unwrap(), value);
        assert!(serde_json::from_str::<TenantId>("\"acme_shop\"").is_err());
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        let value = Tenant::new(id("acme"), "  Acme Inc  ").unwrap();
        assert_eq!(value.name(), "Acme Inc");
        assert_eq!(Tenant::new(id("acme"), "   "), Err(Error::EmptyTenantName));
        assert_eq!(
            Tenant::new(id("acme"), "a".repeat(MAX_TENANT_NAME_LEN + 1)),
            Err(Error::TenantNameTooLong {
                max: MAX_TENANT_NAME_LEN
            })
        );
    }

    #[test]
    fn tenant_serde_uses_the_validating_constructor() {
        let value = tenant("acme");
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(serde_json::from_str::<Tenant>(&json).unwrap(), value);
        assert!(
            serde_json::from_str::<Tenant>(r#"{"id":"acme","name":"   ","active":true}"#).is_err()
        );
    }

    #[test]
    fn memory_store_is_ordered_and_rejects_duplicates() {
        let store = MemoryTenantStore::new();
        store.insert(tenant("zeta")).unwrap();
        store.insert(tenant("acme")).unwrap();
        assert_eq!(
            store
                .list()
                .unwrap()
                .iter()
                .map(|row| row.id().as_str())
                .collect::<Vec<_>>(),
            vec!["acme", "zeta"]
        );
        assert_eq!(
            store.insert(tenant("acme")),
            Err(Error::DuplicateTenant("acme".to_string()))
        );
        assert!(store.remove(&id("acme")).unwrap());
        assert!(!store.remove(&id("acme")).unwrap());
        assert!(store.get(&id("acme")).unwrap().is_none());
        assert!(store.contains(&id("zeta")).unwrap());
    }

    #[test]
    fn memory_store_clones_share_one_registry() {
        let store = MemoryTenantStore::new();
        let clone = store.clone();
        clone.insert(tenant("acme")).unwrap();
        assert!(store.get(&id("acme")).unwrap().is_some());
    }

    #[test]
    fn context_requires_an_active_known_tenant() {
        let store = MemoryTenantStore::with_tenants([tenant("acme")]).unwrap();
        let context = TenantContext::require(&store, &id("acme")).unwrap();
        assert_eq!(context.tenant().name(), "acme Inc");
        assert_eq!(
            TenantContext::require(&store, &id("missing")),
            Err(Error::UnknownTenant("missing".to_string()))
        );

        let disabled = Tenant::new(id("closed"), "Closed")
            .unwrap()
            .with_active(false);
        store.insert(disabled).unwrap();
        assert_eq!(
            TenantContext::require(&store, &id("closed")),
            Err(Error::DisabledTenant("closed".to_string()))
        );
        assert_eq!(
            TenantContext::new(
                Tenant::new(id("closed"), "Closed")
                    .unwrap()
                    .with_active(false)
            ),
            Err(Error::DisabledTenant("closed".to_string()))
        );
    }

    #[test]
    fn resolver_reads_one_subdomain_label() {
        let resolver = TenantResolver::subdomain("Example.COM.").unwrap();
        assert_eq!(resolver.base_domain(), Some("example.com"));
        assert_eq!(
            resolver.resolve_host("ACME.example.com").unwrap().unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver
                .resolve_host("acme.example.com:8443")
                .unwrap()
                .unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver.resolve_host("acme.example.com.").unwrap().unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver.resolve_host("ACME.EXAMPLE.COM.").unwrap().unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver
                .resolve_host("ACME.EXAMPLE.COM:8443")
                .unwrap()
                .unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver
                .resolve_host("ACME.EXAMPLE.COM.:8443")
                .unwrap()
                .unwrap(),
            id("acme")
        );
        assert!(resolver.resolve_host("example.com").unwrap().is_none());
        assert!(resolver.resolve_host(".example.com").unwrap().is_none());
        assert!(resolver
            .resolve_host("example.com.evil.test")
            .unwrap()
            .is_none());
        assert!(resolver.resolve_host("a.b.example.com").unwrap().is_none());
        assert!(resolver.resolve_host("acme.example.net").unwrap().is_none());
        assert!(resolver.resolve_host("[::1]:8080").unwrap().is_none());
        assert_eq!(
            resolver.resolve_host("bad_id.example.com"),
            Err(Error::InvalidTenantIdCharacter('_'))
        );
    }

    #[test]
    fn resolver_reads_one_path_segment() {
        let resolver = TenantResolver::path("/T/").unwrap();
        assert_eq!(resolver.path_prefix(), Some("t"));
        assert_eq!(
            resolver.resolve_path("/t/ACME/posts?x=1").unwrap().unwrap(),
            id("acme")
        );
        assert!(resolver.resolve_path("/t").unwrap().is_none());
        assert!(resolver.resolve_path("/t/").unwrap().is_none());
        assert!(resolver.resolve_path("/other/acme").unwrap().is_none());
        assert_eq!(
            resolver.resolve_path("/t/bad_id"),
            Err(Error::InvalidTenantIdCharacter('_'))
        );
    }

    #[test]
    fn host_wins_over_path_and_missing_tenant_fails_closed() {
        let resolver = TenantResolver::subdomain("example.com")
            .unwrap()
            .with_path_prefix("t")
            .unwrap();
        assert_eq!(
            resolver
                .resolve(Some("acme.example.com"), "/t/other")
                .unwrap()
                .unwrap(),
            id("acme")
        );
        assert_eq!(
            resolver
                .resolve(Some("example.com"), "/t/other")
                .unwrap()
                .unwrap(),
            id("other")
        );
        assert!(resolver
            .resolve(Some("example.net"), "/other")
            .unwrap()
            .is_none());

        let store = MemoryTenantStore::with_tenants([tenant("acme")]).unwrap();
        assert_eq!(
            TenantContext::resolve(&store, &resolver, Some("example.com"), "/"),
            Err(Error::MissingTenant)
        );
        assert_eq!(
            TenantContext::resolve(&store, &resolver, Some("missing.example.com"), "/"),
            Err(Error::UnknownTenant("missing".to_string()))
        );
    }

    #[test]
    fn invalid_resolver_configuration_is_refused() {
        assert_eq!(TenantResolver::subdomain(""), Err(Error::InvalidBaseDomain));
        assert_eq!(
            TenantResolver::subdomain("example..com"),
            Err(Error::InvalidBaseDomain)
        );
        assert_eq!(
            TenantResolver::subdomain("-example.com"),
            Err(Error::InvalidBaseDomain)
        );
        assert_eq!(TenantResolver::path(""), Err(Error::InvalidPathPrefix));
        assert_eq!(TenantResolver::path("a/b"), Err(Error::InvalidPathPrefix));
        assert_eq!(TenantResolver::path("a_b"), Err(Error::InvalidPathPrefix));
    }

    #[test]
    fn context_carries_the_tenant_into_a_job_or_mail_value() {
        fn accepts_send_sync<T: Send + Sync + Clone>(_value: &T) {}
        let context = TenantContext::new(tenant("acme")).unwrap();
        accepts_send_sync(&context);
        let job = context.clone();
        let mail = context.clone();
        assert_eq!(job.id(), mail.id());
        assert_eq!(context.into_tenant().id(), &id("acme"));
    }
}
