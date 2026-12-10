import { Fixture, outcome, testFiles } from '../lib/util.mjs';
import { json, recorded } from '../lib/corpus.mjs';
import { internals } from '../lib/internals.mjs';
import { withPlatform, withPlatformAsync, clone } from '../lib/util.mjs';

const PLATFORMS = ['win32', 'darwin', 'linux'];

export default async function detect({ detect, catalog, root }) {
  const out = [];
  const names = json('names.json');

  // ---------------- nameMatches ----------------
  {
    const f = new Fixture('detect/nameMatches.json', 'detect.nameMatches', 'src/detect.js', {
      notes:
        'input: { name, needle, platform }. Linux accepts only "needle is the same as, or a token run of, name"; every other platform also accepts the reverse. ' +
        'name/needle may be null or the empty string (never a match). Every pair runs on all three platforms.',
    });
    const seen = new Map();
    const add = (name, needle, sources) => {
      const key = JSON.stringify([name, needle]);
      if (!seen.has(key)) seen.set(key, { name, needle, sources: new Set() });
      for (const s of sources) seen.get(key).sources.add(s);
    };
    for (const c of recorded('detect.nameMatches')) add(c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const [a, b] of names.pairs) add(a, b, []);
    for (const { name, needle, sources } of seen.values()) {
      for (const platform of PLATFORMS) {
        f.add(`${JSON.stringify(name)} ~ ${JSON.stringify(needle)} [${platform}]`, { name, needle, platform }, outcome(() => detect.nameMatches(name, needle, platform)), {
          sources: testFiles([...sources].map((file) => ({ file }))),
        });
      }
    }
    out.push(f);

    // The catalog's own names against their repo names, as a table per platform.
    const m = new Fixture('detect/nameMatches.matrix.json', 'detect.nameMatches', 'src/detect.js', {
      notes:
        'One case per platform. output[i] = nameMatches(pairs[i][0], pairs[i][1], platform). Pairs: every catalog entry name and every Linux identifier against the repo name of its own entry (the realistic positives), ' +
        'and against the repo name of the NEXT entry in the catalog (realistic negatives).',
    });
    const pairs = [];
    const C = catalog.CATALOG;
    C.forEach((e, i) => {
      const own = e.repo.split('/')[1];
      const other = C[(i + 1) % C.length].repo.split('/')[1];
      for (const n of [e.name, ...(e.linux || [])]) {
        pairs.push([n, own]);
        pairs.push([n, other]);
      }
    });
    for (const platform of PLATFORMS) m.add(platform, { platform, pairs }, { output: pairs.map(([a, b]) => detect.nameMatches(a, b, platform)) });
    out.push(m);
  }

  // ---------------- tokenRuns, procMatches (not exported; see lib/internals.mjs) ----------------
  const inner = internals(root, 'detect.js', ['tokenRuns', 'tokens', 'norm', 'procMatches']);
  {
    const f = new Fixture('detect/tokenRuns.json', 'detect.tokenRuns (internal)', 'src/detect.js', {
      notes:
        'tokenRuns is not exported; it is reached by evaluating the pinned file with its bindings re-exported (lib/internals.mjs). ' +
        'output.tokens = tokens(name): lower-cased, a trailing .exe/.app removed, split on runs of non [a-z0-9]. ' +
        'output.runs = tokenRuns(name) as a SORTED array (it is a Set: every contiguous run of tokens, joined). output.norm = norm(name): lower-cased, .exe/.app removed, non-alphanumerics dropped.',
    });
    const set = new Set();
    for (const c of recorded('detect.nameMatches')) for (const a of c.args.slice(0, 2)) set.add(a);
    for (const [a, b] of names.pairs) {
      set.add(a);
      set.add(b);
    }
    for (const e of catalog.CATALOG) {
      set.add(e.name);
      set.add(e.repo.split('/')[1]);
      for (const l of e.linux || []) set.add(l);
    }
    for (const v of [undefined, 0, 'a.b.c', 'A--B__C', '.exe', 'x.EXE', 'x.app.app', 'x.exe.app', ' leading space', 'ÄÖ', '7-Zip 26.02 (x64 edition)']) set.add(v);
    const list = [...set].filter((v) => v !== undefined).sort((a, b) => String(a).localeCompare(String(b), 'en') || (a === null ? -1 : 1));
    for (const n of list) {
      f.add(JSON.stringify(n), { name: n }, outcome(() => ({ tokens: inner.tokens(n), runs: [...inner.tokenRuns(n)].sort(), norm: inner.norm(n) })));
    }
    out.push(f);
  }
  {
    const f = new Fixture('detect/procMatches.json', 'detect.procMatches (internal)', 'src/detect.js', {
      notes:
        'procMatches(procName, needle): nameMatches, plus one extra clause for Linux `comm` truncation: a process name of 15 or more normalised characters that is a prefix of the normalised needle also matches. ' +
        'procMatches calls nameMatches WITHOUT a platform, so it reads process.platform; the exporter pins it per case. Not exported by git-updater. One case per platform: output[needle][i] is the result for procNames[i].',
    });
    const inv0 = json('inventories.json');
    const procNames = [...new Set(Object.values(inv0.processes).flat().map((p) => p.name))];
    const needles = inv0.processNeedles.filter((x) => x !== '');
    for (const platform of PLATFORMS) {
      const output = {};
      for (const needle of needles) output[needle] = procNames.map((n) => withPlatform(platform, () => inner.procMatches(n, needle)));
      f.add(platform, { platform, procNames, needles }, { output });
    }
    out.push(f);
  }

  // ---------------- inventory-driven: installedVersion / installedFlavor / launchTarget / isRunning ----------------
  const inv = json('inventories.json');
  const platformMod = (await import('node:module')).createRequire(root + '/src/index.js')(root + '/src/platform');
  {
    const f1 = new Fixture('detect/installedVersion.json', 'detect.installedVersion', 'src/detect.js', {
      notes:
        'One case per (platform, inventory). The inventory is what platform.installedApps() returned (rows with name/version/flavor/path/location); platform is process.platform, which nameMatches reads here. ' +
        'output[needle] = the HIGHEST matching version by cmpVersion (the winner is the last of the cmpVersion-sorted matches), or null when nothing matches.',
    });
    const f2 = new Fixture('detect/installedFlavor.json', 'detect.installedFlavor', 'src/detect.js', {
      notes: 'As installedVersion; output[needle] = flavor of the highest-versioned matching row (null when it has none, or nothing matches).',
    });
    const f3 = new Fixture('detect/launchTarget.json', 'detect.launchTarget', 'src/detect.js', {
      notes:
        'As installedVersion; output[needle] = { path, location } of the highest-versioned matching row, or null. A row with neither path nor location falls through to platform.launchTargetFor, ' +
        'stubbed here to return null, so that case yields { path: null, location: null }.',
    });
    for (const platform of PLATFORMS) {
      for (const [invName, rows] of Object.entries(inv[platform])) {
        const needles = inv.needles;
        const run = async (fn) => {
          const saved = { installedApps: platformMod.installedApps, launchTargetFor: platformMod.launchTargetFor };
          platformMod.installedApps = async () => clone(rows);
          platformMod.launchTargetFor = async () => null;
          detect.clearCache();
          try {
            const res = {};
            for (const n of needles) res[n === '' ? '(empty)' : n] = await withPlatformAsync(platform, async () => (await fn(n)) ?? null);
            return res;
          } finally {
            Object.assign(platformMod, saved);
            detect.clearCache();
          }
        };
        const input = { platform, inventory: rows, needles };
        f1.add(`${platform}: ${invName}`, input, { output: await run((n) => detect.installedVersion(n)) });
        f2.add(`${platform}: ${invName}`, input, { output: await run((n) => detect.installedFlavor(n)) });
        f3.add(`${platform}: ${invName}`, input, { output: await run((n) => detect.launchTarget(n)) });
      }
    }
    out.push(f1, f2, f3);

    const f4 = new Fixture('detect/isRunning.json', 'detect.isRunning', 'src/detect.js', {
      notes:
        'One case per platform. processes is what platform.runningProcesses() returned ([{ name, pid }]); output[needle] = whether any process matches. ' +
        'A needle that normalises to fewer than 3 characters never matches (matchProcs returns early). Process names use procMatches (see procMatches.json).',
    });
    for (const platform of PLATFORMS) {
      const procs = inv.processes[platform];
      const res = {};
      const saved = platformMod.runningProcesses;
      platformMod.runningProcesses = async () => clone(procs);
      try {
        for (const n of inv.processNeedles) res[n] = await withPlatformAsync(platform, () => detect.isRunning(n));
      } finally {
        platformMod.runningProcesses = saved;
      }
      f4.add(platform, { platform, processes: procs, needles: inv.processNeedles }, { output: res });
    }
    out.push(f4);
  }
  return out;
}
