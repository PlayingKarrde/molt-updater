'use strict';
// Runs detect.osRelease() in a fresh process (it caches its first answer) with the platform
// and /etc/os-release pinned. stdin: { root, platform, text } where text === null means
// "the file does not exist". stdout: the JSON result.
const fs = require('fs');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
const realRead = fs.readFileSync;
Object.defineProperty(process, 'platform', { value: input.platform });
fs.readFileSync = function (p, ...rest) {
  if (p === '/etc/os-release') {
    if (input.text === null) throw Object.assign(new Error('ENOENT: no such file or directory, open \'/etc/os-release\''), { code: 'ENOENT' });
    return input.text;
  }
  return realRead.call(this, p, ...rest);
};
const detect = require(input.root + '/src/detect.js');
process.stdout.write(JSON.stringify({ result: detect.osRelease() }));
