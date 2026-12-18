#!/usr/bin/env node
// Windows releases use MSVC with the static C runtime. Native setup writes
// only on an explicitly opted-in, clean GitHub Actions runner.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, readFileSync, rmdirSync, unlinkSync } from 'node:fs';
import path from 'node:path';
import { buildPlan, describe, must, run, stageBuild, verifyNative, verifyTray } from './desktop-build.mjs';
import { buildVersion } from './version.mjs';

const plan = buildPlan('windows', process.argv.slice(2));
const { channel, arch, host, origin } = plan;
const { sha256 } = stageBuild(plan, readme());
if (!plan.cross) {
  verifyNative(plan);
  if (process.env.NETWORK_GUARD_SETUP_SMOKE === '1') smokeSetup();
  console.log('Windows native wire checks passed.');
}

function smokeSetup() {
  assert.ok(process.env.GITHUB_ACTIONS === 'true' && process.env.CI === 'true', 'Windows registration smoke requires a clean CI runner');
  const local = process.env.LOCALAPPDATA;
  const root = path.join(local, 'Anon', 'NetworkGuard', channel);
  const manifestPath = path.join(root, 'hosts', host + '.json');
  const setup = command => must(plan.setup, [command]);
  const registered = () => run('reg', ['query', `HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\${host}`, '/ve']);
  assert.ok(!existsSync(root), 'An existing install must be preserved');
  assert.ok(!existsSync(path.join(local, 'Anon', 'DeviceGuard', channel)), 'An existing tray profile must be preserved');
  assert.match(setup('check'), /not installed/);
  assert.notEqual(registered().status, 0);
  // Record only test-created directories. Never recursively remove a browser
  // vendor's folder, even on an otherwise empty runner.
  const created = [];
  let profile = local;
  try {
    for (const part of ['Google', 'Chrome', 'User Data']) {
      profile = path.join(profile, part);
      if (existsSync(profile)) continue;
      mkdirSync(profile);
      created.unshift(profile);
    }
    assert.match(setup('install'), /Installed Network Guard/);
    const value = registered();
    assert.equal(value.status, 0, 'Chrome registration exists');
    assert.ok(value.stdout.includes(manifestPath));
    const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
    assert.deepEqual(manifest.allowed_origins, [origin]);
    assert.equal(manifest.path, path.join(root, 'versions', buildVersion.version + '-' + sha256, 'anon-network-helper.exe'));
    describe(plan, manifest.path);
    assert.match(setup('check'), /is installed for/);
    unlinkSync(manifestPath);
    assert.match(setup('check'), /needs repair/);
    assert.match(setup('repair'), /Repaired/);
    assert.match(setup('update'), /Updated/);
    assert.deepEqual(JSON.parse(readFileSync(manifestPath, 'utf8')), manifest);
    if (plan.shim) verifyTray(plan, { ...process.env, ANON_GUARD_NO_TRAY: '1' });
    setup('uninstall');
    assert.notEqual(registered().status, 0, 'registration removed');
    assert.ok(!existsSync(root));
    console.log('Windows install, check, repair, update and uninstall passed.');
  } finally {
    for (const dir of created) {
      try { rmdirSync(dir); } catch (error) {
        if (!['ENOENT', 'ENOTEMPTY'].includes(error.code)) throw error;
      }
    }
  }
}

function readme() {
  return `Anon Network Guard ${buildVersion.version} for Windows (${arch})${channel === 'development' ? ' - development channel only' : ''}

Network Guard lets Anon extension read your VPN app's connection status.
If you enable auto-connect, the extension can ask it to connect. A connected
status does not verify browser routing. Guard never inspects or blocks traffic.

Open Google Chrome, Microsoft Edge, Brave or Chromium at least once.
Extract the complete ZIP, double-click anon-network-guard-setup.exe and
choose Install or update. Setup runs for your own user without administrator
rights. Open Network Guard in Anon extension settings, allow local access
and verify the connection.

Reopen Setup to see installed browsers, repair registration or uninstall.
To update, run Setup from the newly downloaded and verified release.
You can also run these commands in PowerShell from the extracted folder.

  .\\anon-network-guard-setup.exe install
  .\\anon-network-guard-setup.exe check
  .\\anon-network-guard-setup.exe repair
  .\\anon-network-guard-setup.exe update
  .\\anon-network-guard-setup.exe uninstall

Setup works offline and leaves your VPN and browser permissions unchanged.
Mullvad and IVPN support status and connect. NordVPN and Proton VPN support
opening the provider app. Install the signed VPN app under Program Files.

https://github.com/anondotinc/network-guard
https://anon.inc/setup/network-guard?os=windows
`;
}
