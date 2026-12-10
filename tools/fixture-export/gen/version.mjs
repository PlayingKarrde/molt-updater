import { Fixture, outcome, testFiles } from '../lib/util.mjs';
import { recorded, json, allVersions, releases } from '../lib/corpus.mjs';
import { internals } from '../lib/internals.mjs';

// core.cmpVersion, core.normTag, core.alignInstalledVersion.
export default function version({ core, root }) {
  const out = [];
  const pairs = json('version-pairs.json');
  const vers = allVersions();

  // ---- normTag ----
  {
    const f = new Fixture('version/normTag.json', 'core.normTag', 'src/core.js');
    const seen = new Map();
    for (const c of recorded('core.normTag')) seen.set(JSON.stringify(c.args[0]), c.sources);
    for (const v of vers) if (!seen.has(JSON.stringify(v))) seen.set(JSON.stringify(v), []);
    for (const extra of [null]) if (!seen.has(JSON.stringify(extra))) seen.set(JSON.stringify(extra), []);
    for (const [k, sources] of [...seen].sort((a, b) => a[0].localeCompare(b[0], 'en'))) {
      const t = JSON.parse(k);
      f.add(`normTag(${k})`, { tag: t }, outcome(() => core.normTag(t)), { sources: testFiles(sources) });
    }
    out.push(f);
  }

  // ---- cmpVersion: flat cases (tests + hand-picked pairs) ----
  {
    const f = new Fixture('version/cmpVersion.json', 'core.cmpVersion', 'src/core.js', {
      notes: 'output is the sign of the comparison (-1, 0, 1); a, b are strings (null allowed, read as "").',
    });
    const add = (a, b, sources, note) => {
      const name = `${JSON.stringify(a)} vs ${JSON.stringify(b)}`;
      if (f.seen.has(name)) return;
      f.add(name, { a, b }, outcome(() => core.cmpVersion(a, b)), { sources: testFiles(sources), ...(note ? { note } : {}) });
    };
    for (const c of recorded('core.cmpVersion')) add(c.args[0], c.args[1], c.sources);
    for (const [a, b, note] of pairs.cmp) add(a, b, [], note);
    add(null, '1.0', [], 'null is read as the empty string');
    add('1.0', null, [], 'null is read as the empty string');
    out.push(f);
  }

  // ---- cmpVersion: all pairs ----
  {
    const f = new Fixture('version/cmpVersion.matrix.json', 'core.cmpVersion', 'src/core.js', {
      notes: 'One case. output[i][j] = cmpVersion(versions[i], versions[j]). Covers every string in corpus/versions.json plus every real release tag in corpus/releases.',
    });
    const table = vers.map((a) => vers.map((b) => core.cmpVersion(a, b)));
    f.add('all pairs', { versions: vers }, { output: table });
    out.push(f);
  }

  // ---- alignInstalledVersion ----
  {
    const f = new Fixture('version/alignInstalledVersion.json', 'core.alignInstalledVersion', 'src/core.js', {
      notes: 'output is a version string, or null when no alignment applies.',
    });
    const add = (installed, latest, sources, note) => {
      const name = `installed ${JSON.stringify(installed)} latest ${JSON.stringify(latest)}`;
      if (f.seen.has(name)) return;
      f.add(name, { installed, latest }, outcome(() => core.alignInstalledVersion(installed, latest)), {
        sources: testFiles(sources),
        ...(note ? { note } : {}),
      });
    };
    for (const c of recorded('core.alignInstalledVersion')) add(c.args[0], c.args[1], c.sources);
    for (const [i, l, note] of pairs.align) add(i, l, [], note);
    out.push(f);

    const m = new Fixture('version/alignInstalledVersion.matrix.json', 'core.alignInstalledVersion', 'src/core.js', {
      notes: 'One case. output[i][j] = alignInstalledVersion(versions[i], versions[j]) (string or null).',
    });
    m.add('all pairs', { versions: vers }, { output: vers.map((a) => vers.map((b) => core.alignInstalledVersion(a, b))) });
    out.push(m);
  }
  // ---- splitVer (not exported by git-updater; reached through lib/internals.mjs) ----
  {
    const { splitVer } = internals(root, 'core.js', ['splitVer']);
    const f = new Fixture('version/splitVer.json', 'core.splitVer (internal)', 'src/core.js', {
      notes:
        'The parser behind cmpVersion/alignInstalledVersion, not exported by git-updater (reached by compiling the pinned file with one appended export line). ' +
        'output: { nums: [integers, parseInt: values past 2^53 lose precision], pre: string } ; pre is "" for a release. Strings that are not dotted numbers fall back (see the cases). ' +
        'A Rust port may keep this private but must reproduce its decisions.',
    });
    const seen = new Set();
    for (const v of [...vers, null, undefined].filter((x) => x !== undefined)) {
      const k = JSON.stringify(v);
      if (seen.has(k)) continue;
      seen.add(k);
      f.add(`splitVer(${k})`, { version: v }, outcome(() => splitVer(v)));
    }
    out.push(f);
  }
  return out;
}
