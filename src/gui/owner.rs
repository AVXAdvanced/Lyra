//! Who made a file or folder, to tell Lyra's own from one that another user of
//! this computer put in the same place.

use std::path::Path;

/// Whether `folder` belongs to the user running Lyra, or to whoever owns `app`
/// and so could change Lyra itself anyway. If there's no telling, it doesn't.
#[cfg(unix)]
pub fn is_trusted(folder: &Path, app: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        // in every C library; it can't fail
        safe fn geteuid() -> u32;
    }
    let owner = |path: &Path| std::fs::symlink_metadata(path).ok().map(|m| m.uid());
    trusted(owner(folder), owner(app), geteuid())
}

#[cfg(unix)]
fn trusted(folder: Option<u32>, app: Option<u32>, user: u32) -> bool {
    folder.is_some_and(|owner| owner == user || Some(owner) == app)
}

/// Whether `folder` belongs to whoever owns `app`, and so could change Lyra
/// itself anyway. An update makes both, so they're the same then. If there's
/// no telling, it doesn't.
#[cfg(windows)]
pub fn is_trusted(folder: &Path, app: &Path) -> bool {
    use windows_sys::Win32::Security::EqualSid;
    match (Owner::of(folder), Owner::of(app)) {
        // SAFETY: both are valid for as long as the `Owner`s exist.
        (Some(a), Some(b)) => unsafe { EqualSid(a.sid, b.sid) != 0 },
        _ => false,
    }
}

/// The owner of a file or folder, inside the description it came with.
#[cfg(windows)]
struct Owner {
    sid: windows_sys::Win32::Security::PSID,
    descriptor: windows_sys::Win32::Security::PSECURITY_DESCRIPTOR,
}

#[cfg(windows)]
impl Owner {
    fn of(path: &Path) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::null_mut;
        use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION;

        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut owner = Self { sid: null_mut(), descriptor: null_mut() };
        // SAFETY: the name ends with a zero, both places to write to are valid,
        // and what isn't asked for may be null.
        let error = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner.sid,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut owner.descriptor,
            )
        };
        (error == 0 && !owner.sid.is_null()).then_some(owner)
    }
}

#[cfg(windows)]
impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it for us this way; null is fine.
        unsafe { windows_sys::Win32::Foundation::LocalFree(self.descriptor) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_folders_are_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, app) = (dir.path().join("folder"), dir.path().join("app"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&app, "").unwrap();
        assert!(is_trusted(&folder, &app));
        assert!(!is_trusted(&dir.path().join("missing"), &app));
    }

    #[cfg(unix)]
    #[test]
    fn folders_of_others_are_not() {
        assert!(trusted(Some(501), Some(0), 501));
        assert!(trusted(Some(0), Some(0), 501));
        assert!(!trusted(Some(502), Some(501), 501));
        assert!(!trusted(Some(502), None, 501));
        assert!(!trusted(None, None, 501));
    }
}
