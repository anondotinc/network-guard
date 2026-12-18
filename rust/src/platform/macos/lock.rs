//! Match the Swift helper's per-user connection lock across build channels.
//! Never use the caller's working directory or a shared /tmp fallback.
use crate::error::{HelperError, Result};
use crate::router::LockGuard;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

const NAME: &str = "inc.anon.network_helper.connect.lock";

pub fn connection() -> Result<Option<LockGuard>> {
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: confstr writes at most buf.len() bytes including a trailing NUL.
    let count = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr().cast(), buf.len()) };
    if count <= 1 || count > buf.len() {
        return Err(HelperError::ProviderUnavailable);
    }
    let directory = Path::new(OsStr::from_bytes(&buf[..count - 1]));
    exclusive(directory).map(|file| Some(Box::new(file) as LockGuard))
}

#[derive(Debug)]
struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: our descriptor is still open. Release explicitly, even if
        // another thread just forked and its exec has not yet closed the fd.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

fn exclusive(directory: &Path) -> Result<Held> {
    let unavailable = HelperError::ProviderUnavailable;
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let dir = fs::symlink_metadata(directory).map_err(|_| unavailable)?;
    if !directory.is_absolute() || !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o022 != 0 {
        return Err(unavailable);
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(directory.join(NAME))
        .map_err(|_| unavailable)?;
    let meta = file.metadata().map_err(|_| unavailable)?;
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 || meta.nlink() != 1 {
        return Err(HelperError::ControlBusy);
    }
    // SAFETY: file owns the descriptor for the lifetime of Held.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(HelperError::ControlBusy);
    }
    Ok(Held(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};

    #[test]
    fn lock_is_exclusive_and_rejects_links_or_shared_paths() {
        let dir = std::env::temp_dir().join(format!("guard-macos-lock-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join(NAME);
        let first = exclusive(&dir).unwrap();
        assert_eq!(exclusive(&dir).unwrap_err(), HelperError::ControlBusy);
        let inherited = first.0.try_clone().unwrap();
        drop(first);
        drop(exclusive(&dir).unwrap());
        drop(inherited);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(exclusive(&dir).unwrap_err(), HelperError::ControlBusy);
        fs::remove_file(&path).unwrap();
        symlink("never-created", &path).unwrap();
        assert_eq!(exclusive(&dir).unwrap_err(), HelperError::ProviderUnavailable);
        assert!(!dir.join("never-created").exists());
        fs::remove_file(path).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(exclusive(&dir).unwrap_err(), HelperError::ProviderUnavailable);
        fs::remove_dir(dir).unwrap();
    }
}
