# Anon Network Guard

A minimal, local bridge between the Anon wallet extension and your existing VPN
app. The wallet can check the VPN's reported connection state and, with your
separate consent, request a connection using your existing provider settings.

**Published 0.2.0, build 9 · Linux x86-64 and ARM64**

Choose the [Linux archive](https://github.com/anondotinc/network-guard/releases/tag/v0.2.0-9)
for your processor, verify its SHA-256 and follow the [Linux instructions](docs/linux.md).
The signed downloads catalog authenticates the archive hashes.

**Candidate 0.2.0, build 10 · macOS and Windows**

The Rust host now handles native messaging and provider operations on all three
platforms. On macOS the installer still uses AppKit. The optional tray app and
host shim are separate previews. See the [build and test matrix](docs/testing.md).

**Published 0.1.5, build 8 · Chrome on macOS 13+**

The signed, notarized production installer is available from the
[Network Guard setup page](https://anon.inc/setup/network-guard).

The standalone helper stores no wallet keys or account data. It runs on
demand, without an HTTP server, background daemon, telemetry or automatic
updater. The optional tray app serves a local, per-user socket.

**This preview does not block wallet requests or verify browser routing.** A VPN
reporting “connected” is not proof that browser traffic uses its tunnel. Background
requests may continue while the wallet's opening screen waits for a local check.
See the [security boundaries](SECURITY.md) before relying on this tool.

[Setup guide](https://anon.inc/setup/vpn) ·
[Release status](docs/release-checklist.md) ·
[Security reporting](SECURITY.md#reporting) ·
[Contributing](CONTRIBUTING.md)

## What it does

The table describes macOS. On [Linux](docs/linux.md) and [Windows](docs/windows.md),
Mullvad 2026.5 and IVPN 3.15.15 support status and explicit connection requests.
NordVPN and Proton VPN support opening the provider app only. Provider support
depends on the operating system, packaging and verified version. The extension
intersects those limits with the capabilities reported by the helper.

| Provider | Supported preview | Actions and limits |
| --- | --- | --- |
| Mullvad | 2026.4; macOS 14+ | Verify the pinned installation, read local status, request the selected connection. First validation target. |
| IVPN | 3.15.15; limited validation | Read status and connect the last profile. Its daemon may refresh provider information; connecting can also enable IVPN's firewall. |
| NordVPN | Supported website-distributed app; launch only | Open the app after a click. No connection-status verification or auto-connect. |
| Proton VPN | 6.5.1; macOS WireGuard profile | Open the app (Guard 0.1.2+) and check its macOS tunnel state (Guard 0.1.3+). While linked and selected, Anon refreshes on wallet opening and about every 30 seconds. Connect in Proton VPN; no Anon auto-connect. |

Supported versions and signing identities are deliberately narrow. An unsupported
version needs a reviewed Guard update; do not downgrade a VPN to bypass a check.
Install the provider app and manage its account, servers, DNS and split tunneling
in that app. Network Guard never accepts provider credentials or picks a server.

## Install and use

Public source availability is separate from installer availability. Local builds
are **unsigned and not notarized**. Do not treat a successful build or this
repository as a production installer endorsement. Use only a verified release
that has passed the [distribution checklist](docs/release-checklist.md).

1. Install and configure a supported VPN app separately.
2. Open **Anon Network Guard Setup** and choose **Install / Repair**.
3. In Anon's connection settings, choose **Allow local access** and approve
   Chrome's permission prompt.
4. Choose **Verify Network Guard / Recheck** to check the helper and provider.
5. Opt into **Connect when Anon opens** separately, only if you want it.

Unlinking removes the wallet's local-access permission. Setup's **Uninstall**
removes only its owned files and matching Chrome registration. Neither action,
nor closing the wallet, disconnects your VPN or undoes an already requested
connection. Use the provider app to manage that connection.

For repair, updates and registration conflicts, follow the [setup guide](https://anon.inc/setup/vpn).
Installation does not grant Chrome permission, change wallet consent or run a VPN.

In a compatible extension, **Share status with Dashboard** permits the Dashboard
at `https://app.anon.inc` to read a recent connection result and check time.
This switch starts off. Dashboard has no native host registration, provider
controls or direct access to the device socket. Sharing and auto-connect
are separate choices. See [security boundaries](SECURITY.md).

## Review the implementation

The native helper is a short-lived Chrome native-messaging process. Requests use
strict schemas, fixed operations, exact extension identities and bounded output.
There is no arbitrary shell-command or wallet-transaction interface. Signature
checks explicitly prohibit certificate-network access. Unknown state never counts
as a verified connection.

Start with these small review surfaces:

- [Security boundaries and threat model](SECURITY.md)
- [Wire protocol and provider capabilities](docs/protocol.md)
- [Native entry point](rust/src/bin/helper.rs) and [channel identities](rust/src/build_info.rs)
- [Protocol dispatch](rust/src/router.rs) and [platform adapters](rust/src/platform)
- [Optional tray and shim](device/README.md)
- [User-only install, repair and removal](Sources/NetworkHelperSetupCore/Installer.swift)
- [Tests and reproducible checks](docs/testing.md)
- [Source and asset provenance](docs/provenance.md)

Source review, platform signing and file hashes answer different questions.
Published source is not an independent audit or proof that a downloaded binary
matches it. [Release verification](release/README.md) describes the separate checks.

## Build and test

Building on macOS requires Xcode or Apple’s command-line tools, Node.js 22+
and stable Rust. Cargo uses the checked-in lockfiles. Packaged installers
run without developer tools.

```sh
git clone https://github.com/anondotinc/network-guard.git
cd network-guard
rustup target add aarch64-apple-darwin x86_64-apple-darwin
(cd rust && cargo test --locked)
node scripts/check-source.mjs
node --test release/tests/*.test.mjs scripts/*.test.mjs
node scripts/test-native.mjs
node scripts/test-native.mjs -c release
node scripts/build-setup.mjs --channel production
node scripts/test-wire.mjs --channel production
```

Output: `dist/production/Anon Network Guard Setup.app`, with both Apple-silicon and
Intel executables. Build/wire tests do not install, register or invoke a provider.
To create an unsigned engineering disk image, run
`node scripts/build-image.mjs --channel production`. Existing image bytes are
never overwritten; bump the build for a new candidate.

The same source supports development builds with `--channel development`. Each
channel currently accepts exactly one extension ID and has a separate host name
and installation root. See [integration contracts](CONTRACTS.md). A development
installer does not replace production or foreign registrations.

Linux and Windows builds come from the same Rust host in `rust/`, which speaks the
same protocol and passes the same [conformance fixtures](conformance/README.md).
Build and trust details: [Linux](docs/linux.md), [Windows](docs/windows.md).

The [CI workflow](.github/workflows/ci.yml) tests and builds from a checkout without
signing keys, provider accounts or wallet state. It does not publish artifacts.
Cross-compilation is not a substitute for live Intel and clean-Mac acceptance.

## Development install

One command builds and installs the development channel for your macOS user:
host `inc.anon.network_helper.dev`, for the development extension only.

```sh
node scripts/dev.mjs install                    # the standalone Rust helper (default)
node scripts/dev.mjs install --variant device   # the Device Guard app, with its embedded helper
node scripts/dev.mjs install --variant helper    # switch back: stops the app, restores the helper's registration
node scripts/dev.mjs status                     # active variant, versions, whether the app answers
node scripts/dev.mjs rollback                   # the previous helper version, or the previous app build
node scripts/dev.mjs uninstall                  # removes the app, and the helper if dev.mjs installed it
```

- **`helper`** (legacy CLI alias and state key `swift`) builds the development Setup app and installs its helper with the
  same installer as the Setup window, without the window. It keeps earlier
  versions for `rollback`. Then it runs a real v8 `describe` against the
  registered host path.
- **`device`** builds the [Device Guard app](device/README.md) and installs it
  as `~/Applications/Anon Network Guard Dev.app`. It signs ad hoc unless
  `SIGN_IDENTITY` is set. It saves the helper's host manifest, points the host
  at the app's shim, and registers the app's LaunchAgent login item. Then it
  starts the app with v9 `openApp`. The app answers v1–v8 through its own
  signed Rust helper. A pre-0.2.0 bundle may require the standalone install. It keeps
  up to three earlier app builds for `rollback`, one copy of each; reinstalling
  the build that is already installed saves nothing.
- **Switching back to `helper`** turns the app's login item off, whether this
  script or the app's tray menu turned it on. A device install that switched
  the host but could not start or verify the app switches back the same way,
  and says so. If start at login can't be turned on, the install says why and
  goes on.
- **`uninstall`** removes the app, its backups, its login item and its run
  directory, and gives the host back to the helper. It removes the development
  helper installation (every version, and its registration) only when
  `dev.mjs` created it in a home that had none. An installation from the
  Setup window stays; its Uninstall button removes it.
- **`--from <path>`** installs a prebuilt `Anon Network Guard Setup.app` or
  `Anon Network Guard Dev.app` instead of building. `--no-login-item` skips
  the login item.
- **Paths.** Every path follows `HOME`, or `--home`, plus `--applications`. A
  temporary home gives a fully separate install. macOS registers login items
  per account, not per home, so a temporary home never gets one. Verification
  sends only `describe` and `appStatus`, never a provider operation.

To try the device variant end to end without touching your own install, use a
temporary home. The following checks exercise the app, the shim and the
standalone installer with no provider operations or login registration.

```sh
DEV_HOME="$(mktemp -d)"
ANON_GUARD_NO_TRAY=1 node scripts/dev.mjs install --variant device --no-login-item --home "$DEV_HOME"
node scripts/dev.mjs status --home "$DEV_HOME"
node scripts/dev.mjs install --variant helper --home "$DEV_HOME"
node scripts/dev.mjs uninstall --home "$DEV_HOME"
```

## Versions and repository scope

[`BuildVersion.swift`](Sources/NetworkHelperCore/BuildVersion.swift) is the single
version/build source. Bump the semantic version for user-visible changes and the
build integer for each new installer candidate. See [changes](CHANGELOG.md).
The maintained branch is `master`; release tags identify approved immutable builds.

- `Sources/`, `Tests/`, `scripts/`: macOS setup app, reference tests and local verification.
- `rust/`: the native host for all platforms and Linux and Windows setup programs.
- `device/`: the Device Guard app and its Chrome host shim (bridge mode, v9).
- `spikes/device-guard/`: the M0 spike and its platform findings, kept as history.
- `conformance/`: wire fixtures every helper must pass.
- `release/`: optional maintainer tooling for Guard releases and Anon's Android
  APK/catalog pipeline. It is **not installed with the helper** and is not needed
  for VPN checks. Publication is explicit and dry-run-first.
- `assets/`: the official installer icon with its separate license.

## License

Anon-owned helper, setup and tooling code is [MIT licensed](LICENSE).
The Anon icon is **not covered by that MIT grant**: its original source license
and provenance are in [assets/README.md](assets/README.md) and [assets/LICENSE](assets/LICENSE).
No trademark rights are granted. Vendor VPN apps are separately installed and are
not bundled. This repository does not change the wallet's license.
