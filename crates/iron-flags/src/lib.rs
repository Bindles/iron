//! Framework-neutral feature flags with percentage rollout and a kill switch.
//!
//! A [`Flag`] is a named switch with an explicit state, a percentage rollout
//! and optional allow and deny lists. A [`FlagProvider`] turns a flag name into
//! an evaluation for one subject. [`MemoryFlags`] is the small provider used by
//! tests and by an application that does not need a remote control plane.
//!
//! The crate is synchronous and framework-neutral. A host decides where the
//! subject comes from, how a provider is loaded and where an evaluation is
//! logged.
//!
//! ```
//! use iron_flags::{Flag, Reason};
//!
//! let flag = Flag::new("checkout-v2")?
//!     .with_enabled(true)
//!     .with_percentage(25)?
//!     .allow_subject("beta-user");
//!
//! let evaluation = flag.evaluate("beta-user");
//! assert!(evaluation.enabled());
//! assert_eq!(evaluation.reason(), Reason::AllowList);
//! # Ok::<(), iron_flags::Error>(())
//! ```
//!
//! # Evaluation order
//!
//! The order is deliberate:
//!
//! 1. A kill switch disables the flag for every subject.
//! 2. A disabled flag is off, even when the subject is allowed.
//! 3. A denied subject is off.
//! 4. An allowed subject is on.
//! 5. The subject is placed in one of 100 buckets. The flag is on when the
//!    bucket is below the rollout percentage.
//!
//! Deny wins over allow, and both lists win over the percentage. A kill switch
//! beats every other rule.
//!
//! # Percentage stability
//!
//! [`rollout_bucket`] uses FNV-1a over the flag name and subject. It uses no
//! process seed, so the same subject stays in the same bucket across restarts
//! and hosts. The bucket for a subject can change if the flag name changes.
//! Treat the algorithm as a stored compatibility rule: do not change it without
//! accepting a new rollout group for every subject.
//!
//! # Limits
//!
//! - The provider is synchronous. A remote provider must fetch and validate
//!   its snapshot before it is installed.
//! - Percentage rollout is per flag name and subject. It does not coordinate
//!   with another process, so every process must load the same flag data.
//! - There is no targeting by region, time or arbitrary attributes. Use a
//!   subject key that already includes those values, or put a richer provider
//!   behind [`FlagProvider`].
//! - The in-memory provider is not persistent. A host must load it from its
//!   configuration or database on start.
//! - An empty subject is valid and receives a bucket. A host that requires a
//!   user should reject the missing subject before it calls this crate.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

/// The largest accepted flag name, in bytes.
pub const MAX_FLAG_NAME_LEN: usize = 128;

/// The number of rollout buckets.
pub const BUCKET_COUNT: u8 = 100;

/// A stable feature-flag definition.
///
/// The fields are private so a percentage cannot be above 100. Build a flag
/// with [`Flag::new`] and the `with_*` methods, or deserialize one; invalid
/// JSON is rejected by [`serde::Deserialize`].
///
/// # Examples
///
/// ```
/// use iron_flags::Flag;
///
/// let flag = Flag::new("new-search")?
///     .with_enabled(true)
///     .with_percentage(10)?;
/// assert_eq!(flag.name(), "new-search");
/// assert_eq!(flag.percentage(), 10);
/// # Ok::<(), iron_flags::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FlagWire", into = "FlagWire")]
pub struct Flag {
    name: String,
    enabled: bool,
    percentage: u8,
    allow: BTreeSet<String>,
    deny: BTreeSet<String>,
    kill_switch: bool,
}

impl Flag {
    /// Create a disabled flag with no subjects and no rollout.
    ///
    /// A flag name must be non-empty, at most [`MAX_FLAG_NAME_LEN`] bytes, and
    /// use only ASCII letters, digits, `_`, `-`, `.` or `:`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyName`], [`Error::NameTooLong`] or
    /// [`Error::InvalidName`] when the name is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::Flag;
    ///
    /// assert!(Flag::new("checkout-v2").is_ok());
    /// assert!(Flag::new("").is_err());
    /// assert!(Flag::new("has a space").is_err());
    /// ```
    pub fn new(name: impl Into<String>) -> Result<Self, Error> {
        let name = name.into();
        validate_name(&name)?;
        Ok(Flag {
            name,
            enabled: false,
            percentage: 0,
            allow: BTreeSet::new(),
            deny: BTreeSet::new(),
            kill_switch: false,
        })
    }

    /// Set the global enabled state.
    ///
    /// A `false` value disables the flag for every subject, including an
    /// allowed subject. Use [`Flag::with_kill_switch`] for the emergency
    /// switch.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::Flag;
    ///
    /// let flag = Flag::new("x")?.with_enabled(true);
    /// assert!(flag.is_enabled());
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Set the percentage of subjects that receive the flag.
    ///
    /// The value is a whole percentage from 0 to 100. A value of 0 disables
    /// the percentage path; a value of 100 enables every subject that is not
    /// denied. Allowed subjects still pass when the percentage is 0.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PercentageTooHigh`] when the value is above 100.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::Flag;
    ///
    /// assert!(Flag::new("x")?.with_percentage(100).is_ok());
    /// assert!(Flag::new("x")?.with_percentage(101).is_err());
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn with_percentage(mut self, percentage: u8) -> Result<Self, Error> {
        if percentage > 100 {
            return Err(Error::PercentageTooHigh { percentage });
        }
        self.percentage = percentage;
        Ok(self)
    }

    /// Allow one subject regardless of the percentage.
    ///
    /// An allowed subject is still disabled by a kill switch, a disabled flag
    /// and a deny-list entry.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::Flag;
    ///
    /// let flag = Flag::new("x")?.allow_subject("user-1");
    /// assert!(flag.allowed_subjects().contains("user-1"));
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn allow_subject(mut self, subject: impl Into<String>) -> Self {
        self.allow.insert(subject.into());
        self
    }

    /// Deny one subject regardless of the percentage.
    ///
    /// Deny wins over allow when a subject is in both lists.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::Flag;
    ///
    /// let flag = Flag::new("x")?.deny_subject("user-1");
    /// assert!(flag.denied_subjects().contains("user-1"));
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn deny_subject(mut self, subject: impl Into<String>) -> Self {
        self.deny.insert(subject.into());
        self
    }

    /// Set the emergency kill switch.
    ///
    /// A `true` value disables the flag for every subject, including allowed
    /// subjects. Set it back to `false` to restore the other rules.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::{Flag, Reason};
    ///
    /// let flag = Flag::new("x")?.with_enabled(true).with_kill_switch(true);
    /// assert_eq!(flag.evaluate("user-1").reason(), Reason::KillSwitch);
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn with_kill_switch(mut self, kill_switch: bool) -> Self {
        self.kill_switch = kill_switch;
        self
    }

    /// The flag name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The global enabled state.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The rollout percentage from 0 to 100.
    pub fn percentage(&self) -> u8 {
        self.percentage
    }

    /// Whether the emergency kill switch is on.
    pub fn is_kill_switch(&self) -> bool {
        self.kill_switch
    }

    /// The subjects on the allow list.
    pub fn allowed_subjects(&self) -> &BTreeSet<String> {
        &self.allow
    }

    /// The subjects on the deny list.
    pub fn denied_subjects(&self) -> &BTreeSet<String> {
        &self.deny
    }

    /// Evaluate this flag for one subject.
    ///
    /// The result always names a reason. A percentage result includes the
    /// subject's stable bucket so a caller can log it.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_flags::{Flag, Reason};
    ///
    /// let flag = Flag::new("x")?.with_enabled(true).with_percentage(100)?;
    /// let result = flag.evaluate("user-1");
    /// assert!(result.enabled());
    /// assert_eq!(result.reason(), Reason::Percentage);
    /// # Ok::<(), iron_flags::Error>(())
    /// ```
    pub fn evaluate(&self, subject: &str) -> Evaluation {
        if self.kill_switch {
            return Evaluation::new(false, Reason::KillSwitch, None);
        }
        if !self.enabled {
            return Evaluation::new(false, Reason::Disabled, None);
        }
        if self.deny.contains(subject) {
            return Evaluation::new(false, Reason::DenyList, None);
        }
        if self.allow.contains(subject) {
            return Evaluation::new(true, Reason::AllowList, None);
        }
        let bucket = rollout_bucket(&self.name, subject);
        Evaluation::new(bucket < self.percentage, Reason::Percentage, Some(bucket))
    }
}

/// A provider of feature-flag definitions.
///
/// The default [`evaluate`](FlagProvider::evaluate) turns a missing flag into
/// an off evaluation with [`Reason::NotFound`]. A provider may override it
/// when it has a different missing-flag policy.
///
/// The trait is object-safe and can be shared across threads.
pub trait FlagProvider: Send + Sync {
    /// Return the current definition of one flag.
    fn get(&self, name: &str) -> Option<Flag>;

    /// Evaluate one flag for one subject.
    ///
    /// A provider that does not know the flag returns
    /// [`Evaluation::not_found`].
    fn evaluate(&self, name: &str, subject: &str) -> Evaluation {
        self.get(name)
            .map_or_else(Evaluation::not_found, |flag| flag.evaluate(subject))
    }
}

/// An in-memory provider keyed by flag name.
///
/// The map is ordered, so iteration and serialization have a stable order.
/// Cloning the provider clones all flag definitions; mutations are not shared.
///
/// # Examples
///
/// ```
/// use iron_flags::{Flag, FlagProvider, MemoryFlags, Reason};
///
/// let mut flags = MemoryFlags::new();
/// flags.insert(Flag::new("x")?.with_enabled(true));
///
/// assert_eq!(flags.evaluate("x", "user-1").reason(), Reason::Percentage);
/// assert_eq!(flags.evaluate("missing", "user-1").reason(), Reason::NotFound);
/// # Ok::<(), iron_flags::Error>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct MemoryFlags {
    flags: BTreeMap<String, Flag>,
}

impl MemoryFlags {
    /// Create an empty provider.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a flag, returning the previous definition.
    pub fn insert(&mut self, flag: Flag) -> Option<Flag> {
        self.flags.insert(flag.name.clone(), flag)
    }

    /// Remove a flag, returning its definition.
    pub fn remove(&mut self, name: &str) -> Option<Flag> {
        self.flags.remove(name)
    }

    /// The number of stored flags.
    pub fn len(&self) -> usize {
        self.flags.len()
    }

    /// Whether the provider stores no flags.
    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }

    /// Iterate over the stored flags in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Flag)> {
        self.flags.iter().map(|(name, flag)| (name.as_str(), flag))
    }
}

impl FlagProvider for MemoryFlags {
    fn get(&self, name: &str) -> Option<Flag> {
        self.flags.get(name).cloned()
    }

    fn evaluate(&self, name: &str, subject: &str) -> Evaluation {
        self.flags
            .get(name)
            .map_or_else(Evaluation::not_found, |flag| flag.evaluate(subject))
    }
}

/// Why an evaluation reached its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The emergency kill switch is on.
    KillSwitch,
    /// The flag's global enabled state is off.
    Disabled,
    /// The subject is on the deny list.
    DenyList,
    /// The subject is on the allow list.
    AllowList,
    /// The subject was placed in the percentage rollout.
    Percentage,
    /// The provider has no such flag.
    NotFound,
}

impl Reason {
    /// The stable lowercase label used in JSON and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::KillSwitch => "kill_switch",
            Reason::Disabled => "disabled",
            Reason::DenyList => "deny_list",
            Reason::AllowList => "allow_list",
            Reason::Percentage => "percentage",
            Reason::NotFound => "not_found",
        }
    }
}

/// The result of evaluating one flag for one subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evaluation {
    enabled: bool,
    reason: Reason,
    bucket: Option<u8>,
}

impl Evaluation {
    fn new(enabled: bool, reason: Reason, bucket: Option<u8>) -> Self {
        Evaluation {
            enabled,
            reason,
            bucket,
        }
    }

    /// The off result for a flag the provider does not know.
    pub fn not_found() -> Self {
        Evaluation::new(false, Reason::NotFound, None)
    }

    /// Whether the subject may use the feature.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Why the evaluation reached this answer.
    pub fn reason(&self) -> Reason {
        self.reason
    }

    /// The stable rollout bucket, when the percentage path ran.
    pub fn bucket(&self) -> Option<u8> {
        self.bucket
    }
}

/// Put a flag and subject into one of 100 stable buckets.
///
/// The function uses FNV-1a over the flag name, a separator and the subject.
/// It has no process seed and no random state. The same inputs always return
/// the same bucket on every host.
///
/// # Examples
///
/// ```
/// let bucket = iron_flags::rollout_bucket("checkout", "user-1");
/// assert!(bucket < 100);
/// assert_eq!(bucket, iron_flags::rollout_bucket("checkout", "user-1"));
/// assert_ne!(
///     iron_flags::rollout_bucket("checkout", "user-1"),
///     iron_flags::rollout_bucket("checkout", "user-2"),
/// );
/// ```
pub fn rollout_bucket(flag: &str, subject: &str) -> u8 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET;
    for byte in flag
        .bytes()
        .chain(std::iter::once(0xff))
        .chain(subject.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    (hash % u64::from(BUCKET_COUNT)) as u8
}

/// A flag definition or deserialization error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A flag name was empty.
    EmptyName,
    /// A flag name was longer than [`MAX_FLAG_NAME_LEN`].
    NameTooLong,
    /// A flag name held a character outside the allowed set.
    InvalidName {
        /// The first refused character.
        character: char,
    },
    /// A rollout percentage was above 100.
    PercentageTooHigh {
        /// The refused percentage.
        percentage: u8,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyName => formatter.write_str("a flag name must not be empty"),
            Error::NameTooLong => write!(
                formatter,
                "a flag name must be at most {MAX_FLAG_NAME_LEN} bytes"
            ),
            Error::InvalidName { character } => write!(
                formatter,
                "a flag name cannot contain `{character}`; use letters, digits, `_`, `-`, `.` or `:`"
            ),
            Error::PercentageTooHigh { percentage } => {
                write!(formatter, "a rollout percentage cannot be {percentage}; use 0 to 100")
            }
        }
    }
}

impl std::error::Error for Error {}

fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(Error::EmptyName);
    }
    if name.len() > MAX_FLAG_NAME_LEN {
        return Err(Error::NameTooLong);
    }
    if let Some(character) = name
        .chars()
        .find(|character| !is_name_character(*character))
    {
        return Err(Error::InvalidName { character });
    }
    Ok(())
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':')
}

/// The serialization form. Validation happens in `TryFrom`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct FlagWire {
    name: String,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    percentage: u8,
    #[serde(default)]
    allow: BTreeSet<String>,
    #[serde(default)]
    deny: BTreeSet<String>,
    #[serde(default)]
    kill_switch: bool,
}

impl From<Flag> for FlagWire {
    fn from(flag: Flag) -> Self {
        FlagWire {
            name: flag.name,
            enabled: flag.enabled,
            percentage: flag.percentage,
            allow: flag.allow,
            deny: flag.deny,
            kill_switch: flag.kill_switch,
        }
    }
}

impl TryFrom<FlagWire> for Flag {
    type Error = Error;

    fn try_from(wire: FlagWire) -> Result<Self, Self::Error> {
        if wire.percentage > 100 {
            return Err(Error::PercentageTooHigh {
                percentage: wire.percentage,
            });
        }
        let mut flag = Flag::new(wire.name)?;
        flag.enabled = wire.enabled;
        flag.percentage = wire.percentage;
        flag.allow = wire.allow;
        flag.deny = wire.deny;
        flag.kill_switch = wire.kill_switch;
        Ok(flag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(name: &str) -> Flag {
        Flag::new(name).unwrap().with_enabled(true)
    }

    #[test]
    fn names_are_checked() {
        assert!(Flag::new("checkout-v2").is_ok());
        assert!(Flag::new("namespace:flag.v2").is_ok());
        assert_eq!(Flag::new(""), Err(Error::EmptyName));
        assert_eq!(
            Flag::new("x".repeat(MAX_FLAG_NAME_LEN + 1)),
            Err(Error::NameTooLong)
        );
        assert_eq!(
            Flag::new("has space"),
            Err(Error::InvalidName { character: ' ' })
        );
        assert!(Flag::new("café").is_err());
    }

    #[test]
    fn percentage_is_bounded() {
        let flag = Flag::new("x").unwrap();
        assert_eq!(flag.percentage(), 0);
        assert!(flag.clone().with_percentage(100).is_ok());
        assert_eq!(
            flag.with_percentage(101),
            Err(Error::PercentageTooHigh { percentage: 101 })
        );
    }

    #[test]
    fn kill_switch_wins() {
        let flag = enabled("x")
            .with_percentage(100)
            .unwrap()
            .allow_subject("user-1")
            .with_kill_switch(true);
        let result = flag.evaluate("user-1");
        assert!(!result.enabled());
        assert_eq!(result.reason(), Reason::KillSwitch);
        assert_eq!(result.bucket(), None);
    }

    #[test]
    fn disabled_flag_wins_before_lists() {
        let flag = Flag::new("x")
            .unwrap()
            .allow_subject("user-1")
            .deny_subject("user-2");
        assert_eq!(flag.evaluate("user-1").reason(), Reason::Disabled);
        assert_eq!(flag.evaluate("user-2").reason(), Reason::Disabled);
    }

    #[test]
    fn deny_wins_over_allow() {
        let flag = enabled("x").allow_subject("user-1").deny_subject("user-1");
        let result = flag.evaluate("user-1");
        assert!(!result.enabled());
        assert_eq!(result.reason(), Reason::DenyList);
    }

    #[test]
    fn allow_wins_over_percentage() {
        let flag = enabled("x")
            .with_percentage(0)
            .unwrap()
            .allow_subject("user-1");
        let result = flag.evaluate("user-1");
        assert!(result.enabled());
        assert_eq!(result.reason(), Reason::AllowList);
    }

    #[test]
    fn percentage_boundaries_are_exact() {
        let off = enabled("x").with_percentage(0).unwrap();
        let on = enabled("x").with_percentage(100).unwrap();
        for subject in ["a", "b", "user-1", "user-2"] {
            let result = off.evaluate(subject);
            assert!(!result.enabled());
            assert_eq!(result.reason(), Reason::Percentage);
            assert!(result.bucket().is_some());
            assert!(on.evaluate(subject).enabled());
        }
    }

    #[test]
    fn rollout_is_deterministic_and_bounded() {
        let flag = enabled("x").with_percentage(50).unwrap();
        for subject in ["a", "b", "user-1", "user-2"] {
            let first = flag.evaluate(subject);
            let second = flag.evaluate(subject);
            assert_eq!(first, second);
            assert_eq!(first.bucket(), Some(rollout_bucket("x", subject)));
            assert!(first.bucket().unwrap() < BUCKET_COUNT);
        }
        assert_ne!(rollout_bucket("x", "user-1"), rollout_bucket("x", "user-2"));
        assert_ne!(rollout_bucket("x", "user-1"), rollout_bucket("y", "user-1"));
    }

    #[test]
    fn serde_round_trips_and_rejects_invalid_percentage() {
        let flag = enabled("checkout")
            .with_percentage(25)
            .unwrap()
            .allow_subject("user-1")
            .deny_subject("user-2")
            .with_kill_switch(true);
        let json = serde_json::to_string(&flag).unwrap();
        let restored: Flag = serde_json::from_str(&json).unwrap();
        assert_eq!(flag, restored);
        assert!(json.contains("\"percentage\":25"));
        assert!(serde_json::from_str::<Flag>(r#"{"name":"x","percentage":101}"#).is_err());
        assert!(serde_json::from_str::<Flag>(r#"{"name":"has space"}"#).is_err());
    }

    #[test]
    fn memory_provider_reports_missing_and_stored_flags() {
        let mut flags = MemoryFlags::new();
        assert!(flags.is_empty());
        assert_eq!(
            flags.evaluate("missing", "user-1").reason(),
            Reason::NotFound
        );
        flags.insert(enabled("x").with_percentage(100).unwrap());
        assert_eq!(flags.len(), 1);
        assert!(flags.evaluate("x", "user-1").enabled());
        assert_eq!(flags.get("x").unwrap().name(), "x");
        assert_eq!(flags.iter().count(), 1);
        assert_eq!(flags.remove("x").unwrap().name(), "x");
        assert!(flags.is_empty());
    }

    #[test]
    fn provider_is_object_safe_and_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<MemoryFlags>();
        let flags = MemoryFlags::new();
        let provider: &dyn FlagProvider = &flags;
        assert_eq!(provider.evaluate("x", "user-1").reason(), Reason::NotFound);
    }

    #[test]
    fn reasons_have_stable_labels() {
        assert_eq!(Reason::KillSwitch.as_str(), "kill_switch");
        assert_eq!(Reason::Disabled.as_str(), "disabled");
        assert_eq!(Reason::DenyList.as_str(), "deny_list");
        assert_eq!(Reason::AllowList.as_str(), "allow_list");
        assert_eq!(Reason::Percentage.as_str(), "percentage");
        assert_eq!(Reason::NotFound.as_str(), "not_found");
    }
}
