// Some pure helpers are not exported by git-updater (detect.tokenRuns, core.splitVer, ...).
// They are reached without touching the checkout: the pinned file's own text is compiled
// as a module with one line appended that re-exports the named bindings. Nothing about the
// code's behaviour changes, and the second copy shares no state with the first.
import fs from 'node:fs';
import Module from 'node:module';
import path from 'node:path';

export function internals(root, rel, bindings) {
  const file = path.join(root, 'src', rel);
  const src = fs.readFileSync(file, 'utf8');
  const m = new Module(file, null);
  m.filename = file;
  m.paths = Module._nodeModulePaths(path.dirname(file));
  m._compile(`${src}\n;module.exports.__molt = { ${bindings.join(', ')} };\n`, file);
  return m.exports.__molt;
}
