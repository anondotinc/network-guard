#!/usr/bin/env node
// Linux releases use static musl executables. Exercise the exact staged bytes
// under a temporary HOME without loading user settings or invoking providers.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { buildPlan, describe, must, run, stageBuild, verifyNative, verifyTray } from './desktop-build.mjs';
import { buildVersion } from './version.mjs';

const plan = buildPlan('linux', process.argv.slice(2));
const { channel, arch, host, origin } = plan;
const { sha256 } = stageBuild(plan, readme());

if (!plan.cross) {
  verifyNative(plan);
  const sandbox = mkdtempSync(path.join(tmpdir(), 'anon-guard-'));
  try {
    const home = path.join(sandbox, 'home');
    const runtime = path.join(sandbox, 'run');
    mkdirSync(runtime, { mode: 0o700 });
    const env = { PATH: '/usr/bin:/bin', HOME: home, XDG_RUNTIME_DIR: runtime, ANON_GUARD_NO_TRAY: '1' };
    const setup = command => must(plan.setup, [command], { env });
    const browsers = ['google-chrome', 'chromium', 'BraveSoftware/Brave-Browser', 'microsoft-edge'];
    const profile = browser => path.join(home, '.config', browser);
    const register = browser => path.join(profile(browser), 'NativeMessagingHosts', host + '.json');
    const create = browser => mkdirSync(profile(browser), { recursive: true, mode: 0o700 });
    create('google-chrome');
    create('BraveSoftware/Brave-Browser');
    assert.match(setup('check'), /not installed/);
    assert.equal(run(plan.setup, ['update'], { env }).status, 1);
    assert.match(setup('install'), /for Google Chrome, Brave\./);
    assert.ok(!existsSync(profile('chromium')), 'setup must not create browser profiles');
    assert.ok(!existsSync(profile('microsoft-edge')));
    assert.ok(setup('check').includes('Network Guard ' + buildVersion.version + ' is installed for Google Chrome, Brave.'));
    create('chromium');
    create('microsoft-edge');
    rmSync(register('google-chrome'));
    assert.match(setup('check'), /needs repair/);
    assert.match(setup('repair'), /Repaired/);
    assert.match(setup('update'), /Updated/);
    assert.match(setup('check'), /is installed for Google Chrome, Chromium, Brave, Microsoft Edge\./);
    const binary = path.join(home, '.local/share/anon/network-guard', channel, 'versions', buildVersion.version + '-' + sha256, 'anon-network-helper');
    for (const browser of browsers) {
      const manifest = JSON.parse(readFileSync(register(browser), 'utf8'));
      assert.deepEqual(manifest.allowed_origins, [origin]);
      assert.equal(manifest.path, binary);
    }
    describe(plan, binary, { env });
    if (plan.shim) verifyTray(plan, env);
    setup('uninstall');
    assert.ok(!existsSync(path.join(home, '.local/share/anon')));
    assert.ok(!existsSync(binary));
    for (const browser of browsers) assert.ok(!existsSync(register(browser)));
    assert.match(setup('check'), /not installed/);
  } finally {
    rmSync(sandbox, { recursive: true, force: true });
  }
  console.log('Native wire, install, update, repair and uninstall checks passed.');
}

function readme() {
  return `Anon Network Guard ${buildVersion.version} for Linux (${arch})${channel === 'development' ? ' - development channel only' : ''}

Network Guard lets Anon extension read your VPN app's connection status.
If you enable auto-connect, the extension can ask it to connect. A connected
status does not verify browser routing. Guard never inspects or blocks traffic.

Open Google Chrome, Chromium, Brave or Microsoft Edge at least once, then
extract the complete folder and run this command as your own user.

  ./anon-network-guard-setup install

Open Network Guard in Anon extension settings. Allow local access, then
verify the connection. Flatpak and Snap browsers cannot start the helper.

  ./anon-network-guard-setup check       Show the installed version and browsers
  ./anon-network-guard-setup repair      Re-register this release or add a browser
  ./anon-network-guard-setup update      Install from a newer extracted release
  ./anon-network-guard-setup uninstall   Remove this channel for your user

Setup works offline and leaves your VPN and browser permissions unchanged.
Mullvad and IVPN support status and connect. NordVPN and Proton VPN support
opening the provider app. Install the VPN from its official package first.

https://github.com/anondotinc/network-guard
https://anon.inc/setup/network-guard?os=linux
`;
}
