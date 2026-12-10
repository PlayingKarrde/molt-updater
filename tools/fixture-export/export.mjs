#!/usr/bin/env node
// WP-F1 golden fixture exporter.
//
//   node export.mjs <path to a git-updater checkout> [--out <fixtures dir>] [--only <area>]
//
// Loads git-updater's pure modules from a checkout that is EXACTLY the pinned commit,
// runs them over the corpus in ./corpus, and writes deterministic JSON into ../../fixtures.
// Offline: nothing here touches the network (corpus/fetch-releases.sh is the only thing that does).
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PINNED_SHA, checkoutDir } from './lib/pin.mjs';
import { stable } from './lib/util.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

// Re-exec with a controlled environment. assetChoices() orders ties with localeCompare(),
// which follows the host's ICU default locale, and a fixture must not depend on it.
if (process.env.MOLT_FIXTURE_CHILD !== '1') {
  // git-updater resolves its config/data dirs from these at require time; point them at a
  // scratch directory so nothing here can read or write the real ones.
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-fixture-'));
  const r = spawnSync(process.execPath, [fileURLToPath(import.meta.url), ...process.argv.slice(2)], {
    stdio: 'inherit',
    env: {
      ...process.env,
      LC_ALL: 'C', LANG: 'C', LANGUAGE: '', TZ: 'UTC', MOLT_FIXTURE_CHILD: '1',
      GITUPDATER_CONFIG_DIR: path.join(scratch, 'config'), GITUPDATER_DATA_DIR: path.join(scratch, 'data'),
    },
  });
  fs.rmSync(scratch, { recursive: true, force: true });
  process.exit(r.status ?? 1);
}

const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : null;
};
const outDir = path.resolve(flag('--out') ?? path.join(here, '..', '..', 'fixtures'));
const only = flag('--only');
const root = checkoutDir(args[0]);

if (path.sep !== '/') {
  console.error('the exporter must run on a POSIX host: a few git-updater helpers use the host `path` module');
  process.exit(2);
}
const locale = new Intl.Collator().resolvedOptions().locale;
if (locale !== 'en-US') {
  console.error(`unexpected default locale ${locale}; the exporter pins LC_ALL=C (en-US)`);
  process.exit(2);
}

const req = createRequire(path.join(root, 'src', 'index.js'));
const load = (m) => req(path.join(root, 'src', m));
const mods = {
  core: load('core.js'),
  assets: load('platform/assets.js'),
  appfilter: load('platform/appfilter.js'),
  detect: load('detect.js'),
  runner: load('runner.js'),
  catalog: load('catalog.js'),
  win: load('platform/win.js'),
  mac: load('platform/mac.js'),
  linux: load('platform/linux.js'),
  install: load('install.js'),
  tar: load('tar.js'),
  selfupdate: load('selfupdate.js'),
  root,
};

const spec = { repo: 'https://github.com/PlayingKarrde/git-updater', commit: PINNED_SHA };

const areas = [
  'version', 'assets', 'config', 'launch', 'detect', 'catalog', 'platform', 'install', 'selfupdate', 'runner',
];
const fixtures = [];
for (const a of areas) {
  if (only && only !== a) continue;
  const mod = await import(`./gen/${a}.mjs`);
  const made = await mod.default(mods);
  for (const f of made) fixtures.push(f);
}

// Write: replace the whole fixture tree (minus README.md) so a deleted case cannot linger.
fs.mkdirSync(outDir, { recursive: true });
if (!only) {
  for (const entry of fs.readdirSync(outDir)) {
    if (entry === 'README.md') continue;
    fs.rmSync(path.join(outDir, entry), { recursive: true, force: true });
  }
}
const index = [];
for (const f of fixtures) {
  const file = path.join(outDir, f.path);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, stable(f.toJSON(spec)) + '\n');
  const bySource = {};
  for (const c of f.cases) for (const s of c.sources || []) bySource[s] = (bySource[s] || 0) + 1;
  index.push({ path: f.path, function: f.function, cases: f.cases.length, testFiles: Object.keys(bySource).sort() });
}
if (!only) {
  index.sort((a, b) => a.path.localeCompare(b.path, 'en'));
  fs.writeFileSync(path.join(outDir, 'index.json'), stable({ spec, fixtures: index }) + '\n');
}
// The coverage table in README.md is generated, so it cannot drift from the files.
const readme = path.join(outDir, 'README.md');
if (!only && fs.existsSync(readme)) {
  const START = '<!-- coverage:start -->';
  const END = '<!-- coverage:end -->';
  const text = fs.readFileSync(readme, 'utf8');
  const a = text.indexOf(START);
  const b = text.indexOf(END);
  if (a >= 0 && b > a) {
    const rows = [...index].sort((x, y) => x.function.localeCompare(y.function, 'en') || x.path.localeCompare(y.path, 'en'));
    const cell = (v) => v.replace(/\|/g, '\\|');
    const lines = [
      '| Function | Fixture file | Cases | JS test files the cases came from |',
      '| --- | --- | ---: | --- |',
      ...rows.map((r) => `| \`${cell(r.function)}\` | \`${r.path}\` | ${r.cases} | ${r.testFiles.length ? r.testFiles.join(', ') : 'none (hand-written or corpus-derived only)'} |`),
      `| **Total** | **${rows.length} files** | **${rows.reduce((n, r) => n + r.cases, 0)}** | |`,
    ];
    fs.writeFileSync(readme, text.slice(0, a + START.length) + '\n' + lines.join('\n') + '\n' + text.slice(b));
  }
}
const total = fixtures.reduce((n, f) => n + f.cases.length, 0);
console.log(`wrote ${fixtures.length} fixture files, ${total} cases -> ${outDir}`);
