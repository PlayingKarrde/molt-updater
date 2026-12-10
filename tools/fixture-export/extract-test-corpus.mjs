#!/usr/bin/env node
// Regenerates corpus/from-tests.json: every call the git-updater test suite makes to the
// pure functions we have fixtures for, with the arguments as the test passed them.
//
//   node extract-test-corpus.mjs <git-updater checkout>
//
// The checkout must be at the pinned commit with dependencies installed (setup.sh). The
// result is committed, so export.mjs never needs to run the tests.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkoutDir } from './lib/pin.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = checkoutDir(process.argv[2]);
const srcDir = path.join(root, 'src');
const testDir = path.join(root, 'test');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-record-'));
const sandbox = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-record-sandbox-'));

// runner.run() passes the REAL machine's os-release host into resolveAsset. That is a host value,
// so it is replaced by null ("no host information"), which is what a pinned run means anyway.
const localHost = (() => {
  try {
    const t = fs.readFileSync('/etc/os-release', 'utf8');
    const get = (k) => (t.match(new RegExp(`^${k}=(.*)$`, 'm')) || [])[1]?.replace(/^["']|["']$/g, '');
    return { id: get('ID'), versionId: get('VERSION_ID') };
  } catch {
    return null;
  }
})();
const scrubHost = (v) => {
  if (Array.isArray(v)) return v.map(scrubHost);
  if (v && typeof v === 'object') {
    const k = Object.keys(v);
    if (localHost && k.length === 2 && k.includes('id') && k.includes('versionId') && v.id === localHost.id && v.versionId === localHost.versionId) return null;
    return Object.fromEntries(k.map((x) => [x, scrubHost(v[x])]));
  }
  return v;
};

const calls = new Map();
const files = fs.readdirSync(testDir).filter((f) => f.endsWith('.test.js')).sort();
for (const f of files) {
  const out = path.join(tmp, f + '.jsonl');
  const r = spawnSync(process.execPath, ['--test', path.join(testDir, f)], {
    cwd: root,
    env: {
      ...process.env,
      // node --test runs the file in a child that inherits NODE_OPTIONS, which is how the
      // recorder gets preloaded while NODE_TEST_CONTEXT (the suite's sandbox switch) is set.
      NODE_OPTIONS: `--require ${path.join(here, 'lib/record-hook.cjs')}`,
      MOLT_RECORD_OUT: out,
      MOLT_RECORD_SRC: srcDir,
      MOLT_RECORD_FILE: f,
      // keep the suite's own sandbox logic away from the real home directory
      GITUPDATER_CONFIG_DIR: sandbox,
      GITUPDATER_DATA_DIR: sandbox,
    },
    encoding: 'utf8',
  });
  if (r.status !== 0) {
    console.error(`test file ${f} failed under the recorder:\n${r.stdout}\n${r.stderr}`);
    process.exit(1);
  }
  if (!fs.existsSync(out)) continue;
  for (const line of fs.readFileSync(out, 'utf8').split('\n').filter(Boolean)) {
    const c = JSON.parse(line);
    c.args = scrubHost(c.args);
    const key = c.fn + '\u0000' + JSON.stringify(c.args);
    if (!calls.has(key)) calls.set(key, { fn: c.fn, args: c.args, sources: [] });
    const s = calls.get(key).sources;
    if (!s.some((x) => x.file === c.file && x.test === c.test)) s.push({ file: c.file, test: c.test });
  }
}
fs.rmSync(tmp, { recursive: true, force: true });
fs.rmSync(sandbox, { recursive: true, force: true });

const list = [...calls.values()].sort(
  (a, b) => a.fn.localeCompare(b.fn) || JSON.stringify(a.args).localeCompare(JSON.stringify(b.args))
);
for (const c of list) c.sources.sort((a, b) => a.file.localeCompare(b.file) || a.test.localeCompare(b.test));
fs.writeFileSync(path.join(here, 'corpus/from-tests.json'), JSON.stringify(list, null, 1) + '\n');
const byFn = {};
for (const c of list) byFn[c.fn] = (byFn[c.fn] || 0) + 1;
console.log(`recorded ${list.length} distinct calls from ${files.length} test files`);
console.log(byFn);
