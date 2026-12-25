'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const assert = require('node:assert/strict');
const pc = require('./pr-checks.js');

const REPO = 'tangency-labs/solidcraft';

test('parseClosing finds closing keywords only', () => {
  assert.deepEqual(pc.parseClosing('Fixes #12', REPO), [12]);
  assert.deepEqual(pc.parseClosing('closes: #3\nResolved #4', REPO), [3, 4]);
  assert.deepEqual(pc.parseClosing('Fixes #5, #6 and #7', REPO), [5, 6, 7]);
  assert.deepEqual(pc.parseClosing('Fix #8', REPO), [8]);
  assert.deepEqual(pc.parseClosing('Refs #9\nSee #10\nrelated to #11', REPO), []);
  assert.deepEqual(pc.parseClosing('Prefixes #1 and suffix fixes#2', REPO), []);
  assert.deepEqual(pc.parseClosing(null, REPO), []);
});

test('parseClosing handles repo-qualified refs, comments and code', () => {
  assert.deepEqual(pc.parseClosing(`Fixes ${REPO}#20`, REPO), [20]);
  assert.deepEqual(pc.parseClosing('Fixes other/repo#21', REPO), []);
  assert.deepEqual(pc.parseClosing('<!-- Fixes #22 -->', REPO), []);
  assert.deepEqual(pc.parseClosing('```\nFixes #23\n```\nFixes #24', REPO), [24]);
  assert.deepEqual(pc.parseClosing('say `Fixes #25` to close', REPO), []);
});

test('parseDefaults', () => {
  assert.equal(pc.parseDefaults('x').status, 'missing');
  assert.equal(pc.parseDefaults('<!-- Changes a default: no -->').status, 'missing');
  assert.equal(pc.parseDefaults('Changes a default: no').status, 'no');
  assert.equal(pc.parseDefaults('- Changes a default: No.\r\nmore').status, 'no');
  assert.equal(pc.parseDefaults('**Changes a default:** no').status, 'no');
  assert.equal(pc.parseDefaults('Changes a default: <no | yes — <what>, old behaviour kept behind preference <name>>').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default:').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: maybe').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: yes').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: yes - faster zoom').status, 'malformed');
});

test('parseDefaults reads a "Changes a default" heading with the value on the next line', () => {
  assert.equal(pc.parseDefaults('## Changes a default\nno — fixes a refused batch\n\n## Validation').status, 'no');
  assert.equal(pc.parseDefaults('### Changes a default:\r\n\r\nNo.').status, 'no');
  const r = pc.parseDefaults('## Changes a default\nyes — M opens Sketch Move, old behaviour kept behind preference shortcuts');
  assert.equal(r.status, 'yes');
  assert.equal(r.preference, 'shortcuts');
  assert.equal(pc.parseDefaults('## Changes a default\nyes — fixes three behaviours:\n1. more').status, 'malformed');
  assert.equal(pc.parseDefaults('## Changes a default\n').status, 'malformed');
  assert.equal(pc.parseDefaults('## Changes a default in the sketch\nno').status, 'missing');
});

test('parseDefaults takes a note after the separator', () => {
  for (const sep of [',', '—', '–', '-', ':', ';']) {
    assert.equal(pc.parseDefaults(`Changes a default: no${sep} only a corrected label`).status, 'no', sep);
    assert.equal(pc.parseDefaults(`Changes a default: no ${sep} only a corrected label`).status, 'no', sep);
    const r = pc.parseDefaults(`Changes a default: yes${sep} M opens Sketch Move, old behaviour kept behind preference shortcuts`);
    assert.equal(r.status, 'yes', sep);
    assert.equal(r.preference, 'shortcuts', sep);
  }
  assert.equal(pc.parseDefaults('Changes a default: yes, x, approved by the owner').approvedByOwner, true);
  // A note alone still has to say how the old behaviour is kept, and "nothing" after "no," is not a note.
  assert.equal(pc.parseDefaults('Changes a default: yes, faster zoom').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: no,').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: nope').status, 'malformed');
});

test('parseDefaults takes a full stop, spaces and backticks', () => {
  for (const v of ['no.', 'no. ', 'No.  ', '`no`', 'no .', 'no. Only a fix.', 'no!']) {
    assert.equal(pc.parseDefaults(`Changes a default: ${v}`).status, 'no', v);
  }
  assert.equal(pc.parseDefaults('Changes a default: yes — x, old behaviour kept behind preference p.  ').status, 'yes');
  assert.equal(pc.parseDefaults('Changes a default: no..x').status, 'no');
  assert.equal(pc.parseDefaults('Changes a default: `nope`').status, 'malformed');
});

test('parseDefaults takes any punctuation and text after no or yes (#16444)', () => {
  // The exact line from #16444, carriage return included.
  const body = 'Changes a default: no. The Latin script is used only when chosen in Preferences. Every Serbian system language, `sr-Latn-RS` included, keeps the Cyrillic catalog it showed before (covered by a test in `i18n.rs`). Users with Serbian selected see the newly translated messages in Serbian instead of English; nothing else about their setup changes.\r\nmore';
  assert.equal(pc.parseDefaults(body).status, 'no');
  for (const v of ['no (only a fix)', 'no) only a fix', 'no / only a fix', 'no... only a fix', 'no? only a fix', 'no. "Quoted" note', 'No! Only a fix.']) {
    assert.equal(pc.parseDefaults(`Changes a default: ${v}`).status, 'no', v);
  }
  for (const sep of ['.', '(', '/', '...', '=>']) {
    const r = pc.parseDefaults(`Changes a default: yes${sep} M opens Sketch Move, old behaviour kept behind preference shortcuts`);
    assert.equal(r.status, 'yes', sep);
    assert.equal(r.preference, 'shortcuts', sep);
  }
  assert.equal(pc.parseDefaults('Changes a default: yes. A4 starts landscape, approved by the owner').approvedByOwner, true);
  assert.equal(pc.parseDefaults('Changes a default: yes. A4 starts landscape', { ownerApproved: true }).detail, 'A4 starts landscape');
  // Still refused: a yes that says neither how the old behaviour is kept nor that the owner approved it.
  assert.equal(pc.parseDefaults('Changes a default: yes. A4 starts landscape').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: notably yes').status, 'malformed');
});

test('parseDefaults: the owner-approved label stands for the owner\'s approval on any yes', () => {
  for (const v of ['yes', 'yes.', 'yes — endpoints share a vertex', 'yes, endpoints share a vertex.', 'yes — approved by the owner']) {
    assert.equal(pc.parseDefaults(`Changes a default: ${v}`).status, 'malformed', v);
    const r = pc.parseDefaults(`Changes a default: ${v}`, { ownerApproved: true });
    assert.equal(r.status, 'yes', v);
    assert.equal(r.approvedByOwner, true, v);
  }
  assert.equal(pc.parseDefaults('Changes a default: yes — endpoints share a vertex', { ownerApproved: true }).detail, 'endpoints share a vertex');
  assert.equal(pc.parseDefaults('Changes a default: maybe', { ownerApproved: true }).status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: no', { ownerApproved: true }).status, 'no');
});

test('checkDefaults: a yes without a preference passes with the owner-approved label', async () => {
  const me = mk(21, 'alice', 'Changes a default: yes — endpoints share a vertex', { created_at: '2026-10-25T00:00:00Z' });
  const files = [{ filename: 'crates/a.rs' }];
  let f = fakes(me, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 1);
  f = fakes({ ...me, labels: [{ name: 'owner-approved' }] }, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 0);
});

test('parseDefaults yes forms', () => {
  for (const sep of ['—', '–', '-', '->', '→', ':']) {
    const r = pc.parseDefaults(`Changes a default: yes ${sep} zoom speed doubled, old behaviour kept behind preference viewport.zoom_speed`);
    assert.equal(r.status, 'yes', sep);
    assert.equal(r.preference, 'viewport.zoom_speed');
    assert.equal(r.detail, 'zoom speed doubled');
  }
  assert.equal(pc.parseDefaults('Changes a default: yes — x, old value kept behind preference `p`').status, 'yes');
  assert.equal(pc.parseDefaults('Changes a default: yes — x, old behaviour kept behind preference <name>').status, 'malformed');
});

test('parseDefaults approved by the owner', () => {
  for (const sep of ['—', '–', '-']) {
    const r = pc.parseDefaults(`Changes a default: yes ${sep} links ask once, Approved By The Owner`);
    assert.equal(r.status, 'yes', sep);
    assert.equal(r.approvedByOwner, true);
    assert.equal(r.detail, 'links ask once');
  }
  assert.equal(pc.parseDefaults('Changes a default: yes — x, approved by the owner.').status, 'yes');
  assert.equal(pc.parseDefaults('Changes a default: yes — approved by the owner').status, 'malformed');
  assert.equal(pc.parseDefaults('Changes a default: yes — x, old behaviour kept behind preference p').approvedByOwner, undefined);
});

test('checkDefaults: approved by the owner needs the owner-approved label', async () => {
  const body = 'Changes a default: yes — links ask once, approved by the owner';
  const me = mk(20, 'alice', body, { created_at: '2026-10-25T00:00:00Z' });
  const files = [{ filename: 'crates/a.rs' }];
  let f = fakes(me, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 1);
  assert.match(f.failures[0], /approved by the owner needs the owner-approved label/);

  f = fakes({ ...me, labels: [{ name: 'owner-approved' }] }, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 0);

  f = fakes({ ...me, body: 'Changes a default: yes — a, old behaviour kept behind preference p' }, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 0);
});

test('isBot and isDocsOnly', () => {
  assert.ok(pc.isBot({ login: 'dependabot[bot]', type: 'Bot' }));
  assert.ok(pc.isBot({ login: 'solidcraft-generated[bot]' }));
  assert.ok(!pc.isBot({ login: 'alice', type: 'User' }));
  assert.ok(pc.isDocsOnly(['README.md', 'docs/a.png']));
  assert.ok(!pc.isDocsOnly(['README.md', 'crates/a.rs']));
  assert.ok(!pc.isDocsOnly([]));
});

const mk = (number, login, body, extra = {}) => ({
  number, state: 'open', user: { login }, body, title: `t${number}`,
  html_url: `https://github.com/${REPO}/pull/${number}`, labels: [], ...extra,
});

test('findDuplicates: lower number, other author, same issue', () => {
  const pulls = [
    mk(10, 'bob', 'Fixes #5'),
    mk(11, 'carol', 'Fixes #6'),
    mk(12, 'alice', 'Fixes #5'),
    mk(13, 'dan', 'Refs #5'),
    mk(14, 'erin', 'Closes #5', { draft: true }),
    mk(15, 'fay', 'Fixes #5', { labels: [{ name: 'not-a-duplicate' }] }),
    mk(30, 'gus', 'Fixes #5'),
    mk(16, 'hal', 'Fixes #5', { state: 'closed' }),
  ];
  const d = pc.findDuplicates({ number: 20, author: 'alice', issues: [5], pulls, repoFullName: REPO });
  assert.deepEqual(d.map((x) => x.number), [10, 14]);
  assert.ok(d[1].draft);
});

// `pulls` are the PRs that mention the issue asked for, as GitHub's cross-references give them.
function fakes(pull, { pulls = [], files = [], pageSize = 100 } = {}) {
  const calls = [];
  const asked = [];
  const github = {
    paginate: async (fn) => { asked.push(fn); assert.equal(fn, 'files'); return files; },
    graphql: async (query, { number, after }) => {
      asked.push(number);
      const all = pulls.filter((p) => new RegExp(`#${number}\\b`).test(p.body)).map((p) => ({ source: {
        number: p.number, title: p.title, url: p.html_url, state: (p.state || 'open').toUpperCase(), isDraft: !!p.draft, body: p.body,
        author: p.user, labels: { nodes: p.labels }, repository: { nameWithOwner: p.repo || REPO },
      } }));
      const from = Number(after || 0);
      const nodes = [{ source: {} }, ...all.slice(from, from + pageSize)]; // `{}`: another issue mentions it
      return { repository: { issueOrPullRequest: { timelineItems: {
        pageInfo: { hasNextPage: from + pageSize < all.length, endCursor: String(from + pageSize) }, nodes,
      } } } };
    },
    rest: {
      pulls: { listFiles: 'files' },
      issues: {
        addLabels: async (a) => calls.push(['add', a.labels]),
        removeLabel: async (a) => calls.push(['remove', a.name]),
      },
    },
  };
  const failures = [];
  const outputs = {};
  const core = { setFailed: (m) => failures.push(m), info() {}, notice() {}, setOutput: (k, v) => { outputs[k] = v; } };
  const context = { repo: { owner: 'tangency-labs', repo: 'solidcraft' }, payload: { pull_request: pull } };
  return { github, core, context, calls, failures, outputs, asked };
}

test('checkDuplicate fails with links, skips on label and bots', async () => {
  const me = mk(20, 'alice', 'Fixes #5');
  let f = fakes(me, { pulls: [mk(10, 'bob', 'Fixes #5')] });
  await pc.checkDuplicate(f);
  assert.equal(f.failures.length, 1);
  assert.match(f.failures[0], /pull\/10/);

  f = fakes({ ...me, labels: [{ name: 'not-a-duplicate' }] }, { pulls: [mk(10, 'bob', 'Fixes #5')] });
  await pc.checkDuplicate(f);
  assert.equal(f.failures.length, 0);

  f = fakes({ ...me, user: { login: 'dependabot[bot]', type: 'Bot' } }, { pulls: [mk(10, 'bob', 'Fixes #5')] });
  await pc.checkDuplicate(f);
  assert.equal(f.failures.length, 0);
});

test('checkDuplicate asks only for the issues the PR closes and judges the mentions itself', async () => {
  const me = mk(50, 'alice', 'Fixes #5, #6');
  const pulls = [
    mk(10, 'bob', 'Refs #5'), // mentions it only
    mk(11, 'bob', 'Fixes #1 and #6', { draft: true }), // second in a list, a draft
    mk(12, 'bob', 'Fixes #5', { state: 'closed' }),
    mk(13, 'alice', 'Fixes #5'), // the author's own
    mk(14, 'bob', 'Fixes #5', { labels: [{ name: 'not-a-duplicate' }] }),
    mk(15, 'bob', 'Fixes #5', { repo: 'bob/other' }),
    mk(16, null, 'x', { user: null, body: `Closes ${REPO}#5` }), // a deleted account
    mk(60, 'bob', 'Fixes #5'), // opened later
  ];
  for (const pageSize of [100, 2]) {
    const f = fakes(me, { pulls, pageSize });
    const { dups, mentions } = await pc.checkDuplicate(f);
    assert.equal(mentions, 6);
    assert.deepEqual(dups.map((d) => [d.number, d.issues, d.draft]), [[11, [6], true], [16, [5], false]]);
    assert.deepEqual([...new Set(f.asked)], [5, 6]);
    assert.equal(f.failures.length, 1);
  }
});

test('checkDuplicate: an issue number that does not exist has no duplicate, another error is not swallowed', async () => {
  const f = fakes(mk(50, 'alice', 'Fixes #5'));
  const failing = (type) => async () => { throw Object.assign(new Error(type), { errors: [{ type }] }); };
  f.github.graphql = failing('NOT_FOUND');
  assert.deepEqual((await pc.checkDuplicate(f)).dups, []);
  f.github.graphql = failing('FORBIDDEN');
  await assert.rejects(pc.checkDuplicate(f), /FORBIDDEN/);
});

test('changedFiles reads the list once for all checks of a commit', async (t) => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'pr-checks-'));
  t.after(() => fs.rmSync(temp, { recursive: true }));
  const files = [{ filename: 'crates/a.rs', status: 'modified', patch: '-a\n+b' }];
  const f = fakes(mk(1, 'a', '', { head: { sha: 'abc' } }), { files });
  assert.deepEqual(await pc.changedFiles({ ...f, temp }), files);
  assert.deepEqual(await pc.changedFiles({ ...f, temp }), files);
  assert.deepEqual(f.asked, ['files']);
  f.context.payload.pull_request.head.sha = 'def';
  await pc.changedFiles({ ...f, temp });
  assert.equal(f.asked.length, 2);
});

const limited = (headers = {}, status = 403) =>
  Object.assign(new Error('API rate limit exceeded for installation ID 1.'), { status, response: { headers } });

test('rateLimitWait tells a used-up limit from other errors', () => {
  const now = Date.parse('2026-12-24T03:48:00Z');
  assert.equal(pc.rateLimitWait(limited({ 'x-ratelimit-reset': String(now / 1000 + 600) }), now), 601);
  assert.equal(pc.rateLimitWait(limited({ 'retry-after': '30' }, 429), now), 30);
  assert.equal(pc.rateLimitWait(Object.assign(new Error('x'), { errors: [{ type: 'RATE_LIMITED' }] }), now), 3600);
  assert.equal(pc.rateLimitWait(Object.assign(new Error('Resource not accessible by integration'), { status: 403 }), now), null);
  assert.equal(pc.rateLimitWait(Object.assign(new Error('Not Found'), { status: 404 }), now), null);
  assert.equal(pc.rateLimitWait(new TypeError('x'), now), null);
});

test('withRateLimit waits once for a short limit, and never passes a check that did not run', async () => {
  const run = async (errors) => {
    const f = fakes(mk(1, 'a', ''));
    const slept = [];
    const r = await pc.withRateLimit(async () => {
      if (errors.length) throw errors.shift();
      return { ok: true };
    }, { ...f, sleep: async (s) => slept.push(s) });
    return { r, slept, ...f };
  };
  let x = await run([limited({ 'retry-after': '30' })]);
  assert.deepEqual([x.r, x.slept, x.failures, x.outputs], [{ ok: true }, [30], [], {}]);
  for (const errors of [[limited({ 'retry-after': '1800' })], [limited({ 'retry-after': '30' }), limited({ 'retry-after': '30' })]]) {
    x = await run(errors);
    assert.equal(x.failures.length, 1);
    assert.match(x.failures[0], /did not run.*hourly limit.*Nothing is wrong with your pull request/);
    assert.equal(x.outputs.rate_limited, 'true');
  }
  await assert.rejects(run([new TypeError('a fault of the script')]), TypeError);
});

test('checkDefaults fails when missing, passes docs-only and bots', async () => {
  const me = mk(20, 'alice', 'Fixes #5', { created_at: '2026-10-25T00:00:00Z' });
  let f = fakes(me, { files: [{ filename: 'crates/a.rs' }] });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 1);

  f = fakes(me, { files: [{ filename: 'docs/a.md' }] });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 0);

  f = fakes({ ...me, body: 'Changes a default: no' }, { files: [{ filename: 'crates/a.rs' }] });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 0);
});

test('syncDefaultLabel adds and removes', async () => {
  const yes = 'Changes a default: yes — a, old behaviour kept behind preference p';
  let f = fakes(mk(1, 'a', yes));
  await pc.syncDefaultLabel(f);
  assert.deepEqual(f.calls, [['add', ['changes-default']]]);
  f = fakes(mk(1, 'a', 'Changes a default: no', { labels: [{ name: 'changes-default' }] }));
  await pc.syncDefaultLabel(f);
  assert.deepEqual(f.calls, [['remove', 'changes-default']]);
});

test('syncDefaultLabel notes a read-only token instead of failing', async () => {
  const yes = 'Changes a default: yes — a, old behaviour kept behind preference p';
  const f = fakes(mk(1, 'a', yes));
  const notes = [];
  f.core.notice = (m) => notes.push(m);
  f.github.rest.issues.addLabels = async () => { throw Object.assign(new Error('Resource not accessible by integration'), { status: 403 }); };
  await pc.syncDefaultLabel(f);
  assert.equal(notes.length, 1);
  f.github.rest.issues.addLabels = async () => { throw Object.assign(new Error('server error'), { status: 500 }); };
  await assert.rejects(pc.syncDefaultLabel(f));
});

test('checkDefaults only enforces from 2026-10-25', async () => {
  const files = [{ filename: 'crates/a.rs' }];
  const old = mk(20, 'alice', 'Fixes #5', { created_at: '2026-10-24T23:59:59Z' });
  let f = fakes(old, { files });
  assert.deepEqual(await pc.checkDefaults(f), { skipped: 'opened before enforcement' });
  assert.equal(f.failures.length, 0);
  f = fakes({ ...old, created_at: '2026-10-25T00:00:00Z' }, { files });
  await pc.checkDefaults(f);
  assert.equal(f.failures.length, 1);
});

test('hasPicture needs one a reader can see in the description', () => {
  assert.equal(pc.hasPicture('![tray](https://example.com/a.gif)'), true);
  assert.equal(pc.hasPicture('<img width="960" alt="x" src="https://github.com/user-attachments/assets/abc" />'), true);
  assert.equal(pc.hasPicture('<video src="https://example.com/a.mp4"></video>'), true);
  assert.equal(pc.hasPicture('https://github.com/user-attachments/assets/abc'), true);
  assert.equal(pc.hasPicture(''), false);
  assert.equal(pc.hasPicture(null), false);
  assert.equal(pc.hasPicture('The GIF is the change.'), false);
  assert.equal(pc.hasPicture('See docs/screenshots/box.gif'), false);
  assert.equal(pc.hasPicture('<!-- ![old](https://example.com/a.gif) -->'), false);
  assert.equal(pc.hasPicture('```\n![x](https://example.com/a.gif)\n```'), false);
  assert.equal(pc.hasPicture('`![x](https://example.com/a.gif)`'), false);
});

test('needsPicture covers the showcase and its media only', () => {
  assert.equal(pc.needsPicture(['docs/showcase.md']), true);
  assert.equal(pc.needsPicture(['crates/a.rs', 'docs/screenshots/a.gif']), true);
  assert.equal(pc.needsPicture(['docs/mcp.md', 'crates/a.rs']), false);
});

test('checkPicture fails a showcase PR with no picture, from 2026-11-02 on', async () => {
  const files = [{ filename: 'docs/showcase.md' }];
  const pr = mk(30, 'alice', 'The GIF is the change.', { created_at: '2026-11-02T00:00:00Z' });
  let f = fakes(pr, { files });
  assert.deepEqual(await pc.checkPicture(f), { shown: false });
  assert.equal(f.failures.length, 1);
  f = fakes({ ...pr, body: '![it](https://example.com/a.gif)' }, { files });
  assert.deepEqual(await pc.checkPicture(f), { shown: true });
  assert.equal(f.failures.length, 0);
  f = fakes({ ...pr, created_at: '2026-11-01T23:59:59Z' }, { files });
  assert.deepEqual(await pc.checkPicture(f), { skipped: 'opened before enforcement' });
  f = fakes(pr, { files: [{ filename: 'crates/a.rs' }] });
  assert.deepEqual(await pc.checkPicture(f), { skipped: 'nothing to show' });
  assert.equal(f.failures.length, 0);
});

test('isTestFile and isKernelSource', () => {
  for (const t of [
    'solidcore/crates/solidcore/tests/general_path_sweep.rs',
    'solidcore/crates/goldens/expected/blend.json',
    'solidcore/crates/goldens/src/units/fixtures/a.json',
    'crates/smlib/src/core/blend_tests.rs',
    'crates/smlib/src/tests.rs',
    'crates/doc/src/feature_walk_tests/x.rs',
    'tests/kernel-cases/fillets/a.json',
    'tests/oracle/85-plate-width-100/expected.json',
    'crates/ui-egui/src/snapshots/a.snap',
    'scripts/pr-checks/pr-checks.test.js',
  ]) assert.ok(pc.isTestFile(t), t);
  for (const t of ['solidcore/crates/solidcore/src/sweep/api_brep.rs', 'crates/smlib/src/core/blend.rs', 'crates/kernel/src/attest.rs'])
    assert.ok(!pc.isTestFile(t), t);
  assert.ok(pc.isKernelSource('solidcore/crates/solidcore/src/sweep/api_brep.rs'));
  assert.ok(pc.isKernelSource('crates/smlib/src/core/blend.rs'));
  assert.ok(!pc.isKernelSource('crates/smlib/src/core/blend_tests.rs'));
  assert.ok(!pc.isKernelSource('solidcore/plan/upstream-issues/WR-774.md'));
  assert.ok(!pc.isKernelSource('crates/kernel/src/ops.rs'));
});

test('testChangeReason', () => {
  assert.equal(pc.testChangeReason('Test change: the old expectation pinned the bug'), 'the old expectation pinned the bug');
  assert.equal(pc.testChangeReason('- **Test change:** radius was wrong in the fixture'), 'radius was wrong in the fixture');
  assert.equal(pc.testChangeReason('Test change:'), null);
  assert.equal(pc.testChangeReason('Test change: <reason>'), null);
  assert.equal(pc.testChangeReason('<!-- Test change: x -->'), null);
  assert.equal(pc.testChangeReason('```\nTest change: x\n```'), null);
  assert.equal(pc.testChangeReason(null), null);
});

test('changedTestLines ignores imports, comments, blank lines and moved lines', () => {
  const f = (patch) => ({ filename: 'x/tests/a.rs', status: 'modified', deletions: 9, patch });
  assert.equal(pc.changedTestLines(f('@@ -1,3 +1,3 @@\n-use solidcore::math::Vec3;\n-\n- // old note\n+use solidcore::math::Point3;')), 0);
  assert.equal(pc.changedTestLines(f('@@ -1,2 +1,2 @@\n-    assert!(ok);\n+        assert!(ok);')), 0);
  assert.equal(pc.changedTestLines(f('@@ -1,2 +1,2 @@\n-    let r = 2.0;\n+    let r = 1.5;')), 1);
  assert.equal(pc.changedTestLines(f('@@ -1,3 +1,0 @@\n-    /* obsolete\n-     * explanation\n-     */')), 0);
  // one re-added copy accounts for one of two removed assertions
  assert.equal(pc.changedTestLines(f('@@ -1,2 +1,1 @@\n-    assert!(ok);\n-    assert!(ok);\n+        assert!(ok);')), 1);
  assert.equal(pc.changedTestLines({ filename: 'x/tests/a.rs', status: 'modified', deletions: 3 }), 3);
  assert.equal(pc.changedTestLines({ filename: 'x/tests/a.rs', status: 'removed', deletions: 0 }), 1);
});

// The files of #14640 ("sweep: refuse a pipe whose radius reaches past a bend's centre"), which
// changed an existing test's input so the test passed.
const PR_14640 = [
  { filename: 'solidcore/crates/solidcore/src/sweep/api_brep.rs', status: 'modified', additions: 116, deletions: 2 },
  { filename: 'solidcore/crates/solidcore/tests/general_path_sweep.rs', status: 'modified', additions: 20, deletions: 3 },
  { filename: 'solidcore/plan/upstream-issues/WR-774--smapicreatepipesweep-builds-a-pipe-folded-past-a-bend.md', status: 'added', additions: 8, deletions: 0 },
];

test('checkTestChange flags a kernel fix that edits an existing test (#14640)', async () => {
  const pr = mk(14640, 'alice', 'Refuses the pipe.\n\nChanges a default: no');
  let f = fakes(pr, { files: PR_14640 });
  const r = await pc.checkTestChange(f);
  assert.deepEqual(r.edited, ['solidcore/crates/solidcore/tests/general_path_sweep.rs']);
  assert.equal(f.failures.length, 1);
  assert.match(f.failures[0], /general_path_sweep\.rs/);
  assert.match(f.failures[0], /Test change: <reason>/);
  f = fakes({ ...pr, body: `${pr.body}\nTest change: the old pipe radius reached past the bend centre` }, { files: PR_14640 });
  assert.equal((await pc.checkTestChange(f)).reason, 'the old pipe radius reached past the bend centre');
  assert.equal(f.failures.length, 0);
});

// A pull-file object for SLOWDOWNS_ACCEPTED with the given patch lines.
const slowdowns = (patch, extra = {}) => ({
  filename: pc.SLOWDOWNS_FILE, status: 'modified', additions: 1, deletions: 0,
  patch: ['@@ -1,3 +1,4 @@', ...patch].join('\n'), ...extra,
});

test('addedSlowdowns reads only the cases a PR newly accepts', () => {
  // A new line, with tabs and spaces between case and reason; context lines and comments do not count.
  assert.deepEqual(pc.addedSlowdowns([slowdowns([' # header', '+ladder/04-x/012-loft\t3x the exact fit, fixes #25995', '+# a comment', '+', ' areas/old kept'])]), [
    { case: 'ladder/04-x/012-loft', reason: '3x the exact fit, fixes #25995' },
  ]);
  // A reworded reason, a lower limit or a moved line accepts nothing new; a removed line is the list shrinking.
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['-areas/a 2x old words', '+areas/a 2x new words', '-areas/b 3x gone'])]), []);
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['-areas/a 3x why', '+areas/a 2x why'])]), []);
  // A raised limit lets the case get slower: it needs the label like a new line (as the gate counts it).
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['-areas/a 3x why', '+areas/a 40x why'])]), [{ case: 'areas/a', reason: '40x why' }]);
  // A line whose limit can't be read is never covered by the old one: a maintainer looks at it.
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['-areas/a 3x why', '+areas/a lots why'])]), [{ case: 'areas/a', reason: 'lots why' }]);
  // The same case twice is one acceptance; a case with no reason is still shown (the gate refuses it).
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['+areas/c why', '+areas/c why again', '+areas/d'])]), [
    { case: 'areas/c', reason: 'why' }, { case: 'areas/d', reason: '' },
  ]);
  // A new file counts its lines; the file's own +++/--- header never does.
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['--- /dev/null', '+++ b/x', '+areas/e why'], { status: 'added' })]), [{ case: 'areas/e', reason: 'why' }]);
  // No patch (a diff too large): any addition is for a maintainer to look at.
  assert.equal(pc.addedSlowdowns([slowdowns([], { patch: undefined, additions: 3 })]).length, 1);
  assert.deepEqual(pc.addedSlowdowns([slowdowns([], { patch: undefined, additions: 0 })]), []);
  // Deleting the list, or another file that only looks like it, accepts nothing.
  assert.deepEqual(pc.addedSlowdowns([slowdowns(['-areas/a x'], { status: 'removed' })]), []);
  assert.deepEqual(pc.addedSlowdowns([{ ...slowdowns(['+areas/a x']), filename: 'docs/SLOWDOWNS_ACCEPTED' }]), []);
  assert.deepEqual(pc.addedSlowdowns([]), []);
});

test('checkSlowdown: the author asks, a maintainer decides with the label', async () => {
  const pr = mk(26304, 'alice', 'Fix.\n\nChanges a default: no');
  const files = [{ filename: 'solidcore/src/loft.rs', status: 'modified' }, slowdowns(['+ladder/04-x/012-loft 3x exact fit'])];
  let f = fakes(pr, { files });
  assert.deepEqual(await pc.checkSlowdown(f), { added: [{ case: 'ladder/04-x/012-loft', reason: '3x exact fit' }], accepted: false });
  assert.equal(f.failures.length, 1);
  assert.match(f.failures[0], /ladder\/04-x\/012-loft — 3x exact fit/);
  assert.match(f.failures[0], /`slowdown-accepted` label/);
  assert.match(f.failures[0], /cargo xtask perf/);
  // The author learns the block lifts on its own: the label, or a fix that drops the line.
  assert.match(f.failures[0], /stops blocking your pull request as soon as a maintainer adds the label, or as soon as you push a fix/);
  // The label, added by a maintainer, is the decision: the check re-runs on `labeled` and passes.
  f = fakes({ ...pr, labels: [{ name: pc.SLOWDOWN_LABEL }] }, { files });
  assert.equal((await pc.checkSlowdown(f)).accepted, true);
  assert.equal(f.failures.length, 0);
  // Another label, even the owner's, is not this decision.
  f = fakes({ ...pr, labels: [{ name: 'owner-approved' }, { name: 'ready to merge' }] }, { files });
  await pc.checkSlowdown(f);
  assert.equal(f.failures.length, 1);
  // Nothing accepted: nothing to decide. A bot's PR is not checked.
  f = fakes(pr, { files: [files[0], slowdowns(['-areas/a fixed now'])] });
  assert.deepEqual(await pc.checkSlowdown(f), { added: [] });
  assert.equal(f.failures.length, 0);
  f = fakes({ ...pr, user: { login: 'dependabot[bot]', type: 'Bot' } }, { files });
  assert.deepEqual(await pc.checkSlowdown(f), { skipped: 'bot' });
});

test('syncSlowdownLabel takes an approval off once the PR accepts no slowdown, and never adds one', async () => {
  const pr = mk(26304, 'alice', 'Fix.');
  const labelled = { ...pr, labels: [{ name: pc.SLOWDOWN_LABEL }] };
  const accepting = [slowdowns(['+ladder/04-x/012-loft 3x exact fit'])];
  const fixed = [{ filename: 'solidcore/src/loft.rs', status: 'modified' }];
  // Still accepting: the maintainer's label stays.
  let f = fakes(labelled, { files: accepting });
  assert.deepEqual(await pc.syncSlowdownLabel(f), { kept: true });
  assert.deepEqual(f.calls, []);
  // The author fixed it instead: the label comes off, so a later line needs a new decision.
  f = fakes(labelled, { files: fixed });
  assert.deepEqual(await pc.syncSlowdownLabel(f), { removed: true });
  assert.deepEqual(f.calls, [['remove', pc.SLOWDOWN_LABEL]]);
  // A line the PR removes is not one it accepts: the label comes off too.
  f = fakes(labelled, { files: [slowdowns(['-areas/a 2x fixed now'])] });
  assert.deepEqual(await pc.syncSlowdownLabel(f), { removed: true });
  // No label: nothing to do, and the label is never added here.
  f = fakes(pr, { files: accepting });
  assert.deepEqual(await pc.syncSlowdownLabel(f), { kept: false });
  assert.deepEqual(f.calls, []);
  // A fork PR's read-only token: a notice, not a failure.
  f = fakes(labelled, { files: fixed });
  f.github.rest.issues.removeLabel = async () => { const e = new Error('forbidden'); e.status = 403; throw e; };
  const notices = [];
  f.core.notice = (m) => notices.push(m);
  assert.deepEqual(await pc.syncSlowdownLabel(f), { removed: false });
  assert.match(notices[0], /could not be taken off/);
  // Any other error is a real one.
  f = fakes(labelled, { files: fixed });
  f.github.rest.issues.removeLabel = async () => { const e = new Error('boom'); e.status = 500; throw e; };
  await assert.rejects(pc.syncSlowdownLabel(f), /boom/);
});

test('checkTestChange passes added tests, ledgers, non-kernel PRs and bots', async () => {
  const pr = mk(50, 'alice', 'Fix.');
  const added = [
    { filename: 'crates/smlib/src/core/blend.rs', status: 'modified', deletions: 4 },
    { filename: 'crates/smlib/src/core/blend_tests.rs', status: 'modified', deletions: 0 },
    { filename: 'solidcore/crates/goldens/expected/new_case.json', status: 'added', deletions: 0 },
    { filename: 'tests/KNOWN_FAILING_TESTS', status: 'modified', deletions: 1 },
  ];
  let f = fakes(pr, { files: added });
  assert.deepEqual(await pc.checkTestChange(f), { edited: [] });
  assert.equal(f.failures.length, 0);
  // a test file deleted outright counts
  f = fakes(pr, { files: [...added, { filename: 'crates/smlib/src/core/offset_tests.rs', status: 'removed', deletions: 40 }] });
  await pc.checkTestChange(f);
  assert.equal(f.failures.length, 1);
  // edited tests without kernel source: someone else's check
  f = fakes(pr, { files: [{ filename: 'crates/doc/src/tests.rs', status: 'modified', deletions: 9 }] });
  assert.deepEqual(await pc.checkTestChange(f), { skipped: 'no kernel source' });
  f = fakes({ ...pr, user: { login: 'dependabot[bot]', type: 'Bot' } }, { files: PR_14640 });
  assert.deepEqual(await pc.checkTestChange(f), { skipped: 'bot' });
});
