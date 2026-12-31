//! Pure generation-load, reload, stream and staging sweep decisions.

/// The lowest worker protocol version this host accepts.
pub const MIN_PROTOCOL_VERSION: u32 = 1;

/// The stream status for a successful call.
pub const STATUS_OK: i32 = 0;

/// The stream status for a receiver that closed before the worker finished.
pub const STATUS_STREAM_CLOSED: i32 = 4;

/// The content hash and byte length of a staged artifact.
pub type ArtifactSignature = (u64, u64);

/// Whether a worker's ABI magic matches the host's magic.
pub fn abi_matches(host: u64, guest: u64) -> bool {
    host == guest
}

/// Whether `guest` is a protocol version the host at `host` supports.
///
/// The accepted range is inclusive: [`MIN_PROTOCOL_VERSION`] through `host`.
pub fn protocol_supported(host: u32, guest: u32) -> bool {
    guest >= MIN_PROTOCOL_VERSION && guest <= host
}

/// Whether an optional warm hook admitted the generation.
///
/// Status zero is ready; every other value is a refusal.
pub fn warm_admits(status: i32) -> bool {
    status == 0
}

/// What a validated reload candidate does to the current generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReloadAction {
    /// The path and known signature match: keep the current generation.
    Unchanged,
    /// The path differs, or the signature differs or is unknown: load and swap.
    Swap,
}

/// The reload decision for a candidate artifact.
pub fn reload_decision(
    same_path: bool,
    current: Option<ArtifactSignature>,
    candidate: ArtifactSignature,
) -> ReloadAction {
    if same_path && current == Some(candidate) {
        ReloadAction::Unchanged
    } else {
        ReloadAction::Swap
    }
}

/// The host's decision after a streaming worker call returns, when the emit
/// callback did not already fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutcome {
    /// The stream ended normally: a head was sent, or the receiver closed.
    Done,
    /// The worker reported success before sending a head.
    MissingHead,
    /// The worker returned a non-zero status other than stream closed.
    Guest(i32),
}

/// Classify a streaming worker's return status.
pub fn stream_outcome(saw_head: bool, status: i32) -> StreamOutcome {
    match status {
        STATUS_OK if saw_head => StreamOutcome::Done,
        STATUS_OK => StreamOutcome::MissingHead,
        STATUS_STREAM_CLOSED => StreamOutcome::Done,
        other => StreamOutcome::Guest(other),
    }
}

/// The fields the staging sweep reads from a staged file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedName {
    /// The process id that staged the file.
    pub pid: u32,
    /// The staging time, in Unix milliseconds.
    pub millis: u128,
}

/// Parse `{stem}-{pid}-{counter}-{unix_millis}{.ext}` from the right.
///
/// The stem may itself contain hyphens, so only the last three fields are
/// positional. A name that does not fit the pattern is not a staged file.
pub fn parse_staged_name(name: &str) -> Option<StagedName> {
    let mut fields = name.rsplit('-');
    let time_and_extension = fields.next()?;
    let counter = fields.next()?;
    let pid = fields.next()?;
    let stem = fields.next()?;
    if stem.is_empty()
        || fields.next().is_some_and(|rest| rest.is_empty())
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if time.is_empty() || !time.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(StagedName {
        pid: pid.parse().ok()?,
        millis: time.parse().ok()?,
    })
}

/// Whether a well-formed staged file is stale and safe for this process to
/// remove.
///
/// The file must belong to another process and its age must be at least
/// `threshold_millis`. A timestamp in the future has age zero.
pub fn should_sweep(
    parsed: StagedName,
    now_millis: u128,
    threshold_millis: u128,
    own_pid: u32,
) -> bool {
    parsed.pid != own_pid && now_millis.saturating_sub(parsed.millis) >= threshold_millis
}
