//! Proton VPN 6.5.1 on macOS. Match only the exact WireGuard service identity.
//! No profile names, provider settings or extended scutil output are retained.
use super::trust::field_matches;
use crate::error::{HelperError, Result};
use crate::wire;
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{Boolean, CFAllocatorRef, CFRange, CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringGetCharacters, CFStringRef};
use std::ptr;

const BUNDLE: &str = "ch.protonvpn.mac.WireGuard-Extension";

// The five read-only functions used by the original Swift adapter, from
// SCPreferences.h, SCPreferencesPath.h and SCNetworkConfiguration.h.
#[link(name = "SystemConfiguration", kind = "framework")]
extern "C" {
    fn SCPreferencesCreate(allocator: CFAllocatorRef, name: CFStringRef, prefs_id: CFStringRef) -> CFTypeRef;
    fn SCPreferencesPathGetValue(prefs: CFTypeRef, path: CFStringRef) -> CFDictionaryRef;
    fn SCNetworkServiceCopyAll(prefs: CFTypeRef) -> CFArrayRef;
    fn SCNetworkServiceGetServiceID(service: CFTypeRef) -> CFStringRef;
    fn SCNetworkServiceGetEnabled(service: CFTypeRef) -> Boolean;
}

fn section(preferences: &CFType, id: &str, section: &str) -> Option<CFDictionary> {
    let path = CFString::new(&format!("/NetworkServices/{id}/{section}"));
    // SAFETY: preferences is a live SCPreferencesRef. A non-null value is
    // borrowed from it. Retain the CF object and verify its runtime type.
    unsafe {
        let value = SCPreferencesPathGetValue(preferences.as_CFTypeRef(), path.as_concrete_TypeRef());
        if value.is_null() {
            return None;
        }
        CFType::wrap_under_get_rule(value.cast()).downcast_into::<CFDictionary>()
    }
}

fn service_component(id: &CFString) -> Result<String> {
    // Filter preference path components before the more restrictive UUID
    // check on the selected service. A service from another app need not
    // have a UUID. Never pass such a name on to scutil.
    let length = id.char_len();
    if !(1..=256).contains(&length) {
        return Err(HelperError::ProviderUnavailable);
    }
    let mut units = vec![0; length as usize];
    // SAFETY: the full UTF-16 range fits exactly in the allocated buffer.
    unsafe { CFStringGetCharacters(id.as_concrete_TypeRef(), CFRange { location: 0, length }, units.as_mut_ptr()) };
    let value = String::from_utf16(&units).map_err(|_| HelperError::ProviderUnavailable)?;
    if value.contains(['/', '\0']) || value == "." || value == ".." {
        return Err(HelperError::ProviderUnavailable);
    }
    Ok(value)
}

fn is_proton(interface: &CFDictionary) -> bool {
    field_matches(interface, "Type", "VPN") && field_matches(interface, "SubType", "ch.protonvpn.mac")
}

struct Candidate {
    id: String,
    wireguard: bool,
    enabled: bool,
}

fn select(mut candidates: Vec<Candidate>) -> Result<String> {
    if candidates.len() == 1 {
        let candidate = candidates.remove(0);
        if candidate.enabled && candidate.wireguard && wire::is_uuid(&candidate.id) {
            return Ok(candidate.id);
        }
    }
    Err(HelperError::ProviderUnavailable)
}

pub(super) fn service_id() -> Result<String> {
    let name = CFString::from_static_string("Anon Network Guard");
    // SAFETY: the name is live for the call, null selects default preferences,
    // and each non-null Create/Copy return is transferred to one CF owner.
    let (preferences, services) = unsafe {
        let prefs = SCPreferencesCreate(ptr::null(), name.as_concrete_TypeRef(), ptr::null());
        if prefs.is_null() {
            return Err(HelperError::ProviderUnavailable);
        }
        let preferences = CFType::wrap_under_create_rule(prefs);
        let list = SCNetworkServiceCopyAll(prefs);
        if list.is_null() {
            return Err(HelperError::ProviderUnavailable);
        }
        (preferences, CFArray::wrap_under_create_rule(list))
    };

    let mut candidates = Vec::new();
    for service in services.iter() {
        // SAFETY: SCNetworkServiceCopyAll retains an array of SCNetworkService
        // references. The array remains live until after this loop.
        let id = unsafe {
            let value = SCNetworkServiceGetServiceID(*service);
            if value.is_null() {
                continue;
            }
            CFString::wrap_under_get_rule(value)
        };
        let id = service_component(&id)?;
        if !section(&preferences, &id, "Interface").as_ref().is_some_and(is_proton) {
            continue;
        }
        let wireguard = section(&preferences, &id, "VPN").is_some_and(|vpn| field_matches(&vpn, "NEProviderBundleIdentifier", BUNDLE));
        // SAFETY: the service is borrowed from the same live array as above.
        let enabled = unsafe { SCNetworkServiceGetEnabled(*service) } != 0;
        candidates.push(Candidate { id, wireguard, enabled });
    }
    select(candidates)
}

pub(super) fn parse(output: &[u8]) -> Result<&'static str> {
    if output.len() > crate::process::DEFAULT.output {
        return Err(HelperError::UnrecognizedStatus);
    }
    let text = std::str::from_utf8(output).map_err(|_| HelperError::UnrecognizedStatus)?;
    match text.split('\n').next() {
        Some("Connected") => Ok("connected"),
        Some("Disconnected") => Ok("disconnected"),
        Some("Connecting") => Ok("connecting"),
        Some("Disconnecting") => Ok("disconnecting"),
        _ => Err(HelperError::UnrecognizedStatus),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01234567-89AB-4DEF-8123-456789ABCDEF";

    #[test]
    fn service_identity_requires_a_single_enabled_proton_wireguard_profile() {
        let interface = |kind: &str, subtype: &str| {
            CFDictionary::from_CFType_pairs(&[
                (CFString::new("Type"), CFString::new(kind)),
                (CFString::new("SubType"), CFString::new(subtype)),
            ])
            .into_untyped()
        };
        assert!(is_proton(&interface("VPN", "ch.protonvpn.mac")));
        assert!(!is_proton(&interface("Ethernet", "ch.protonvpn.mac")));
        assert!(!is_proton(&interface("VPN", "another.vendor")));
        let valid = || Candidate { id: ID.into(), enabled: true, wireguard: true };
        assert_eq!(select(vec![valid()]).unwrap(), ID);
        for candidates in [
            vec![],
            vec![valid(), valid()],
            vec![Candidate { id: "--start".into(), ..valid() }],
            vec![Candidate { wireguard: false, ..valid() }],
            vec![Candidate { enabled: false, ..valid() }],
            vec![valid(), Candidate { enabled: false, ..valid() }],
        ] {
            assert_eq!(select(candidates), Err(HelperError::ProviderUnavailable));
        }
        assert_eq!(service_component(&CFString::new(ID)).unwrap(), ID);
        for path in ["", "..", "../VPN", "invalid\0id"] {
            assert!(service_component(&CFString::new(path)).is_err());
        }
    }

    #[test]
    fn only_an_exact_first_line_of_bounded_utf8_can_report_state() {
        for state in ["Connected", "Disconnected", "Connecting", "Disconnecting"] {
            assert_eq!(parse(format!("{state}\nsynthetic").as_bytes()).unwrap(), state.to_lowercase());
        }
        for unknown in ["", "connected", " Connected", "Connected extra", "\nConnected", "Unknown"] {
            assert_eq!(parse(unknown.as_bytes()), Err(HelperError::UnrecognizedStatus));
        }
        assert!(parse(b"Connected\n\xff").is_err());
        assert!(parse(&[b'a'; 65537]).is_err());
    }
}
