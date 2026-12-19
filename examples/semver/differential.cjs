// Optional oracle for the shared strict, safe-integer subset of SemVer 2.0.0.
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const { resolve } = require('node:path');
const semver = require('semver');
const spore = resolve(__dirname, '../../target/release/spore');

const versions = [
  '0.0.0', '1.0.0-0', '1.0.0-1', '1.0.0-alpha', '1.0.0-alpha.1',
  '1.0.0-alpha.beta', '1.0.0-beta', '1.0.0-beta.2', '1.0.0-beta.11',
  '1.0.0-rc.1', '1.0.0', '1.0.0+001', '1.0.0+git.42', '1.0.1', '2.0.0',
  '10.2.0', '3.1.03', '1.1.1-01', '1.0.0-a..b', '1.0.0-00ab', 'x.y.z',
  '1.0.0+00', '1.2.3-a-b.c+f.d', '1.2.3-测试', '1.2.3-1a', '2026.10.23.1', '1.2.3+1+2',
];
let checks = 0;
function check(args, expected, status = 0) {
  const result = spawnSync(spore, ['run', 'spore.toml', '--', ...args],
    { cwd: __dirname, encoding: 'utf8' });
  if (result.error) throw result.error;
  assert.equal(result.status, status, `${args}: ${result.stderr}`);
  assert.equal(result.stdout, `${expected}\n`, args.join(' '));
  checks++;
}
const valid = versions.filter(v => semver.valid(v));
for (const v of versions) {
  if (semver.valid(v)) check(['validate', v], 'valid');
  else check(['validate', v], 'invalid', 1);
}
for (const a of valid) {
  for (const b of valid) {
    check(['compare', a, b], ['less', 'equal', 'greater'][1 + semver.compare(a, b)]);
  }
}
console.log(`${checks} checks agree with node-semver`);
