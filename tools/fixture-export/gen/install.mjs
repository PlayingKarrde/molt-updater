import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { Fixture, outcome, errorInfo, testFiles } from '../lib/util.mjs';
import { json, recorded } from '../lib/corpus.mjs';

const seg = (s) => {
  if ('text' in s) return Buffer.from(s.text, 'latin1');
  if ('hex' in s) return Buffer.from(s.hex, 'hex');
  if ('zero' in s) return Buffer.alloc(s.zero, 0);
  throw new Error('bad segment');
};

export default function install({ core, install: inst, tar }) {
  const out = [];
  const data = json('installers.json');

  // ---------------- guessKind ----------------
  {
    const f = new Fixture('installer/guessKind.json', 'core.guessKind', 'src/core.js', {
      notes: 'Fallback silent-install kind from a file NAME when its bytes cannot identify it: .msi, .pkg, .deb, .rpm by extension (case-insensitive), anything else "nsis".',
    });
    const seen = new Set();
    const add = (n, sources) => {
      if (seen.has(n)) return;
      seen.add(n);
      f.add(JSON.stringify(n), { name: n }, outcome(() => core.guessKind(n)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('core.guessKind')) add(c.args[0], c.sources.map((s) => s.file));
    for (const n of data.guessKind) add(n);
    out.push(f);
  }

  // ---------------- installerCmd ----------------
  {
    const f = new Fixture('installer/installerCmd.json', 'core.installerCmd', 'src/core.js', {
      notes:
        'The program and argv to spawn for a silent install. input: { kind, file, args? }. A non-empty ARRAY of args overrides the default switches ' +
        '(msi and pkg keep the file argument in place; nsis and inno take args as the whole list; deb and rpm append the file). Anything else falls back to the defaults. output: { exe, args }.',
    });
    const seen = new Set();
    const add = (kind, file, args, sources) => {
      const key = JSON.stringify([kind, file, args === undefined ? '__undef' : args]);
      if (seen.has(key)) return;
      seen.add(key);
      const input = { kind, file, ...(args === undefined ? {} : { args }) };
      f.add(`${kind} ${JSON.stringify(file)}${args === undefined ? '' : ' args=' + JSON.stringify(args)}`, input, outcome(() => core.installerCmd(kind, file, args)), {
        sources: testFiles((sources || []).map((x) => ({ file: x }))),
      });
    };
    for (const c of recorded('core.installerCmd')) add(c.args[0], c.args[1], c.args[2], c.sources.map((s) => s.file));
    for (const kind of ['msi', 'nsis', 'inno', 'pkg', 'deb', 'rpm']) {
      for (const file of data.installerFiles) for (const args of [undefined, ...data.installerArgs]) add(kind, file, args);
    }
    for (const kind of ['wix', '', null, 'MSI', 'exe', 'toString', '__proto__', 'constructor']) add(kind, 'x.exe', undefined);
    out.push(f);
  }

  // ---------------- detectInstallerKind ----------------
  {
    const f = new Fixture('installer/detectInstallerKind.json', 'install.detectInstallerKind', 'src/install.js', {
      notes:
        'Installer technology from a file\'s BYTES (the name only matters for the .msi shortcut). input: { file (a name only), segments: [{text|hex|zero}], missing? }. ' +
        'segments are concatenated; text is latin-1. Checks in order: .msi name, OLE header (needs > 8 bytes), "xar!" (pkg), "!<arch>" (deb), RPM lead (needs > 4 bytes), then a whole-file search for "Inno Setup" (inno) then "Nullsoft" (nsis). ' +
        'output: "msi" | "pkg" | "deb" | "rpm" | "inno" | "nsis" | null (never guessed).',
    });
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-sniff-'));
    try {
      let n = 0;
      for (const c of data.sniff) {
        const p = path.join(dir, String(n++), c.file);
        fs.mkdirSync(path.dirname(p), { recursive: true });
        if (!c.missing) fs.writeFileSync(p, Buffer.concat((c.segments || []).map(seg)));
        f.add(c.name, { file: c.file, segments: c.segments || [], ...(c.missing ? { missing: true } : {}) }, outcome(() => inst.detectInstallerKind(p)), {
          sources: c.name === 'mystery file' || /pkg|deb|rpm/.test(c.name) ? [] : [],
        });
      }
      // The same cases the JS tests make, so the coverage table can name them.
      const tests = {
        'OLE compound header in an .exe is msi': ['hardening.test.js'],
        'Inno Setup text anywhere in the file': ['hardening.test.js'],
        'Nullsoft text anywhere in the file': ['hardening.test.js'],
        'an unrecognisable exe is null, never guessed': ['hardening.test.js'],
        'xar header is pkg': ['extract.test.js'],
        'ar header is deb': ['extract.test.js'],
        'rpm lead magic': ['extract.test.js'],
        'mystery file': ['extract.test.js'],
        'an .msi extension wins without reading the file': ['hardening.test.js'],
      };
      for (const c of f.cases) if (tests[c.name]) c.sources = tests[c.name];
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
    out.push(f);
  }

  // ---------------- renameWithRetry ----------------
  {
    const f = new Fixture('install/renameWithRetry.json', 'install.renameWithRetry', 'src/install.js', {
      notes:
        'Scripted: input.script lists what each successive rename() call does: "ok" returns, an error code string throws an error carrying that code (null = no code). ' +
        'waits is the backoff schedule (default [100, 200, 400, 800]). Only EPERM, EACCES, EBUSY and ENOTEMPTY are retried. ' +
        'output: { calls, sleeps, result } on success, or error with { calls, sleeps } alongside. The sleeps are what the injected sleep() was asked for, in ms.',
    });
    for (const c of data.rename) {
      let calls = 0;
      const sleeps = [];
      const opts = {
        rename: () => {
          const step = c.script[calls++];
          if (step === 'ok' || step === undefined) return 'renamed';
          throw Object.assign(new Error(`${step ?? 'ERR'}: operation not permitted, rename`), step === null ? {} : { code: step });
        },
        sleep: (ms) => sleeps.push(ms),
        ...(c.waits ? { waits: c.waits } : {}),
      };
      let res;
      try {
        res = { output: { result: inst.renameWithRetry('from', 'to', opts), calls, sleeps } };
      } catch (e) {
        res = { error: errorInfo(e), observed: { calls, sleeps } };
      }
      f.add(c.name, { script: c.script, ...(c.waits ? { waits: c.waits } : {}) }, res, c.name.startsWith('a lock that clears') || c.name.startsWith('a lock that never') || c.name.startsWith('ENOENT') ? { sources: ['rename.test.js'] } : {});
    }
    out.push(f);
  }

  // ---------------- stripDirs ----------------
  {
    const f = new Fixture('install/stripDirs.json', 'install.stripDirs', 'src/install.js', {
      notes:
        'Descends past up to n single-folder wrappers in an extracted archive, never into a bundle directory (.app .framework .bundle .plugin .appex .kext .xpc .prefPane .qlgenerator, case-insensitive) and never into a file. ' +
        'input: { tree, n } where tree lists entries relative to the stage root (a trailing "/" marks a directory); the JS tests pass n = Infinity, written here as 99. ' +
        'output: the directory it ends in, relative to the stage root ("" is the root itself). ' +
        'Built in a scratch directory by the exporter, so the fixture holds no host paths.',
    });
    for (const c of data.strip) {
      const base = fs.mkdtempSync(path.join(os.tmpdir(), 'molt-strip-'));
      try {
        for (const e of c.tree) {
          const p = path.join(base, e);
          if (e.endsWith('/')) fs.mkdirSync(p, { recursive: true });
          else {
            fs.mkdirSync(path.dirname(p), { recursive: true });
            fs.writeFileSync(p, 'x');
          }
        }
        const res = outcome(() => path.relative(base, inst.stripDirs(base, c.n)));
        f.add(c.name, { tree: c.tree, n: c.n }, res, {
          ...(res.output === '' ? { note: 'output "" means the stage root: nothing was stripped' } : {}),
          sources: /\.app is never entered|stage root|framework|wrapper around an \.app|nested wrappers, n large/.test(c.name) ? ['extract.test.js'] : [],
        });
      } finally {
        fs.rmSync(base, { recursive: true, force: true });
      }
    }
    out.push(f);
  }

  // ---------------- tar containment helpers ----------------
  {
    const f = new Fixture('install/safeJoin.json', 'tar.safeJoin', 'src/tar.js', {
      notes:
        'Lexical containment of an archive entry name inside a destination. Backslashes become "/"; absolute names, drive letters ("C:...") and anything that resolves outside destDir give null. ' +
        'output: the resolved absolute path (POSIX, built from the pinned destDir) or null. Uses the host `path` module, so the exporter requires a POSIX host. ' +
        'The symlink-aware realpath checks (realContained / containmentChecker) need a real filesystem and are not fixtured.',
    });
    for (const destDir of data.safeJoinDirs) for (const name of data.safeJoin) f.add(`${JSON.stringify(destDir)} + ${JSON.stringify(name)}`, { destDir, name }, outcome(() => tar.safeJoin(destDir, name)));
    out.push(f);

    const g = new Fixture('install/safeLinkTarget.json', 'tar.safeLinkTarget', 'src/tar.js', {
      notes: 'Where a symlink/hardlink target may point: resolved against baseDir, validated against destDir (so "../Frameworks/x" inside the root is fine). output: the resolved absolute path or null.',
    });
    const seen = new Set();
    const add = (c, sources) => {
      const key = JSON.stringify(c);
      if (seen.has(key)) return;
      seen.add(key);
      g.add(`${c.destDir} | ${c.baseDir} | ${JSON.stringify(c.linkname)}`, c, outcome(() => tar.safeLinkTarget(c.destDir, c.baseDir, c.linkname)), { sources: testFiles((sources || []).map((x) => ({ file: x }))) });
    };
    for (const c of recorded('tar.safeLinkTarget')) add({ destDir: c.args[0], baseDir: c.args[1], linkname: c.args[2] }, c.sources.map((s) => s.file));
    for (const c of data.safeLink) add(c);
    out.push(g);
  }
  return out;
}
