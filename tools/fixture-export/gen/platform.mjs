import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Fixture, outcome, testFiles } from '../lib/util.mjs';
import { json, recorded, textFiles } from '../lib/corpus.mjs';
import { internals } from '../lib/internals.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const EMPTY = 'the input holds no row the parser accepts; the case name says what the input is';

// One parser fixture: recorded test inputs + every file in a corpus directory + hand strings.
function parserFixture({ file, fn, source, notes, fnImpl, kind, recordedFn, extraStrings = [], mapRecorded, wrap }) {
  const f = new Fixture(file, fn, source, { notes, emptyOutputs: EMPTY });
  const seen = new Set();
  const add = (name, text, sources, extraInput = {}, call = (t) => fnImpl(t)) => {
    const key = JSON.stringify([text, extraInput]);
    if (seen.has(key)) return;
    seen.add(key);
    f.add(name, { text, ...extraInput }, outcome(() => call(text)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
  };
  if (recordedFn) {
    for (const c of recorded(recordedFn)) add(`test: ${c.sources[0].test}`, c.args[0], c.sources.map((s) => s.file));
  }
  if (kind) for (const t of textFiles(kind)) add(`corpus: ${t.name}`, t.text, [], { corpusFile: t.file });
  for (const [name, text] of extraStrings) add(name, text, []);
  return { f, add };
}

export default function platform({ win, mac, linux, appfilter, root, detect }) {
  const out = [];

  // ---------------- Windows ----------------
  {
    const { f } = parserFixture({
      file: 'platform/win/parseHive.json',
      fn: 'platform/win.parseHive',
      source: 'src/platform/win.js',
      notes:
        'Parses the text of `reg query <hive> /s`. input.text is the exact text (CRLF where the file has CRLF). output: [{ name, version, flavor: "msi"|"exe", path?, location? }]. ' +
        'The three hives (HKLM, HKLM WOW6432Node, HKCU) are queried separately and their results concatenated, so each hive text is a separate input.',
      fnImpl: win.parseHive,
      kind: 'win-reg',
      recordedFn: 'platform/win.parseHive',
    });
    out.push(f);
  }
  {
    const { f } = parserFixture({
      file: 'platform/win/parseTasklist.json',
      fn: 'platform/win.parseTasklist',
      source: 'src/platform/win.js',
      notes: 'Parses `tasklist /fo csv /nh`. Only the first two quoted columns are read. output: [{ name, pid }] with pid a STRING.',
      fnImpl: win.parseTasklist,
      kind: 'win-tasklist',
      recordedFn: 'platform/win.parseTasklist',
    });
    out.push(f);
  }
  {
    const f = new Fixture('platform/win/cleanIconPath.json', 'platform/win.cleanIconPath', 'src/platform/win.js', {
      notes: 'DisplayIcon value to a plain path, or null. Strips ONE trailing ",<index>" then ONE pair of wrapping quotes.',
    });
    const seen = new Set();
    const add = (v, sources) => {
      const key = JSON.stringify(v);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(JSON.stringify(v), { value: v }, outcome(() => win.cleanIconPath(v) ?? null), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/win.cleanIconPath')) add(c.args[0], c.sources.map((s) => s.file));
    for (const v of ['C:\\a\\b.exe', 'C:\\a\\b.exe,0', 'C:\\a\\b.exe, 0', 'C:\\a\\b.exe,-15', '"C:\\a b\\c.exe"', '"C:\\a b\\c.exe",0', '"C:\\a b\\c.exe", 1 ', '', '   ', null, undefined, '""', '"', ',0', '"C:\\x.exe', 'C:\\x.exe"', "'C:\\x.exe'", 'C:\\x.exe,0,1', 'C:\\x.exe,abc', '  C:\\x.exe  ', '"  C:\\x.exe  "', 'C:\\Program Files (x86)\\App\\app.exe,3'].filter((v) => v !== undefined)) add(v);
    out.push(f);
  }

  // ---------------- macOS ----------------
  {
    const f = new Fixture('platform/mac/parseSystemProfiler.json', 'platform/mac.parseSystemProfiler', 'src/platform/mac.js', {
      notes:
        'input: { text, dirs }. dirs is ALWAYS passed explicitly (the default is read from the host home directory). output: [{ name, version, flavor: "app", path }]. ' +
        'Rows are dropped when: the provenance is apple / apple_sw / mac_app_store, there is no version, or the path is not an installed application path (see appfilter). Malformed JSON gives [].',
      emptyOutputs: EMPTY,
    });
    const DIRS = ['/Applications', '/Users/example/Applications'];
    const seen = new Set();
    const add = (name, text, dirs, sources, extra = {}) => {
      const key = JSON.stringify([text, dirs]);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { text, dirs, ...extra }, outcome(() => mac.parseSystemProfiler(text, dirs)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/mac.parseSystemProfiler')) add(`test: ${c.sources[0].test}`, c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const t of textFiles('mac-system-profiler')) add(`corpus: ${t.name}`, t.text, DIRS, [], { corpusFile: t.file });
    const typical = textFiles('mac-system-profiler').find((t) => t.name === 'typical').text;
    add('corpus: typical with only /Applications as an app dir', typical, ['/Applications'], []);
    add('corpus: typical with no app dirs at all', typical, [], []);
    add('corpus: typical with a trailing slash on a dir', typical, ['/Applications/', '/Users/example/Applications/'], []);
    out.push(f);
  }
  {
    const { f } = parserFixture({
      file: 'platform/mac/parseInfoPlistXml.json',
      fn: 'platform/mac.parseInfoPlistXml',
      source: 'src/platform/mac.js',
      notes:
        'Reads CFBundleShortVersionString, else CFBundleVersion, from XML plist text with a regular expression (case-insensitive key, whitespace allowed between key and string). ' +
        'output: the trimmed string or null. Binary plists never reach this function.',
      fnImpl: (t) => mac.parseInfoPlistXml(t) ?? null,
      kind: 'mac-plist',
      recordedFn: 'platform/mac.parseInfoPlistXml',
    });
    out.push(f);
  }
  {
    const { f } = parserFixture({
      file: 'platform/mac/parsePs.json',
      fn: 'platform/mac.parsePs',
      source: 'src/platform/mac.js',
      notes: 'Parses `ps -Ao pid=,comm=`: name is the BASENAME of the (possibly spaced) path, pid a string.',
      fnImpl: mac.parsePs,
      kind: 'mac-ps',
      recordedFn: 'platform/mac.parsePs',
      extraStrings: [['empty string', ''], ['blank lines only', '\n  \n']],
    });
    out.push(f);
  }
  {
    const f = new Fixture('platform/mac/stderrReason.json', 'platform/mac.stderrReason', 'src/platform/mac.js', {
      notes: 'The last non-empty stderr line with the tool\'s own "<tool>:" prefix removed (case-insensitive); undefined when there is none, written here as null.',
    });
    const cases = [
      [{ code: 1, err: 'hdiutil: attach failed - Resource temporarily unavailable\n' }, 'hdiutil'],
      [{ code: 1, err: 'ditto: /x: No such file or directory\nditto: copying aborted\n' }, 'ditto'],
      [{ code: 1, err: 'HDIUTIL: attach canceled' }, 'hdiutil'],
      [{ code: 1, err: '\n\n   \n' }, 'ditto'],
      [{ code: 1, err: '' }, 'ditto'],
      [{ code: 1 }, 'ditto'],
      [null, 'ditto'],
      [undefined, 'ditto'],
      [{ err: 'line one\r\nline two\r\n' }, 'tool'],
      [{ err: 'other: not prefixed with the tool' }, 'ditto'],
      [{ err: 'ditto:ditto: twice' }, 'ditto'],
      [{ err: 'a.b: regex chars in the tool name' }, 'a.b'],
    ];
    for (const [r, tool] of cases) f.add(`${JSON.stringify(r)} / ${tool}`, { result: r === undefined ? { $undefined: true } : r, tool }, outcome(() => mac.stderrReason(r, tool) ?? null));
    out.push(f);
  }
  {
    const f = new Fixture('platform/mac/mountFailure.json', 'platform/mac.mountFailure', 'src/platform/mac.js', {
      notes:
        'The user-facing reason a hdiutil attach failed. input: { attach: { code, timedOut?, err? }, hasLicence }. Order of precedence: timeout, then known licence agreement, then hdiutil\'s own words, then the exit code.',
    });
    const seen = new Set();
    const add = (name, attach, hasLicence, sources) => {
      const key = JSON.stringify([attach, hasLicence]);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { attach, hasLicence: hasLicence ?? false }, outcome(() => mac.mountFailure(attach, hasLicence)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/mac.mountFailure')) add(`test: ${c.sources[0].test}`, c.args[0], c.args[1], c.sources.map((s) => s.file));
    add('timeout and licence: the timeout wins', { code: null, timedOut: true, err: '' }, true);
    add('exit code null with no stderr', { code: null, err: '' }, false);
    add('stderr with the hdiutil prefix', { code: 1, err: 'hdiutil: attach failed - image not recognized\n' }, false);
    add('licence agreement known', { code: 1, err: 'hdiutil: attach canceled' }, true);
    out.push(f);

    const g = new Fixture('platform/mac/constants.json', 'platform/mac.{PKG_IN_DMG, LICENCE_AGREEMENT, STORE_MANAGED}', 'src/platform/mac.js', {
      notes: 'User-facing strings and the provenance set the macOS inventory skips. STORE_MANAGED is internal (not exported) and written as a sorted array.',
    });
    const inner = internals(root, 'platform/mac.js', ['STORE_MANAGED']);
    g.add('constants', {}, { output: { PKG_IN_DMG: mac.PKG_IN_DMG, LICENCE_AGREEMENT: mac.LICENCE_AGREEMENT, STORE_MANAGED: [...inner.STORE_MANAGED].sort() } });
    out.push(g);
  }
  {
    const f = new Fixture('platform/mac/isInstalledAppPath.json', 'platform/appfilter.isInstalledAppPath', 'src/platform/appfilter.js', {
      notes:
        'Which .app paths count as an installed application. dirs is passed explicitly (the default APP_DIRS() reads the host home directory and is not fixtured). ' +
        'POSIX paths only: the function uses the host `path` module, which is exactly what it needs on macOS. Rules: ends in .app, no .app ancestor, directory is an app dir or ONE level below it.',
    });
    const DIRS = ['/Applications', '/Users/example/Applications'];
    const seen = new Set();
    const add = (p, dirs, sources) => {
      const key = JSON.stringify([p, dirs]);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(`${JSON.stringify(p)} in ${dirs.length} dir(s)`, { path: p, dirs }, outcome(() => appfilter.isInstalledAppPath(p, dirs)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/appfilter.isInstalledAppPath')) add(c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const p of [
      '/Applications/Docker.app', '/Applications/Docker.APP', '/Applications/Docker.app/', '/Applications//Docker.app', '/Applications/./Docker.app', '/Applications/Utilities/Terminal.app',
      '/Applications/A/B/Thing.app', '/Applications/.hidden/Thing.app', '/Applications/Foo.app/Contents/Library/LoginItems/H.app', '/Applications/Foo.app.app',
      '/Users/example/Applications/Some Tool.app', '/Users/example/Applications/Vendor/Tool.app', '/Users/example/Applications/Vendor/Sub/Tool.app',
      '/Users/example/Downloads/Thing.app', '/Volumes/Disk/Applications/Thing.app', '/Applications', '/Applications/', '.app', '/Applications/.app', 'Docker.app', 'Applications/Docker.app',
      '/applications/Docker.app', '/Applications/Docker.app ', ' /Applications/Docker.app', '\\Applications\\Docker.app', 'C:\\Applications\\Docker.app', '/Applications/../Docker.app', '/Applications/Sub/../Docker.app',
    ]) add(p, DIRS);
    add('/Applications/Docker.app', [], []);
    add('/Applications/Docker.app', ['/Applications/'], []);
    add('/Applications/Utilities/Terminal.app', ['/Applications/Utilities'], []);
    for (const bad of [null, undefined, 5, {}]) {
      const key = String(bad);
      f.add(`non-string path ${key}`, { path: bad === undefined ? { $undefined: true } : bad, dirs: DIRS }, outcome(() => appfilter.isInstalledAppPath(bad, DIRS)));
    }
    out.push(f);
  }

  // ---------------- Linux ----------------
  {
    const f = new Fixture('platform/linux/cleanDebVersion.json', 'platform/linux.cleanDebVersion', 'src/platform/linux.js', {
      notes: 'Debian version to an upstream-style version: epoch and revision dropped, "~" becomes "-".',
    });
    const seen = new Set();
    const add = (v, sources) => {
      const key = JSON.stringify(v);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(JSON.stringify(v), { version: v }, outcome(() => linux.cleanDebVersion(v)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/linux.cleanDebVersion')) add(c.args[0], c.sources.map((s) => s.file));
    for (const v of ['2:1.2.3-1ubuntu2', '1.2.3-1', '1.2.3', '1.2.3~rc1-1', '1.2.3~rc1', '1:2:3-4', '0:1.0-1', '1.0-1-2', '1.0-', '-1', '1.0+dfsg-2', '24.05+dfsg-2', '2:140.0+build1-0ubuntu0.24.04.1', '1.2.3~~rc1~beta-1', '1.0~', '', '  1.2.3-1  ', 'abc:1.0-1', '10:1.0', '1.0-1.1', '1.0.1-1~bpo12+1', '4.5+really4.4-1', null, undefined].filter((v) => v !== undefined)) add(v);
    out.push(f);
  }
  const lin = [
    ['parseDpkg', 'dpkg-query -W -f=${db:Status-Abbrev}\\t${Package}\\t${Version}\\n. Only status "ii" counts. Epoch, revision dropped, ~ becomes -.', 'linux-dpkg'],
    ['parseRpm', 'rpm -qa --qf %{NAME}\\t%{VERSION}\\n. A version of "(none)" is skipped.', 'linux-rpm'],
    ['parseFlatpak', 'flatpak list --app --columns=name,version. Rows with no version are skipped.', 'linux-flatpak'],
    ['parseSnap', '`snap list`. A header row, then whitespace-aligned columns; the version column must contain a digit.', 'linux-snap'],
    ['parsePs', 'ps -eo pid=,comm=. name is the basename of comm, pid a string.', 'linux-ps'],
  ];
  for (const [name, notes, kind] of lin) {
    const { f } = parserFixture({
      file: `platform/linux/${name}.json`,
      fn: `platform/linux.${name}`,
      source: 'src/platform/linux.js',
      notes: `Parses ${notes} output is [{ name, version, flavor }] (parsePs: [{ name, pid }]).`,
      fnImpl: linux[name],
      kind,
      recordedFn: `platform/linux.${name}`,
      extraStrings: [['empty string (the package manager is absent)', ''], ['blank lines only', '\n\n  \n']],
    });
    out.push(f);
  }
  {
    const f = new Fixture('platform/linux/pickLaunchPath.json', 'platform/linux.pickLaunchPath', 'src/platform/linux.js', {
      notes: 'Which of a package\'s files to launch: a .desktop entry beats a binary; within a kind the name match wins, then the shortest name. output: a path or null.',
    });
    const seen = new Set();
    const add = (name, files, pkg, sources) => {
      const key = JSON.stringify([files, pkg]);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { files, name: pkg }, outcome(() => linux.pickLaunchPath(files, pkg) ?? null), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/linux.pickLaunchPath')) add(`test: ${c.sources[0].test}`, c.args[0], c.args[1], c.sources.map((s) => s.file));
    const OBS = ['/usr/bin/obs', '/usr/bin/obs-ffmpeg-mux', '/usr/bin/obs-nvenc-test', '/usr/share/applications/com.obsproject.Studio.desktop', '/usr/lib/obs-plugins/obs-x264.so'];
    add('two desktop entries: the name match wins', ['/usr/share/applications/zzz.desktop', '/usr/share/applications/obs.desktop'], 'obs');
    add('two desktop entries, no name match: shortest wins', ['/usr/share/applications/longer-name.desktop', '/usr/share/applications/short.desktop'], 'other');
    add('sbin counts as a bin dir', ['/usr/sbin/daemon', '/etc/daemon.conf'], 'daemon');
    add('a bin dir must be s?bin directly under a prefix', ['/opt/app/bin/tool', '/opt/app/bin/sub/tool', '/usr/lib/bin/x'], 'tool');
    add('desktop file outside share/applications is ignored', ['/opt/app/app.desktop'], 'app');
    add('desktop beats bin even when the bin matches the name exactly', ['/usr/bin/obs-studio', '/usr/share/applications/x.desktop'], 'obs-studio');
    add('files include empty strings and nulls', ['', null, '/usr/bin/tool'], 'tool');
    add('null file list', null, 'tool', []);
    add('null package name', OBS, null, []);
    add('uppercase package name', OBS, 'OBS-Studio');
    add('flatpak-style export dir', ['/var/lib/flatpak/exports/share/applications/org.gimp.GIMP.desktop'], 'GIMP');
    out.push(f);
  }
  {
    const f = new Fixture('platform/linux/parseExec.json', 'platform/linux.parseExec', 'src/platform/linux.js', {
      notes: 'Exec= line of a desktop entry to argv. Field codes (%f %F %u %U %d %D %n %N %i %c %k %v %m) are removed; double-quoted arguments keep their spaces and drop backslash escapes. output: [argv...] or null.',
    });
    const seen = new Set();
    const add = (line, sources, extra = {}) => {
      const key = JSON.stringify(line);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(JSON.stringify(line), { line, ...extra }, outcome(() => linux.parseExec(line) ?? null), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('platform/linux.parseExec')) add(c.args[0], c.sources.map((s) => s.file));
    const lines = textFiles('linux-desktop-exec')[0].text.split('\n');
    lines.pop();
    for (const l of lines) add(l, [], { corpusFile: 'corpus/platform/linux-desktop-exec/lines.txt' });
    add(null, []);
    out.push(f);
  }

  // ---------------- os-release (via detect.osRelease, IO stubbed in a child process) ----------------
  {
    const f = new Fixture('platform/linux/osRelease.json', 'detect.osRelease', 'src/detect.js', {
      notes:
        'detect.osRelease() reads /etc/os-release and caches the first answer, so each case runs in a fresh process with process.platform and the file pinned. ' +
        'input: { platform, text } (text null = the file does not exist). output: { id, versionId } or null when not Linux, the file is missing, or ID / VERSION_ID is absent or empty. ' +
        'The parsing is inline in the JS (a per-key regex `^KEY=(.*)$`, first match wins, surrounding quotes stripped), so this is the only way to fixture it.',
      emptyOutputs: undefined,
    });
    const run = (platform, text) => {
      const r = spawnSync(process.execPath, [path.join(here, '../lib/osrelease-child.cjs')], {
        input: JSON.stringify({ root, platform, text }),
        encoding: 'utf8',
        env: { ...process.env, GITUPDATER_CONFIG_DIR: '/nonexistent', GITUPDATER_DATA_DIR: '/nonexistent' },
      });
      if (r.status !== 0) throw new Error(`os-release child failed: ${r.stderr}`);
      return JSON.parse(r.stdout).result;
    };
    for (const t of textFiles('linux-os-release')) f.add(`corpus: ${t.name}`, { platform: 'linux', text: t.text, corpusFile: t.file }, { output: run('linux', t.text) });
    f.add('the file does not exist', { platform: 'linux', text: null }, { output: run('linux', null) });
    const ubuntu = textFiles('linux-os-release').find((t) => t.name === 'ubuntu-24.04').text;
    for (const p of ['darwin', 'win32', 'freebsd']) f.add(`${p} never reads the file`, { platform: p, text: ubuntu }, { output: run(p, ubuntu) });
    out.push(f);
  }
  return out;
}
