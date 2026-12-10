import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { Fixture, outcome, withArch, testFiles } from '../lib/util.mjs';
import { recorded } from '../lib/corpus.mjs';
import { listPool } from '../lib/lists.mjs';

const objs = (names) => (names ? names.map((name) => ({ name })) : names);
const nameOf = (a) => (typeof a === 'string' ? a : a.name);

export default function selfupdate({ selfupdate: su }) {
  const out = [];
  const pool = listPool();

  {
    const f = new Fixture('selfupdate/selfUpdateAssets.json', 'selfupdate.selfUpdateAssets', 'src/selfupdate.js', {
      notes: 'The assets the self-updater may use: everything except an AppImage, unless that leaves nothing (then the list is returned unchanged so the picker can report). output: the surviving asset NAMES.',
    });
    const seen = new Set();
    const add = (name, names, sources, emptyReason) => {
      const key = JSON.stringify(names);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { assets: names }, outcome(() => (su.selfUpdateAssets(objs(names)) || []).map(nameOf)), { sources: testFiles((sources || []).map((x) => ({ file: x }))), ...(emptyReason ? { emptyReason } : {}) });
    };
    for (const c of recorded('selfupdate.selfUpdateAssets')) add(c.sources[0].test, (c.args[0] || []).map(nameOf), c.sources.map((s) => s.file));
    add('empty list', [], [], 'there are no assets to filter');
    add('only AppImages: returned unchanged', ['a.AppImage', 'b.appimage']);
    add('an AppImage among others is dropped, case-insensitively', ['a.AppImage', 'b.APPIMAGE', 'c.tar.gz']);
    add('a name merely containing appimage is kept', ['appimage-tools-1.0.tar.gz', 'x.AppImage.zsync']);
    for (const l of pool.filter((x) => x.kind === 'release')) add(`release ${l.id}`, l.names);
    out.push(f);

    const g = new Fixture('selfupdate/appImageAsset.json', 'selfupdate.appImageAsset', 'src/selfupdate.js', {
      notes:
        'The AppImage among a release\'s assets for this machine: filters to *.AppImage then core.pickAsset(list, "portable", null, null, "linux"). ' +
        'The arch is NOT a parameter (pickAsset gets null and reads process.arch), so the exporter pins process.arch per case. output: the asset NAME or an error.',
    });
    const seen2 = new Set();
    const add2 = (name, names, arch, sources) => {
      const key = JSON.stringify([names, arch]);
      if (seen2.has(key)) return;
      seen2.add(key);
      g.add(`${name} [${arch}]`, { assets: names, arch }, outcome(() => withArch(arch, () => su.appImageAsset(objs(names)).name)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('selfupdate.appImageAsset')) for (const a of ['x64', 'arm64', 'ia32']) add2(c.sources[0].test, (c.args[0] || []).map(nameOf), a, c.sources.map((s) => s.file));
    add2('null list', null, 'x64');
    for (const l of pool.filter((x) => x.names.some((n) => /\.appimage$/i.test(n)))) for (const a of ['x64', 'arm64']) add2(`release ${l.id}`, l.names, a);
    out.push(g);
  }

  {
    const f = new Fixture('selfupdate/waitPidArg.json', 'selfupdate.waitPidArg', 'src/selfupdate.js', { notes: 'Parses `--wait-pid <pid>` from argv: a positive finite number, else null.' });
    const seen = new Set();
    const add = (argv, sources) => {
      const key = JSON.stringify(argv);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(JSON.stringify(argv), { argv }, outcome(() => su.waitPidArg(argv)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('selfupdate.waitPidArg')) add(c.args[0], c.sources.map((s) => s.file));
    for (const a of [[], ['--wait-pid'], ['--wait-pid', '0'], ['--wait-pid', '-5'], ['--wait-pid', 'abc'], ['--wait-pid', '1234'], ['--wait-pid', '12.5'], ['--wait-pid', '1e3'], ['--wait-pid', ' 77 '], ['--wait-pid', ''], ['x', '--wait-pid', '9', '--wait-pid', '10'], ['--wait-pid=5'], ['--wait-pid', 'Infinity'], ['--wait-pid', '0x10']]) add(a);
    out.push(f);
  }

  {
    const f = new Fixture('selfupdate/relaunchEnv.json', 'selfupdate.relaunchEnv', 'src/selfupdate.js', {
      notes: 'Environment for a relaunched AppImage: drops APPDIR, APPIMAGE, ARGV0, OWD, and removes colon-separated entries under APPDIR from LD_LIBRARY_PATH, PATH, XDG_DATA_DIRS, GSETTINGS_SCHEMA_DIR, PYTHONPATH, PERLLIB, QT_PLUGIN_PATH (the variable is deleted when nothing is left).',
    });
    const seen = new Set();
    const add = (name, env, sources, emptyReason) => {
      const key = JSON.stringify(env);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { env }, outcome(() => su.relaunchEnv({ ...env })), { sources: testFiles((sources || []).map((x) => ({ file: x }))), ...(emptyReason ? { emptyReason } : {}) });
    };
    for (const c of recorded('selfupdate.relaunchEnv')) add(c.sources[0].test, c.args[0], c.sources.map((s) => s.file));
    add('no APPDIR: only the four runtime vars are dropped, PATH untouched', { APPIMAGE: '/opt/x.AppImage', ARGV0: 'x', OWD: '/w', PATH: '/usr/bin:/mnt/app/usr/bin', HOME: '/home/example' });
    add('APPDIR: entries under it are removed from every listed variable', { APPDIR: '/tmp/.mount_x', LD_LIBRARY_PATH: '/tmp/.mount_x/usr/lib:/usr/lib', PATH: '/tmp/.mount_x/usr/bin:/usr/bin', XDG_DATA_DIRS: '/tmp/.mount_x/usr/share', GSETTINGS_SCHEMA_DIR: '/tmp/.mount_x/s', PYTHONPATH: '/tmp/.mount_x/p:/q', PERLLIB: '/q', QT_PLUGIN_PATH: '/tmp/.mount_x/q' });
    add('APPDIR as a prefix of a sibling path is also removed (string prefix, not path prefix)', { APPDIR: '/tmp/.mount_x', PATH: '/tmp/.mount_xyz/bin:/usr/bin' });
    add('empty segments are dropped', { APPDIR: '/a', PATH: '::/usr/bin::' });
    add('a variable that is only empty after filtering is deleted', { APPDIR: '/a', PATH: '/a/bin' }, [], 'APPDIR is dropped and PATH filters down to nothing, so no variable is left');
    add('an empty APPDIR is falsy and filters nothing', { APPDIR: '', PATH: '/a/bin' });
    add('unrelated variables survive', { FOO: 'bar', LANG: 'C' });
    add('empty env', {}, [], 'there is nothing to carry over');
    out.push(f);
  }

  {
    const f = new Fixture('selfupdate/layout.json', 'selfupdate.layout', 'src/selfupdate.js', {
      notes: 'Install root and version folder from the running executable path: a parent folder named app-<version> means a versioned copy. POSIX paths only (the function uses the host `path` module).',
      emptyOutputs: undefined,
    });
    const seen = new Set();
    const add = (name, p, sources) => {
      if (seen.has(p)) return;
      seen.add(p);
      f.add(name, { execPath: p }, outcome(() => su.layout(p)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('selfupdate.layout')) add(c.sources[0].test, c.args[0], c.sources.map((s) => s.file));
    add('launcher at the root', '/opt/git-updater/git-updater');
    add('versioned copy', '/opt/git-updater/app-0.1.6/git-updater');
    add('prerelease version folder', '/opt/git-updater/app-1.0.0-beta.1/git-updater');
    add('folder that only starts with app-', '/opt/app-store/git-updater');
    add('folder app- with a non-version suffix', '/opt/git-updater/app-latest/git-updater');
    add('nested: the nearest folder decides', '/opt/app-1.0.0/sub/git-updater');
    add('a path with no directory', 'git-updater');
    out.push(f);

    // listVersions / newestNewerThan / handoffTarget on a scratch tree.
    const g = new Fixture('selfupdate/versionFolders.json', 'selfupdate.{listVersions, newestNewerThan, handoffTarget}', 'src/selfupdate.js', {
      notes:
        'Scratch-directory fixtures. input.tree lists entries under a root (trailing "/" = directory; the launcher file is named git-updater, which is the Linux/macOS name — Windows uses git-updater.exe). ' +
        'output.versions = listVersions(root) as [{ version, dir }] with dir relative to the root; output.newest[v] = newestNewerThan(root, v); output.handoff[execPath] = handoffTarget(root + "/" + execPath, current) for each { execPath, current } probe. ' +
        'Folders named app-<version> only count when they contain the launcher. Sorted newest first by core.cmpVersion.',
    });
    const trees = [
      ['two versions, newest first', ['app-0.1.6/git-updater', 'app-0.1.10/git-updater', 'app-9.9.9/', 'resources/'], ['0.1.5', '0.1.10', '0.2.0'], [{ execPath: 'git-updater', current: '0.1.4' }, { execPath: 'app-0.1.6/git-updater', current: '0.1.6' }, { execPath: 'app-0.1.10/git-updater', current: '0.1.4' }]],
      ['an empty root', [], ['1.0.0'], [{ execPath: 'git-updater', current: '1.0.0' }]],
      ['prerelease folders sort below their release', ['app-1.0.0/git-updater', 'app-1.0.0-rc1/git-updater', 'app-0.9.0/git-updater'], ['0.9.5', '1.0.0-rc1', '1.0.0'], [{ execPath: 'git-updater', current: '1.0.0-rc1' }]],
      ['folders without the launcher are ignored', ['app-1.0.0/readme.txt', 'app-2.0.0/'], ['0.0.1'], [{ execPath: 'git-updater', current: '0.0.1' }]],
      ['files named like version folders are ignored', ['app-3.0.0'], ['0.0.1'], []],
      ['a version folder that overstates itself never hands off to its own folder', ['app-9.9.9/git-updater'], ['0.1.4'], [{ execPath: 'app-9.9.9/git-updater', current: '0.1.4' }, { execPath: 'git-updater', current: '0.1.4' }]],
      ['non-version names after app- are ignored', ['app-latest/git-updater', 'app-1/git-updater', 'app-1.2/git-updater'], ['0.0.1'], []],
    ];
    for (const [name, tree, newestFor, probes] of trees) {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-ver-'));
      try {
        for (const e of tree) {
          const p = path.join(root, e);
          if (e.endsWith('/')) fs.mkdirSync(p, { recursive: true });
          else {
            fs.mkdirSync(path.dirname(p), { recursive: true });
            fs.writeFileSync(p, 'x');
          }
        }
        const rel = (t) => (t ? { version: t.version, dir: path.relative(root, t.dir) } : null);
        const output = {
          versions: su.listVersions(root).map(rel),
          newest: Object.fromEntries(newestFor.map((v) => [v, rel(su.newestNewerThan(root, v))])),
          handoff: Object.fromEntries(probes.map((p) => [`${p.execPath} @ ${p.current}`, rel(su.handoffTarget(path.join(root, p.execPath), p.current))])),
        };
        g.add(name, { tree, newestFor, handoffProbes: probes }, { output }, { sources: /two versions/.test(name) || /overstates/.test(name) ? ['selfupdate.test.js'] : [] });
      } finally {
        fs.rmSync(root, { recursive: true, force: true });
      }
    }
    out.push(g);
  }
  return out;
}
