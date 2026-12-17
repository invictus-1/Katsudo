// Builds Katsudō, then the setup around it, into release/. Published files mustn't carry this
// PC's folder names (they hold the Windows user name): source paths are remapped and only the
// .pdb's file name is kept. Separated by 0x1f so paths may hold spaces.
import { execSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url)).replace(/[\\/]$/, '');
const home = homedir();
// rustc applies the last prefix that matches, so the broad one goes first.
const env = {
  ...process.env,
  CARGO_ENCODED_RUSTFLAGS: [
    `--remap-path-prefix=${home}=user`,
    `--remap-path-prefix=${process.env.CARGO_HOME || join(home, '.cargo')}=cargo`,
    `--remap-path-prefix=${process.env.RUSTUP_HOME || join(home, '.rustup')}=rustup`,
    `--remap-path-prefix=${root}=katsudo`,
    '-Clink-arg=/PDBALTPATH:%_PDB%',
  ].join('\x1f'),
};
// Vite's emptyOutDir doesn't empty a folder whose path holds Japanese letters (seen with Node 24),
// and everything left in dist gets packed into the app.
for (const dir of [join(root, 'dist'), join(root, 'installer', 'dist')]) {
  if (existsSync(dir)) {
    console.error(`Move ${dir} away first: old page files in it would be packed into Katsudō.`);
    process.exit(1);
  }
}
// The setup's file properties show its own version, which stood at 0.1.0 until 1.9.1.
const version = (file) => JSON.parse(readFileSync(join(root, file), 'utf8')).version;
if (version('src-tauri/tauri.conf.json') !== version('installer/src-tauri/tauri.conf.json')) {
  console.error('Give installer/src-tauri (tauri.conf.json, Cargo.toml) the same version as Katsudō first.');
  process.exit(1);
}
const run = (cmd, cwd = root) => execSync(cmd, { cwd, env, stdio: 'inherit' });
run('npx tauri build --no-bundle');
run('npx tauri build --no-bundle', join(root, 'installer'));
run('node scripts/copy-setup.mjs');
