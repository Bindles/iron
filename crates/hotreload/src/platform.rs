//! The per-OS layer: library handles, unload checks, file locking and paths.
//!
//! The rest of `hotreload` asks this module instead of using `cfg` forks.
//! Linux and macOS unload checks are real: Linux reads `/proc/self/maps` and
//! macOS asks dyld for its loaded images. Windows asks `GetModuleHandleW`.
//! [`UnloadTracker`] accepts any [`ImageProbe`], so a simulated handle can
//! prove the refusal path where a real still-mapped library cannot be built.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Dynamic-library suffix on this host (`.dll`, `.so`, `.dylib`).
pub const fn library_suffix() -> &'static str {
    std::env::consts::DLL_SUFFIX
}

/// Default loaded-generation cap. Linux and macOS keep a bound until the
/// unload check proves an image gone; Windows defaults to unlimited.
pub const DEFAULT_MAX_GENERATIONS: u64 = if cfg!(any(target_os = "linux", target_os = "macos")) {
    128
} else {
    0
};

/// Whether this OS locks a loaded library file against deletion. Windows does;
/// Unix lets the path be unlinked while the image stays mapped.
pub const fn loaded_file_locks_path() -> bool {
    cfg!(windows)
}

/// Whether the target uses the MSVC linker configuration style.
pub const fn target_uses_msvc_linker() -> bool {
    cfg!(target_env = "msvc")
}

/// Split debug info mode for this host: `unpacked` keeps `.dwo` sidecars on
/// Linux and Windows, while macOS bundles a dSYM with `packed`.
pub const fn split_debuginfo_mode() -> &'static str {
    if cfg!(target_os = "macos") {
        "packed"
    } else {
        "unpacked"
    }
}

/// Fast-linker candidates for `iron dev` builds on this host.
pub fn linker_candidates() -> &'static [&'static str] {
    if target_uses_msvc_linker() {
        &["lld-link"]
    } else if cfg!(windows) {
        &["lld", "rust-lld"]
    } else {
        &["mold", "lld"]
    }
}

/// Extra compiler flag for building a C shared library on this host.
pub fn c_shared_library_flag() -> Option<&'static str> {
    if cfg!(windows) {
        None
    } else {
        Some("-fPIC")
    }
}

/// The change timestamp of a file in nanoseconds when this OS exposes one.
pub fn change_time(metadata: &fs::Metadata) -> Option<i128> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(i128::from(metadata.ctime()) * 1_000_000_000 + i128::from(metadata.ctime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        None
    }
}

/// The NTFS change time of a file. Windows `std` metadata does not expose it,
/// but unlike the modification time a normal write cannot set it back. This is
/// a cheap stat check that catches a same-size, restored-mtime rewrite.
#[cfg(windows)]
pub fn path_change_time(path: &Path) -> Option<i128> {
    use std::ffi::c_void;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileBasicInfo {
        creation_time: i64,
        last_access_time: i64,
        last_write_time: i64,
        change_time: i64,
        file_attributes: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            file_information_class: u32,
            file_information: *mut c_void,
            buffer_size: u32,
        ) -> i32;
    }

    const FILE_BASIC_INFO: u32 = 0;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    // Metadata needs only attribute access. A data-access open makes the
    // Windows filter stack scan the whole DLL before the hash or load starts.
    let file = fs::OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES)
        .open(path)
        .ok()?;
    let mut info = FileBasicInfo {
        creation_time: 0,
        last_access_time: 0,
        last_write_time: 0,
        change_time: 0,
        file_attributes: 0,
    };
    // SAFETY: the handle is live and `info` is sized for FILE_BASIC_INFO.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle().cast::<c_void>(),
            FILE_BASIC_INFO,
            (&mut info as *mut FileBasicInfo).cast::<c_void>(),
            std::mem::size_of::<FileBasicInfo>() as u32,
        )
    };
    (ok != 0).then_some(i128::from(info.change_time))
}

/// Platforms without an NTFS change time keep no extra change field.
#[cfg(not(windows))]
pub fn path_change_time(path: &Path) -> Option<i128> {
    let _ = path;
    None
}

/// The staged file name `{stem}-{pid}-{counter}-{unix_millis}{.ext}`.
///
/// The extension is taken from the artifact, so `.so`, `.dylib` and `.dll`
/// keep their platform suffix.
pub fn staged_name_for(source: &Path, pid: u32, counter: u64, millis: u128) -> OsString {
    let stem = source
        .file_stem()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from("generation"));
    let suffix = source
        .extension()
        .map(|extension| {
            let mut name = OsString::from(".");
            name.push(extension);
            name
        })
        .unwrap_or_default();
    let mut name = stem;
    name.push(format!(
        "-{pid}-{counter}-{millis}{}",
        suffix.to_string_lossy()
    ));
    name
}

/// Remove a staged library file. Returns true when the path is gone. On
/// Windows a still-mapped DLL refuses deletion; on Unix deletion normally
/// succeeds even while mapped, so callers check [`library_is_mapped`] first.
pub fn remove_library_file(path: &Path) -> bool {
    match fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

#[cfg(feature = "loader")]
pub use libloading::Error as LibraryError;
#[cfg(feature = "loader")]
pub type LibrarySymbol<'lib, T> = libloading::Symbol<'lib, T>;

/// One open dynamic library and the path used to load it.
///
/// Dropping the handle unloads the library. The wrapper keeps the path so
/// callers can check whether the image is still mapped after the drop.
#[cfg(feature = "loader")]
pub struct LibraryHandle {
    library: libloading::Library,
    path: PathBuf,
}

#[cfg(feature = "loader")]
impl LibraryHandle {
    /// Open `path` with the host dynamic loader.
    ///
    /// # Safety
    ///
    /// The caller must trust the library and keep its exported ABI valid.
    pub unsafe fn open(path: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let path = path.as_ref();
        let library = unsafe { libloading::Library::new(path) }?;
        Ok(Self {
            library,
            path: path.to_path_buf(),
        })
    }

    /// The path this handle loaded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the image is mapped in this process right now.
    pub fn is_mapped(&self) -> bool {
        library_is_mapped(&self.path)
    }

    /// Look up a symbol in the loaded library.
    ///
    /// # Safety
    ///
    /// The symbol's type must match its exported ABI and stay valid while the
    /// library is loaded.
    pub unsafe fn get<T>(&self, symbol: &[u8]) -> Result<LibrarySymbol<'_, T>, LibraryError> {
        unsafe { self.library.get(symbol) }
    }
}

/// A source of mapped-image facts. Tests supply a simulated handle;
/// production uses [`OsImageProbe`].
pub trait ImageProbe {
    /// Whether `path` is mapped in this process.
    fn is_mapped(&self, path: &Path) -> bool;
}

/// The real OS probe.
#[derive(Clone, Copy, Debug, Default)]
pub struct OsImageProbe;

impl ImageProbe for OsImageProbe {
    fn is_mapped(&self, path: &Path) -> bool {
        os_library_is_mapped(path)
    }
}

/// Whether `path` is mapped in this process right now.
pub fn library_is_mapped(path: &Path) -> bool {
    OsImageProbe.is_mapped(path)
}

/// A retired image is still mapped after its handle was dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StillMapped {
    /// The staged path that is still mapped.
    pub path: PathBuf,
}

impl std::fmt::Display for StillMapped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "old library image is still mapped at {}",
            self.path.display()
        )
    }
}

impl std::error::Error for StillMapped {}

/// Paths of retired images that were still mapped when their handle dropped.
///
/// A reloader records a generation path here when unloading leaves it mapped.
/// Before the next load, [`UnloadTracker::check`] asks the probe whether each
/// path is gone. A path that is still mapped refuses the load; a path that is
/// now unmapped clears and its staged file is removed.
#[derive(Debug, Default)]
pub struct UnloadTracker {
    still_mapped: Mutex<Vec<PathBuf>>,
}

impl UnloadTracker {
    /// Create an empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Remember a retired image that was still mapped after its handle drop.
    pub fn record(&self, path: PathBuf) {
        let mut paths = self
            .still_mapped
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !paths.contains(&path) {
            paths.push(path);
        }
    }

    /// Check every recorded path with `probe`.
    ///
    /// Unmapped paths are removed from the tracker and their staged files are
    /// cleaned. If any path is still mapped, the first one is returned as an
    /// error and every still-mapped path stays recorded.
    pub fn check(&self, probe: &impl ImageProbe) -> Result<(), StillMapped> {
        let mut paths = self
            .still_mapped
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut retained = Vec::new();
        let mut first = None;
        for path in paths.drain(..) {
            if probe.is_mapped(&path) {
                if first.is_none() {
                    first = Some(StillMapped { path: path.clone() });
                }
                retained.push(path);
            } else {
                let _ = remove_library_file(&path);
            }
        }
        *paths = retained;
        match first {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// The paths currently recorded as still mapped.
    pub fn still_mapped(&self) -> Vec<PathBuf> {
        self.still_mapped
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Normalize a path for mapped-image comparisons.
fn image_key(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = fs::canonicalize(&absolute).unwrap_or(absolute);
    strip_verbatim(canonical)
}

#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let Some(rest) = units.strip_prefix(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
    else {
        return path;
    };
    let unc: [u16; 4] = [b'U' as u16, b'N' as u16, b'C' as u16, b'\\' as u16];
    if let Some(unc_rest) = rest.strip_prefix(&unc) {
        let mut out = Vec::with_capacity(unc_rest.len() + 2);
        out.extend_from_slice(&[b'\\' as u16, b'\\' as u16]);
        out.extend_from_slice(unc_rest);
        return PathBuf::from(OsString::from_wide(&out));
    }
    // Only a drive-letter path (`\\?\C:\...`) becomes a normal path. A
    // volume path (`\\?\Volume{...}\...`) must keep its verbatim prefix,
    // because removing the prefix would make the path relative.
    let drive_letter = rest.first().copied().is_some_and(|unit| {
        (b'A' as u16..=b'Z' as u16).contains(&unit) || (b'a' as u16..=b'z' as u16).contains(&unit)
    });
    if drive_letter && rest.len() >= 3 && rest[1] == b':' as u16 && rest[2] == b'\\' as u16 {
        return PathBuf::from(OsString::from_wide(rest));
    }
    path
}

#[cfg(not(windows))]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    path
}

#[cfg(target_os = "linux")]
fn os_library_is_mapped(path: &Path) -> bool {
    let key = image_key(path);
    let Ok(maps) = fs::read_to_string("/proc/self/maps") else {
        return false;
    };
    for line in maps.lines() {
        let Some(raw) = maps_path(line) else {
            continue;
        };
        let raw = raw.strip_suffix(" (deleted)").unwrap_or(raw);
        let decoded = unescape_maps_path(raw);
        if image_key(Path::new(&decoded)) == key {
            return true;
        }
    }
    false
}

/// Read the pathname field of one `/proc/self/maps` line.
#[cfg(target_os = "linux")]
fn maps_path(line: &str) -> Option<&str> {
    let mut rest = line;
    for _ in 0..5 {
        rest = rest.trim_start();
        let end = rest.find(|character: char| character.is_ascii_whitespace())?;
        rest = &rest[end..];
    }
    let path = rest.trim_start();
    if !path.starts_with('/') {
        return None;
    }
    Some(path.trim_end())
}

/// Decode the octal escapes `/proc/self/maps` uses for spaces and newlines.
#[cfg(target_os = "linux")]
fn unescape_maps_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 3 < bytes.len() {
            let octal = &path[index + 1..index + 4];
            if octal.bytes().all(|byte| (b'0'..=b'7').contains(&byte)) {
                if let Ok(value) = u8::from_str_radix(octal, 8) {
                    out.push(value);
                    index += 4;
                    continue;
                }
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(target_os = "macos")]
fn os_library_is_mapped(path: &Path) -> bool {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;

    #[link(name = "System")]
    extern "C" {
        fn _dyld_image_count() -> u32;
        fn _dyld_get_image_name(index: u32) -> *const std::ffi::c_char;
    }

    let key = image_key(path);
    let count = unsafe { _dyld_image_count() };
    for index in 0..count {
        let name = unsafe { _dyld_get_image_name(index) };
        if name.is_null() {
            continue;
        }
        let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
        let candidate = Path::new(std::ffi::OsStr::from_bytes(bytes));
        if image_key(candidate) == key {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn os_library_is_mapped(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> *mut std::ffi::c_void;
    }

    let key = image_key(path);
    let mut wide: Vec<u16> = key.as_os_str().encode_wide().collect();
    wide.push(0);
    !unsafe { GetModuleHandleW(wide.as_ptr()) }.is_null()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn os_library_is_mapped(_path: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn strip_verbatim_keeps_unc_and_non_unicode_paths_intact() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\C:\work\guest.dll")),
            PathBuf::from(r"C:\work\guest.dll")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\server\share\guest.dll")),
            PathBuf::from(r"\\server\share\guest.dll")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\Volume{0123}\guest.dll")),
            PathBuf::from(r"\\?\Volume{0123}\guest.dll")
        );

        let verbatim: Vec<u16> = r"\\?\C:\work\".encode_utf16().collect();
        let mut wide = verbatim.clone();
        wide.push(0xD800);
        wide.extend(r".dll".encode_utf16());
        let stripped = strip_verbatim(PathBuf::from(OsString::from_wide(&wide)));
        let mut expected: Vec<u16> = r"C:\work\".encode_utf16().collect();
        expected.extend_from_slice(&wide[verbatim.len()..]);
        assert_eq!(
            stripped,
            PathBuf::from(OsString::from_wide(&expected)),
            "a valid Windows path can contain an unpaired surrogate"
        );
    }
}
