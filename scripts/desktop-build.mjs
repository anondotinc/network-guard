// Shared Rust build, staging and native smoke checks for Linux and Windows.
// Helper releases and the optional tray/shim preview stay in separate folders.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, lstatSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { inspectElf, LINUX_FILES } from '../release/linux.mjs';
import { inspectPe, WINDOWS_FILES } from '../release/windows.mjs';
import { sha256 } from '../release/lib.mjs';
import { buildVersion } from './version.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
const { version, build } = buildVersion;
const origins = {
  development: 'chrome-extension://foghepoakbdbpbjknofnhbhpiehpmdac/',
  production: 'chrome-extension://gnkbgepgknkbhnnbaihklcfkjhbclajk/',
};
const archNames = { x64: 'x86_64', arm64: 'arm64' };
const id = '00000000-0000-4000-8000-000000000001';

export function buildPlan(platform, args, os = process.platform, cpu = process.arch) {
  assert.ok(['linux', 'windows'].includes(platform));
  const { values, tokens } = parseArgs({ args, tokens: true, options: {
    channel: { type: 'string' }, 'with-device': { type: 'boolean' },
    'cross-arch': { type: 'string' }, 'verify-cross': { type: 'boolean' },
  } });
  assert.equal(new Set(tokens.map(t => t.name)).size, tokens.length, 'Duplicate option');
  const { channel, 'cross-arch': cross, 'verify-cross': verify, 'with-device': device } = values;
  assert.ok(['development', 'production'].includes(channel), 'Specify --channel development or --channel production');
  assert.ok(cross === undefined || !verify, 'Choose either --cross-arch or --verify-cross');
  const windows = platform === 'windows';
  if (cross === undefined) assert.equal(os, windows ? 'win32' : 'linux', 'Run native checks on the target OS');
  const arch = cross ?? archNames[cpu];
  assert.ok(['x86_64', 'arm64'].includes(arch), 'Supported architectures are x86_64 and arm64');
  const target = (arch === 'arm64' ? 'aarch64' : 'x86_64') + (windows ? '-pc-windows-msvc' : '-unknown-linux-musl');
  const out = path.join(root, 'dist', cross || verify ? 'cross' : '');
  const release = `${version}-${platform}-${arch}${channel === 'development' ? '-development' : ''}`;
  const folder = path.join(out, platform, channel, 'anon-network-guard-' + release);
  const deviceFolder = device && path.join(out, 'device', platform, channel, 'anon-guard-preview-' + release);
  const exe = windows ? '.exe' : '';
  return {
    platform, arch, channel, target, windows, cross, verify, folder, deviceFolder,
    origin: origins[channel], other: origins[channel === 'development' ? 'production' : 'development'],
    host: channel === 'development' ? 'inc.anon.network_helper.dev' : 'inc.anon.network_helper',
    helper: path.join(folder, 'anon-network-helper' + exe), setup: path.join(folder, 'anon-network-guard-setup' + exe),
    app: device && path.join(deviceFolder, 'anon-guard' + exe), shim: device && path.join(deviceFolder, 'anon-guard-host' + exe),
  };
}

export function run(command, args, options = {}) {
  const result = spawnSync(command, args, { windowsHide: true, timeout: 15000, encoding: 'utf8', ...options });
  if (result.error) throw result.error;
  return result;
}
export function must(command, args, options) {
  const result = run(command, args, options);
  assert.equal(result.status, 0, `${path.basename(command)} failed. ${result.stderr ?? ''}`);
  return result.stdout;
}

function compile(plan, crate) {
  const cwd = path.join(root, crate);
  // Cargo reads target flags (especially Windows CRT linkage) relative to cwd.
  const dir = path.resolve(process.env.CARGO_TARGET_DIR || path.join(cwd, 'target'));
  const args = ['build', '--release', '--locked', '--bins', '--target', plan.target, '--target-dir', dir];
  if (plan.channel === 'development') args.push('--features', 'development');
  must('cargo', args, { cwd, stdio: ['ignore', 'inherit', 'inherit'], timeout: 20 * 60 * 1000 });
  return path.join(dir, plan.target, 'release');
}

function checkExecutable(plan, binary) {
  assert.ok(lstatSync(binary).isFile(), 'Expected a regular binary');
  const bytes = readFileSync(binary);
  assert.equal((plan.windows ? inspectPe : inspectElf)(bytes), plan.arch, 'Binary architecture mismatch');
  return bytes;
}

function checkFolder(plan, folder, complete) {
  const allowed = folder === plan.deviceFolder
    ? [plan.windows ? 'LICENSE.txt' : 'LICENSE', 'README.txt', path.basename(plan.app), path.basename(plan.shim)]
    : plan.windows ? WINDOWS_FILES : Object.keys(LINUX_FILES);
  assert.ok(lstatSync(folder).isDirectory(), 'Expected a staging directory');
  const entries = readdirSync(folder);
  for (const name of entries) {
    const stat = lstatSync(path.join(folder, name));
    assert.ok(allowed.includes(name) && stat.isFile() && stat.nlink === 1, 'Unrecognized staging contents. Choose a clean output folder.');
  }
  if (complete) assert.equal(entries.length, allowed.length, 'Incomplete staging directory');
}

function stage(plan, crate, folder, binaries, readme) {
  const source = compile(plan, crate);
  const license = plan.windows ? 'LICENSE.txt' : 'LICENSE';
  const text = value => plan.windows ? value.replace(/\r?\n/g, '\r\n') : value;
  // Never remove old release folders recursively, or write through a link.
  mkdirSync(folder, { recursive: true });
  checkFolder(plan, folder, false);
  for (const binary of binaries) {
    const input = path.join(source, path.basename(binary));
    checkExecutable(plan, input);
    copyFileSync(input, binary);
    if (!plan.windows) chmodSync(binary, 0o755);
  }
  writeFileSync(path.join(folder, license), text(readFileSync(path.join(root, 'LICENSE'), 'utf8')));
  writeFileSync(path.join(folder, 'README.txt'), text(readme));
}

export function stageBuild(plan, readme) {
  const { folder, deviceFolder, helper, setup, app, shim, channel, platform, arch } = plan;
  if (!plan.verify) {
    stage(plan, 'rust', folder, [helper, setup], readme);
    const manifest = { schemaVersion: 1, version, channel, sha256: sha256(readFileSync(helper)) };
    writeFileSync(path.join(folder, 'payload.json'), JSON.stringify(manifest, null, 2) + '\n');
    if (deviceFolder) {
      stage(plan, 'device', deviceFolder, [app, shim],
        `Anon Network Guard tray preview ${version} (${build}) for ${platform} ${arch}, ${channel}\n\n`
        + 'For local verification only. This folder is unsigned and separate from the helper release.\n'
        + 'The tray app needs a matching helper. Staging does not register the shim or enable login.\n');
    }
  }
  checkFolder(plan, folder, true);
  const payload = JSON.parse(readFileSync(path.join(folder, 'payload.json'), 'utf8'));
  assert.deepEqual(payload, { schemaVersion: 1, version, channel, sha256: sha256(checkExecutable(plan, helper)) });
  checkExecutable(plan, setup);
  if (deviceFolder) {
    checkFolder(plan, deviceFolder, true);
    checkExecutable(plan, app);
    checkExecutable(plan, shim);
  }
  console.log(`Verified ${platform} ${arch} helper and setup in ${path.relative(root, folder)}`);
  if (deviceFolder) console.log(`Tray and host preview in ${path.relative(root, deviceFolder)}`);
  if (plan.cross) {
    console.log('Static checks only. Run the same build command with --verify-cross instead of --cross-arch <arch> on the target.');
  }
  return payload;
}

function frame(object) {
  const data = Buffer.from(JSON.stringify(object));
  const header = Buffer.alloc(4);
  header.writeUInt32LE(data.length);
  return Buffer.concat([header, data]);
}
export function exchange(plan, binary, requests, options = {}) {
  const args = plan.windows ? [plan.origin, '--parent-window=0'] : [plan.origin];
  const bytes = must(binary, args, { ...options, input: Buffer.concat(requests.map(frame)), encoding: 'buffer' });
  const replies = [];
  for (let offset = 0; offset < bytes.length;) {
    const length = bytes.readUInt32LE(offset);
    offset += 4;
    assert.ok(length > 0 && length <= 4096 && offset + length <= bytes.length, 'Malformed reply length');
    replies.push(JSON.parse(bytes.subarray(offset, offset + length).toString()));
    offset += length;
  }
  assert.equal(replies.length, requests.length);
  return replies;
}

export function describe(plan, binary, options) {
  const [reply] = exchange(plan, binary, [{ v: 8, id, method: 'describe' }], options);
  assert.deepEqual(reply, { v: 8, id, ok: true, helper: {
    version, build, channel: plan.channel, platform: plan.platform, arch: plan.arch, protocols: [1, 2, 3, 4, 5, 8],
    providers: { ivpn: ['read-status', 'connect-selected'], mullvad: ['read-status', 'connect-selected'], nordvpn: ['open-app'], protonvpn: ['open-app'] },
  } });
}

export function verifyNative(plan) {
  assert.ok(!plan.cross, 'Native checks require the target OS and architecture');
  const { helper, setup, app, shim, channel, origin, other, host, platform, arch } = plan;
  assert.equal(must(helper, ['--version']).trim(), `${version} (${build}) ${channel} ${platform}/${arch}`);
  assert.equal(must(setup, ['--version']).trim(), `Anon Network Guard ${version} (${build}) · ${channel} channel · ${platform}/${arch}`);
  describe(plan, helper);
  // No probe or status operation on a developer's actual VPN app.
  const [v4, v1, invalid] = exchange(plan, helper, [
    { v: 4, id, method: 'describe' }, { v: 1, id, method: 'capabilities' },
    { v: 3, id, method: 'connectSelected', provider: 'not-a-provider' },
  ]);
  assert.deepEqual(v4.helper, { version, channel, protocols: [1, 2, 3, 4], providers: ['mullvad', 'ivpn', 'nordvpn'], capabilities: ['describe', 'read-status', 'connect-selected', 'open-provider-app'] });
  assert.deepEqual(v1, { v: 1, id, ok: true, capabilities: ['read-status', 'read-only-prototype'] });
  assert.deepEqual(invalid, { v: 3, ok: false, error: 'invalidRequest' });
  const rejected = run(helper, [other], { input: Buffer.alloc(0) });
  assert.equal(rejected.status, 64);
  assert.equal(rejected.stdout, '');
  assert.equal(rejected.stderr, 'Native caller is not enrolled. Read-only local check: --inspect\n');
  assert.equal(run(helper, [origin, 'extra']).status, 64);
  const oversized = run(helper, [origin], { input: Buffer.from([0x01, 0x10, 0, 0]) });
  assert.equal(oversized.status, 65);
  assert.equal(oversized.stderr, 'Native protocol ended.\n');
  assert.equal(run(setup, ['bogus']).status, 2);
  if (shim) {
    assert.equal(must(app, ['--version']).trim(), `${version} ${channel} inc.anon.network-guard${channel === 'development' ? '.dev' : ''}`);
    assert.equal(must(shim, ['--version']).trim(), `${version} ${channel}`);
    const manifest = JSON.parse(must(shim, ['--print-host-manifest']));
    assert.equal(manifest.name, host);
    assert.deepEqual(manifest.allowed_origins, [origin]);
    assert.equal(path.resolve(manifest.path), path.resolve(shim));
    assert.equal(run(shim, [other]).status, 64);
  }
}

export function verifyTray(plan, env) {
  // Explicit openApp targets an isolated, headless tray app. The shim stays
  // unregistered and the helper only answers describe.
  assert.equal(env.ANON_GUARD_NO_TRAY, '1');
  const request = method => exchange(plan, plan.shim, [{ v: 9, method, id: '00000000-0000-4000-8000-000000000002' }], { env })[0];
  const stopped = request('appStatus');
  assert.equal(stopped.app.running, false);
  assert.equal(stopped.shim.version, buildVersion.version);
  try {
    const opened = request('openApp');
    assert.equal(opened.app.running, true);
    assert.equal(opened.app.version, buildVersion.version);
    describe(plan, plan.shim, { env });
    const status = JSON.parse(must(plan.app, ['status'], { env }));
    assert.equal(status.channel, plan.channel);
    assert.equal(status.bridge.helperRuns, 1);
    assert.equal(status.bridge.failures, 0);
    assert.equal(status.startAtLogin, 'off');
  } finally {
    must(plan.app, ['quit'], { env });
  }
  console.log('Tray startup, host shim and bridge checks passed.');
}
