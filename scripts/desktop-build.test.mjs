import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import test from 'node:test';
import { jsonBytes, sha256 } from '../release/lib.mjs';
import { buildPlan, stageBuild, verifyNative } from './desktop-build.mjs';
import { finalizeWindows } from './finalize-windows.mjs';
import { signWindows } from './sign-windows.mjs';
import { buildVersion } from './version.mjs';

const prod = ['--channel', 'production'];
const dev = ['--channel', 'development'];
const helper = 'anon-network-helper.exe';
const setup = 'anon-network-guard-setup.exe';

test('build channels and target CPUs stay separate from each other and the tray preview', () => {
  for (const [platform, os, target] of [['linux', 'linux', 'unknown-linux-musl'], ['windows', 'win32', 'pc-windows-msvc']]) {
    const native = buildPlan(platform, prod, os, 'x64');
    const preview = buildPlan(platform, [...dev, '--with-device'], os, 'arm64');
    assert.equal(native.target, 'x86_64-' + target);
    assert.equal(preview.target, 'aarch64-' + target);
    assert.equal(preview.other, native.origin);
    assert.equal(preview.host, native.host + '.dev');
    assert.ok(!native.shim && !preview.shim.startsWith(preview.folder));
    const cross = buildPlan(platform, [...prod, '--cross-arch', 'arm64'], 'darwin');
    const verify = buildPlan(platform, [...prod, '--verify-cross'], os, 'arm64');
    assert.equal(cross.folder, verify.folder);
    assert.notEqual(cross.folder, buildPlan(platform, prod, os, 'arm64').folder);
    assert.throws(() => verifyNative(cross), /Native checks/);
  }
});

test('no accidental release, unsupported CPU or ambiguous verification mode', () => {
  const plan = args => buildPlan('linux', args, 'linux', 'x64');
  for (const args of [[], ['--channel', 'stable'], [...prod, ...dev], [...prod, '--cross-arch', 'ia32'],
    [...dev, '--verify-cross', '--cross-arch', 'arm64'], [...dev, '--with-device', '--with-device']]) {
    assert.throws(() => plan(args));
  }
  assert.throws(() => buildPlan('windows', [...prod, '--verify-cross'], 'linux', 'x64'), /target OS/);
  assert.throws(() => buildPlan('linux', prod, 'linux', 'arm'), /Supported architectures/);
});

function scratch(t) {
  const folder = mkdtempSync(join(tmpdir(), 'guard-build-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  return folder;
}

const payload = bytes => jsonBytes({ schemaVersion: 1, version: buildVersion.version, channel: 'production', sha256: sha256(bytes) });

test('staged Linux checks require complete, static, matching executables and the exact helper hash', t => {
  const folder = scratch(t);
  const plan = buildPlan('linux', [...prod, '--verify-cross'], 'linux', 'x64');
  plan.folder = folder;
  plan.helper = join(folder, basename(plan.helper));
  plan.setup = join(folder, basename(plan.setup));
  const bytes = Buffer.alloc(120);
  bytes.set([0x7f, 0x45, 0x4c, 0x46, 2, 1]);
  bytes.writeUInt16LE(62, 18);
  bytes.writeBigUInt64LE(64n, 32);
  bytes.writeUInt16LE(56, 54);
  bytes.writeUInt16LE(1, 56);
  bytes.writeUInt32LE(1, 64);
  for (const file of [plan.helper, plan.setup]) writeFileSync(file, bytes);
  writeFileSync(join(folder, 'LICENSE'), '');
  writeFileSync(join(folder, 'payload.json'), payload(bytes));
  assert.throws(() => stageBuild(plan), /Incomplete/);
  writeFileSync(join(folder, 'README.txt'), '');
  assert.equal(stageBuild(plan).sha256, sha256(bytes));
  bytes.writeUInt16LE(183, 18);
  writeFileSync(plan.setup, bytes);
  assert.throws(() => stageBuild(plan), /architecture mismatch/);
  bytes.writeUInt32LE(3, 64);
  writeFileSync(plan.setup, bytes);
  assert.throws(() => stageBuild(plan), /statically linked/);
  writeFileSync(join(folder, 'payload.json'), payload(bytes));
  assert.throws(() => stageBuild(plan), /deep-equal/);
  writeFileSync(join(folder, 'unexpected'), '');
  assert.throws(() => stageBuild(plan), /Unrecognized/);
});

// Synthetic PE fixtures and a stub examiner. No signing keys or OS calls.
function windowsFixture(t) {
  const root = scratch(t);
  const folder = join(root, 'original');
  const signed = join(root, 'signed');
  const out = join(root, 'final');
  mkdirSync(folder);
  mkdirSync(signed);
  writeFileSync(join(folder, 'README.txt'), 'instructions');
  writeFileSync(join(folder, 'LICENSE.txt'), 'license');
  for (const name of [helper, setup]) {
    const bytes = Buffer.alloc(512);
    bytes.write('MZ');
    bytes.writeUInt32LE(64, 60);
    bytes.write('PE', 64);
    bytes.writeUInt16LE(0x8664, 68);
    const optional = 64 + 24;
    bytes.writeUInt16LE(0x20b, optional);
    bytes.writeUInt32LE(16, optional + 108);
    bytes.write(name, 400);
    writeFileSync(join(folder, name), bytes);
    if (name === helper) writeFileSync(join(folder, 'payload.json'), payload(bytes));
    bytes.writeUInt32LE(400, optional + 64);
    bytes.writeUInt32LE(bytes.length, optional + 144);
    bytes.writeUInt32LE(16, optional + 148);
    writeFileSync(join(signed, name), Buffer.concat([bytes, Buffer.alloc(16, 1)]));
  }
  return { folder, signed, out, signerSubject: 'Example' };
}

const evidence = () => "Signer's certificate:\nSubject: CN=Example\nTimestamp verified\nSignature verification: ok\n";

test('signing handoff verifies both executables and binds the new hash without modifying staging', t => {
  const fixture = windowsFixture(t);
  const { folder, signed, out } = fixture;
  const original = readFileSync(join(folder, 'payload.json'));
  const checked = [];
  finalizeWindows(fixture, (tool, args) => {
    assert.equal(tool, 'osslsigncode');
    assert.deepEqual(args.slice(0, 2), ['verify', '-in']);
    checked.push(basename(args[2]));
    return evidence();
  });
  assert.deepEqual(checked.sort(), [setup, helper]);
  assert.deepEqual(readFileSync(join(out, 'payload.json')), payload(readFileSync(join(signed, helper))));
  assert.deepEqual(readFileSync(join(folder, 'payload.json')), original);
  assert.throws(() => finalizeWindows(fixture, evidence), { code: 'EEXIST' });
});

test('signing handoff refuses a mismatched publisher, altered build, stale hash or development channel', t => {
  const fixture = windowsFixture(t);
  const { folder, signed } = fixture;
  assert.throws(() => finalizeWindows({ ...fixture, signerSubject: 'Other' }, evidence), /publisher/);
  const bytes = readFileSync(join(signed, setup));
  bytes[400] ^= 1;
  writeFileSync(join(signed, setup), bytes);
  assert.throws(() => finalizeWindows(fixture, evidence), /Signing changed/);
  const path = join(folder, 'payload.json');
  const original = JSON.parse(readFileSync(path));
  for (const change of [{ channel: 'development' }, { sha256: '0'.repeat(64) }]) {
    writeFileSync(path, jsonBytes({ ...original, ...change }));
    assert.throws(() => finalizeWindows(fixture, evidence), /intact production/);
  }
});

test('Windows signing preflight performs no signing and rejects an altered payload', t => {
  const { folder } = windowsFixture(t);
  const preflight = () => signWindows({ folder }, () => assert.fail('unexpected signing invocation'));
  assert.equal(preflight().mode, 'preflight');
  assert.deepEqual(Object.keys(preflight().hashes).sort(), [setup, helper]);
  writeFileSync(join(folder, 'payload.json'), '{}');
  assert.throws(preflight, /intact production/);
});

for (const cloud of [false, true]) {
  test('Windows signing uses a single publisher, timestamps both files and checks trust ' + (cloud ? 'via Azure' : 'via certificate store'), t => {
    const { folder, signed, out } = windowsFixture(t);
    const tool = name => join(scratch(t), name);
    const signtool = tool('signtool.exe');
    const dlib = tool('Azure.CodeSigning.Dlib.dll');
    const metadata = tool('metadata.json');
    const thumbprint = 'A'.repeat(40);
    for (const path of [signtool, dlib]) writeFileSync(path, '');
    const args = { folder, out, signtool, 'signer-subject': 'Example', execute: true };
    const refuse = () => assert.fail('unexpected signing invocation');
    assert.throws(() => signWindows({ ...args, dlib, metadata, thumbprint }, refuse), /thumbprint/);
    writeFileSync(metadata, JSON.stringify({ Endpoint: 'https://other.example' }));
    assert.throws(() => signWindows({ ...args, dlib, metadata }, refuse), /match/);
    writeFileSync(metadata, JSON.stringify({ Endpoint: 'https://eus.codesigning.azure.net', CodeSigningAccountName: 'test', CertificateProfileName: 'operator' }));
    const checked = [];
    const invoke = (tool, argv) => {
      const file = argv.at(-1);
      const name = basename(file);
      if (tool === 'osslsigncode') { checked.push(name); return evidence(); }
      assert.equal(tool, signtool);
      if (argv[0] === 'sign') {
        const provider = cloud ? ['/dlib', dlib, '/dmdf', metadata] : ['/s', 'My', '/sha1', thumbprint];
        assert.deepEqual(argv, ['sign', '/fd', 'SHA256', '/tr', 'http://timestamp.acs.microsoft.com', '/td', 'SHA256', ...provider, file]);
        assert.deepEqual(readFileSync(file), readFileSync(join(folder, name)));
        writeFileSync(file, readFileSync(join(signed, name)));
      } else assert.deepEqual(argv, ['verify', '/pa', '/all', '/tw', file]);
    };
    const config = { ...args, ...(cloud ? { dlib, metadata } : { thumbprint }) };
    signWindows(config, invoke);
    assert.deepEqual(checked.sort(), [setup, helper]);
    assert.deepEqual(readFileSync(join(out, 'payload.json')), payload(readFileSync(join(signed, helper))));
    assert.throws(() => signWindows(config, refuse), /new output/);
  });
}
