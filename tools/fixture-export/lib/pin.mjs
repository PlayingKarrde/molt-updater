import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

// The ONE commit the fixtures are measured at. Never loosen this: the fixtures are a
// statement about this exact tree, and a different commit would silently change them.
export const PINNED_SHA = 'e91c02d232be844b01e99edc4f7f6cd07c21c01e';

export function checkoutDir(arg) {
  if (!arg) {
    console.error('usage: <script> <path to a git-updater checkout>   (see setup.sh)');
    process.exit(2);
  }
  const dir = path.resolve(arg);
  if (!fs.existsSync(path.join(dir, 'src', 'core.js'))) {
    console.error(`${dir} does not look like a git-updater checkout (no src/core.js)`);
    process.exit(2);
  }
  let head;
  try {
    head = execFileSync('git', ['-C', dir, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
  } catch (e) {
    console.error(`cannot read the git HEAD of ${dir}: ${e.message}`);
    process.exit(2);
  }
  if (head !== PINNED_SHA) {
    console.error(`refusing to run: ${dir} is at ${head}\nthe fixtures are pinned to ${PINNED_SHA}`);
    process.exit(2);
  }
  const dirty = execFileSync('git', ['-C', dir, 'status', '--porcelain', '--untracked-files=no'], { encoding: 'utf8' }).trim();
  if (dirty) {
    console.error(`refusing to run: ${dir} has local modifications to tracked files:\n${dirty}`);
    process.exit(2);
  }
  return dir;
}
