import { Fixture, outcome, withArch, testFiles, elide, names as nm } from '../lib/util.mjs';
import { json, recorded, releases } from '../lib/corpus.mjs';
import { ARCHS, PLATFORMS, FLAVORS, HOSTS, listPool, hasDistroToken } from '../lib/lists.mjs';

const nameOf = (a) => (typeof a === 'string' ? a : a.name);
const assetObjs = (names) => (names ? names.map((name) => ({ name })) : names);
const hostKey = (h) => (h ? `${h.id}-${h.versionId}` : 'no-host');

// Expand a (possibly unpinned) recorded call into fully pinned (platform, arch) pairs.
function pins(platform, arch) {
  const ps = platform ? [platform] : PLATFORMS;
  const out = [];
  for (const p of ps) for (const a of arch ? [arch] : ARCHS[p] || ARCHS.linux) out.push([p, a]);
  return out;
}

export default function assets({ core, assets: assetMod }) {
  const out = [];
  const pool = listPool();
  const probes = json('asset-probes.json');

  // =====================================================================================
  // pickAsset (flat): every call the tests make (pinned and expanded) + hand probes
  // =====================================================================================
  const pick = new Fixture('assets/pickAsset.json', 'core.pickAsset', 'src/core.js', {
    notes:
      'input: { assets: [names], type, arch, flavor, platform, host }. output: the chosen asset NAME. ' +
      'Calls that left arch or platform unset in the JS tests are expanded to every real value, so nothing inherits the host.',
  });
  {
    const merged = new Map();
    const add = (inp, sources, label, note) => {
      const key = JSON.stringify(inp);
      if (!merged.has(key)) merged.set(key, { inp, sources: new Set(), label, note });
      for (const s of sources) merged.get(key).sources.add(s);
    };
    for (const c of recorded('core.pickAsset')) {
      const [assets, type, arch, flavor, platform, host] = c.args;
      for (const [p, a] of pins(platform, arch)) {
        add({ assets: nm(assets || []), type, arch: a, flavor: flavor ?? null, platform: p, host: host ?? null }, c.sources.map((s) => s.file), c.sources[0].test);
      }
    }
    for (const c of recorded('core.pickWindowsAsset')) {
      const [assets, type, arch, flavor] = c.args;
      for (const [p, a] of pins('win32', arch)) {
        add({ assets: nm(assets || []), type, arch: a, flavor: flavor ?? null, platform: p, host: null }, c.sources.map((s) => s.file), c.sources[0].test);
      }
    }
    for (const pr of probes.pick) add({ assets: pr.assets === null ? null : pr.assets, type: pr.type, arch: pr.arch, flavor: pr.flavor, platform: pr.platform, host: pr.host }, [], pr.name);
    for (const { inp, sources, label } of merged.values()) {
      const res = outcome(() => {
        const a = core.pickAsset(assetObjs(inp.assets), inp.type, inp.arch, inp.flavor, inp.platform, inp.host);
        return a.name;
      });
      pick.add(`${label} [${inp.platform}/${inp.arch}/${inp.type}${inp.flavor ? '/' + inp.flavor : ''}${inp.host ? '/' + hostKey(inp.host) : ''}]`, inp, res, {
        sources: testFiles([...sources].map((file) => ({ file }))),
      });
    }
    out.push(pick);
  }

  // =====================================================================================
  // pickAsset (matrix): every list x platform x arch x type x flavour x host
  // =====================================================================================
  {
    const f = new Fixture('assets/pickAsset.matrix.json', 'core.pickAsset', 'src/core.js', {
      notes:
        'One case per release asset list. output is an array of rows { platform, arch, type, flavor, host, name | error }. ' +
        'host is only varied on Linux, and only for lists whose names carry a distro release token. ' +
        'In error messages the trailing asset list ("Assets: a, b, c") is replaced by the placeholder <assets>; the flat fixtures keep the full text.',
    });
    for (const l of pool) {
      const rows = [];
      for (const platform of PLATFORMS) {
        for (const arch of ARCHS[platform]) {
          for (const type of ['portable', 'installer']) {
            for (const flavor of type === 'installer' ? FLAVORS[platform] : [null]) {
              const hosts = platform === 'linux' && hasDistroToken(l.names) && type === 'installer' && arch !== 'ia32' && (flavor === null || flavor === 'deb') ? HOSTS : [null];
              for (const host of hosts) {
                const r = outcome(() => core.pickAsset(assetObjs(l.names), type, arch, flavor, platform, host).name);
                rows.push({ platform, arch, type, flavor, host, ...(r.error ? { error: elide(r.error, l.names) } : { name: r.output }) });
              }
            }
          }
        }
      }
      f.add(l.id, { assets: l.names }, { output: rows }, { sources: l.sources });
    }
    out.push(f);
  }

  // =====================================================================================
  // resolveAsset
  // =====================================================================================
  {
    const f = new Fixture('assets/resolveAsset.json', 'core.resolveAsset', 'src/core.js', {
      notes:
        'input: { repo: { type, asset? }, assets, flavor, platform, host, arch }. resolveAsset has NO arch parameter: it reads process.arch ' +
        'when repo.asset is absent, so the exporter overrides process.arch with `arch`. Ports must take arch explicitly. ' +
        'When repo.asset is set, arch is irrelevant and omitted. error.chooseAsset is the flag that offers the chooser.',
    });
    const merged = new Map();
    const add = (inp, sources, label) => {
      const key = JSON.stringify(inp);
      if (!merged.has(key)) merged.set(key, { inp, sources: new Set(), label });
      for (const s of sources) merged.get(key).sources.add(s);
    };
    for (const c of recorded('core.resolveAsset')) {
      const [repo, assets, flavor, platform, host] = c.args;
      const plats = platform ? [platform] : PLATFORMS;
      for (const p of plats) {
        const archs = repo.asset ? [null] : ARCHS[p];
        for (const a of archs) {
          add({ repo, assets: nm(assets || []), flavor: flavor ?? null, platform: p, host: host ?? null, ...(a ? { arch: a } : {}) }, c.sources.map((s) => s.file), c.sources[0].test);
        }
      }
    }
    for (const { inp, sources, label } of merged.values()) {
      const res = outcome(() => withArch(inp.arch || 'x64', () => core.resolveAsset(JSON.parse(JSON.stringify(inp.repo)), assetObjs(inp.assets), inp.flavor, inp.platform, inp.host).name));
      f.add(`${label} [${inp.platform}${inp.arch ? '/' + inp.arch : ''}]`, inp, res, { sources: testFiles([...sources].map((file) => ({ file }))) });
    }
    // hand cases
    const hand = [
      ['a repo with a saved pattern ignores type and arch', { repo: { type: 'portable', asset: '*-linux-x86_64.AppImage' }, assets: ['a-1.0-linux-x86_64.AppImage', 'a-1.0-linux-aarch64.AppImage'], flavor: null, platform: 'linux', host: null }],
      ['a saved pattern matching two assets asks for a choice', { repo: { type: 'portable', asset: '*.AppImage' }, assets: ['a-1.0-x86_64.AppImage', 'a-1.0-aarch64.AppImage'], flavor: null, platform: 'linux', host: null }],
      ['a saved regex pattern', { repo: { type: 'installer', asset: '/setup\\.exe$/' }, assets: ['a-1.2.3-setup.exe', 'a-1.2.3.zip'], flavor: null, platform: 'win32', host: null }],
      ['an invalid saved regex surfaces the regex error without chooseAsset', { repo: { type: 'installer', asset: '/(/' }, assets: ['a.exe'], flavor: null, platform: 'win32', host: null }],
      ['an empty saved pattern is falsy, so auto-pick runs', { repo: { type: 'portable', asset: '' }, assets: ['a-linux-x64.tar.gz'], flavor: null, platform: 'linux', host: null, arch: 'x64' }],
    ];
    for (const [name, inp] of hand) {
      const res = outcome(() => withArch(inp.arch || 'x64', () => core.resolveAsset(JSON.parse(JSON.stringify(inp.repo)), assetObjs(inp.assets), inp.flavor, inp.platform, inp.host).name));
      f.add(name, inp, res);
    }
    out.push(f);

    // matrix over lists
    const m = new Fixture('assets/resolveAsset.matrix.json', 'core.resolveAsset', 'src/core.js', {
      notes:
        'One case per release asset list. rows: { platform, arch, type, flavor, host, via, name | error }. via = "auto" (no saved pattern), ' +
        '"saved" (pattern made by assetPatternFor(auto-picked name, tag, all names) when auto-pick succeeded), "stale" (that pattern with its first character replaced by "#", so nothing matches), ' +
        '"any" (the pattern "*"). Error messages elide the trailing asset list as <assets>.',
    });
    const combos = [
      ['win32', 'x64', null, null],
      ['win32', 'arm64', null, null],
      ['darwin', 'arm64', null, null],
      ['linux', 'x64', null, { id: 'ubuntu', versionId: '24.04' }],
      ['linux', 'arm64', 'deb', null],
    ];
    for (const l of pool) {
      const rows = [];
      for (const [platform, arch, flavor, host] of combos) {
        for (const type of ['portable', 'installer']) {
          const base = { platform, arch, type, flavor, host };
          const auto = outcome(() => withArch(arch, () => core.resolveAsset({ type }, assetObjs(l.names), flavor, platform, host).name));
          rows.push({ ...base, via: 'auto', ...(auto.error ? { error: elide(auto.error, l.names) } : { name: auto.output }) });
          if (auto.output) {
            const pattern = core.assetPatternFor(auto.output, l.tag ?? '', l.names);
            const saved = outcome(() => withArch(arch, () => core.resolveAsset({ type, asset: pattern }, assetObjs(l.names), flavor, platform, host).name));
            rows.push({ ...base, via: 'saved', pattern, ...(saved.error ? { error: elide(saved.error, l.names) } : { name: saved.output }) });
            const stale = '#' + pattern.slice(1);
            const sr = outcome(() => withArch(arch, () => core.resolveAsset({ type, asset: stale }, assetObjs(l.names), flavor, platform, host).name));
            rows.push({ ...base, via: 'stale', pattern: stale, ...(sr.error ? { error: elide(sr.error, l.names) } : { name: sr.output }) });
          }
        }
      }
      const any = outcome(() => core.resolveAsset({ type: 'portable', asset: '*' }, assetObjs(l.names), null, 'linux', null).name);
      rows.push({ platform: 'linux', arch: 'x64', type: 'portable', flavor: null, host: null, via: 'any', pattern: '*', ...(any.error ? { error: elide(any.error, l.names) } : { name: any.output }) });
      m.add(l.id, { assets: l.names, tag: l.tag }, { output: rows }, { sources: l.sources });
    }
    out.push(m);
  }

  // =====================================================================================
  // assetChoices
  // =====================================================================================
  {
    const f = new Fixture('assets/assetChoices.json', 'core.assetChoices', 'src/core.js', {
      notes:
        'input: { assets: [{name,size}], type, arch, flavor, platform, host }. output: { label, choices: [{name,size,score,status,auto}], auto, close }. ' +
        'score is null for -Infinity. Ties after status and score are ordered by String.prototype.localeCompare, which follows the ICU default locale; the exporter pins en-US. ' +
        'Sizes in the real-release matrix are 0 because the corpus keeps names only.',
    });
    const merged = new Map();
    for (const c of recorded('core.assetChoices')) {
      const [assets, type, arch, flavor, platform, host] = c.args;
      for (const [p, a] of pins(platform, arch)) {
        const inp = { assets: (assets || []).map((x) => ({ name: x.name, size: x.size ?? 0 })), type, arch: a, flavor: flavor ?? null, platform: p, host: host ?? null };
        const key = JSON.stringify(inp);
        if (!merged.has(key)) merged.set(key, { inp, sources: new Set(), label: c.sources[0].test });
        for (const s of c.sources) merged.get(key).sources.add(s.file);
      }
    }
    // hand: metadata filtering and tie ordering
    const handLists = [
      ['metadata files are hidden, builds kept', ['app-1.0-linux-x64.tar.gz', 'app-1.0-linux-x64.tar.gz.sha256', 'SHA256SUMS', 'checksums.txt', 'latest-linux.yml', 'app.blockmap', 'app.sig', 'app.asc', 'app.json', 'sbom.spdx', 'app.intoto.jsonl', 'app.sigstore', 'MD5SUMS.txt', 'app.minisig', 'app.pem', 'app.crt']],
      ['equal scores are ordered by localeCompare (case and punctuation)', ['app_b-linux-x64.tar.gz', 'App_a-linux-x64.tar.gz', 'app-c-linux-x64.tar.gz', 'APP-d-linux-x64.tar.gz', 'app.e-linux-x64.tar.gz', 'App1-linux-x64.tar.gz', 'app10-linux-x64.tar.gz', 'app2-linux-x64.tar.gz']],
      ['empty list', []],
    ];
    for (const [label, ns] of handLists) {
      const inp = { assets: ns.map((name) => ({ name, size: 0 })), type: 'portable', arch: 'x64', flavor: null, platform: 'linux', host: null };
      merged.set(JSON.stringify(inp), { inp, sources: new Set(), label });
    }
    for (const { inp, sources, label } of merged.values()) {
      const res = outcome(() => core.assetChoices(JSON.parse(JSON.stringify(inp.assets)), inp.type, inp.arch, inp.flavor, inp.platform, inp.host));
      f.add(`${label} [${inp.platform}/${inp.arch}/${inp.type}]`, inp, res, { sources: testFiles([...sources].map((file) => ({ file }))) });
    }
    out.push(f);

    const m = new Fixture('assets/assetChoices.matrix.json', 'core.assetChoices', 'src/core.js', {
      notes: 'One case per asset list of at most 25 assets (larger releases would only add bulk); output rows { platform, arch, type, result } with result as for assetChoices.json. flavor null, host null.',
    });
    for (const l of pool.filter((x) => x.names.length <= 25)) {
      const rows = [];
      for (const [platform, arch] of [['win32', 'x64'], ['win32', 'arm64'], ['darwin', 'x64'], ['darwin', 'arm64'], ['linux', 'x64']]) {
        for (const type of ['portable', 'installer']) {
          const r = outcome(() => core.assetChoices(l.names.map((name) => ({ name, size: 0 })), type, arch, null, platform, null));
          rows.push({ platform, arch, type, result: r.output });
        }
      }
      m.add(l.id, { assets: l.names }, { output: rows }, { sources: l.sources });
    }
    out.push(m);
  }

  // =====================================================================================
  // assetPatternFor
  // =====================================================================================
  {
    const f = new Fixture('assets/assetPatternFor.json', 'core.assetPatternFor', 'src/core.js', {
      notes: 'input: { name, tag, names? }; output: the pattern string (a glob, an exact name, or an anchored /regex/).',
    });
    const add = (inp, sources, label) => {
      const key = JSON.stringify(inp);
      if (f.seen.has(key)) return;
      f.seen.add(key);
      f.cases.push({ name: label || `${inp.name} @ ${JSON.stringify(inp.tag)}${inp.names ? ` names=${inp.names.length}` : ''}`, input: inp, ...outcome(() => core.assetPatternFor(inp.name, inp.tag, inp.names)), sources: testFiles(sources) });
    };
    // Fixture.seen is keyed by case name elsewhere; here we dedupe on the whole input, then disambiguate names.
    for (const c of recorded('core.assetPatternFor')) {
      const [name, tag, ns] = c.args;
      add({ name, tag: tag ?? null, ...(ns ? { names: ns } : {}) }, c.sources, c.sources[0].test);
    }
    for (const p of probes.patternFor) add({ name: p.name, tag: p.tag, ...(p.names ? { names: p.names } : {}) }, []);
    const used = new Set();
    for (const c of f.cases) {
      let n = c.name;
      for (let i = 2; used.has(n); i++) n = `${c.name} #${i}`;
      used.add(n);
      c.name = n;
    }
    f.seen = used;
    out.push(f);

    const m = new Fixture('assets/assetPatternFor.matrix.json', 'core.assetPatternFor', 'src/core.js', {
      notes:
        'One case per real release. output.withNames[i] / output.withoutNames[i] = assetPatternFor(assets[i], tag, assets) / assetPatternFor(assets[i], tag). ' +
        'roundTrip[i] is the number of assets the withNames pattern matches in the same release, via the same glob/regex rules as core.matchAsset.',
    });
    for (const l of pool.filter((x) => x.kind === 'release')) {
      const withNames = l.names.map((n) => core.assetPatternFor(n, l.tag, l.names));
      const withoutNames = l.names.map((n) => core.assetPatternFor(n, l.tag));
      const roundTrip = withNames.map((p) => l.names.filter(core.compilePattern(p)).length);
      m.add(l.id, { assets: l.names, tag: l.tag }, { output: { withNames, withoutNames, roundTrip } });
    }
    out.push(m);
  }

  // =====================================================================================
  // compilePattern / matchAsset
  // =====================================================================================
  {
    const f = new Fixture('assets/compilePattern.json', 'core.compilePattern', 'src/core.js', {
      notes:
        'The glob/regex matcher behind the per-app `asset` option. One case per pattern; output is an array of booleans aligned with input.names, ' +
        'or an error when the pattern is empty/invalid. Globs: * and ? only, case-insensitive, anchored. "/re/": a JavaScript RegExp, NOT case-insensitive, unanchored; ' +
        'Rust ports must decide how to treat JS-only syntax (lookahead etc.) and record the decision.',
    });
    const poolNames = probes.patternNames;
    for (const p of probes.patterns) {
      const r = outcome(() => {
        const t = core.compilePattern(p);
        return poolNames.map((n) => t(n));
      });
      f.add(p === '' ? '(empty pattern)' : p, { pattern: p, names: poolNames }, r);
    }
    for (const bad of [null, undefined, 5]) {
      const r = outcome(() => core.compilePattern(bad));
      f.add(`non-string pattern ${bad === undefined ? 'undefined' : JSON.stringify(bad)}`, { pattern: bad === undefined ? { $undefined: true } : bad, names: [] }, r);
    }
    out.push(f);

    const g = new Fixture('assets/matchAsset.json', 'core.matchAsset', 'src/core.js', {
      notes: 'input: { assets: [names], pattern }; output: the single matching asset NAME. Errors: nothing matched, or more than one matched.',
    });
    const seen = new Set();
    const addm = (assets, pattern, sources, label) => {
      const key = JSON.stringify([assets, pattern]);
      if (seen.has(key)) return;
      seen.add(key);
      let nm2 = label || `${pattern} over ${assets.length} assets`;
      for (let i = 2; g.seen.has(nm2); i++) nm2 = `${label || pattern} #${i}`;
      g.add(nm2, { assets, pattern }, outcome(() => core.matchAsset(assetObjs(assets), pattern).name), { sources: testFiles(sources) });
    };
    for (const c of recorded('core.matchAsset')) addm(nm(c.args[0] || []), c.args[1], c.sources, `${c.sources[0].test}: ${c.args[1]}`);
    addm(null, '*', [], 'null asset list');
    addm([], '*.zip', [], 'empty asset list');
    out.push(g);

    const mm = new Fixture('assets/matchAsset.matrix.json', 'core.matchAsset', 'src/core.js', {
      notes: 'One case per release asset list; output rows { pattern, name | error } over the shared pattern pool in corpus/asset-probes.json (invalid patterns included). Error messages elide the trailing "Available: ..." list as <assets>.',
    });
    for (const l of pool.filter((x) => x.kind === 'release')) {
      const rows = probes.patterns.map((pattern) => {
        const r = outcome(() => core.matchAsset(assetObjs(l.names), pattern).name);
        return { pattern, ...(r.error ? { error: elide(r.error, l.names) } : { name: r.output }) };
      });
      mm.add(l.id, { assets: l.names }, { output: rows });
    }
    out.push(mm);
  }

  // =====================================================================================
  // assetTable: the scoring components, name by name
  // =====================================================================================
  {
    const f = new Fixture('assets/assetTable.json', 'platform/assets.assetTable(platform).*', 'src/platform/assets.js', {
      notes:
        'One case per platform (win32, darwin, linux, plus the unknown-platform fallback "aix" which is the Linux table). output.rows[i] describes input.names[i]: ' +
        'reject (the table.reject regex), portableExt / installerExt (table.ext.*), osBonus, tokens (archTokens), archScore per arch, typeScore for portable and for each installer flavour. ' +
        'Names are the distinct names of every asset list of at most 20 assets, the test lists, and the probes.',
    });
    const set = new Set();
    for (const l of pool) if (l.names.length <= 20) for (const n of l.names) set.add(n);
    for (const pr of probes.pick) for (const n of pr.assets || []) set.add(n);
    for (const n of probes.patternNames) if (n) set.add(n);
    const all = [...set].sort();
    for (const platform of ['win32', 'darwin', 'linux', 'aix']) {
      const t = assetMod.assetTable(platform);
      const rows = all.map((name) => {
        const tokens = t.archTokens(name);
        const archScore = {};
        for (const a of ['x64', 'arm64', 'ia32']) archScore[a] = t.archScore(tokens, a);
        const installer = {};
        for (const fl of [null, 'msi', 'exe', 'deb', 'rpm']) installer[fl === null ? 'none' : fl] = t.typeScore(name, 'installer', fl);
        return {
          name,
          reject: t.reject.test(name),
          portableExt: t.ext.portable.test(name),
          installerExt: t.ext.installer.test(name),
          osBonus: t.osBonus(name),
          tokens,
          archScore,
          typeScore: { portable: t.typeScore(name, 'portable', null), installer },
        };
      });
      f.add(`${platform} table (id ${t.id}, label ${t.label})`, { platform, names: all }, { output: { id: t.id, label: t.label, rows } });
    }
    out.push(f);
  }

  // =====================================================================================
  // macCompanionZips, linuxReleaseScore
  // =====================================================================================
  {
    const f = new Fixture('assets/macCompanionZips.json', 'platform/assets.macCompanionZips', 'src/platform/assets.js', {
      notes: 'output is a SET of asset names (a .zip that has a .dmg of the same stem, compared case-insensitively), written as a sorted array.',
    });
    const seen = new Set();
    const add = (ns, sources, label, note) => {
      const key = JSON.stringify(ns);
      if (seen.has(key)) return;
      seen.add(key);
      const res = [...assetMod.macCompanionZips(ns)].sort();
      let name = label;
      for (let i = 2; f.seen.has(name); i++) name = `${label} #${i}`;
      f.add(name, { names: ns }, { output: res }, { sources: testFiles(sources), ...(res.length === 0 && note ? { emptyReason: note } : {}) });
    };
    for (const c of recorded('platform/assets.macCompanionZips')) add(c.args[0] || [], c.sources, c.sources[0].test, 'no .dmg/.zip pair: the empty set is the point');
    add(['A.dmg', 'a.zip', 'B.ZIP', 'b.DMG', 'c.zip'], [], 'case-insensitive stems', '');
    add(['foo.dmg', 'foo.zip', 'foo.zip'], [], 'duplicate names', '');
    add(['foo.dmg.zip', 'foo.dmg'], [], 'stem must be exactly the dmg stem', 'a zip named like the dmg itself is not a pair');
    for (const l of pool.filter((x) => x.kind === 'release')) add(l.names, [], `release ${l.id}`, 'real release with no .dmg/.zip pair of the same stem');
    out.push(f);

    const g = new Fixture('assets/linuxReleaseScore.json', 'platform/assets.linuxReleaseScore', 'src/platform/assets.js', {
      notes: 'One case per host; output[i] = linuxReleaseScore(names[i], host). host null/without id or versionId always scores 0.',
    });
    const names = new Set();
    for (const l of pool) for (const n of l.names) if (/(ubuntu|debian|fedora|opensuse|leap|rhel|centos|rocky|alma|noble|jammy|\.fc\d|\.el\d)/i.test(n)) names.add(n);
    for (const n of [
      'App-1.0-amd64.deb', 'App-1.0-ubuntu2404.deb', 'App-1.0-ubuntu_24.04.deb', 'App-1.0-ubuntu-24.deb', 'App-1.0-Ubuntu-24.04.deb', 'App-1.0-opensuse-15.6.rpm',
      'App-1.0-opensuse-15.06.rpm', 'App-1.0-fedora-42.rpm', 'App-1.0-fedora42.rpm', 'App-1.0-debian12.deb', 'App-1.0-ubuntu2204.deb', 'App-1.0-ubuntu26.04.deb',
      'App-1.0-xubuntu-24.04.deb', 'App-1.0-ubuntu-24.04.1.deb', 'App-1.0-ubuntu-240.deb', 'ubuntu-24.04-App.deb', 'App.ubuntu.24.04.deb', 'App-ubuntu-2.deb', 'App-ubuntu-24.4.deb',
    ]) names.add(n);
    const list = [...names].sort();
    const hosts = [
      null, { id: 'ubuntu' }, { versionId: '24.04' }, { id: '', versionId: '24.04' },
      ...['22.04', '24.04', '24', '26.04', '28.04', '24.04.1', '24.10', '9.99', 'rolling', ''].map((v) => ({ id: 'ubuntu', versionId: v })),
      { id: 'Ubuntu', versionId: '24.04' }, { id: 'debian', versionId: '12' }, { id: 'fedora', versionId: '42' }, { id: 'fedora', versionId: 43 }, { id: 'opensuse', versionId: '15.6' },
      { id: 'opensuse-leap', versionId: '15.6' }, { id: 'a.b', versionId: '1' },
    ];
    for (const h of hosts) {
      const label = h === null ? 'host null' : JSON.stringify(h);
      const res = outcome(() => list.map((n) => assetMod.linuxReleaseScore(n, h)));
      g.add(label, { host: h, names: list }, res);
    }
    for (const c of recorded('platform/assets.linuxReleaseScore')) {
      const [n, h] = c.args;
      const res = outcome(() => [assetMod.linuxReleaseScore(n, h)]);
      g.add(`${c.sources[0].test}: ${n} @ ${JSON.stringify(h)}`, { host: h ?? null, names: [n] }, res, { sources: testFiles(c.sources) });
    }
    out.push(g);
  }

  return out;
}
