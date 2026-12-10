import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
export const CORPUS = path.join(here, '..', 'corpus');

const readJson = (p) => JSON.parse(fs.readFileSync(p, 'utf8'));

export function releases() {
  const dir = path.join(CORPUS, 'releases');
  return fs
    .readdirSync(dir)
    .filter((f) => f.endsWith('.json'))
    .sort()
    .map((f) => {
      const r = readJson(path.join(dir, f));
      return { ...r, id: `${r.owner}/${r.repo}` };
    });
}

export function json(name) {
  return readJson(path.join(CORPUS, name));
}

// Raw text files of one platform-input kind, in a stable order. The file name (minus
// extension) is the case name.
export function textFiles(kind) {
  const dir = path.join(CORPUS, 'platform', kind);
  return fs
    .readdirSync(dir)
    .sort()
    .map((f) => ({ name: f.replace(/\.[^.]+$/, ''), file: `corpus/platform/${kind}/${f}`, text: fs.readFileSync(path.join(dir, f), 'utf8') }));
}

function decode(v) {
  if (Array.isArray(v)) return v.map(decode);
  if (v && typeof v === 'object') {
    if ('$undefined' in v) return undefined;
    if ('$set' in v) return new Set(v.$set.map(decode));
    if ('$regex' in v) return new RegExp(v.$regex, v.flags);
    if ('$number' in v) return Number(v.$number);
    if ('$buffer' in v) return Buffer.from(v.$buffer, 'base64');
    const o = {};
    for (const k of Object.keys(v)) o[k] = decode(v[k]);
    return o;
  }
  return v;
}

let recordedAll;
// Calls the git-updater test suite made, as recorded by extract-test-corpus.mjs.
// Each: { args (decoded), sources: [{ file, test }] }.
export function recorded(fn) {
  recordedAll ??= readJson(path.join(CORPUS, 'from-tests.json'));
  return recordedAll.filter((c) => c.fn === fn).map((c) => ({ args: decode(c.args), sources: c.sources }));
}

export function allVersions() {
  const v = json('versions.json');
  const out = [];
  for (const [k, list] of Object.entries(v)) if (!k.startsWith('_')) out.push(...list);
  for (const r of releases()) out.push(r.tag);
  return [...new Set(out)];
}
