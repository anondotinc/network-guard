#!/usr/bin/env node
// Authenticode changes each executable's bytes. Keep the original staging
// folder intact, then bind a fresh payload to the verified signed helper.
import assert from 'node:assert/strict';
import { lstatSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { jsonBytes, run, sha256 } from '../release/lib.mjs';
import { inspectAuthenticode, inspectPe, WINDOWS_FILES } from '../release/windows.mjs';
import { buildVersion } from './version.mjs';

const helper = 'anon-network-helper.exe';
const executables = WINDOWS_FILES.filter(name => name.endsWith('.exe'));

function readFolder(folder, allowed) {
  assert.ok(lstatSync(folder).isDirectory(), 'Expected a staging directory');
  assert.deepEqual(readdirSync(folder).sort(), [...allowed].sort(), 'Unexpected staged files');
  return Object.fromEntries(allowed.map(name => {
    const path = join(folder, name);
    assert.ok(lstatSync(path).isFile(), 'Expected a regular file');
    return [name, readFileSync(path)];
  }));
}

// For PE32+ signed by the release process, only CheckSum, the certificate
// directory and the appended, 8-byte-aligned certificate table may differ.
// This is an equality check against the build. osslsigncode verifies trust.
function compareBuild(before, signed) {
  assert.equal(inspectPe(before), inspectPe(signed), 'Signing changed the architecture');
  const optional = before.readUInt32LE(0x3c) + 24;
  const checksum = optional + 64;
  const cert = optional + 112 + 4 * 8;
  assert.ok(before.readUInt16LE(optional) === 0x20b && before.readUInt32LE(optional + 108) >= 5, 'Expected PE32+ directories');
  assert.equal(before.readBigUInt64LE(cert), 0n, 'Expected an unsigned build');
  const offset = signed.readUInt32LE(cert);
  const size = signed.readUInt32LE(cert + 4);
  assert.ok(offset === Math.ceil(before.length / 8) * 8 && size > 8 && offset + size === signed.length, 'Unexpected certificate table');
  const normalized = Buffer.from(signed.subarray(0, offset));
  before.copy(normalized, checksum, checksum, checksum + 4);
  before.copy(normalized, cert, cert, cert + 8);
  const padded = Buffer.alloc(offset);
  before.copy(padded);
  assert.ok(normalized.equals(padded), 'Signing changed the executable');
}

export function readProductionBuild(folder) {
  const original = readFolder(folder, WINDOWS_FILES);
  const payload = JSON.parse(original['payload.json']);
  assert.deepEqual(payload, {
    schemaVersion: 1, version: buildVersion.version, channel: 'production', sha256: sha256(original[helper]),
  }, 'Expected an intact production build of this release');
  const architecture = inspectPe(original[helper]);
  for (const name of executables) {
    assert.equal(inspectPe(original[name]), architecture, 'Mixed architectures');
    const offset = original[name].readUInt32LE(0x3c) + 24;
    assert.equal(original[name].readUInt16LE(offset), 0x20b, 'Expected PE32+');
    assert.ok(original[name].readUInt32LE(offset + 108) >= 5, 'Missing certificate directory');
    assert.equal(original[name].readBigUInt64LE(offset + 144), 0n, 'Expected unsigned production files');
  }
  return { original, payload, architecture };
}

export function finalizeWindows({ folder, signed, out, signerSubject }, execute = run) {
  const { original, payload, architecture } = readProductionBuild(folder);
  const binaries = readFolder(signed, executables);
  for (const name of executables) {
    compareBuild(original[name], binaries[name]);
    const path = resolve(signed, name);
    inspectAuthenticode(execute('osslsigncode', ['verify', '-in', path]), signerSubject);
    assert.ok(readFileSync(path).equals(binaries[name]), 'Signed file changed during verification');
  }
  const manifest = { ...payload, sha256: sha256(binaries[helper]) };
  mkdirSync(out); // Must be new. Never write over a previous release or either input.
  const files = { ...original, ...binaries, 'payload.json': jsonBytes(manifest) };
  for (const name of WINDOWS_FILES) writeFileSync(join(out, name), files[name], { flag: 'wx' });
  return { architecture, version: manifest.version, sha256: manifest.sha256 };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const options = Object.fromEntries(['folder', 'signed', 'out', 'signer-subject'].map(name => [name, { type: 'string' }]));
  const { values, tokens } = parseArgs({ options, tokens: true });
  assert.ok(tokens.length === 4 && Object.values(options).length === Object.keys(values).length,
    'Specify --folder, --signed, --signer-subject and --out once each');
  console.log(finalizeWindows({ ...values, signerSubject: values['signer-subject'] }));
}
