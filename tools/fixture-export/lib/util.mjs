// Shared helpers: deterministic JSON, outcome capture, process.arch pinning.

const isPrim = (v) => v === null || ['string', 'number', 'boolean'].includes(typeof v);

// JSON with every object's keys sorted and short primitive arrays kept on one line.
// Deterministic by construction: no timestamps, no host values, no insertion-order leaks.
export function stable(value, indent = '') {
  if (value === undefined) throw new Error('undefined cannot be written to a fixture');
  if (typeof value === 'number' && !Number.isFinite(value)) {
    throw new Error(`non-finite number ${value} cannot be written to a fixture`);
  }
  if (isPrim(value)) return JSON.stringify(value);
  const next = indent + '  ';
  if (Array.isArray(value)) {
    if (!value.length) return '[]';
    if (value.every(isPrim)) {
      const one = '[' + value.map((v) => stable(v)).join(', ') + ']';
      if (one.length + indent.length <= 100) return one;
    }
    return '[\n' + value.map((v) => next + stable(v, next)).join(',\n') + '\n' + indent + ']';
  }
  const keys = Object.keys(value).filter((k) => value[k] !== undefined).sort();
  if (!keys.length) return '{}';
  // A small flat object stays on one line, so rows of a matrix read as rows.
  if (keys.every((k) => isPrim(value[k]) || (Array.isArray(value[k]) && value[k].length <= 3 && value[k].every(isPrim)))) {
    const one = '{ ' + keys.map((k) => `${JSON.stringify(k)}: ${stable(value[k])}`).join(', ') + ' }';
    if (one.length + indent.length <= 110) return one;
  }
  return '{\n' + keys.map((k) => `${next}${JSON.stringify(k)}: ${stable(value[k], next)}`).join(',\n') + '\n' + indent + '}';
}

export const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));

// A V8 regular-expression error message. Rust cannot reproduce these byte for byte.
const ENGINE_TEXT = /Invalid regular expression|Cannot read propert|is not a function|Unexpected token|is not iterable|Invalid flags/;

export function errorInfo(e) {
  const info = { message: String(e && e.message !== undefined ? e.message : e) };
  const type = e && e.constructor && e.constructor.name;
  if (type && type !== 'Error') info.type = type;
  for (const k of Object.keys(e || {})) {
    if (k === 'stack' || k === 'message') continue;
    info[k] = e[k];
  }
  if (ENGINE_TEXT.test(info.message)) info.messageIsEngineSpecific = true;
  return info;
}

// Run fn and report either its value or the error it threw, as fixture fields.
export function outcome(fn) {
  try {
    const v = fn();
    if (v === undefined) throw new Error('function returned undefined; give the case an explicit encoding');
    return { output: v };
  } catch (e) {
    if (e && e.message && e.message.startsWith('function returned undefined')) throw e;
    return { error: errorInfo(e) };
  }
}

// Several JS functions read process.arch when their arch parameter is null/absent
// (resolveAsset, retypeIfUnavailable, appImageAsset). A fixture must never inherit the host's,
// so those calls run with it overridden. Restored afterwards.
export function withArch(arch, fn) {
  const desc = Object.getOwnPropertyDescriptor(process, 'arch');
  Object.defineProperty(process, 'arch', { value: arch, configurable: true, writable: true, enumerable: true });
  try {
    return fn();
  } finally {
    Object.defineProperty(process, 'arch', desc);
  }
}

// Same for process.platform, used only to prove a function ignores it.
export function withPlatform(platform, fn) {
  const desc = Object.getOwnPropertyDescriptor(process, 'platform');
  Object.defineProperty(process, 'platform', { value: platform, configurable: true, writable: true, enumerable: true });
  try {
    return fn();
  } finally {
    Object.defineProperty(process, 'platform', desc);
  }
}

export const names = (list) => list.map((a) => (typeof a === 'string' ? a : a.name));
export const asAssets = (list) => list.map((a) => (typeof a === 'string' ? { name: a } : a));
export const uniq = (a) => [...new Set(a)];
export const sortedUniq = (a) => [...new Set(a)].sort();

// Fixture file accumulator with per-case provenance.
export class Fixture {
  constructor(path, fn, source, extra = {}) {
    this.path = path;
    this.function = fn;
    this.source = source;
    this.cases = [];
    this.extra = extra;
    this.seen = new Set();
  }
  add(name, input, result, more = {}) {
    // Names are for humans, but they must be unique so a failing case can be found.
    const base = name;
    for (let i = 2; this.seen.has(name); i++) name = `${base} #${i}`;
    this.seen.add(name);
    const c = { name, input, ...result, ...more };
    delete c.emptyReason; // set below, and only when the expectation really is empty
    // An empty expected collection passes vacuously for an implementation that returns
    // nothing at all, so every such case must say why emptiness is the right answer.
    const o = c.output;
    const empty = (Array.isArray(o) && o.length === 0) || (o && typeof o === 'object' && !Array.isArray(o) && Object.keys(o).length === 0);
    if (empty && c.error === undefined) {
      const why = more.emptyReason ?? this.extra.emptyOutputs;
      if (!why) throw new Error(`${this.path}: case "${name}" expects an empty result but gives no emptyReason`);
      c.emptyReason = why === 'name' ? name : why;
    }
    this.cases.push(c);
  }
  toJSON(spec) {
    const { emptyOutputs, ...extra } = this.extra;
    return { spec, function: this.function, source: this.source, ...extra, ...(emptyOutputs ? { emptyOutputs: emptyOutputs === 'name' ? 'each empty result carries an emptyReason; where it equals the case name, the name states why nothing is expected' : emptyOutputs } : {}), cases: this.cases };
  }
}

export const testFiles = (sources) => [...new Set((sources || []).map((s) => s.file))].sort();

// Matrix fixtures repeat the same asset list in many error messages ("... Assets: a, b, c").
// There the list is replaced by the literal placeholder <assets>; the flat fixtures keep
// the full text so the message format is still pinned exactly.
export function elide(error, names) {
  if (!error) return error;
  const joined = names.join(', ') || '(none)';
  const suffixes = ['Assets: ', 'Available: '];
  let message = error.message;
  for (const s of suffixes) {
    if (message.endsWith(s + joined)) message = message.slice(0, message.length - joined.length) + '<assets>';
  }
  return { ...error, message };
}

// withPlatform for async functions: the override must outlive the first await.
export async function withPlatformAsync(platform, fn) {
  const desc = Object.getOwnPropertyDescriptor(process, 'platform');
  Object.defineProperty(process, 'platform', { value: platform, configurable: true, writable: true, enumerable: true });
  try {
    return await fn();
  } finally {
    Object.defineProperty(process, 'platform', desc);
  }
}
