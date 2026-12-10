import { Fixture, outcome, clone, testFiles } from '../lib/util.mjs';
import { json, recorded } from '../lib/corpus.mjs';

const PLATFORMS = ['win32', 'darwin', 'linux'];
const rowsOf = (list) => list.map((r) => ({ DisplayName: r.name, DisplayVersion: r.version }));

export default function catalogGen({ catalog }) {
  const out = [];
  const C = catalog.CATALOG;
  const inv = json('inventories.json');

  // ---------------- the data itself ----------------
  {
    const f = new Fixture('catalog/CATALOG.json', 'catalog.CATALOG', 'src/catalog.js', {
      notes:
        'The catalog as data, in source order. match is a JavaScript RegExp (source + flags, always case-insensitive); platforms is absent for "all platforms"; ' +
        'linux is absent for "never offered on Linux". output.count is the entry count the Rust catalog must equal.',
    });
    const entries = C.map((e, i) => ({
      index: i,
      name: e.name,
      repo: e.repo,
      match: { source: e.match.source, flags: e.match.flags },
      ...(e.platforms ? { platforms: e.platforms } : {}),
      ...(e.linux ? { linux: e.linux } : {}),
    }));
    const byPlat = {};
    for (const p of PLATFORMS) byPlat[p] = C.filter((e) => catalog.onPlatform(e, p)).length;
    f.add(
      'the whole catalog',
      {},
      {
        output: {
          count: C.length,
          offeredOnPlatform: byPlat,
          withLinuxIdentifiers: C.filter((e) => e.linux).length,
          withPlatformsField: C.filter((e) => e.platforms).length,
          entries,
        },
      }
    );
    out.push(f);
  }

  // ---------------- onPlatform ----------------
  {
    const f = new Fixture('catalog/onPlatform.json', 'catalog.onPlatform', 'src/catalog.js', {
      notes: 'One case per platform over the REAL catalog: output is the entry names offered on it, in catalog order. Then synthetic entries (platforms field shapes).',
    });
    for (const p of [...PLATFORMS, 'freebsd']) f.add(`real catalog on ${p}`, { platform: p }, { output: C.filter((e) => catalog.onPlatform(e, p)).map((e) => e.name) });
    for (const [label, entry] of [
      ['no platforms field means everywhere', {}],
      ['platforms win32 only', { platforms: ['win32'] }],
      ['platforms darwin + linux', { platforms: ['darwin', 'linux'] }],
      ['an empty platforms array means nowhere', { platforms: [] }],
      ['platforms null means everywhere', { platforms: null }],
    ]) {
      f.add(label, { entry, platforms: PLATFORMS.concat('freebsd') }, { output: Object.fromEntries(PLATFORMS.concat('freebsd').map((p) => [p, catalog.onPlatform(entry, p)])) });
    }
    out.push(f);
  }

  // ---------------- findInstalled ----------------
  {
    const f = new Fixture('catalog/findInstalled.json', 'catalog.findInstalled', 'src/catalog.js', {
      notes:
        'input: { entry: { name, match: {source, flags}, linux? }, installed: [{ DisplayName, DisplayVersion }], platform }. output: the first matching row (the object as given) or null. ' +
        'Windows/macOS: entry.match.test(DisplayName). Linux: exact, case-insensitive equality with an identifier in entry.linux, and nothing else.',
    });
    const mk = (e) => ({ ...e, match: new RegExp(e.match.source, e.match.flags) });
    const cases = [
      ['regex matches the first row that fits', { name: 'X', repo: 'o/x', match: { source: '^foo', flags: 'i' } }, ['Bar', 'FOO 1.0', 'foo 2.0'], PLATFORMS],
      ['regex is not anchored unless the entry says so', { name: 'X', repo: 'o/x', match: { source: 'foo', flags: 'i' } }, ['libfoo-dev'], PLATFORMS],
      ['linux ignores the regex entirely', { name: 'X', repo: 'o/x', match: { source: '.*', flags: '' }, linux: ['x'] }, ['anything', 'X'], PLATFORMS],
      ['linux without identifiers never matches', { name: 'X', repo: 'o/x', match: { source: '.*', flags: '' } }, ['x', 'X'], PLATFORMS],
      ['linux identifiers compare case-insensitively', { name: 'X', repo: 'o/x', match: { source: 'zzz', flags: '' }, linux: ['MyApp'] }, ['myapp'], PLATFORMS],
      ['linux identifier must be the whole name', { name: 'X', repo: 'o/x', match: { source: 'zzz', flags: '' }, linux: ['obs'] }, ['obs-studio', 'libobs'], PLATFORMS],
      ['rows without a DisplayName do not match on linux', { name: 'X', repo: 'o/x', match: { source: 'zzz', flags: '' }, linux: [''] }, [null, ''], ['linux']],
      ['empty inventory', { name: 'X', repo: 'o/x', match: { source: 'foo', flags: 'i' }, linux: ['foo'] }, [], PLATFORMS],
    ];
    for (const [label, entry, names, plats] of cases) {
      for (const platform of plats) {
        const installed = names.map((n, i) => ({ DisplayName: n, DisplayVersion: String(i + 1) }));
        const res = outcome(() => catalog.findInstalled(mk(entry), clone(installed), platform) ?? null);
        f.add(`${label} [${platform}]`, { entry, installed, platform }, res, names.length ? {} : { emptyReason: 'no installed rows: nothing can match' });
      }
    }
    // null installed list
    f.add('a null installed list behaves as empty [win32]', { entry: { name: 'X', repo: 'o/x', match: { source: 'foo', flags: 'i' } }, installed: null, platform: 'win32' }, outcome(() => catalog.findInstalled(mk({ name: 'X', repo: 'o/x', match: { source: 'foo', flags: 'i' } }), null, 'win32') ?? null));
    out.push(f);
  }

  // ---------------- matchInstalled ----------------
  {
    const f = new Fixture('catalog/matchInstalled.json', 'catalog.matchInstalled', 'src/catalog.js', {
      notes:
        'input: { installed: [{ DisplayName, DisplayVersion }], trackedRepos: [lower-case "owner/repo"], platform }. output: [{ name, repo, displayName, version, tracked }] in CATALOG ORDER, ' +
        'one row per entry that is offered on the platform and has a match. version is "" when DisplayVersion is missing. ' +
        'Cases that expect no rows say why in emptyReason.',
    });
    const seen = new Map();
    const add = (name, installed, tracked, platform, sources, emptyReason) => {
      const key = JSON.stringify([installed, tracked, platform]);
      if (seen.has(key)) return;
      seen.set(key, true);
      const res = outcome(() => catalog.matchInstalled(clone(installed), new Set(tracked), platform));
      f.add(name, { installed, trackedRepos: tracked, platform }, res, { sources: testFiles((sources || []).map((file) => ({ file }))), ...(emptyReason ? { emptyReason } : {}) });
    };
    for (const c of recorded('catalog.matchInstalled')) {
      const tracked = c.args[1] ? [...c.args[1]].sort() : [];
      add(c.sources[0].test, c.args[0], tracked, c.args[2], c.sources.map((s) => s.file), `${c.sources[0].test}: the test asserts that nothing matches`);
    }
    add('rows with no DisplayVersion give an empty version [win32]', [{ DisplayName: 'ShareX' }], [], 'win32');
    add('a null installed list behaves as empty [win32]', null, [], 'win32', [], 'no inventory');
    add('a null trackedRepos set is "nothing tracked" [win32]', [{ DisplayName: 'ShareX', DisplayVersion: '1' }], null, 'win32');
    add('tracked is matched on the lower-cased repo [win32]', [{ DisplayName: 'ShareX', DisplayVersion: '1' }], ['sharex/sharex'], 'win32');
    add('tracked set given in the wrong case does not match [win32]', [{ DisplayName: 'ShareX', DisplayVersion: '1' }], ['ShareX/ShareX'], 'win32');
    add('one inventory row matching two entries yields two rows [win32]', [{ DisplayName: 'Open-Shell Classic Shell', DisplayVersion: '4' }], [], 'win32');
    add('unknown platform (freebsd): the regex path applies, not the Linux identifier path', [{ DisplayName: 'obs-studio', DisplayVersion: '1' }, { DisplayName: 'ShareX', DisplayVersion: '1' }], [], 'freebsd', [], '"obs-studio" does not satisfy /OBS Studio/i (the Linux identifier list is only consulted for platform linux) and ShareX is a win32-only entry');
    add('unknown platform (freebsd) matches by regex on a human-facing name', [{ DisplayName: 'OBS Studio', DisplayVersion: '1' }], [], 'freebsd');
    out.push(f);

    const m = new Fixture('catalog/matchInstalled.matrix.json', 'catalog.matchInstalled', 'src/catalog.js', {
      notes:
        'One case per platform and inventory. The inventories are: every inventory in corpus/inventories.json for that platform ("inventory:<name>"), every catalog entry name ("every entry name"), ' +
        'every Linux identifier ("every linux id"), and the entry names upper-cased ("entry names upper-cased"). trackedRepos is the first three repos of the result set lower-cased where present, else empty.',
    });
    for (const platform of PLATFORMS) {
      const invs = Object.entries(inv[platform] || {}).map(([k, rows]) => [`inventory:${k}`, rowsOf(rows)]);
      invs.push(['every entry name', C.map((e) => ({ DisplayName: e.name, DisplayVersion: '1.0' }))]);
      invs.push(['every linux id', C.flatMap((e) => (e.linux || []).map((id) => ({ DisplayName: id, DisplayVersion: '1.0' })))]);
      invs.push(['entry names upper-cased', C.map((e) => ({ DisplayName: e.name.toUpperCase(), DisplayVersion: '1.0' }))]);
      for (const [label, installed] of invs) {
        const first = catalog.matchInstalled(clone(installed), new Set(), platform);
        const tracked = first.slice(0, 3).map((r) => r.repo.toLowerCase()).sort();
        const res = outcome(() => catalog.matchInstalled(clone(installed), new Set(tracked), platform));
        m.add(`${platform}: ${label}`, { installed, trackedRepos: tracked, platform }, res, res.output && res.output.length === 0 ? { emptyReason: 'this inventory contains nothing the platform rules accept' } : {});
      }
    }
    out.push(m);
  }
  return out;
}
