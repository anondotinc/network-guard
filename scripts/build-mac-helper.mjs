// The setup application and the optional menu bar app ship the same host.
// The Rust build embeds exactly one channel at compile time.
import { spawnSync } from 'node:child_process';
import { chmodSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { minimumSystemVersion, rustTargets, identity } from './device-bundle.mjs';

export function buildMacHelper(channel, destination) {
  identity(channel);
  const cwd = fileURLToPath(new URL('../rust', import.meta.url));
  // Separate the two channels even if two release jobs run at once.
  const target = path.join(cwd, 'target', 'universal', channel);
  const run = (command, args) => {
    const result = spawnSync(command, args, {
      cwd, stdio: 'inherit',
      env: { ...process.env, MACOSX_DEPLOYMENT_TARGET: minimumSystemVersion },
    });
    if (result.error || result.status !== 0) throw new Error(`Rust helper build failed in ${command}`);
  };
  for (const triple of rustTargets) {
    run('cargo', ['build', '--locked', '--release', '--bin', 'anon-network-helper',
      '--target', triple, '--target-dir', target,
      ...(channel === 'development' ? ['--features', 'development'] : [])]);
  }
  run('/usr/bin/xcrun', ['lipo', '-create',
    ...rustTargets.map((triple) => path.join(target, triple, 'release', 'anon-network-helper')),
    '-output', destination]);
  chmodSync(destination, 0o755);
  run('/usr/bin/xcrun', ['lipo', destination, '-verify_arch', 'arm64', 'x86_64']);
}
