//! Synthetic installations only. No provider app or system preferences are touched.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

const SERVICE: &str = "01234567-89ab-4def-8123-456789abcdef";

struct Fake {
    verified: RefCell<Vec<(&'static str, &'static str, &'static str)>>,
    versions: RefCell<Vec<String>>,
    commands: RefCell<Vec<String>>,
    replies: RefCell<VecDeque<&'static str>>,
    fail_at: Option<usize>,
    unsupported: bool,
    service: &'static str,
}

impl System for Fake {
    fn verify(&self, code: Signed) -> Result<()> {
        let mut calls = self.verified.borrow_mut();
        calls.push((code.path, code.identifier, code.team));
        if self.fail_at == Some(calls.len()) {
            return Err(HelperError::UntrustedInstallation);
        }
        Ok(())
    }
    fn require_version(&self, app: &str, version: &str) -> Result<()> {
        self.versions.borrow_mut().push(format!("{app} {version}"));
        if self.unsupported {
            return Err(HelperError::UnsupportedProviderVersion);
        }
        Ok(())
    }
    fn proton_service(&self) -> Result<String> {
        assert_eq!(*self.versions.borrow(), ["/Applications/ProtonVPN.app 6.5.1"]);
        Ok(self.service.to_owned())
    }
    fn run(&self, path: &str, args: &[&str], limits: Limits) -> Result<Vec<u8>> {
        assert_eq!(limits.output, 65_536);
        self.commands.borrow_mut().push(format!("{}s {path} {}", limits.timeout.as_secs(), args.join(" ")));
        Ok(self.replies.borrow_mut().pop_front().expect("unexpected command").into())
    }
}

fn fake(provider: Provider, replies: &[&'static str]) -> MacAdapter<Fake> {
    MacAdapter {
        provider,
        system: Fake {
            verified: RefCell::default(),
            versions: RefCell::default(),
            commands: RefCell::default(),
            replies: RefCell::new(replies.iter().copied().collect()),
            fail_at: None,
            unsupported: false,
            service: SERVICE,
        },
    }
}

#[test]
fn mullvad_revalidates_before_control_and_reads_back_status() {
    let vpn = fake(Provider::Mullvad, &[r#"{"state":"disconnected"}"#, "", r#"{"state":"connecting","details":"synthetic"}"#]);
    let reply = vpn.connect().unwrap();
    assert_eq!(reply.tunnel, "connecting");
    assert_eq!(reply.provider_version.as_deref(), Some("2026.4"));
    assert_eq!(reply.installation, "verified-local-signature");
    assert!(!reply.to_json().to_string().contains("synthetic"));
    assert_eq!(*vpn.system.verified.borrow(), [("/Applications/Mullvad VPN.app/Contents/Resources/mullvad", "mullvad", "CKG9MXH72F"); 3]);
    assert_eq!(*vpn.system.versions.borrow(), ["/Applications/Mullvad VPN.app 2026.4"; 3]);
    assert_eq!(
        *vpn.system.commands.borrow(),
        [
            "3s /Applications/Mullvad VPN.app/Contents/Resources/mullvad status --json",
            "3s /Applications/Mullvad VPN.app/Contents/Resources/mullvad connect",
            "3s /Applications/Mullvad VPN.app/Contents/Resources/mullvad status --json",
        ]
    );
}

#[test]
fn legacy_control_never_consults_the_other_daemon() {
    let vpn = fake(Provider::Mullvad, &[r#"{"state":"disconnected"}"#]);
    assert_eq!(vpn.legacy_connect(|| false), Err(HelperError::ProviderConflict));
    assert_eq!(vpn.system.commands.borrow().len(), 1);

    let connected = fake(Provider::Mullvad, &[r#"{"state":"connected"}"#]);
    assert_eq!(connected.legacy_connect(|| panic!("no check needed")).unwrap().tunnel, "connected");
}

#[test]
fn ivpn_checks_both_signatures_and_only_uses_last_profile() {
    let vpn = fake(Provider::Ivpn, &["VPN : DISCONNECTED", "", "VPN : CONNECTED"]);
    assert_eq!(vpn.connect().unwrap().tunnel, "connected");
    let verified = vpn.system.verified.borrow();
    assert_eq!(verified.len(), 6);
    for pair in verified.chunks_exact(2) {
        assert_eq!(
            pair,
            [
                ("/Applications/IVPN.app", "com.electron.ivpn-ui", "WQXXM75BYN"),
                ("/Applications/IVPN.app/Contents/MacOS/cli/ivpn", "ivpn", "WQXXM75BYN"),
            ]
        );
    }
    assert_eq!(*vpn.system.versions.borrow(), ["/Applications/IVPN.app 3.15.15"; 3]);
    assert_eq!(
        *vpn.system.commands.borrow(),
        [
            "3s /Applications/IVPN.app/Contents/MacOS/cli/ivpn status",
            "18s /Applications/IVPN.app/Contents/MacOS/cli/ivpn connect -last",
            "3s /Applications/IVPN.app/Contents/MacOS/cli/ivpn status",
        ]
    );
}

#[test]
fn failed_revalidation_or_unhealthy_connection_blocks_the_mutation() {
    let mut vpn = fake(Provider::Ivpn, &["VPN : DISCONNECTED"]);
    vpn.system.fail_at = Some(4); // CLI changed between status and connect.
    assert_eq!(vpn.connect(), Err(HelperError::UntrustedInstallation));
    assert_eq!(vpn.system.commands.borrow().len(), 1);

    for output in ["VPN : PAUSED", "VPN : CONNECTED\nWARNING! Unhealthy Connection", "VPN : EXITING"] {
        assert_eq!(fake(Provider::Ivpn, &[output]).connect(), Err(HelperError::ProviderUnavailable));
    }
    for provider in [Provider::Ivpn, Provider::Mullvad, Provider::ProtonVpn] {
        let mut vpn = fake(provider, &[]);
        vpn.system.unsupported = true;
        assert_eq!(vpn.status(), Err(HelperError::UnsupportedProviderVersion));
    }
}

#[test]
fn launch_only_uses_open_and_never_connects() {
    for (provider, path, identifier, team) in [
        (Provider::NordVpn, "/Applications/NordVPN.app", "com.nordvpn.macos", "W5W395V82Y"),
        (Provider::ProtonVpn, "/Applications/ProtonVPN.app", "ch.protonvpn.mac", "J6S6Q257EK"),
    ] {
        let vpn = fake(provider, &[""]);
        assert_eq!(vpn.connect(), Err(HelperError::UnsupportedMethod));
        if provider == Provider::NordVpn {
            assert_eq!(vpn.status(), Err(HelperError::UnsupportedMethod));
        }
        vpn.open_app().unwrap();
        assert_eq!(*vpn.system.verified.borrow(), [(path, identifier, team)]);
        assert_eq!(*vpn.system.commands.borrow(), [format!("3s /usr/bin/open -a {path}")]);
        assert!(vpn.system.versions.borrow().is_empty());
    }
    for provider in [Provider::Mullvad, Provider::Ivpn] {
        assert_eq!(fake(provider, &[]).open_app(), Err(HelperError::UnsupportedMethod));
    }
}

#[test]
fn proton_uses_only_the_verified_read_only_service() {
    let mut vpn = fake(Provider::ProtonVpn, &["Connected\nExtended status synthetic-private-data"]);
    vpn.system.service = "--start";
    assert_eq!(vpn.status(), Err(HelperError::ProviderUnavailable));
    assert!(vpn.system.commands.borrow().is_empty());
    let vpn = fake(Provider::ProtonVpn, &["Connected\nExtended status synthetic-private-data"]);
    let reply = vpn.status().unwrap().to_json();
    assert_eq!(reply["tunnel"], "connected");
    assert_eq!(reply["protection"], "unknown");
    assert_eq!(reply["providerVersion"], "6.5.1");
    assert_eq!(*vpn.system.verified.borrow(), [("/Applications/ProtonVPN.app", "ch.protonvpn.mac", "J6S6Q257EK")]);
    assert_eq!(*vpn.system.commands.borrow(), [format!("3s /usr/sbin/scutil --nc status {SERVICE}")]);
    assert!(!reply.to_string().contains("synthetic"));
    assert!(!reply.to_string().contains(SERVICE));
}
