use super::FinanceError;
use std::path::{Path, PathBuf};
pub struct SecretStore {
    directory: PathBuf,
}
impl SecretStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }
    fn path(&self, name: &str) -> Result<PathBuf, FinanceError> {
        if name.is_empty()
            || name.len() > 100
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(FinanceError::invalid("Invalid credential identity."));
        }
        Ok(self.directory.join(format!("{name}.dpapi")))
    }
    pub fn put(&self, name: &str, value: &str) -> Result<(), FinanceError> {
        let path = self.path(name)?;
        let bytes = protect(value.as_bytes(), false)?;
        std::fs::create_dir_all(&self.directory).map_err(|_| failure())?;
        let temp = path.with_extension("new");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&temp).map_err(|_| failure())?;
            f.write_all(&bytes).map_err(|_| failure())?;
            f.sync_all().map_err(|_| failure())?;
        }
        replace(&temp, &path)?;
        Ok(())
    }
    pub fn get(&self, name: &str) -> Result<Option<String>, FinanceError> {
        let path = self.path(name)?;
        if !path.exists() {
            return Ok(None);
        }
        let bytes = std::fs::read(path).map_err(|_| failure())?;
        let mut clear = protect(&bytes, true)?;
        let result = String::from_utf8(clear.clone()).map_err(|_| failure());
        clear.fill(0);
        result.map(Some)
    }
    pub fn remove(&self, name: &str) -> Result<(), FinanceError> {
        let p = self.path(name)?;
        if p.exists() {
            std::fs::remove_file(p).map_err(|_| failure())?;
        }
        Ok(())
    }
}
fn failure() -> FinanceError {
    FinanceError::new(
        "credential_unavailable",
        "Windows could not protect or read the device credential.",
    )
}
#[cfg(windows)]
fn protect(bytes: &[u8], decrypt: bool) -> Result<Vec<u8>, FinanceError> {
    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[link(name = "Crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            a: *const Blob,
            b: *const u16,
            c: *const Blob,
            d: *mut std::ffi::c_void,
            e: *mut std::ffi::c_void,
            f: u32,
            g: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            a: *const Blob,
            b: *mut *mut u16,
            c: *const Blob,
            d: *mut std::ffi::c_void,
            e: *mut std::ffi::c_void,
            f: u32,
            g: *mut Blob,
        ) -> i32;
    }
    #[link(name = "Kernel32")]
    unsafe extern "system" {
        fn LocalFree(p: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }
    let input = Blob {
        len: bytes.len().try_into().map_err(|_| failure())?,
        data: bytes.as_ptr() as *mut u8,
    };
    let mut output = Blob {
        len: 0,
        data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                1,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                1,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(failure());
    }
    let out = unsafe { std::slice::from_raw_parts(output.data, output.len as usize).to_vec() };
    unsafe {
        if decrypt {
            std::slice::from_raw_parts_mut(output.data, output.len as usize).fill(0);
        }
        LocalFree(output.data.cast());
    }
    Ok(out)
}
#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> Result<(), FinanceError> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "Kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(a: *const u16, b: *const u16, flags: u32) -> i32;
    }
    let a = from
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let b = to
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 1 | 8) } == 0 {
        Err(failure())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Result<Vec<u8>, FinanceError> {
    Err(failure())
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> Result<(), FinanceError> {
    std::fs::rename(from, to).map_err(|_| failure())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_secret_roundtrip_has_no_plaintext() {
        let path = std::env::temp_dir().join(format!(
            "cadence-secrets-{}",
            finance_input::opaque().unwrap()
        ));
        let s = SecretStore::new(path.clone());
        s.put("qa", "fixture-device-secret-123").unwrap();
        assert_eq!(
            s.get("qa").unwrap().as_deref(),
            Some("fixture-device-secret-123")
        );
        assert!(!std::fs::read(path.join("qa.dpapi"))
            .unwrap()
            .windows(7)
            .any(|v| v == b"fixture"));
        s.put("qa", "replacement").unwrap();
        assert_eq!(s.get("qa").unwrap().as_deref(), Some("replacement"));
        s.remove("qa").unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
