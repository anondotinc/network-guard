# Network Guard on Windows

The Windows helper shares the Rust core in [`rust/`](../rust) with [Linux](linux.md)
and passes the same [conformance fixtures](../conformance/README.md). This page
covers what differs on Windows.

## Supported systems

- Windows 10 22H2 and Windows 11, x86_64 and arm64. The C runtime is linked
  statically, so no Visual C++ redistributable is needed.
- Google Chrome, Microsoft Edge, Brave and Chromium running the Chrome Web Store
  build of Anon (the extension ID is the same in all four).

## Providers

Checked against each vendor's official Windows installer in September 2026.
All four sign with EV certificates. Publishers are pinned by name, not
thumbprint, so routine certificate renewals keep working.

| Provider | Runs | Publisher (O = CN) | Pinned from | What the helper does |
| --- | --- | --- | --- | --- |
| Mullvad | `Mullvad VPN\resources\mullvad.exe` | Mullvad VPN AB | `Mullvad VPN.exe` 2026.5.0.0 | `status --json`, `connect` |
| IVPN | `IVPN Client\cli\ivpn.exe` | IVPN Limited | `ui\IVPN Client.exe` 3.15.15.0 | `status`, `connect -last` |
| NordVPN | `NordVPN\NordVPN.exe` | nordvpn s.a. | not pinned | opens the app |
| Proton VPN | `Proton\VPN\ProtonVPN.Launcher.exe` | Proton AG | not pinned | opens the app |

Paths are under Program Files. The CLIs aren't version-stamped (Mullvad's reads
0.0.0.0 and IVPN's has no version resource), so the helper verifies the CLI and
the app executable signed with it, and pins the app's version. NordVPN's
installer is a downloader that fetches the app at install time, so its in-app
path comes from NordVPN's documentation and needs a check on a real install.
Proton has no CLI on Windows.

## Trusting a provider app

Before running any provider program the helper requires all of the following,
and fails closed otherwise:

1. The program is at a fixed path under Program Files (from the shell's known
   folder, not the environment). Callers can only choose a provider.
2. No component of that path is a reparse point (symlink or junction).
3. The file and every folder above it, up to Program Files, is owned by
   Administrators, SYSTEM or TrustedInstaller, and no access rule grants write,
   delete or permission changes to Everyone, Authenticated Users, Users,
   Interactive, or the current user. So only an administrator can replace it.
4. `WinVerifyTrust` accepts its Authenticode signature, with revocation checks
   off and cached URLs only, so verification makes no network request.
5. The leaf certificate's organization and common name match the vendor's
   pinned publisher.
6. For status and connect, a file version is pinned (see Providers).

Snapshots verified this way report `installation: "verified-authenticode"`.

Children run with no shell and no console window, a minimal environment built
from the system's Windows folder (`SystemRoot`, `windir`, `SystemDrive`, `PATH`),
stdin from NUL and stderr discarded, a 3-second deadline (18 seconds for IVPN
connect) and a 64 KiB output cap. Each child runs in a kill-on-close Job Object,
so a timeout ends the whole process tree. Opening a provider's app passes a
short list of profile variables so the app finds the user's settings, and asks
Windows to start it outside Chrome's job where that's allowed, so it outlives
the helper.

Chrome passes the caller origin first and, on Windows, `--parent-window=<handle>`
(0 from a service worker). The helper accepts exactly those two arguments. By
default Chrome starts the host through `cmd.exe /d /s /c "…"` with redirected
pipes; direct `.exe` launch is behind a feature flag and an enterprise policy
that are both off by default. Rust's standard streams read and write raw bytes
on pipes, so the length-prefixed framing needs no text-mode workaround.

## Files

Setup runs as the current user. It never asks for administrator rights,
installs no service, and makes no network requests.

```
%LOCALAPPDATA%\Anon\NetworkGuard\<channel>\installation.json
%LOCALAPPDATA%\Anon\NetworkGuard\<channel>\versions\<version>-<sha256>\anon-network-helper.exe
%LOCALAPPDATA%\Anon\NetworkGuard\<channel>\hosts\<host>.json
HKCU\Software\Google\Chrome\NativeMessagingHosts\<host>     (Chrome, and Brave)
HKCU\Software\Microsoft\Edge\NativeMessagingHosts\<host>
HKCU\Software\Chromium\NativeMessagingHosts\<host>
```

Each registry key's default value is the path of the single host manifest.
Brave has no key of its own on Windows; it reads Chromium's key, then Chrome's.
Edge reads its own key, then Chromium's, then Chrome's.
Setup registers only browsers whose `User Data` folder exists under
`%LOCALAPPDATA%`, and never creates one. The receipt, SHA-256, conflict and
no-recursive-delete rules match Linux and macOS. A registry value that points
anywhere else is another installation's, and is never replaced or removed.
Setup refuses reparse points below `%LOCALAPPDATA%`. The setup lock and the
connection lock are named mutexes in the session's `Local\` namespace.

## Install, repair and update

Extract the whole verified ZIP and open each supported browser once.
Double-click `anon-network-guard-setup.exe` to view the installed version and
browsers. Choose **Install or update**, **Repair this version** or **Uninstall**.
Press Enter to close without making changes. Menu removal requires typing
`REMOVE` to confirm. Setup runs offline under the current user and makes no
Apps & Features entry. Keep the release folder for future maintenance.

Open Network Guard in Anon extension settings to allow local access and
verify the connection. Setup leaves browser permissions and VPN settings
unchanged. PowerShell also supports these individual commands.

| Command from the extracted folder | Effect |
| --- | --- |
| `.\anon-network-guard-setup.exe check` | List installed browsers and compare with the extracted version. |
| `.\anon-network-guard-setup.exe install` | Set up the helper for this user. |
| `.\anon-network-guard-setup.exe repair` | Restore registrations or add another browser from the same release. |
| `.\anon-network-guard-setup.exe update` | Update an existing install from a newly extracted release. Older releases are refused. |
| `.\anon-network-guard-setup.exe uninstall` | Remove this channel for this user. |

## Build and release

On Windows, use Node 22, Rust stable and the matching x86_64 or arm64 MSVC
toolchain. Start in the repository root in PowerShell.

```powershell
Push-Location rust
cargo test --locked
cargo test --locked --features development
Pop-Location
node scripts/build-windows.mjs --channel production
$version = node --input-type=module -e "import {buildVersion as v} from './scripts/version.mjs'; console.log(v.version)"
$build = node --input-type=module -e "import {buildVersion as v} from './scripts/version.mjs'; console.log(v.build)"
$arch = node -p "process.arch === 'x64' ? 'x86_64' : 'arm64'"
$folder = "dist/windows/production/anon-network-guard-$version-windows-$arch"
node release/cli.mjs package-windows --folder $folder --version $version --build-id $build --out dist/windows/package
```

The build checks both executables and native messaging through real pipes
including `--parent-window`. The Rust tests use temporary folders and scratch
HKCU keys. An explicit `NETWORK_GUARD_SETUP_SMOKE=1` on clean GitHub Actions
runners additionally exercises browser registration, repair, update and removal.
The default package is a local test ZIP.

Use `--channel development` for the unpacked extension. Add `--with-device`
to stage a separate tray and host preview under `dist/device/windows` and
check its version, origin and manifest. The clean CI smoke also exercises
headless startup, bridge and shutdown. Setup registers the helper directly.
The preview stays out of the ZIP and browser registration.

Cross-builds require the target MSVC linker and libraries. Add
`--cross-arch arm64` or `--cross-arch x86_64` for static staging under
`dist/cross`. Transfer that tree into the same checkout on the target and
replace `--cross-arch <arch>` with `--verify-cross` to run the native checks.
Keep the same channel and preview flags.

### Signing the release

Run this on a trusted Windows release workstation from the reviewed production
commit. Use the native build for the target CPU, the Windows SDK SignTool and
an up-to-date `osslsigncode` with the public CA trust store configured. Check
the two preflight hashes against the reviewed build before signing. CI runs
only this offline preflight. No CI credentials or long-lived keys are needed.

```powershell
node scripts/build-windows.mjs --channel production
# Use the exact staging directory printed by the build for $folder.
node scripts/sign-windows.mjs --folder $folder
```

Set `$signtool` to the absolute SDK executable path and `$publisher` to the
approved certificate common name. Choose a **new** output folder per build
and architecture. Use exactly one of these commands.

```powershell
# Existing public code signing certificate in CurrentUser\My (hardware-backed keys supported).
node scripts/sign-windows.mjs --execute --folder $folder --out $verified --signtool $signtool --signer-subject $publisher --thumbprint $thumbprint

# Microsoft Artifact Signing with a Public Trust profile.
node scripts/sign-windows.mjs --execute --folder $folder --out $verified --signtool $signtool --signer-subject $publisher --dlib $dlib --metadata $metadata
```

For Microsoft Artifact Signing, complete organization validation, assign the
operator the Certificate Profile Signer role scoped to this profile and
authenticate locally. Follow the [Microsoft SignTool integration](https://learn.microsoft.com/azure/trusted-signing/how-to-signing-integrations)
to install the client, use an absolute path to the matching
`Azure.CodeSigning.Dlib.dll` and supply an external JSON file with
`Endpoint`, `CodeSigningAccountName` and `CertificateProfileName`. Keep credentials
and profile configuration outside the checkout. The certificate thumbprint
selects an existing certificate. Both paths use SHA-256 for the file and
RFC 3161 timestamp.

The command signs temporary copies, verifies each with SignTool and runs
the same finalizer as the external handoff below. Only the verified output
folder goes to `package-windows`. Keep the production inputs intact until
publication. Check both install and uninstall on a clean target before release.

### External Authenticode handoff

Have the release signer sign and timestamp copies of both production
executables. Leave the original staging folder intact. Put just the two
signed files under their original names in a separate folder. Signing changes
the helper hash, so use the following step on a machine with `osslsigncode`.
Supply the approved certificate common name as `$publisher` and the signed
folder as `$signed`. The output directory must be new.

```powershell
node scripts/finalize-windows.mjs --folder $folder --signed $signed --signer-subject $publisher --out dist/windows/verified
```

This step compares both binaries with the original build, verifies the
publisher and timestamp, then writes a new `payload.json` for the signed
helper. Use the new folder for stable packaging in the
[release guide](../release/README.md). Stable packaging verifies both
signatures again and requires signed release metadata.

CI builds and tests on `windows-2025` (x86_64) and `windows-11-arm` (arm64).
No provider is installed or contacted in CI. Live checks against each VPN app
are a manual release gate.
