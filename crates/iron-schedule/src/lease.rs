//! A single-host leader lease backed by a JSON file.
//!
//! One process holds the lease at a time. Acquisition, renewal and release
//! serialize through an advisory lock on a sidecar `.guard` file, and the lease
//! record is replaced with an atomic rename, so two contenders never both
//! believe they are leader.
//!
//! Each acquisition gets a new **fencing token**. The token starts at 1 and
//! increases on every release or expiry takeover, including across process
//! restarts. A guard from an earlier acquisition cannot renew or release once
//! a newer token exists.
//!
//! ## Format
//!
//! The lease file is JSON:
//!
//! ```json
//! {
//!   "version": 1,
//!   "name": "scheduler",
//!   "owner": "worker-a",
//!   "fencing_token": 1,
//!   "acquired_at": 1000,
//!   "expires_at": 1030,
//!   "active": true
//! }
//! ```
//!
//! A released lease keeps its token with `"active": false` so the next
//! acquisition gets the next token instead of restarting at 1. An active
//! lease is available when `expires_at <= now`.
//!
//! ## Durability boundary
//!
//! This is a single-host lease for a filesystem that honors advisory file
//! locks (`flock` on Unix, `LockFileEx` on Windows) and atomic rename. Do not
//! place the file on a network share whose locks or renames are unreliable.
//! The lease relies on the host clock: a large clock jump can expire a lease
//! early or keep it alive longer. The guard file is left in place on purpose;
//! deleting it while another process holds the lock would break exclusion.

use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ScheduleError;
use crate::util::{atomic_write, ensure_parent, with_suffix};

/// Format version written to and required from a lease file.
const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeaseRecord {
    version: u32,
    name: String,
    owner: String,
    fencing_token: u64,
    acquired_at: i64,
    expires_at: i64,
    active: bool,
}

/// A snapshot of the current leader, returned by [`LeaderLease::current`].
///
/// ```
/// use iron_schedule::LeaderLease;
///
/// # fn main() -> Result<(), iron_schedule::ScheduleError> {
/// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-info-{}", std::process::id()));
/// let path = dir.join("leader.json");
/// let lease = LeaderLease::open(&path, "scheduler")?;
/// let guard = lease.try_acquire("worker-a", 30, 1_000)?.unwrap();
/// let info = lease.current(1_001)?.unwrap();
/// assert_eq!(info.owner, "worker-a");
/// assert_eq!(info.fencing_token, 1);
/// guard.release()?;
/// let _ = std::fs::remove_dir_all(dir);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseInfo {
    /// The owner string that acquired the lease.
    pub owner: String,
    /// The fencing token of this acquisition. Increases on every acquisition.
    pub fencing_token: u64,
    /// The epoch second at which this acquisition happened.
    pub acquired_at: i64,
    /// The epoch second at which the lease expires unless renewed.
    pub expires_at: i64,
}

/// A handle to a named leader lease file.
///
/// The handle is cheap to clone and does not hold a lock by itself. Call
/// [`LeaderLease::try_acquire`] to become leader and keep the returned
/// [`LeaseGuard`] while doing leader work.
///
/// ```
/// use iron_schedule::LeaderLease;
///
/// # fn main() -> Result<(), iron_schedule::ScheduleError> {
/// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-handle-{}", std::process::id()));
/// let path = dir.join("leader.json");
/// let lease = LeaderLease::open(&path, "scheduler")?;
/// let guard = lease.try_acquire("worker-a", 30, 1_000)?.unwrap();
/// assert_eq!(guard.fencing_token(), 1);
/// assert!(lease.try_acquire("worker-b", 30, 1_001)?.is_none());
/// guard.release()?;
/// let next = lease.try_acquire("worker-b", 30, 1_002)?.unwrap();
/// assert_eq!(next.fencing_token(), 2);
/// next.release()?;
/// let _ = std::fs::remove_dir_all(dir);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct LeaderLease {
    path: PathBuf,
    name: String,
}

impl LeaderLease {
    /// Open a handle for the lease at `path` under the logical name `name`.
    ///
    /// No file is created until the first acquisition. `name` must not be
    /// empty or whitespace only; a lease file written for a different name is
    /// rejected instead of silently shared.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// let lease = LeaderLease::open("tmp/leader.json", "scheduler").unwrap();
    /// assert_eq!(lease.name(), "scheduler");
    /// assert!(LeaderLease::open("tmp/leader.json", "  ").is_err());
    /// assert!(LeaderLease::open("", "scheduler").is_err());
    /// ```
    pub fn open(
        path: impl Into<PathBuf>,
        name: impl Into<String>,
    ) -> Result<LeaderLease, ScheduleError> {
        let path = path.into();
        if path.as_os_str().is_empty() {
            return Err(ScheduleError::Lease(
                "lease file path must not be empty".to_string(),
            ));
        }
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ScheduleError::Lease(
                "lease name must not be empty".to_string(),
            ));
        }
        Ok(LeaderLease { path, name })
    }

    /// The lease file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The logical lease name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Try to acquire leadership for `owner` for `ttl_secs` seconds at `now`.
    ///
    /// Returns `Ok(None)` when another owner's unexpired lease is still
    /// active, including when the same owner already holds it. An expired
    /// lease, a released lease and a missing file can all be acquired. Every
    /// successful acquisition returns a guard with a new fencing token.
    ///
    /// `owner` must not be empty, `ttl_secs` must be positive, and
    /// `now + ttl_secs` must fit in an `i64`.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-acquire-{}", std::process::id()));
    /// let path = dir.join("leader.json");
    /// let lease = LeaderLease::open(&path, "scheduler")?;
    ///
    /// let mut guard = lease.try_acquire("worker-a", 30, 1_000)?.unwrap();
    /// assert_eq!(guard.fencing_token(), 1);
    /// assert!(lease.try_acquire("worker-b", 30, 1_010)?.is_none());
    ///
    /// // At 1_030 the lease has expired and worker-b can take over.
    /// let takeover = lease.try_acquire("worker-b", 30, 1_030)?.unwrap();
    /// assert_eq!(takeover.fencing_token(), 2);
    /// assert!(guard.renew(30, 1_030).is_err());
    /// assert!(guard.release().is_err());
    /// assert_eq!(lease.current(1_031)?.unwrap().owner, "worker-b");
    /// takeover.release()?;
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn try_acquire(
        &self,
        owner: &str,
        ttl_secs: i64,
        now: i64,
    ) -> Result<Option<LeaseGuard>, ScheduleError> {
        validate_owner(owner)?;
        validate_ttl(ttl_secs)?;
        let expires_at = now.checked_add(ttl_secs).ok_or_else(|| {
            ScheduleError::Lease(format!(
                "expiry {now} + {ttl_secs} overflows a 64-bit timestamp"
            ))
        })?;

        ensure_parent(&self.path).map_err(|error| {
            ScheduleError::Lease(format!(
                "could not create the directory for {}: {error}",
                self.path.display()
            ))
        })?;
        let guard_file = lock_guard_file(&self.path)?;
        let record = read_record(&self.path, &self.name)?;
        let fencing_token = match record {
            None => 1,
            Some(old) => {
                if old.active && old.expires_at > now {
                    drop(guard_file);
                    return Ok(None);
                }
                old.fencing_token.checked_add(1).ok_or_else(|| {
                    ScheduleError::Lease(format!(
                        "fencing token in {} overflowed",
                        self.path.display()
                    ))
                })?
            }
        };
        let new_record = LeaseRecord {
            version: VERSION,
            name: self.name.clone(),
            owner: owner.to_string(),
            fencing_token,
            acquired_at: now,
            expires_at,
            active: true,
        };
        write_record(&self.path, &new_record)?;
        drop(guard_file);
        Ok(Some(LeaseGuard {
            path: self.path.clone(),
            name: self.name.clone(),
            owner: owner.to_string(),
            fencing_token,
            acquired_at: now,
            expires_at,
        }))
    }

    /// The active holder at `now`, or `None` when the lease is missing,
    /// released or expired.
    ///
    /// A corrupt file or a file for another lease name is an error, not
    /// `None`.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-current-{}", std::process::id()));
    /// let path = dir.join("leader.json");
    /// let lease = LeaderLease::open(&path, "scheduler")?;
    /// assert!(lease.current(1_000)?.is_none());
    /// let guard = lease.try_acquire("worker-a", 10, 1_000)?.unwrap();
    /// assert_eq!(lease.current(1_009)?.unwrap().owner, "worker-a");
    /// assert!(lease.current(1_010)?.is_none());
    /// guard.release()?;
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn current(&self, now: i64) -> Result<Option<LeaseInfo>, ScheduleError> {
        let Some(record) = read_record(&self.path, &self.name)? else {
            return Ok(None);
        };
        if record.active && record.expires_at > now {
            Ok(Some(LeaseInfo {
                owner: record.owner,
                fencing_token: record.fencing_token,
                acquired_at: record.acquired_at,
                expires_at: record.expires_at,
            }))
        } else {
            Ok(None)
        }
    }
}

/// Proof of one successful leadership acquisition.
///
/// A guard is not `Clone`: only one value represents a given acquisition.
/// Renew it with [`LeaseGuard::renew`] before it expires, and release it with
/// [`LeaseGuard::release`] on a graceful shutdown. If the process stops
/// renewing, the lease expires after its TTL and another process can take over
/// with a higher fencing token.
///
/// Dropping a guard does not release the lease automatically; the lease
/// expires by itself. Use `release` when the leader knows it is stepping down.
#[derive(Debug)]
pub struct LeaseGuard {
    path: PathBuf,
    name: String,
    owner: String,
    fencing_token: u64,
    acquired_at: i64,
    expires_at: i64,
}

impl LeaseGuard {
    /// The owner that acquired this lease.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The logical lease name.
    pub fn lease_name(&self) -> &str {
        &self.name
    }

    /// The fencing token for this acquisition. It is unique and strictly
    /// increasing for the lease file.
    pub fn fencing_token(&self) -> u64 {
        self.fencing_token
    }

    /// The epoch second at which this acquisition happened.
    pub fn acquired_at(&self) -> i64 {
        self.acquired_at
    }

    /// The epoch second at which this lease currently expires.
    pub fn expires_at(&self) -> i64 {
        self.expires_at
    }

    /// True while `now` is strictly before the current expiry.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-valid-{}", std::process::id()));
    /// let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")?;
    /// let guard = lease.try_acquire("worker-a", 10, 100)?.unwrap();
    /// assert!(guard.is_valid_at(109));
    /// assert!(!guard.is_valid_at(110));
    /// guard.release()?;
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn is_valid_at(&self, now: i64) -> bool {
        now < self.expires_at
    }

    /// Extend this lease to expire at `now + ttl_secs`.
    ///
    /// Renewal fails with [`ScheduleError::Lease`] when the guard has already
    /// expired, when another owner has taken over, or when the lease file was
    /// changed or removed. On success the guard's expiry and the file's
    /// `expires_at` both move forward; the fencing token does not change.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-renew-{}", std::process::id()));
    /// let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")?;
    /// let mut guard = lease.try_acquire("worker-a", 10, 100)?.unwrap();
    /// guard.renew(20, 105)?;
    /// assert_eq!(guard.expires_at(), 125);
    /// assert!(lease.try_acquire("worker-b", 20, 124)?.is_none());
    /// assert!(guard.release().is_ok());
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn renew(&mut self, ttl_secs: i64, now: i64) -> Result<(), ScheduleError> {
        validate_ttl(ttl_secs)?;
        if now >= self.expires_at {
            return Err(ScheduleError::Lease(format!(
                "lease `{}` owned by `{}` expired at {} and cannot be renewed at {now}",
                self.name, self.owner, self.expires_at
            )));
        }
        let new_expires = now.checked_add(ttl_secs).ok_or_else(|| {
            ScheduleError::Lease(format!(
                "expiry {now} + {ttl_secs} overflows a 64-bit timestamp"
            ))
        })?;
        let guard_file = lock_guard_file(&self.path)?;
        let record = read_record(&self.path, &self.name)?;
        let Some(record) = record else {
            return Err(ScheduleError::Lease(format!(
                "leadership of `{}` was lost: the lease file is missing",
                self.name
            )));
        };
        if !record.active
            || record.owner != self.owner
            || record.fencing_token != self.fencing_token
            || record.expires_at != self.expires_at
        {
            return Err(ScheduleError::Lease(format!(
                "leadership of `{}` was lost: expected owner `{}` with fencing token {}, found owner `{}` with token {}",
                self.name, self.owner, self.fencing_token, record.owner, record.fencing_token
            )));
        }
        let updated = LeaseRecord {
            expires_at: new_expires,
            ..record
        };
        write_record(&self.path, &updated)?;
        drop(guard_file);
        self.expires_at = new_expires;
        Ok(())
    }

    /// Release the lease so the next acquisition can happen immediately.
    ///
    /// Fails with [`ScheduleError::Lease`] when leadership was already lost
    /// (another owner took over, or the file was changed). A failed release
    /// never alters the new leader's record.
    ///
    /// ```
    /// use iron_schedule::LeaderLease;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!("iron-schedule-lease-release-{}", std::process::id()));
    /// let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")?;
    /// let guard = lease.try_acquire("worker-a", 10, 100)?.unwrap();
    /// guard.release()?;
    /// assert!(lease.current(100)?.is_none());
    /// let next = lease.try_acquire("worker-b", 10, 101)?.unwrap();
    /// assert_eq!(next.fencing_token(), 2);
    /// next.release()?;
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn release(self) -> Result<(), ScheduleError> {
        let guard_file = lock_guard_file(&self.path)?;
        let record = read_record(&self.path, &self.name)?;
        let Some(record) = record else {
            return Err(ScheduleError::Lease(format!(
                "cannot release `{}`: the lease file is missing",
                self.name
            )));
        };
        if !record.active
            || record.owner != self.owner
            || record.fencing_token != self.fencing_token
        {
            return Err(ScheduleError::Lease(format!(
                "cannot release `{}`: leadership is now held by owner `{}` with fencing token {}",
                self.name, record.owner, record.fencing_token
            )));
        }
        let released = LeaseRecord {
            active: false,
            ..record
        };
        write_record(&self.path, &released)?;
        drop(guard_file);
        Ok(())
    }
}

fn validate_owner(owner: &str) -> Result<(), ScheduleError> {
    if owner.trim().is_empty() {
        return Err(ScheduleError::Lease(
            "lease owner must not be empty".to_string(),
        ));
    }
    Ok(())
}

fn validate_ttl(ttl_secs: i64) -> Result<(), ScheduleError> {
    if ttl_secs <= 0 {
        return Err(ScheduleError::Lease(format!(
            "lease TTL must be positive, got {ttl_secs}"
        )));
    }
    Ok(())
}

/// Open and exclusively lock the sidecar guard file for the lease.
///
/// The returned `File` releases the lock when dropped. The guard file stays on
/// disk; removing it while locked would allow a second lock on a new inode.
fn lock_guard_file(lease_path: &Path) -> Result<File, ScheduleError> {
    let guard_path = with_suffix(lease_path, ".guard");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&guard_path)
        .map_err(|error| {
            ScheduleError::Lease(format!(
                "could not open lease guard file {}: {error}",
                guard_path.display()
            ))
        })?;
    file.lock().map_err(|error| {
        ScheduleError::Lease(format!(
            "could not lock lease guard file {}: {error}",
            guard_path.display()
        ))
    })?;
    Ok(file)
}

fn read_record(path: &Path, expected_name: &str) -> Result<Option<LeaseRecord>, ScheduleError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ScheduleError::Lease(format!(
                "could not read lease file {}: {error}",
                path.display()
            )));
        }
    };
    let record: LeaseRecord = serde_json::from_str(&text).map_err(|error| {
        ScheduleError::Lease(format!(
            "lease file {} is not a valid lease record: {error}",
            path.display()
        ))
    })?;
    if record.version != VERSION {
        return Err(ScheduleError::Lease(format!(
            "lease file {} has format version {} but this crate reads version {VERSION}",
            path.display(),
            record.version
        )));
    }
    if record.name != expected_name {
        return Err(ScheduleError::Lease(format!(
            "lease file {} belongs to lease `{}`, not `{expected_name}`",
            path.display(),
            record.name
        )));
    }
    if record.fencing_token == 0 {
        return Err(ScheduleError::Lease(format!(
            "lease file {} has an invalid zero fencing token",
            path.display()
        )));
    }
    if record.active && record.owner.trim().is_empty() {
        return Err(ScheduleError::Lease(format!(
            "lease file {} has an active lease with an empty owner",
            path.display()
        )));
    }
    Ok(Some(record))
}

fn write_record(path: &Path, record: &LeaseRecord) -> Result<(), ScheduleError> {
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|error| {
        ScheduleError::Lease(format!(
            "could not encode lease record for {}: {error}",
            path.display()
        ))
    })?;
    bytes.push(b'\n');
    atomic_write(path, &bytes).map_err(|error| {
        ScheduleError::Lease(format!(
            "could not write lease file {}: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "iron-schedule-lease-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn lease(&self) -> LeaderLease {
            LeaderLease::open(self.0.join("leader.json"), "scheduler").unwrap()
        }

        fn path(&self) -> PathBuf {
            self.0.join("leader.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn acquire_blocks_others_until_release_and_increments_token() {
        let dir = TempDir::new("release");
        let lease = dir.lease();
        assert!(lease.current(100).unwrap().is_none());

        let guard = lease.try_acquire("worker-a", 30, 100).unwrap().unwrap();
        assert_eq!(guard.owner(), "worker-a");
        assert_eq!(guard.fencing_token(), 1);
        assert_eq!(guard.acquired_at(), 100);
        assert_eq!(guard.expires_at(), 130);
        assert_eq!(guard.lease_name(), "scheduler");
        assert!(lease.try_acquire("worker-b", 30, 100).unwrap().is_none());
        assert!(lease.try_acquire("worker-a", 30, 120).unwrap().is_none());

        let info = lease.current(120).unwrap().unwrap();
        assert_eq!(info.owner, "worker-a");
        assert_eq!(info.fencing_token, 1);
        assert_eq!(info.acquired_at, 100);
        assert_eq!(info.expires_at, 130);

        guard.release().unwrap();
        assert!(lease.current(120).unwrap().is_none());
        let next = lease.try_acquire("worker-b", 30, 121).unwrap().unwrap();
        assert_eq!(next.fencing_token(), 2);
        assert_eq!(next.owner(), "worker-b");
        next.release().unwrap();
    }

    #[test]
    fn lease_expires_at_the_exact_expiry_second() {
        let dir = TempDir::new("expiry-boundary");
        let lease = dir.lease();
        let guard = lease.try_acquire("worker-a", 10, 100).unwrap().unwrap();
        assert!(lease.try_acquire("worker-b", 10, 109).unwrap().is_none());
        assert!(guard.is_valid_at(109));
        assert!(!guard.is_valid_at(110));
        assert!(lease.current(109).unwrap().is_some());
        assert!(lease.current(110).unwrap().is_none());

        let takeover = lease.try_acquire("worker-b", 10, 110).unwrap().unwrap();
        assert_eq!(takeover.fencing_token(), 2);
        assert_eq!(lease.current(110).unwrap().unwrap().owner, "worker-b");
        takeover.release().unwrap();
    }

    #[test]
    fn stale_owner_cannot_renew_or_release_after_takeover() {
        let dir = TempDir::new("stale");
        let lease = dir.lease();
        let mut old = lease.try_acquire("worker-a", 10, 100).unwrap().unwrap();
        let new = lease.try_acquire("worker-b", 60, 110).unwrap().unwrap();
        assert_eq!(new.fencing_token(), 2);

        let renew_error = old.renew(30, 111).unwrap_err();
        assert!(matches!(renew_error, ScheduleError::Lease(_)));
        let message = renew_error.to_string();
        assert!(
            message.contains("expired") || message.contains("lost"),
            "unexpected renewal error: {message}"
        );

        let release_error = old.release().unwrap_err();
        assert!(matches!(release_error, ScheduleError::Lease(_)));
        assert!(release_error.to_string().contains("fencing token 2"));

        // The new leader's record is intact and still usable.
        let info = lease.current(111).unwrap().unwrap();
        assert_eq!(info.owner, "worker-b");
        assert_eq!(info.fencing_token, 2);
        assert_eq!(info.expires_at, 170);
        drop(new);
    }

    #[test]
    fn expired_owner_cannot_renew_even_without_a_takeover() {
        let dir = TempDir::new("expired-renew");
        let lease = dir.lease();
        let mut guard = lease.try_acquire("worker-a", 10, 100).unwrap().unwrap();
        let error = guard.renew(30, 110).unwrap_err();
        assert!(matches!(error, ScheduleError::Lease(_)));
        assert!(error.to_string().contains("expired"));
        // The file is still the old active record (now stale by time), so a
        // takeover is allowed.
        let next = lease.try_acquire("worker-b", 10, 110).unwrap().unwrap();
        assert_eq!(next.fencing_token(), 2);
        next.release().unwrap();
    }

    #[test]
    fn renew_extends_expiry_and_keeps_the_same_token() {
        let dir = TempDir::new("renew");
        let lease = dir.lease();
        let mut guard = lease.try_acquire("worker-a", 10, 100).unwrap().unwrap();
        guard.renew(20, 105).unwrap();
        assert_eq!(guard.expires_at(), 125);
        assert_eq!(guard.fencing_token(), 1);
        assert!(lease.try_acquire("worker-b", 20, 124).unwrap().is_none());
        let info = lease.current(124).unwrap().unwrap();
        assert_eq!(info.fencing_token, 1);
        assert_eq!(info.expires_at, 125);
        assert_eq!(info.acquired_at, 100);
        guard.renew(30, 124).unwrap();
        assert_eq!(guard.expires_at(), 154);
        guard.release().unwrap();
    }

    #[test]
    fn release_after_expiry_without_takeover_is_allowed() {
        let dir = TempDir::new("late-release");
        let lease = dir.lease();
        let guard = lease.try_acquire("worker-a", 5, 100).unwrap().unwrap();
        guard.release().unwrap();
        let next = lease.try_acquire("worker-b", 5, 200).unwrap().unwrap();
        assert_eq!(next.fencing_token(), 2);
        next.release().unwrap();
    }

    #[test]
    fn threads_contending_have_exactly_one_leader() {
        let dir = TempDir::new("contention");
        let lease = dir.lease();
        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for index in 0..8 {
            let lease = lease.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                lease
                    .try_acquire(&format!("worker-{index}"), 30, 1_000)
                    .unwrap()
            }));
        }
        let mut leaders: Vec<LeaseGuard> = Vec::new();
        for handle in handles {
            if let Some(guard) = handle.join().unwrap() {
                leaders.push(guard);
            }
        }
        assert_eq!(leaders.len(), 1, "exactly one contender must win");
        let leader = leaders.pop().unwrap();
        assert_eq!(leader.fencing_token(), 1);
        assert_eq!(lease.current(1_001).unwrap().unwrap().owner, leader.owner());
        leader.release().unwrap();
        let next = lease.try_acquire("after-race", 30, 1_002).unwrap().unwrap();
        assert_eq!(next.fencing_token(), 2);
        next.release().unwrap();
    }

    #[test]
    fn corrupt_wrong_version_and_wrong_name_files_are_errors() {
        let dir = TempDir::new("corrupt");
        fs::write(dir.path(), "{ not json").unwrap();
        let lease = dir.lease();
        let error = lease.try_acquire("worker-a", 10, 100).unwrap_err();
        assert!(matches!(error, ScheduleError::Lease(_)));
        assert!(error.to_string().contains("valid lease record"));

        fs::write(
            dir.path(),
            r#"{"version":99,"name":"scheduler","owner":"a","fencing_token":1,"acquired_at":1,"expires_at":2,"active":true}"#,
        )
        .unwrap();
        let error = lease.try_acquire("worker-a", 10, 100).unwrap_err();
        assert!(error.to_string().contains("format version 99"));

        fs::write(
            dir.path(),
            r#"{"version":1,"name":"other","owner":"a","fencing_token":1,"acquired_at":1,"expires_at":2,"active":true}"#,
        )
        .unwrap();
        let error = lease.try_acquire("worker-a", 10, 100).unwrap_err();
        assert!(error.to_string().contains("belongs to lease `other`"));
    }

    #[test]
    fn invalid_arguments_are_rejected_before_creating_files() {
        let dir = TempDir::new("invalid");
        let lease = dir.lease();
        assert!(lease.try_acquire("", 10, 100).is_err());
        assert!(lease.try_acquire("   ", 10, 100).is_err());
        assert!(lease.try_acquire("worker", 0, 100).is_err());
        assert!(lease.try_acquire("worker", -5, 100).is_err());
        assert!(lease.try_acquire("worker", i64::MAX, 1).is_err());
        assert!(LeaderLease::open("", "scheduler").is_err());
        assert!(LeaderLease::open(dir.path(), "   ").is_err());
        assert!(!dir.path().exists(), "no lease file should exist yet");
    }

    #[test]
    fn guard_cannot_renew_after_file_is_removed() {
        let dir = TempDir::new("removed");
        let lease = dir.lease();
        let mut guard = lease.try_acquire("worker-a", 30, 100).unwrap().unwrap();
        fs::remove_file(dir.path()).unwrap();
        let error = guard.renew(30, 101).unwrap_err();
        assert!(error.to_string().contains("missing"));
        // A fresh acquisition starts from token 1 again only because the file
        // was removed outside the lease protocol; normal release/expiry keeps
        // the token increasing.
        let next = lease.try_acquire("worker-b", 30, 102).unwrap().unwrap();
        assert_eq!(next.fencing_token(), 1);
        next.release().unwrap();
    }

    #[test]
    fn current_reports_expired_released_and_missing_states() {
        let dir = TempDir::new("current");
        let lease = dir.lease();
        assert!(lease.current(0).unwrap().is_none());
        let guard = lease.try_acquire("worker-a", 10, 100).unwrap().unwrap();
        assert_eq!(lease.current(100).unwrap().unwrap().owner, "worker-a");
        assert!(lease.current(110).unwrap().is_none());
        guard.release().unwrap();
        assert!(lease.current(100).unwrap().is_none());
    }
}
