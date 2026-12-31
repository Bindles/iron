//! Platform checks for mapped generation images.
//!
//! The host can ask whether a generation's mapped image is still present in
//! the process after it was dropped. Linux reads `/proc/self/maps`; macOS asks
//! dyld for loaded image names. Other platforms return `None`.
//!
//! This is a diagnostic, not a proof of memory safety: an image can stay
//! mapped because a runtime thread, TLS destructor or extra reference still
//! pins it, and the host's restart bound is the limit behind that case.

use std::collections::BTreeSet;
use std::path::Path;

/// Count loaded image paths that contain `marker`.
///
/// Returns `None` on platforms without a mapped-image probe.
pub fn mapped_generation_count(marker: &str) -> Option<usize> {
    if marker.is_empty() {
        return None;
    }
    platform_mapped_paths().map(|paths| {
        paths
            .into_iter()
            .filter(|path| path.contains(marker))
            .count()
    })
}

/// Whether the image at `path` is currently mapped in this process.
///
/// The marker is the file name. Staged generation links have unique names, so
/// one file name identifies one loaded generation.
pub fn is_image_mapped(path: &Path) -> Option<bool> {
    let name = path.file_name()?.to_string_lossy();
    mapped_generation_count(&name).map(|count| count > 0)
}

/// Parse the unique file-backed paths in Linux `/proc/self/maps` text.
pub fn parse_linux_maps(maps: &str) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for line in maps.lines() {
        let mut fields = line.splitn(6, ' ');
        let _address = fields.next();
        let _perms = fields.next();
        let _offset = fields.next();
        let _device = fields.next();
        let _inode = fields.next();
        let Some(raw) = fields.next() else {
            continue;
        };
        let path = raw.trim();
        if path.starts_with('/') {
            paths.insert(path.to_string());
        }
    }
    paths.into_iter().collect()
}

fn platform_mapped_paths() -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    {
        let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
        Some(parse_linux_maps(&maps))
    }
    #[cfg(target_os = "macos")]
    {
        Some(macos_image_names())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn macos_image_names() -> Vec<String> {
    use std::ffi::CStr;
    use std::os::raw::c_char;

    extern "C" {
        fn _dyld_image_count() -> u32;
        fn _dyld_get_image_name(index: u32) -> *const c_char;
    }

    let mut names = BTreeSet::new();
    // SAFETY: dyld returns a borrowed C string for each index below the count.
    unsafe {
        let count = _dyld_image_count();
        for index in 0..count {
            let name = _dyld_get_image_name(index);
            if name.is_null() {
                continue;
            }
            let text = CStr::from_ptr(name).to_string_lossy();
            if text.starts_with('/') {
                names.insert(text.into_owned());
            }
        }
    }
    names.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_maps_parser_keeps_unique_file_paths() {
        let maps = "\
55d0-55d4 r--p 00000000 08:02 123 /tmp/libold.so
55d4-55d8 r-xp 00004000 08:02 123 /tmp/libold.so
7f00-7f04 rw-p 00000000 00:00 0
7f10-7f20 r--p 00000000 08:02 456 /tmp/libnew (deleted)
";
        let paths = parse_linux_maps(maps);
        assert_eq!(
            paths,
            vec![
                "/tmp/libnew (deleted)".to_string(),
                "/tmp/libold.so".to_string()
            ]
        );
    }

    #[test]
    fn empty_marker_has_no_probe() {
        assert_eq!(mapped_generation_count(""), None);
    }
}
