# Testing Network Guard

Tests must not require a wallet, provider account, live VPN, signing key or Chrome
registration. Run from the repository root on macOS with Apple command-line tools
and Node.js 22+, plus a stable Rust toolchain.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
(cd rust && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings)
(cd rust && cargo test --locked && cargo test --locked --features development)
node scripts/check-source.mjs
node --test release/tests/*.test.mjs scripts/*.test.mjs
node scripts/test-native.mjs
node scripts/test-native.mjs -c release
node scripts/build-setup.mjs --channel production
node scripts/test-wire.mjs --channel production
node scripts/build-setup.mjs --channel development
node scripts/test-wire.mjs --channel development
```

### 0.2.0 validation matrix

| Target | Local coverage | Still required for public release |
| --- | --- | --- |
| macOS 13+ ARM64 and x86-64 | Universal Setup and menu bar bundles, host wire and malformed requests, temporary install, switch and uninstall on Apple silicon | Clean Intel and Apple silicon acceptance, provider tests, Developer ID and notarization |
| [Linux](linux.md) ARM64 and x86-64 | Debian guest on ARM64, x86-64 under QEMU, static builds, setup lifecycle and wire tests | Native distribution and browser acceptance with approved provider builds, release verification |
| [Windows](windows.md) ARM64 and x86-64 | MSVC cross-target checks and Clippy on both targets | Native CI, browser and real provider checks, publisher verification, Authenticode and final package validation |

Check both channels. Keep the macOS public update recommendation on 0.1.5 until
a signed release is verified. An unsigned candidate must never replace a public
download. The AppKit tests also keep reference behavior for older releases.
The executable that Setup installs comes from Cargo. Discovery and capabilities
are suitable for CI. Real provider reads or actions require a separate test device.

The Device Guard app and shim have their own Rust tests, including fixtures
in `conformance/shim.json` and the real binaries in a temporary home with a fake
helper (`cd device && cargo test --features development`). Use the [temporary development install](../README.md#development-install)
for a provider-free smoke test. The separate Chromium harness includes real
provider reads. Only use it on a designated test device.

The [CI workflow](../.github/workflows/ci.yml) runs these same checks with read-only
repository permissions and pinned actions. It does not use provider operations,
signing keys, release credentials or upload artifacts. Fork pull requests must
never run through `pull_request_target` or receive secrets.

## What the tests establish

| Layer | Coverage |
| --- | --- |
| Source hygiene | No tracked installers, credential files or obvious token/private-key patterns; local documentation targets exist. This is not a comprehensive secret scanner. |
| Native framing | Frame sizes, malformed/truncated input, session cap, UUIDs, versions, exact enrolled origins and redacted errors. |
| Provider policy | Fake adapters; fixed operations; unknown/conflicting connections; paused/error states; no silent provider fallback. Synthetic subprocesses exercise timeouts and output limits. |
| Installer | Temporary homes and fake bytes; exact registration, interrupted installation/update, repair, foreign-registration refusal, unsafe paths, ownership and bounded uninstall. |
| Build | Exact bundle contents; separate channels; arm64 and x86_64 slices; icon/license/payload/version agreement. |
| Compiled wire | Discovery, legacy capabilities and rejected requests only. No status, probe, connect or open-app call against real providers. |
| Release tooling | Synthetic APK metadata, generated test keys and fake cloud transports. See [coverage](../release/TEST-REPORT.md). |

The 0.1.1 review reran 46 native/setup tests in debug and 46 in release, alongside
the Node tooling tests and both compiled-wire suites. Check the workflow run for
the exact commit under review rather than treating a historical count as approval.

Build outputs stay under ignored `.build/` and `dist/`. Test images are explicitly
unsigned and not notarized. Creating or checking a bundle does not install it.

## What still needs manual acceptance

- A clean Mac with only production Anon, the signed installer and supported VPN;
  no developer extension, checkout, Xcode, Node or terminal registration.
- Actual Chrome permission allowed/denied/revoked, restart, missing/outdated
  helper, channel mismatch and interrupted update behavior.
- Fresh VPN status after closing/reopening the wallet, connected/disconnected
  transitions and preservation of separate auto-connect consent.
- Independent provider identity/version verification from official distributions.
- Setup keyboard and VoiceOver use; real install/repair/uninstall and ownership.
- Signed/notarized distribution and Gatekeeper acceptance on Apple silicon and
  a real Intel Mac. Cross-compilation alone does not establish Intel runtime support.

Live tests must be explicitly authorized. Do not connect/disconnect a real VPN or
change native registrations as a side effect of CI. A reported connected state
still does not prove browser routing or request blocking.
