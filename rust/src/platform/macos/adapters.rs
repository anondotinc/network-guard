//! Exact distribution identities and operations from MullvadReader,
//! IVPNAdapter, NordVPNAdapter and ProtonVPNAdapter in NetworkHelperCore.
//! A request may select an enrolled provider, never an executable or argument.
use super::{lock, proton, trust};
use crate::error::{HelperError, Result};
use crate::process::{self, Limits};
use crate::provider::{ensure_connected, Adapter, Adapters, LegacyControl, Provider, Snapshot};
use crate::{status, wire};
use std::path::Path;
use std::time::Duration;
use trust::Signed;

const MULLVAD_APP: &str = "/Applications/Mullvad VPN.app";
const MULLVAD_CLI: Signed =
    Signed { path: "/Applications/Mullvad VPN.app/Contents/Resources/mullvad", identifier: "mullvad", team: "CKG9MXH72F" };
const IVPN_APP: Signed = Signed { path: "/Applications/IVPN.app", identifier: "com.electron.ivpn-ui", team: "WQXXM75BYN" };
const IVPN_CLI: Signed = Signed { path: "/Applications/IVPN.app/Contents/MacOS/cli/ivpn", identifier: "ivpn", team: IVPN_APP.team };
const NORDVPN_APP: Signed = Signed { path: "/Applications/NordVPN.app", identifier: "com.nordvpn.macos", team: "W5W395V82Y" };
const PROTON_APP: Signed = Signed { path: "/Applications/ProtonVPN.app", identifier: "ch.protonvpn.mac", team: "J6S6Q257EK" };
const MULLVAD_VERSION: &str = "2026.4";
const IVPN_VERSION: &str = "3.15.15";
const PROTON_STATUS_VERSION: &str = "6.5.1";
const IVPN_CONNECT: Limits = Limits { timeout: Duration::from_secs(18), ..process::DEFAULT };

// A private seam for synthetic tests. Nothing on native messaging can supply
// these dependencies or any of the identities, paths, limits or version pins.
trait System {
    fn verify(&self, code: Signed) -> Result<()>;
    fn require_version(&self, app: &str, version: &str) -> Result<()>;
    fn proton_service(&self) -> Result<String>;
    fn run(&self, path: &str, args: &[&str], limits: Limits) -> Result<Vec<u8>>;
}

struct Darwin;

impl System for Darwin {
    fn verify(&self, code: Signed) -> Result<()> {
        code.verify()
    }

    fn require_version(&self, app: &str, version: &str) -> Result<()> {
        trust::require_version(app, version)
    }

    fn proton_service(&self) -> Result<String> {
        proton::service_id()
    }

    fn run(&self, path: &str, args: &[&str], limits: Limits) -> Result<Vec<u8>> {
        process::run(path, args, limits)
    }
}

struct MacAdapter<S> {
    provider: Provider,
    system: S,
}

impl<S: System> MacAdapter<S> {
    fn command(&self) -> Result<()> {
        // Revalidate immediately before a mutation, even after reading status.
        self.validate()?;
        match self.provider {
            Provider::Mullvad => self.system.run(MULLVAD_CLI.path, &["connect"], process::DEFAULT).map(drop),
            Provider::Ivpn => self.system.run(IVPN_CLI.path, &["connect", "-last"], IVPN_CONNECT).map(drop),
            _ => Err(HelperError::UnsupportedMethod),
        }
    }

    fn legacy_connect(&self, ivpn_absent: impl FnOnce() -> bool) -> Result<Snapshot> {
        // v2 never obtained consent to query an alternate provider's daemon.
        ensure_connected(
            || self.status(),
            || {
                if !ivpn_absent() {
                    return Err(HelperError::ProviderConflict);
                }
                self.command()
            },
        )
    }
}

impl<S: System> Adapter for MacAdapter<S> {
    fn validate(&self) -> Result<()> {
        match self.provider {
            Provider::Mullvad => {
                self.system.verify(MULLVAD_CLI)?;
                self.system.require_version(MULLVAD_APP, MULLVAD_VERSION)
            }
            Provider::Ivpn => {
                self.system.verify(IVPN_APP)?;
                self.system.verify(IVPN_CLI)?;
                self.system.require_version(IVPN_APP.path, IVPN_VERSION)
            }
            Provider::NordVpn => self.system.verify(NORDVPN_APP),
            Provider::ProtonVpn => self.system.verify(PROTON_APP),
        }
    }

    fn status(&self) -> Result<Snapshot> {
        let (version, tunnel) = match self.provider {
            Provider::Mullvad => {
                self.validate()?;
                let bytes = self.system.run(MULLVAD_CLI.path, &["status", "--json"], process::DEFAULT)?;
                (MULLVAD_VERSION, status::mullvad(&bytes)?)
            }
            Provider::Ivpn => {
                self.validate()?;
                let bytes = self.system.run(IVPN_CLI.path, &["status"], process::DEFAULT)?;
                (IVPN_VERSION, status::ivpn(&bytes)?)
            }
            Provider::ProtonVpn => {
                // v5 opens a signed app. Only v6 reads the pinned WireGuard service.
                self.validate()?;
                self.system.require_version(PROTON_APP.path, PROTON_STATUS_VERSION)?;
                let id = self.system.proton_service()?;
                if !wire::is_uuid(&id) {
                    return Err(HelperError::ProviderUnavailable);
                }
                let bytes = self.system.run("/usr/sbin/scutil", &["--nc", "status", &id], process::DEFAULT)?;
                (PROTON_STATUS_VERSION, proton::parse(&bytes)?)
            }
            Provider::NordVpn => return Err(HelperError::UnsupportedMethod),
        };
        Ok(Snapshot { provider: self.provider, installation: "verified-local-signature", provider_version: Some(version.into()), tunnel })
    }

    fn connect(&self) -> Result<Snapshot> {
        if !matches!(self.provider, Provider::Mullvad | Provider::Ivpn) {
            return Err(HelperError::UnsupportedMethod);
        }
        // The shared router already holds the lock and checked the other VPN.
        ensure_connected(|| self.status(), || self.command())
    }

    fn open_app(&self) -> Result<()> {
        let app = match self.provider {
            Provider::NordVpn => NORDVPN_APP,
            Provider::ProtonVpn => PROTON_APP,
            _ => return Err(HelperError::UnsupportedMethod),
        };
        self.validate()?;
        self.system.run("/usr/bin/open", &["-a", app.path], process::DEFAULT).map(drop)
    }
}

#[derive(Default)]
pub struct Live;

impl Live {
    pub fn new() -> Self {
        Self
    }
}

const MULLVAD: MacAdapter<Darwin> = MacAdapter { provider: Provider::Mullvad, system: Darwin };
const IVPN: MacAdapter<Darwin> = MacAdapter { provider: Provider::Ivpn, system: Darwin };
const NORDVPN: MacAdapter<Darwin> = MacAdapter { provider: Provider::NordVpn, system: Darwin };
const PROTON: MacAdapter<Darwin> = MacAdapter { provider: Provider::ProtonVpn, system: Darwin };

impl Adapters for Live {
    fn get(&self, provider: Provider) -> &dyn Adapter {
        match provider {
            Provider::Mullvad => &MULLVAD,
            Provider::Ivpn => &IVPN,
            Provider::NordVpn => &NORDVPN,
            Provider::ProtonVpn => &PROTON,
        }
    }
}

impl LegacyControl for Live {
    fn connect_selected(&self) -> Result<Snapshot> {
        let _guard = lock::connection()?;
        MULLVAD.legacy_connect(|| matches!(Path::new(IVPN_APP.path).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound))
    }
}

#[cfg(test)]
mod tests;
