//! Offline validation for one fixed executable or bundle, followed (where
//! required) by an exact version check. No shell or provider code is involved.
use crate::error::{HelperError, Result};
use core_foundation::base::{CFType, TCFType};
use core_foundation::data::CFData;
use core_foundation::dictionary::CFDictionary;
use core_foundation::propertylist::{self, CFPropertyList};
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use security_framework_sys::code_signing::{
    kSecCSCheckAllArchitectures, kSecCSNoNetworkAccess, kSecCSStrictValidate, SecRequirementCreateWithString, SecStaticCodeCheckValidity,
    SecStaticCodeCreateWithPath,
};
use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::ptr;

#[derive(Clone, Copy)]
pub(super) struct Signed {
    pub path: &'static str,
    pub identifier: &'static str,
    pub team: &'static str,
}

impl Signed {
    pub fn verify(self) -> Result<()> {
        let path = Path::new(self.path);
        let directory = self.path.ends_with(".app");
        check_path(path, directory)?;
        let url = CFURL::from_path(path, directory).ok_or(HelperError::UntrustedInstallation)?;
        let expression = CFString::new(&format!(
            "anchor apple generic and identifier \"{}\" and certificate leaf[subject.OU] = \"{}\"",
            self.identifier, self.team
        ));
        validate_signature(&url, &expression)
    }
}

fn check_path(path: &Path, directory: bool) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|err| match err.kind() {
        ErrorKind::NotFound => HelperError::NotInstalled,
        _ => HelperError::UntrustedInstallation,
    })?;
    let correct_type = if directory { metadata.is_dir() } else { metadata.is_file() && metadata.permissions().mode() & 0o111 != 0 };
    if !correct_type || !path.is_absolute() || !path.canonicalize().is_ok_and(|resolved| resolved == path) {
        return Err(HelperError::UntrustedInstallation);
    }
    if !directory {
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| HelperError::UntrustedInstallation)?;
        // SAFETY: name is a live, NUL-terminated path. A mode bit for a
        // different user alone does not make a CLI executable by this user.
        if unsafe { libc::access(name.as_ptr(), libc::X_OK) } != 0 {
            return Err(HelperError::UntrustedInstallation);
        }
    }
    Ok(())
}

fn validate_signature(url: &CFURL, expression: &CFString) -> Result<()> {
    let mut code = ptr::null_mut();
    let mut requirement = ptr::null_mut();
    // SAFETY: both Create APIs return retained CF objects on success. Each
    // owner releases its reference on every exit path, after validation.
    unsafe {
        if SecStaticCodeCreateWithPath(url.as_concrete_TypeRef(), 0, &mut code) != 0 || code.is_null() {
            return Err(HelperError::UntrustedInstallation);
        }
        let _code_owner = CFType::wrap_under_create_rule(code.cast());
        if SecRequirementCreateWithString(expression.as_concrete_TypeRef(), 0, &mut requirement) != 0 || requirement.is_null() {
            return Err(HelperError::UntrustedInstallation);
        }
        let _requirement_owner = CFType::wrap_under_create_rule(requirement.cast());
        let flags = kSecCSStrictValidate | kSecCSCheckAllArchitectures | kSecCSNoNetworkAccess;
        if SecStaticCodeCheckValidity(code, flags, requirement) != 0 {
            return Err(HelperError::UntrustedInstallation);
        }
    }
    Ok(())
}

/// Compare CF strings without converting non-string values or accepting a
/// truncated C string. Both callers supply dictionaries of plist values.
pub(super) fn field_matches(dict: &CFDictionary, key: &str, expected: &str) -> bool {
    let key = CFString::new(key);
    let Some(value) = dict.find(key.as_CFTypeRef()) else { return false };
    // SAFETY: a property-list dictionary holds CF objects for its lifetime.
    let value = unsafe { CFType::wrap_under_get_rule(*value) };
    value.downcast_into::<CFString>().is_some_and(|actual| actual == expected)
}

pub(super) fn require_version(app: &str, expected: &str) -> Result<()> {
    const MAX_PLIST: u64 = 4 * 1024 * 1024;
    let unsupported = HelperError::UnsupportedProviderVersion;
    let path = Path::new(app).join("Contents/Info.plist");
    if !path.canonicalize().is_ok_and(|resolved| resolved == path) {
        return Err(unsupported);
    }
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(|_| unsupported)?;
    let meta = file.metadata().map_err(|_| unsupported)?;
    if !meta.is_file() || meta.len() > MAX_PLIST {
        return Err(unsupported);
    }
    let mut bytes = Vec::new();
    file.take(MAX_PLIST + 1).read_to_end(&mut bytes).map_err(|_| unsupported)?;
    if bytes.len() as u64 > MAX_PLIST || !version_matches(&bytes, expected) {
        return Err(unsupported);
    }
    Ok(())
}

fn version_matches(bytes: &[u8], expected: &str) -> bool {
    let Ok((raw, _format)) = propertylist::create_with_data(CFData::from_buffer(bytes), propertylist::kCFPropertyListImmutable) else {
        return false;
    };
    // SAFETY: create_with_data returns an owned CF property list on success.
    let plist = unsafe { CFPropertyList::wrap_under_create_rule(raw) };
    plist.downcast_into::<CFDictionary>().is_some_and(|dict| field_matches(&dict, "CFBundleShortVersionString", expected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn offline_signature_validation_requires_the_exact_requirement() {
        // An OS utility gives us a signed fixture without reading or running
        // any provider or requiring a test signing identity.
        let url = CFURL::from_path("/usr/bin/true", false).unwrap();
        validate_signature(&url, &CFString::new("anchor apple")).unwrap();
        let mismatch =
            CFString::new("anchor apple generic and identifier \"invalid.synthetic\" and certificate leaf[subject.OU] = \"SYNTHETIC\"");
        assert_eq!(validate_signature(&url, &mismatch), Err(HelperError::UntrustedInstallation));
    }

    #[test]
    fn identity_and_version_checks_reject_links_wrong_types_and_unreadable_metadata() {
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!("guard-macos-trust-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let app = base.join("Synthetic.app");
        fs::create_dir(&app).unwrap();
        check_path(&app, true).unwrap();
        let info = app.join("Contents/Info.plist");
        fs::create_dir(info.parent().unwrap()).unwrap();
        assert_eq!(check_path(&info, false), Err(HelperError::NotInstalled));
        let file = base.join("metadata");
        fs::write(&file, b"<plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key><string>6.5.1</string></dict></plist>")
            .unwrap();
        symlink(&file, &info).unwrap();
        assert_eq!(check_path(&info, false), Err(HelperError::UntrustedInstallation));
        assert_eq!(require_version(app.to_str().unwrap(), "6.5.1"), Err(HelperError::UnsupportedProviderVersion));
        fs::remove_file(&info).unwrap();
        fs::rename(&file, &info).unwrap();
        require_version(app.to_str().unwrap(), "6.5.1").unwrap();
        assert_eq!(require_version(app.to_str().unwrap(), "6.5.2"), Err(HelperError::UnsupportedProviderVersion));
        assert_eq!(check_path(&info, false), Err(HelperError::UntrustedInstallation));
        fs::set_permissions(&info, fs::Permissions::from_mode(0o700)).unwrap();
        check_path(&info, false).unwrap();
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn binary_and_xml_versions_are_exact_strings() {
        let key = CFString::new("CFBundleShortVersionString");
        let dict = CFDictionary::from_CFType_pairs(&[(key, CFString::new("3.15.15"))]);
        let binary = propertylist::create_data(dict.as_CFTypeRef(), propertylist::kCFPropertyListBinaryFormat_v1_0).unwrap();
        assert!(version_matches(binary.bytes(), "3.15.15"));
        assert!(!version_matches(binary.bytes(), "3.15.1"));
        assert!(!version_matches(b"not a property list", "1"));
        assert!(!version_matches(b"<plist><dict><key>CFBundleShortVersionString</key><integer>1</integer></dict></plist>", "1"));
    }
}
