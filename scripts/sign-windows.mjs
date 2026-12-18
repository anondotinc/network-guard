#!/usr/bin/env node
// Operator-only. CI runs the offline preflight on each native production build.
import assert from 'node:assert/strict';
import { existsSync, lstatSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, isAbsolute, join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { run, sha256 } from '../release/lib.mjs';
import { finalizeWindows, readProductionBuild } from './finalize-windows.mjs';

function input(path, pattern) {
  assert.ok(path && isAbsolute(path) && pattern.test(basename(path)) && lstatSync(path).isFile(),
    'Supply an absolute path to the required regular file');
  return path;
}

function signingArgs({ thumbprint, dlib, metadata }) {
  if (thumbprint !== undefined) {
    assert.ok(!dlib && !metadata && /^[a-f0-9]{40}$/i.test(thumbprint), 'Expected only the Windows certificate thumbprint');
    return ['/s', 'My', '/sha1', thumbprint];
  }
  input(dlib, /^Azure\.CodeSigning\.Dlib\.dll$/i);
  input(metadata, /\.json$/i);
  const config = JSON.parse(readFileSync(metadata, 'utf8'));
  assert.match(config.Endpoint, /^https:\/\/[a-z0-9-]+\.codesigning\.azure\.net\/?$/);
  for (const field of ['CodeSigningAccountName', 'CertificateProfileName']) {
    assert.ok(typeof config[field] === 'string' && config[field].trim(), 'Missing Artifact Signing profile');
  }
  return ['/dlib', dlib, '/dmdf', metadata];
}

export function signWindows(options, invoke = run) {
  const { folder, out, signtool, execute } = options;
  const { original, architecture } = readProductionBuild(folder);
  const files = Object.keys(original).filter(name => name.endsWith('.exe'));
  const hashes = Object.fromEntries(files.map(name => [name, sha256(original[name])]));
  if (!execute) return { mode: 'preflight', architecture, hashes };
  const signerSubject = options['signer-subject'];
  assert.ok(signerSubject?.trim() && !/[\x00-\x1f\x7f,=/]/.test(signerSubject) && signerSubject.length <= 200,
    'Expected an approved publisher common name');
  assert.ok(out && !existsSync(out), 'Specify a new output directory');
  input(signtool, /^signtool\.exe$/i);
  const args = signingArgs(options);
  const signed = mkdtempSync(join(tmpdir(), 'anon-guard-sign-'));
  try {
    for (const name of files) {
      const path = join(signed, name);
      writeFileSync(path, original[name], { flag: 'wx' });
      invoke(signtool, ['sign', '/fd', 'SHA256', '/tr', 'http://timestamp.acs.microsoft.com',
        '/td', 'SHA256', ...args, path], { timeout: 180000 });
      invoke(signtool, ['verify', '/pa', '/all', '/tw', path]);
    }
    return finalizeWindows({ folder, signed, out, signerSubject }, invoke);
  } finally {
    rmSync(signed, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const options = Object.fromEntries(['folder', 'out', 'signtool', 'signer-subject', 'thumbprint', 'dlib', 'metadata']
    .map(name => [name, { type: 'string' }]));
  const { values, tokens } = parseArgs({ options: { ...options, execute: { type: 'boolean' } }, tokens: true });
  assert.ok(values.folder && tokens.length === Object.keys(values).length, 'Provide --folder and each option only once');
  if (values.execute) assert.equal(process.platform, 'win32', 'Execute on a trusted Windows release workstation');
  console.log(signWindows(values));
}
