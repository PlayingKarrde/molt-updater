import { Fixture, outcome, testFiles } from '../lib/util.mjs';
import { recorded } from '../lib/corpus.mjs';

const PLATFORMS = ['win32', 'darwin', 'linux'];

export default function launch({ core }) {
  const f = new Fixture('launch/pickLaunchFile.json', 'core.pickLaunchFile', 'src/core.js', {
    notes:
      'Which file to launch for a PORTABLE app from its install manifest. input: { files, repoName, platform, execFiles? }. execFiles stands in for the isExec predicate ' +
      '(a function in JS, so it cannot be serialised): when present the predicate is `p => execFiles.includes(p)`; when absent no predicate is passed. ' +
      'Manifest paths may use either separator and are normalised to "/". output: the chosen path (a .app directory on macOS) or null. Every manifest runs on all three platforms unless a test pinned one.',
    emptyOutputs: undefined,
  });
  const seen = new Map();
  const add = (name, files, repoName, platform, execFiles, sources) => {
    const key = JSON.stringify([files, repoName, platform, execFiles]);
    if (seen.has(key)) return;
    seen.set(key, true);
    const input = { files, repoName, platform, ...(execFiles ? { execFiles } : {}) };
    const isExec = execFiles ? (p) => execFiles.includes(p) : undefined;
    f.add(`${name} [${platform}]`, input, outcome(() => core.pickLaunchFile(files, repoName, platform, isExec) ?? null), {
      sources: testFiles((sources || []).map((x) => ({ file: x }))),
    });
  };
  for (const c of recorded('core.pickLaunchFile')) {
    const [files, repoName, platform] = c.args;
    for (const p of platform ? [platform] : PLATFORMS) add(c.sources[0].test, files ?? null, repoName, p, null, c.sources.map((s) => s.file));
  }
  // The three isExec cases from openapp.test.js (a function argument, so the recorder could not keep them).
  const OPEN = ['openapp.test.js'];
  add('launch file: the execute bit decides when the caller can check it', ['LICENSE', 'brave', 'chrome_crashpad_handler'], 'brave-browser', 'linux', ['brave', 'chrome_crashpad_handler'], OPEN);
  add('launch file: without the predicate the name still decides', ['LICENSE', 'brave', 'chrome_crashpad_handler'], 'brave-browser', 'linux', null, OPEN);
  add('launch file: a manifest with no modes falls back rather than refusing', ['myapp', 'data/blob'], 'myapp', 'linux', [], OPEN);

  const hand = [
    ['win: backslash manifest paths are normalised', ['bin\\App.exe', 'bin\\unins000.exe'], 'app'],
    ['win: every exe is noise, so the unfiltered set is used', ['setup.exe', 'update.exe', 'helper.exe'], 'zzz'],
    ['win: the shorter path breaks a depth tie', ['a/longer-name.exe', 'b/x.exe'], 'zzz'],
    ['win: a repo-name substring match beats a shallower non-match', ['main.exe', 'deep/er/MyApp-gui.exe'], 'myapp'],
    ['win: the repo name contained in the exe name', ['x/notepad++.exe', 'notepad.exe'], 'notepad-plus-plus'],
    ['win: .EXE upper case', ['APP.EXE'], 'app'],
    ['win: noise words inside a longer exe name', ['updater-helper.exe', 'Real.exe'], 'real'],
    ['win: empty repo name', ['a.exe', 'b/c.exe'], ''],
    ['mac: a .app inside a .app counts both prefixes; the shallowest wins', ['Outer.app/Contents/Library/Inner.app/Contents/x', 'Outer.app/Contents/y'], 'inner'],
    ['mac: name match beats shallowness among equal depth', ['A.app/x', 'B.app/x'], 'b'],
    ['mac: no .app anywhere', ['readme.txt', 'bin/tool'], 'tool'],
    ['mac: a path that merely ends in .app as a file', ['Foo.app'], 'foo'],
    ['mac: .APP in capitals', ['FOO.APP/Contents/x'], 'foo'],
    ['linux: two AppImages, name match first', ['a/other.AppImage', 'deskflow.AppImage'], 'deskflow'],
    ['linux: two AppImages, shallower first', ['x/y/z.AppImage', 'w.AppImage'], 'nomatch'],
    ['linux: bare binary beats nothing; docs excluded by name', ['LICENSE', 'README', 'CHANGELOG', 'COPYING', 'NOTICE', 'Makefile', 'tool'], 'tool'],
    ['linux: only docs, so null', ['LICENSE', 'README', 'AUTHORS', 'TODO'], 'x'],
    ['linux: a file with a 6-character extension counts as a binary', ['file.abcdef'], 'file'],
    ['linux: a file with a 5-character extension does not', ['file.abcde'], 'file'],
    ['linux: .AppImage in capitals', ['APP.APPIMAGE'], 'app'],
    ['linux: the execute bit narrows only when something passes', ['tool', 'other'], 'other'],
    ['no files', [], 'x'],
    ['null manifest', null, 'x'],
    ['junk entries in the manifest are dropped', ['', null, 'a.exe'], 'a'],
    ['numeric entries are stringified', [5, 'a.exe'], 'a'],
  ];
  for (const [name, files, repoName] of hand) for (const p of PLATFORMS) add(name, files, repoName, p, null);
  add('linux: the execute bit narrows only when something passes (tool is executable)', ['tool', 'other'], 'other', 'linux', ['tool']);
  return [f];
}
