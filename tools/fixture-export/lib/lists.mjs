// The pool of release asset lists the matrix fixtures run over: every real release in
// corpus/releases plus every distinct list the git-updater tests used.
import { releases, recorded } from './corpus.mjs';

export const ARCHS = { win32: ['x64', 'arm64', 'ia32'], darwin: ['x64', 'arm64'], linux: ['x64', 'arm64', 'ia32'] };
export const PLATFORMS = ['win32', 'darwin', 'linux'];
export const FLAVORS = { win32: [null, 'msi', 'exe'], darwin: [null], linux: [null, 'deb', 'rpm'] };

const nameOf = (a) => (typeof a === 'string' ? a : a.name);

// [{ id, names, tag|null, kind: 'release'|'tests', sources: [test files] }]
export function listPool() {
  const pool = [];
  const byKey = new Map();
  for (const r of releases()) {
    const e = { id: `${r.id}@${r.tag}`, names: r.assets, tag: r.tag, kind: 'release', sources: [] };
    pool.push(e);
  }
  const fromTests = [
    ['core.pickAsset', (a) => a[0]],
    ['core.pickWindowsAsset', (a) => a[0]],
    ['core.resolveAsset', (a) => a[1]],
    ['core.assetChoices', (a) => a[0]],
    ['runner.retypeIfUnavailable', (a) => a[1] && a[1].assets],
    ['core.matchAsset', (a) => a[0]],
    ['selfupdate.appImageAsset', (a) => a[0]],
    ['selfupdate.selfUpdateAssets', (a) => a[0]],
  ];
  for (const [fn, pick] of fromTests) {
    for (const c of recorded(fn)) {
      const list = pick(c.args);
      if (!Array.isArray(list) || !list.length) continue;
      const names = list.map(nameOf);
      const key = JSON.stringify(names);
      let e = byKey.get(key);
      if (!e) {
        e = { id: `tests: ${names[0]}${names.length > 1 ? ` +${names.length - 1}` : ''}`, names, tag: null, kind: 'tests', sources: [] };
        byKey.set(key, e);
        pool.push(e);
      }
      for (const s of c.sources) if (!e.sources.includes(s.file)) e.sources.push(s.file);
    }
  }
  // unique ids
  const seen = new Map();
  for (const e of pool) {
    const n = seen.get(e.id) || 0;
    seen.set(e.id, n + 1);
    if (n) e.id += ` #${n + 1}`;
  }
  for (const e of pool) e.sources.sort();
  return pool;
}

// Does any asset name carry a distro release token the Linux scorer could act on?
export const hasDistroToken = (names) => names.some((n) => /(ubuntu|debian|fedora|opensuse|leap|rhel|centos|rocky|alma)[-_.]?\d/i.test(n));

export const HOSTS = [
  null,
  { id: 'ubuntu', versionId: '22.04' },
  { id: 'ubuntu', versionId: '24.04' },
  { id: 'ubuntu', versionId: '26.04' },
  { id: 'ubuntu', versionId: '28.04' },
  { id: 'debian', versionId: '12' },
  { id: 'fedora', versionId: '42' },
  { id: 'opensuse', versionId: '15.6' },
];
