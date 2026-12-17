//! Windows file reads for hot object files.
//!
//! `closed` waits for rustc to close an object file by opening it with an
//! exclusive share mode. `mapped` reads a file through a read-only mapping and
//! falls back to `std::fs::read`.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: *const c_void,
    ) -> Handle;
    fn GetFileSizeEx(handle: Handle, size: *mut i64) -> i32;
    fn ReadFile(
        handle: Handle,
        buffer: *mut u8,
        to_read: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn CreateFileMappingW(
        file: Handle,
        security: *const c_void,
        protect: u32,
        high: u32,
        low: u32,
        name: *const u16,
    ) -> Handle;
    fn MapViewOfFile(
        mapping: Handle,
        access: u32,
        high: u32,
        low: u32,
        bytes: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(address: *const c_void) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

const GENERIC_READ: u32 = 0x8000_0000;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const FILE_SHARE_READ: u32 = 0x1;
const FILE_SHARE_WRITE: u32 = 0x2;
const FILE_SHARE_DELETE: u32 = 0x4;
const PAGE_READONLY: u32 = 0x02;
const FILE_MAP_READ: u32 = 0x0004;
const MAX_OBJECT_BYTES: i64 = 64 * 1024 * 1024;

struct OwnedHandle(Handle);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct MappingView(*mut c_void);

impl Drop for MappingView {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}

fn open(path: &Path, share: u32) -> Option<OwnedHandle> {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null(),
        )
    };
    (handle as isize != -1).then_some(OwnedHandle(handle))
}

pub(super) fn closed(path: &Path) -> Option<Vec<u8>> {
    // Share mode 0 only succeeds after rustc closed the file, so a partial
    // object can never be read while the compiler still writes it.
    let handle = open(path, 0)?;
    unsafe {
        let mut size = 0i64;
        if GetFileSizeEx(handle.0, &mut size) == 0 || size <= 0 || size > MAX_OBJECT_BYTES {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let mut filled = 0usize;
        while filled < bytes.len() {
            let mut read = 0u32;
            let want = (bytes.len() - filled).min(u32::MAX as usize) as u32;
            if ReadFile(
                handle.0,
                bytes[filled..].as_mut_ptr(),
                want,
                &mut read,
                std::ptr::null_mut(),
            ) == 0
                || read == 0
            {
                return None;
            }
            filled += read as usize;
        }
        Some(bytes)
    }
}

pub(super) fn mapped(path: &Path) -> Result<Vec<u8>, String> {
    let fallback = || std::fs::read(path).map_err(|error| format!("hot object read: {error}"));
    let Some(handle) = open(path, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE) else {
        return fallback();
    };
    let len = match std::fs::metadata(path) {
        Ok(metadata) => metadata.len() as usize,
        Err(error) => return Err(format!("hot object read: {error}")),
    };
    if len == 0 {
        return Ok(Vec::new());
    }
    unsafe {
        let mapping = CreateFileMappingW(
            handle.0,
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        );
        if mapping.is_null() {
            drop(handle);
            return fallback();
        }
        let mapping = OwnedHandle(mapping);
        let view = MapViewOfFile(mapping.0, FILE_MAP_READ, 0, 0, 0);
        if view.is_null() {
            drop(mapping);
            drop(handle);
            return fallback();
        }
        let view = MappingView(view);
        Ok(std::slice::from_raw_parts(view.0 as *const u8, len).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_and_mapped_read_the_same_bytes() {
        let unique = format!(
            "iron-file-read-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::write(&path, b"object-bytes").unwrap();
        assert_eq!(closed(&path).as_deref(), Some(&b"object-bytes"[..]));
        assert_eq!(mapped(&path).unwrap(), b"object-bytes");
        assert_eq!(closed(&path.join("missing")).is_none(), true);
        let _ = std::fs::remove_file(&path);
    }
}
