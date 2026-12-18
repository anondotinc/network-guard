//! The pipe name is only for discovery. Authorize both ends before the hello
//! using the Windows user SID, independent of USERNAME or the claimed role.
use interprocess::local_socket::{prelude::*, Stream};
use interprocess::os::windows::security_descriptor::SecurityDescriptor;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use widestring::{U16CStr, U16CString};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_SUCCESS, HANDLE},
    Security::{
        Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
        GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSID, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
};

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "pipe peer is not this user")
}

/// SAFETY: sid must be a live SID returned by Windows for this call.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: Windows allocates a nul-terminated numeric SID string on success.
    unsafe {
        if sid.is_null() || ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(denied());
        }
        let result = U16CStr::from_ptr_str(text).to_string().map_err(|_| denied());
        LocalFree(text.cast());
        result
    }
}

fn process_sid(process: HANDLE) -> io::Result<String> {
    // TokenUser contains a pointer into the buffer returned by Windows. Keep
    // it aligned and in place until the SID has been copied out.
    #[repr(C)]
    struct Buffer(TOKEN_USER, [u8; SECURITY_MAX_SID_SIZE as usize]);
    let mut token = null_mut();
    let mut len = 0;
    // SAFETY: callers keep the process handle live. The token is owned on
    // success. Buffer is plain data and fits TOKEN_USER and the largest SID.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut buffer = std::mem::MaybeUninit::<Buffer>::uninit();
        if GetTokenInformation(token.as_raw_handle(), TokenUser, buffer.as_mut_ptr().cast(), size_of::<Buffer>() as u32, &mut len) == 0 {
            return Err(io::Error::last_os_error());
        }
        sid_text((*buffer.as_ptr()).0.User.Sid)
    }
}

fn our_sid() -> io::Result<String> {
    // SAFETY: GetCurrentProcess returns a borrowed pseudo-handle.
    process_sid(unsafe { GetCurrentProcess() })
}

pub(super) fn private_descriptor() -> io::Result<SecurityDescriptor> {
    let sid = our_sid()?;
    // Explicit owner, protected DACL, one allow rule. No fallback to the
    // default named-pipe permissions on any failure.
    let sddl = U16CString::from_str(format!("O:{sid}D:P(A;;GA;;;{sid})")).map_err(|_| denied())?;
    SecurityDescriptor::deserialize(&sddl)
}

fn owner_sid(pipe: HANDLE) -> io::Result<String> {
    let (mut owner, mut descriptor) = (null_mut(), null_mut());
    // SAFETY: the stream owns pipe. The owner SID lives in the returned
    // security descriptor, released after copying the SID on every path.
    unsafe {
        let result = GetSecurityInfo(
            pipe,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32));
        }
        let result = sid_text(owner);
        LocalFree(descriptor);
        result
    }
}

pub fn check_peer(conn: &Stream) -> io::Result<()> {
    verify(conn, &our_sid()?)
}

fn verify(conn: &Stream, expected: &str) -> io::Result<()> {
    let Stream::NamedPipe(pipe) = conn;
    // Also bind client trust to the pipe object itself. On the server end
    // the protected DACL has already checked the connecting access token.
    if pipe.inner().is_client() && owner_sid(pipe.as_handle().as_raw_handle())? != expected {
        return Err(denied());
    }
    let pid = conn.peer_creds()?.pid().filter(|pid| *pid != 0).ok_or_else(denied)?;
    // SAFETY: only query access is requested. Hold the process open while
    // checking the token and re-reading the peer ID from this same pipe.
    let process = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(handle)
    };
    if process_sid(process.as_raw_handle())? != expected || conn.peer_creds()?.pid() != Some(pid) {
        return Err(denied());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use interprocess::local_socket::{GenericNamespaced, ListenerOptions};
    use interprocess::os::windows::{local_socket::ListenerOptionsExt, security_descriptor::AsSecurityDescriptorExt};
    use windows_sys::Win32::{
        Security::{GetAce, ACCESS_ALLOWED_ACE, SE_DACL_PROTECTED},
        System::SystemServices::ACCESS_ALLOWED_ACE_TYPE,
    };

    #[test]
    fn private_pipe_requires_same_sid_at_both_ends() -> io::Result<()> {
        let descriptor = private_descriptor()?;
        assert_ne!(descriptor.control_and_revision()?.0 & SE_DACL_PROTECTED, 0);
        let (acl, defaulted) = descriptor.dacl()?.expect("missing DACL");
        assert!(!acl.is_null() && !defaulted);
        // SAFETY: the descriptor owns the owner SID, ACL and the single ACE.
        // Check its type before reading the variable-length SID at SidStart.
        unsafe {
            let expected = our_sid()?;
            assert!(sid_text(descriptor.owner()?.0.cast_mut())? == expected);
            assert_eq!((*acl).AceCount, 1);
            let mut rule = null_mut();
            assert_ne!(GetAce(acl.cast(), 0, &mut rule), 0);
            let ace = rule.cast::<ACCESS_ALLOWED_ACE>();
            assert_eq!(u32::from((*ace).Header.AceType), ACCESS_ALLOWED_ACE_TYPE);
            assert!(sid_text(std::ptr::addr_of_mut!((*ace).SidStart).cast())? == expected);
        }

        // Separate from any running app. No hello or wallet frames needed.
        let name = format!("anon-guard-test-{}", std::process::id()).to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new().name(name.clone()).security_descriptor(descriptor).create_sync()?;
        let client = Stream::connect(name)?;
        let server = listener.accept()?;
        for conn in [&server, &client] {
            check_peer(conn)?;
            assert_eq!(verify(conn, "S-1-0-0").unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        }
        Ok(())
    }
}
