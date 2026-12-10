import { Fixture, outcome, clone, withArch, testFiles } from '../lib/util.mjs';
import { recorded } from '../lib/corpus.mjs';
import { ARCHS, PLATFORMS, listPool } from '../lib/lists.mjs';

const ROOT = { win32: 'C:\\Apps', darwin: '/Users/example/Applications', linux: '/home/example/Apps' };

export default function runner({ runner: rn }) {
  const out = [];
  const pool = listPool();

  // Run the function on a private copy of the repo; report result and the repo afterwards (it mutates).
  const call = (repo, rel, portableRoot, platform, arch) => {
    const r = clone(repo);
    const res = outcome(() => withArch(arch, () => rn.retypeIfUnavailable(r, rel, portableRoot, platform) ?? null));
    return { ...res, repoAfter: r };
  };
  const shape = (res) => {
    const { repoAfter, ...rest } = res;
    return rest.error ? { ...rest, observed: { repoAfter } } : { output: { result: rest.output, repoAfter } };
  };

  const f = new Fixture('runner/retypeIfUnavailable.json', 'runner.retypeIfUnavailable (alias retypeIfNoInstaller)', 'src/runner.js', {
    notes:
      'Switches an entry to the other install type when a release only ships that one. input: { repo, release: { assets: [{name}] }, portableRoot, platform, arch }. ' +
      'REPO IS MUTATED: output is { result, repoAfter } where result is { from, to, dir, note } or null. ' +
      'HIDDEN HOST INPUT: the function calls pickAsset(..., null arch, ..., platform), which reads process.arch; the exporter pins it and records it as input.arch. ' +
      'Calls that left platform unset in the JS tests are expanded to all three platforms. portableRoot is the string given (the real caller passes a per-platform default).',
  });
  const seen = new Set();
  const add = (name, repo, release, portableRoot, platform, arch, sources) => {
    const key = JSON.stringify([repo, release, portableRoot, platform, arch]);
    if (seen.has(key)) return;
    seen.add(key);
    f.add(`${name} [${platform}/${arch}]`, { repo, release, portableRoot, platform, arch }, shape(call(repo, release, portableRoot, platform, arch)), {
      sources: testFiles((sources || []).map((x) => ({ file: x }))),
    });
  };
  for (const c of recorded('runner.retypeIfUnavailable')) {
    const [repo, rel, root, platform] = c.args;
    for (const p of platform ? [platform] : PLATFORMS) for (const a of ['x64', 'arm64']) add(c.sources[0].test, repo, rel, root ?? null, p, a, c.sources.map((s) => s.file));
  }
  const asset = (...n) => ({ assets: n.map((name) => ({ name })) });
  const hand = [
    ['installer entry, release has only portable zips', { owner: 'o', repo: 'tool', type: 'installer' }, asset('tool-win-x64.zip', 'tool-mac-arm64.zip', 'tool-linux-x64.tar.gz')],
    ['portable entry, release has only installers', { owner: 'o', repo: 'tool', type: 'portable' }, asset('tool-setup-x64.exe', 'tool-x64.msi', 'tool-1.0.pkg', 'tool_1.0_amd64.deb')],
    ['portable entry with an explicit install.dir keeps it', { owner: 'o', repo: 'tool', type: 'portable', install: { dir: 'D:\\Mine' } }, asset('tool-setup.exe')],
    ['installer entry with an install.dir that becomes portable keeps that dir', { owner: 'o', repo: 'tool', type: 'installer', install: { dir: '/mine' } }, asset('tool-win-x64.zip', 'tool-linux-x64.tar.gz', 'tool-mac-arm64.zip')],
    ['both types published: left alone', { owner: 'o', repo: 'tool', type: 'installer' }, asset('tool-setup-x64.exe', 'tool-win-x64.zip', 'tool_1.0_amd64.deb', 'tool-linux-x64.tar.gz', 'tool-mac-arm64.dmg', 'tool-mac-arm64.zip')],
    ['no asset at all for the platform: stays an error for the user to see', { owner: 'o', repo: 'tool', type: 'installer' }, asset('source.tar.gz')],
    ['empty release', { owner: 'o', repo: 'tool', type: 'portable' }, asset()],
    ['type missing', { owner: 'o', repo: 'tool' }, asset('tool-win-x64.zip')],
    ['type auto-like value is ignored', { owner: 'o', repo: 'tool', type: 'auto' }, asset('tool-win-x64.zip')],
    ['pinned asset pattern: never retyped', { owner: 'o', repo: 'tool', type: 'portable', asset: '*.exe' }, asset('tool-setup.exe')],
    ['an empty asset string is falsy so retyping still happens', { owner: 'o', repo: 'tool', type: 'portable', asset: '' }, asset('tool-setup-x64.exe')],
  ];
  for (const [name, repo, rel] of hand) {
    for (const p of PLATFORMS) {
      for (const a of ARCHS[p]) {
        for (const root of [ROOT[p], null]) {
          if (root === null && !/installer entry, release|portable entry, release/.test(name)) continue;
          add(`${name}${root === null ? ' (no portableRoot)' : ''}`, repo, rel, root, p, a);
        }
      }
    }
  }
  out.push(f);

  // Matrix over the real releases.
  const m = new Fixture('runner/retypeIfUnavailable.matrix.json', 'runner.retypeIfUnavailable', 'src/runner.js', {
    notes:
      'One case per real release asset list x declared type (installer, portable). input: { assets: [names], type, portableRoot (per platform), owner/repo are fixed placeholders }. ' +
      'output: rows [{ platform, arch, result, repoAfter }] for every platform x arch (win32 x64/arm64/ia32, darwin x64/arm64, linux x64/arm64/ia32); a row with `error` has the failure instead.',
  });
  for (const l of pool) {
    for (const type of ['installer', 'portable']) {
      const rows = [];
      for (const p of PLATFORMS) {
        for (const a of ARCHS[p]) {
          const repo = { owner: 'o', repo: 'tool', type };
          const res = call(repo, { assets: l.names.map((name) => ({ name })) }, ROOT[p], p, a);
          rows.push({ platform: p, arch: a, ...(res.error ? { error: res.error } : { result: res.output }), repoAfter: res.repoAfter });
        }
      }
      m.add(`${l.id} as ${type}`, { assets: l.names, type, portableRoot: ROOT, tag: l.tag }, { output: rows }, { sources: l.sources || [] });
    }
  }
  out.push(m);
  return out;
}
