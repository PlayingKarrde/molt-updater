'use strict';
// Preloaded (node --require) while a git-updater test file runs. It wraps the pure
// functions the tests call and appends one JSON line per OUTERMOST call: the function, the
// arguments exactly as the test passed them, and the test that made the call. This is how
// the corpus gets "every input the existing tests use" without anyone retyping them.
//
// Only the outermost call is recorded, so core.pickAsset reached from inside
// runner.retypeIfUnavailable is not mistaken for a test input.

const fs = require('fs');
const path = require('path');
const Module = require('module');

const OUT = process.env.MOLT_RECORD_OUT;
const SRC = process.env.MOLT_RECORD_SRC; // absolute path of git-updater's src/
const FILE = process.env.MOLT_RECORD_FILE; // test file being run
if (!OUT || !SRC || !FILE) throw new Error('record-hook: MOLT_RECORD_OUT / _SRC / _FILE are required');

const WRAP = {
  'core.js': [
    'normTag', 'cmpVersion', 'pickLaunchFile', 'alignInstalledVersion', 'compilePattern', 'matchAsset',
    'pickAsset', 'pickWindowsAsset', 'assetPatternFor', 'assetChoices', 'resolveAsset', 'guessKind',
    'installerCmd', 'validateConfig', 'resolvePortableDir', 'findCategory', 'portableRootFor',
    'defaultPortableDir', 'validateCategories', 'planRelocations', 'buildSummary',
  ],
  'detect.js': ['nameMatches'],
  'runner.js': ['retypeIfUnavailable'],
  'catalog.js': ['matchInstalled', 'onPlatform', 'findInstalled'],
  'platform/win.js': ['parseHive', 'parseTasklist', 'cleanIconPath'],
  'platform/mac.js': ['parseSystemProfiler', 'parseInfoPlistXml', 'parsePs', 'stderrReason', 'mountFailure'],
  'platform/linux.js': [
    'cleanDebVersion', 'parseDpkg', 'parseRpm', 'parseFlatpak', 'parseSnap', 'parsePs', 'pickLaunchPath', 'parseExec',
  ],
  'platform/appfilter.js': ['isInstalledAppPath'],
  'platform/assets.js': ['macCompanionZips', 'linuxReleaseScore'],
  'tar.js': ['safeJoin', 'safeLinkTarget'],
  'selfupdate.js': ['selfUpdateAssets', 'appImageAsset', 'relaunchEnv', 'waitPidArg', 'layout'],
};

// Neutral stand-ins for the third-party author's home directories that appear in the suite.
const SCRUB = [
  [/\/Users\/teej/g, '/Users/example'],
  [/\/home\/tj\b/g, '/home/example'],
  // mkdtemp suffixes are random per run; a fixture must not carry them.
  [/\/tmp\/(gu-[a-z-]+)-[A-Za-z0-9]{6}\b/g, '/tmp/$1-XXXXXX'],
];

let current = '(outside a test)';
let depth = 0;
let skipped = 0;

function enc(v, seen = new Set()) {
  if (v === undefined) return { $undefined: true };
  if (typeof v === 'function') throw new Error('function');
  if (v === null || typeof v !== 'object') {
    if (typeof v === 'number' && !Number.isFinite(v)) return { $number: String(v) };
    return v;
  }
  if (seen.has(v)) throw new Error('cycle');
  seen.add(v);
  try {
    if (v instanceof Set) return { $set: [...v].map((x) => enc(x, seen)) };
    if (v instanceof RegExp) return { $regex: v.source, flags: v.flags };
    if (Buffer.isBuffer(v)) return { $buffer: v.toString('base64') };
    if (Array.isArray(v)) return v.map((x) => enc(x, seen));
    const o = {};
    for (const k of Object.keys(v)) o[k] = enc(v[k], seen);
    return o;
  } finally {
    seen.delete(v);
  }
}

function record(fn, args) {
  let line;
  try {
    line = JSON.stringify({ fn, args: args.map((a) => enc(a)), file: FILE, test: current });
  } catch {
    skipped++;
    return;
  }
  for (const [re, to] of SCRUB) line = line.replace(re, to);
  fs.appendFileSync(OUT, line + '\n');
}

function wrapExports(rel, exp) {
  if (exp.__molt_wrapped) return;
  Object.defineProperty(exp, '__molt_wrapped', { value: true, enumerable: false });
  for (const name of WRAP[rel]) {
    const orig = exp[name];
    if (typeof orig !== 'function') continue;
    const label = rel.replace(/\.js$/, '').replace(/^platform\//, 'platform/') + '.' + name;
    const wrapped = function (...args) {
      if (depth === 0) record(label, args);
      depth++;
      try {
        return orig.apply(this, args);
      } finally {
        depth--;
      }
    };
    // retypeIfNoInstaller is the same function under its old name.
    for (const k of Object.keys(exp)) if (exp[k] === orig) exp[k] = wrapped;
  }
}

// Intercept src/ modules as they load.
const origLoad = Module._load;
Module._load = function (request, parent, isMain) {
  const exp = origLoad.apply(this, arguments);
  if (request === 'node:test' && !exp.__molt_wrapped_test) return wrapTest(exp);
  try {
    const file = Module._resolveFilename(request, parent);
    if (file.startsWith(SRC + path.sep)) {
      const rel = file.slice(SRC.length + 1).split(path.sep).join('/');
      if (WRAP[rel] && exp && typeof exp === 'object') wrapExports(rel, exp);
    }
  } catch {
    // builtin or unresolved: nothing to wrap
  }
  return exp;
};

// Track which test is running, so each recorded input says where it came from.
let testWrapped;
function wrapTest(mod) {
  if (testWrapped) return testWrapped;
  const wrap = (orig) =>
    function (...args) {
      const i = args.findIndex((a) => typeof a === 'function');
      if (i >= 0) {
        const name = typeof args[0] === 'string' ? args[0] : '(unnamed)';
        const fn = args[i];
        args[i] = function (...a) {
          current = name;
          return fn.apply(this, a);
        };
      }
      return orig.apply(this, args);
    };
  const t = wrap(mod.test);
  for (const k of Object.keys(mod.test)) t[k] = mod.test[k] && typeof mod.test[k] === 'function' ? wrap(mod.test[k]) : mod.test[k];
  testWrapped = Object.assign({}, mod, { test: t, it: t });
  Object.defineProperty(testWrapped, '__molt_wrapped_test', { value: true });
  return testWrapped;
}

process.on('exit', () => {
  if (skipped) fs.appendFileSync(OUT + '.skipped', `${FILE}\t${skipped}\n`);
});
