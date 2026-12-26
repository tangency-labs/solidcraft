// Pull request checks for .github/workflows/pr-checks.yml (CONTRIBUTING.md, "Sending a change"):
//   1. duplicate: fails when a lower-numbered open PR already closes the same issue;
//   2. defaults: the template line `Changes a default: no | yes - <what>, old behaviour kept behind
//      preference <name>` must be present and well formed; `yes` earns the `changes-default` label;
//   3. picture: a PR adding to the showcase or docs/screenshots shows a picture in its description.
//   4. test change: a PR that changes kernel source (solidcore/, crates/smlib/) and also changes or
//      deletes existing lines of a test or golden expectation says why on a `Test change: <reason>`
//      line. Added tests are fine; a fix that edits the test it is judged by needs a reason.
//   5. slowdown: a PR that adds a case to tests/kernel-cases/SLOWDOWNS_ACCEPTED (the speed and quality
//      gate lets that case be dramatically slower or worse than on main) needs the `slowdown-accepted`
//      label, which only a maintainer can add: the author asks, a maintainer decides (#26304). Once
//      the PR adds no such line (the slowdown was fixed), the label is taken off again, so an old
//      approval never lets a later line through (best effort: a fork PR's token is read-only).
// The parsing is pure and tested in scripts/pr-checks/pr-checks.test.js; the functions that talk to
// GitHub take the github-script `github` client and `context`, so the tests can pass fakes.
'use strict';

const fs = require('node:fs');
const path = require('node:path');

const SKIP_LABEL = 'not-a-duplicate';
const DEFAULT_LABEL = 'changes-default';
const OWNER_APPROVED_LABEL = 'owner-approved';
const SLOWDOWN_LABEL = 'slowdown-accepted';
const SLOWDOWNS_FILE = 'tests/kernel-cases/SLOWDOWNS_ACCEPTED';
// PRs opened before this predate the template line; they pass the defaults check with a notice.
const DEFAULTS_ENFORCED_FROM = Date.parse('2026-10-25T00:00:00Z');
// PRs opened before this predate the picture rule; they pass the picture check with a notice.
const PICTURE_ENFORCED_FROM = Date.parse('2026-11-02T00:00:00Z');
const PICTURE_HELP =
  'Show it in the description: drag a picture or video into the PR text so it can be seen without ' +
  'opening the changed files, and say in plain words what it is (CONTRIBUTING.md, "Sending a change").';
const BOT_LOGINS = new Set(['dependabot[bot]', 'github-actions[bot]', 'dependabot-preview[bot]']);

// Template comments and code blocks hold examples, not claims.
function stripNoise(body, { inlineCode = true } = {}) {
  const text = String(body || '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/```[\s\S]*?```/g, '')
    .replace(/~~~[\s\S]*?~~~/g, '');
  return inlineCode ? text.replace(/`[^`\n]*`/g, '') : text;
}

// Issue numbers after a closing keyword: Fixes #1, closes: #2, Resolved owner/repo#3.
// A list ("Fixes #1, #2") counts every number; a URL to another repo does not.
function parseClosing(body, repoFullName) {
  const text = stripNoise(body);
  const found = new Set();
  const re = /\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\b:?[ \t]+((?:(?:[\w.-]+\/[\w.-]+)?#\d+(?:[ \t]*(?:,|and|&)[ \t]*)?)+)/gi;
  for (const m of text.matchAll(re)) {
    for (const ref of m[1].matchAll(/(?:([\w.-]+\/[\w.-]+))?#(\d+)/g)) {
      if (ref[1] && repoFullName && ref[1].toLowerCase() !== repoFullName.toLowerCase()) continue;
      found.add(Number(ref[2]));
    }
  }
  return [...found].sort((a, b) => a - b);
}

// -> { status: 'missing' | 'malformed' | 'no' | 'yes', preference?, detail? }
// `ownerApproved`: the PR carries the owner-approved label, which stands for "approved by the owner" on any `yes`.
function parseDefaults(body, { ownerApproved = false } = {}) {
  const text = stripNoise(body, { inlineCode: false }).replace(/\*\*/g, '');
  // The line form `Changes a default: no`, or a heading `## Changes a default` with the value on the
  // first non-blank line under it.
  const m = text.match(/^[ \t]*(?:[-*][ \t]+)?Changes a default:[ \t]*(.*?)[ \t]*$/im)
    || text.match(/^[ \t]*#{1,6}[ \t]*Changes a default[ \t]*:?[ \t]*#*[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*(?:[-*][ \t]+)?(.*?)[ \t]*$/im);
  if (!m) return { status: 'missing' };
  const value = m[1].replace(/\*\*/g, '').trim().replace(/^`([^`]*)`$/, '$1').trim();
  // `no` may end in a full stop or be followed by a note after any punctuation: `no.`, `no, only a fix`,
  // `no — a new button`, `no. Only a fix.`, `no (only a fix)`, `no) …`. `yes` likewise takes any punctuation
  // before what changes.
  if (/^no\b[ \t]*(?:[.!]*|[\p{P}\p{S}]+[ \t]*\S.*)$/iu.test(value)) return { status: 'no' };
  const yes = value.match(/^yes\b[ \t]*[\p{P}\p{S}]+[ \t]*(.+)$/iu);
  if (yes) {
    const pref = yes[1].match(/^(.*?)[ ,;]*\bold (?:behaviou?r|value) kept behind (?:preference|pref|setting)[ \t]+`?([\w.:/-]+)`?\.?$/i);
    if (pref && pref[1].trim() && !/^<.*>$/.test(pref[2])) {
      return { status: 'yes', detail: pref[1].trim(), preference: pref[2] };
    }
    // No setting restores the old behaviour, but the owner approved the change; checkDefaults
    // requires the `owner-approved` label for this form.
    const owner = yes[1].match(/^(.*?)[ ,;]*\bapproved by the owner\.?$/i);
    if (owner && owner[1].trim()) return { status: 'yes', detail: owner[1].trim(), approvedByOwner: true };
  }
  // The owner-approved label is the owner's approval: any `yes` line passes with it, whatever follows.
  if (ownerApproved && /^yes\b/i.test(value)) {
    const detail = value.replace(/^yes\b[ \t]*[\p{P}\p{S}]*[ \t]*/iu, '').replace(/[ \t.]+$/, '');
    return { status: 'yes', detail, approvedByOwner: true };
  }
  return { status: 'malformed', detail: value };
}

const DEFAULTS_HELP =
  'Add one line to the description: `Changes a default: no`, or ' +
  '`Changes a default: yes — <what>, old behaviour kept behind preference <name>`, or ' +
  '`Changes a default: yes — <what>, approved by the owner` (needs the owner-approved label). ' +
  '(UX defaults only: a kernel result change, a bug fix or a new button, command or tool is \'no\', ' +
  'unless it replaces, moves or rearranges UI people already use.)';

function isBot(user) {
  return !!user && (user.type === 'Bot' || BOT_LOGINS.has(user.login) || /\[bot\]$/.test(user.login || ''));
}

const DOC_FILE = /(^docs\/|\.md$|^LICENSE|^\.github\/ISSUE_TEMPLATE\/|^\.github\/pull_request_template\.md$)/;
function isDocsOnly(files) {
  return files.length > 0 && files.every((f) => DOC_FILE.test(f));
}

// Open PRs with a lower number than `number` that close one of `issues`, by someone else.
// `pulls` is a list of pull objects as REST gives them.
function findDuplicates({ number, author, issues, pulls, repoFullName }) {
  const out = [];
  for (const p of pulls) {
    if (p.number >= number || p.state !== 'open') continue;
    if (p.user && p.user.login === author) continue; // stacked work by the same author
    if ((p.labels || []).some((l) => l.name === SKIP_LABEL)) continue;
    const shared = parseClosing(p.body, repoFullName).filter((n) => issues.includes(n));
    if (shared.length) out.push({ number: p.number, title: p.title, url: p.html_url, draft: !!p.draft, issues: shared });
  }
  return out.sort((a, b) => a.number - b.number);
}

function hasLabel(pull, name) {
  return (pull.labels || []).some((l) => l.name === name);
}

// The longest a check waits for GitHub's limit to come back, in seconds: the job has 10 minutes for all.
const LIMIT_WAIT = 60;

// Seconds until GitHub answers again when `e` says a rate limit is used up (null: it says something
// else). REST answers 403 or 429, GraphQL answers 200 with an error of type RATE_LIMITED or RATE_LIMIT.
function rateLimitWait(e, now = Date.now()) {
  const headers = (e && (e.headers || (e.response && e.response.headers))) || {};
  const limited = ((e && (e.status === 403 || e.status === 429)) &&
      (/rate limit/i.test(e.message || '') || headers['x-ratelimit-remaining'] === '0' || e.status === 429))
    || ((e && e.errors) || []).some((x) => /^RATE_LIMIT/.test(x.type || ''))
    || /API rate limit (?:already )?exceeded/i.test((e && e.message) || '');
  if (!limited) return null;
  if (Number(headers['retry-after']) > 0) return Number(headers['retry-after']);
  if (Number(headers['x-ratelimit-reset']) > 0) return Math.max(1, Math.ceil(Number(headers['x-ratelimit-reset']) - now / 1000) + 1);
  return 3600;
}

// Runs `check`. With GitHub's rate limit used up it waits once if that is short, and otherwise fails
// saying so: the check has not run, so it must not pass, but nothing is wrong with the pull request.
// The step's `rate_limited` output tells the job's summary.
async function withRateLimit(check, args) {
  const { core, sleep = (s) => new Promise((done) => setTimeout(done, s * 1000)) } = args;
  for (let again = true; ; again = false) {
    try {
      return await check(args);
    } catch (e) {
      const wait = rateLimitWait(e);
      if (wait === null) throw e;
      if (again && wait <= LIMIT_WAIT) {
        core.info(`GitHub's rate limit is used up: waiting ${wait} s.`);
        await sleep(wait);
        continue;
      }
      core.setOutput('rate_limited', 'true');
      core.setFailed(
        `This check did not run: GitHub's hourly limit for this repository's checks is used up (about ${Math.ceil(wait / 60)} min left). ` +
          'Nothing is wrong with your pull request. The check runs again with the next push, edit or label, or when a maintainer re-runs it.',
      );
      return { rateLimited: true };
    }
  }
}

// The PR's changed files, as REST pull-file objects. Each check is a step of its own, so the first one
// keeps the list in the runner's temp folder for the others.
async function changedFiles({ github, context, temp = process.env.RUNNER_TEMP }) {
  const pull = context.payload.pull_request;
  const kept = temp && pull.head && path.join(temp, `pr-files-${pull.number}-${pull.head.sha}.json`);
  if (kept && fs.existsSync(kept)) return JSON.parse(fs.readFileSync(kept, 'utf8'));
  const files = await github.paginate(github.rest.pulls.listFiles, {
    ...context.repo, pull_number: pull.number, per_page: 100,
  });
  if (kept) fs.writeFileSync(kept, JSON.stringify(files));
  return files;
}

// The two kinds an issue number can be have connections of different types, so the fields are given twice.
const MENTION_FIELDS = `timelineItems(first: 100, after: $after, itemTypes: [CROSS_REFERENCED_EVENT]) {
  pageInfo { hasNextPage endCursor }
  nodes { ... on CrossReferencedEvent { source { ... on PullRequest {
    number title url state isDraft body author { login } labels(first: 100) { nodes { name } } repository { nameWithOwner }
  } } } }
}`;
const MENTIONS = `query($owner: String!, $repo: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $repo) { issueOrPullRequest(number: $number) {
    ... on Issue { ${MENTION_FIELDS} } ... on PullRequest { ${MENTION_FIELDS} }
  } }
}`;

// The open PRs of this repository that mention one of `issues`, as `findDuplicates` takes them: GitHub
// lists every mention with the issue, so one call per issue answers it, not the list of all open PRs
// (20 calls). Its own list of closing PRs (closedByPullRequestsReferences) leaves some out, such as a
// PR to another branch: `parseClosing` decides which of these close the issue.
async function pullsMentioning({ github, context, issues, repoFullName }) {
  const found = new Map();
  for (const number of issues) {
    let after = null;
    do {
      let data;
      try {
        data = await github.graphql(MENTIONS, { ...context.repo, number, after });
      } catch (e) {
        // No such issue: nothing mentions it.
        if (!(e.errors && e.errors.length && e.errors.every((x) => x.type === 'NOT_FOUND'))) throw e;
        break;
      }
      const page = data.repository.issueOrPullRequest.timelineItems;
      for (const { source: p } of page.nodes) {
        if (!p || !p.number || p.state !== 'OPEN' || p.repository.nameWithOwner.toLowerCase() !== repoFullName.toLowerCase()) continue;
        found.set(p.number, {
          number: p.number, title: p.title, html_url: p.url, state: 'open', draft: p.isDraft, body: p.body, user: p.author, labels: p.labels.nodes,
        });
      }
      after = page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null;
    } while (after);
  }
  return [...found.values()];
}

async function checkDuplicate({ github, context, core }) {
  const pull = context.payload.pull_request;
  const repoFullName = `${context.repo.owner}/${context.repo.repo}`;
  if (isBot(pull.user)) return { skipped: 'bot' };
  if (hasLabel(pull, SKIP_LABEL)) return { skipped: SKIP_LABEL };
  const issues = parseClosing(pull.body, repoFullName);
  if (!issues.length) return { skipped: 'no closing keyword' };
  const pulls = await pullsMentioning({ github, context, issues, repoFullName });
  const dups = findDuplicates({ number: pull.number, author: pull.user.login, issues, pulls, repoFullName });
  // `mentions` is for the log: this PR mentions its own issue, so 0 means GitHub gave no list.
  const mentions = pulls.length;
  if (!dups.length) return { dups, mentions };
  const lines = dups.map(
    (d) => `  #${d.number}${d.draft ? ' (draft)' : ''} ${d.title}\n    ${d.url}  (closes ${d.issues.map((n) => '#' + n).join(', ')})`,
  );
  core.setFailed(
    `A lower-numbered open pull request already closes the same issue, and the lowest number wins:\n${lines.join('\n')}\n` +
      `Close this one or help on that one. If this is not a duplicate (a different fix that happens to name the same issue), ` +
      `change "Fixes" to "Refs" or ask a maintainer to add the \`${SKIP_LABEL}\` label.`,
  );
  return { dups, mentions };
}

// A picture or video someone can see in the description: not one in a comment, a code block or the
// template's own text.
function hasPicture(body) {
  const text = stripNoise(body);
  return /!\[[^\]]*\]\([^)\s]+[^)]*\)/.test(text)
    || /<(?:img|video)\b[^>]*\bsrc=/i.test(text)
    || /https:\/\/github\.com\/user-attachments\/assets\/\S+/.test(text);
}

// Files that are about something to look at, whatever the rest of the PR does.
function needsPicture(files) {
  return files.some((f) => f === 'docs/showcase.md' || f.startsWith('docs/screenshots/'));
}

async function checkPicture({ github, context, core }) {
  const pull = context.payload.pull_request;
  if (isBot(pull.user)) return { skipped: 'bot' };
  if (!(Date.parse(pull.created_at) >= PICTURE_ENFORCED_FROM)) return { skipped: 'opened before enforcement' };
  const files = (await changedFiles({ github, context })).map((f) => f.filename);
  if (!needsPicture(files)) return { skipped: 'nothing to show' };
  const shown = hasPicture(pull.body);
  if (!shown) core.setFailed(`This PR adds something to look at, but the description shows no picture. ${PICTURE_HELP}`);
  return { shown };
}

// Kernel source: the Rust under solidcore/ and crates/smlib/ that is not a test or a golden.
const KERNEL_ROOT = /^(solidcore|crates\/smlib)\//;
// Test files and golden expectations, anywhere: a tests/test/goldens/fixtures/snapshots directory
// (or one named `*_tests`), a `tests.rs`, `test.rs`, `*_tests.rs`, `*_test.rs`, a `*.test.js`, a
// `.snap`, an `expected*.json`.
const TEST_DIR = /^(?:tests?|goldens?|fixtures|snapshots|testdata|[\w-]+_tests)$/;
const TEST_FILE = /(?:^|_)tests?\.rs$|\.(?:test|spec)\.[cm]?[jt]s$|\.snap$|^expected[\w.-]*\.json$/;
// Shrink-only ledgers a fix is meant to edit: a test that now passes leaves the list.
const TEST_LEDGERS = new Set([
  'tests/KNOWN_FAILING_TESTS',
  'tests/QUARANTINED_TESTS',
  'solidcore/crates/goldens/expected/known_failing.json',
]);
const TEST_CHANGE_HELP =
  'If the test or expectation itself was wrong, add a line to the description saying why: ' +
  '`Test change: <reason>`. Otherwise keep the existing test as it was and add new tests beside it.';

function isTestFile(path) {
  const parts = path.split('/');
  const name = parts.pop();
  return parts.some((d) => TEST_DIR.test(d)) || TEST_FILE.test(name);
}

function isKernelSource(path) {
  return KERNEL_ROOT.test(path) && path.endsWith('.rs') && !isTestFile(path);
}

// `Test change: <reason>` outside comments and code blocks, with a reason that is not the template's.
function testChangeReason(body) {
  const m = stripNoise(body, { inlineCode: false }).replace(/\*\*/g, '').match(/^[ \t]*(?:[-*][ \t]+)?Test change:[ \t]*(.*?)[ \t]*$/im);
  if (!m) return null;
  const reason = m[1].trim();
  return reason && !/^<.*>$/.test(reason) ? reason : null;
}

// Removed lines of a file's patch that change what the test says: not a blank line, a comment or an
// import, and not a line put back elsewhere in the same patch (moved or re-indented). Without a
// patch (GitHub leaves it out of very large diffs) every deletion counts.
function changedTestLines(file) {
  if (file.status === 'removed') return file.deletions || 1;
  if (typeof file.patch !== 'string') return file.deletions || 0;
  const lines = file.patch.split('\n');
  // Each added line can account for one removed copy of itself.
  const added = new Map();
  for (const l of lines) {
    if (l.startsWith('+')) added.set(l.slice(1).trim(), (added.get(l.slice(1).trim()) || 0) + 1);
  }
  const comment = (t) => t.startsWith('//') || t.startsWith('/*') || t.startsWith('*/') || t === '*' || t.startsWith('* ');
  return lines.filter((l) => {
    if (!l.startsWith('-')) return false;
    const t = l.slice(1).trim();
    if (t === '' || comment(t) || /^(?:pub(?:\([\w:]+\))?\s+)?(?:use|mod)\s/.test(t)) return false;
    const n = added.get(t) || 0;
    if (n > 0) {
      added.set(t, n - 1);
      return false;
    }
    return true;
  }).length;
}

// `files` are REST pull-file objects ({ filename, status, deletions, patch, previous_filename }).
// -> { kernel: [paths], edited: [paths] }: kernel source changed, existing test lines changed or deleted.
function testEdits(files) {
  const kernel = [];
  const edited = [];
  for (const f of files) {
    const name = f.filename;
    if (isKernelSource(name) || (f.previous_filename && isKernelSource(f.previous_filename))) kernel.push(name);
    const test = isTestFile(name) || (f.previous_filename && isTestFile(f.previous_filename));
    if (!test || TEST_LEDGERS.has(name)) continue;
    // A removed file, or a removed line (a changed line is a removed line plus an added one).
    if (changedTestLines(f) > 0) edited.push(name);
  }
  return { kernel, edited };
}

async function checkTestChange({ github, context, core }) {
  const pull = context.payload.pull_request;
  if (isBot(pull.user)) return { skipped: 'bot' };
  const files = await changedFiles({ github, context });
  const { kernel, edited } = testEdits(files);
  if (!kernel.length) return { skipped: 'no kernel source' };
  if (!edited.length) return { edited };
  const reason = testChangeReason(pull.body);
  if (reason) {
    core.info(`Test change: ${reason}`);
    return { edited, reason };
  }
  const list = (xs) => xs.slice(0, 10).map((x) => `  ${x}`).join('\n') + (xs.length > 10 ? `\n  … and ${xs.length - 10} more` : '');
  core.setFailed(
    `This PR changes kernel source and also changes or deletes existing lines of tests or golden expectations. ` +
      `A fix should leave the test that judges it as it was.\nKernel source:\n${list(kernel)}\n` +
      `Tests or expectations with changed or deleted lines:\n${list(edited)}\n${TEST_CHANGE_HELP}`,
  );
  return { edited };
}

// The cases a PR adds to SLOWDOWNS_ACCEPTED, as `{ case, reason }`: an added line that is not blank or
// a comment, for a case no removed line held, or with a higher limit than the removed line had (`3x`
// to `40x` lets the case get slower, so it needs the label like a new line). A reworded reason, a
// lower limit or a moved line is not a new acceptance. The gate counts the same lines
// (`new_acceptances` in xtask/src/kernel_perf.rs). `files` are REST pull-file objects. Without a patch (GitHub leaves it out of very large
// diffs) any added line could be one, so it counts as one the maintainer must look at.
function addedSlowdowns(files) {
  const f = files.find((x) => x.filename === SLOWDOWNS_FILE);
  if (!f || f.status === 'removed') return [];
  if (typeof f.patch !== 'string') {
    return f.additions > 0 || f.status === 'added' ? [{ case: `(${SLOWDOWNS_FILE}: diff too large to show)`, reason: '' }] : [];
  }
  const entry = (l) => {
    const t = l.slice(1).trim();
    if (!t || t.startsWith('#')) return null;
    const m = t.match(/^(\S+)\s*(.*)$/);
    return { case: m[1], reason: m[2].trim() };
  };
  const lines = f.patch.split('\n').filter((l) => !l.startsWith('+++') && !l.startsWith('---'));
  // A limit as the gate reads it (`3x`, `1.5×`); NaN when there is none, which no removed line covers.
  const factor = (reason) => {
    const m = /^(\d+(?:\.\d+)?)[xX×](?:\s|$)/.exec(reason);
    return m ? Number(m[1]) : NaN;
  };
  const removed = new Map(lines.filter((l) => l.startsWith('-')).map(entry).filter(Boolean).map((e) => [e.case, factor(e.reason)]));
  // Not new: a removed line held this case with a limit at least as high (NaN compares false).
  const held = (e) => removed.has(e.case) && removed.get(e.case) >= factor(e.reason);
  const seen = new Set();
  return lines
    .filter((l) => l.startsWith('+'))
    .map(entry)
    .filter((e) => e && !held(e) && !seen.has(e.case) && seen.add(e.case));
}

const SLOWDOWN_HELP =
  `A maintainer decides whether main takes a dramatic slowdown or a worse output: they add the ` +
  `\`${SLOWDOWN_LABEL}\` label when the reason is worth the price, and this check passes. If it is not ` +
  'meant, find the cause instead: `cargo xtask perf` shows it on your machine, and the speed and quality ' +
  'gate\'s message names where the time or the calls went (tests/kernel-cases/README.md, "The speed and quality gate"). ' +
  'This check stops blocking your pull request as soon as a maintainer adds the label, or as soon as you push a fix ' +
  'that no longer slows the case down and remove the line again: nobody has to unblock it by hand.';

async function checkSlowdown({ github, context, core }) {
  const pull = context.payload.pull_request;
  if (isBot(pull.user)) return { skipped: 'bot' };
  const files = await changedFiles({ github, context });
  const added = addedSlowdowns(files);
  if (!added.length) return { added };
  const list = added.map((e) => `  ${e.case}${e.reason ? ` — ${e.reason}` : ''}`).join('\n');
  if (hasLabel(pull, SLOWDOWN_LABEL)) {
    core.info(`Slowdowns accepted by a maintainer (${SLOWDOWN_LABEL}):\n${list}`);
    return { added, accepted: true };
  }
  core.setFailed(
    `This PR accepts a dramatic slowdown or a worse output for ${added.length === 1 ? 'a case' : `${added.length} cases`} ` +
      `(${SLOWDOWNS_FILE}):\n${list}\n${SLOWDOWN_HELP}`,
  );
  return { added, accepted: false };
}

// The `slowdown-accepted` label holds only while the PR adds a line to SLOWDOWNS_ACCEPTED: once it
// adds none (the author fixed the slowdown instead), it is taken off, so a line a later push adds
// needs a maintainer's label again. Never added here: that is a maintainer's decision. Removing needs
// write access, which a fork PR's token never has, so it is best effort, as syncDefaultLabel is.
async function syncSlowdownLabel({ github, context, core }) {
  const pull = context.payload.pull_request;
  if (!hasLabel(pull, SLOWDOWN_LABEL)) return { kept: false };
  const files = await changedFiles({ github, context });
  if (addedSlowdowns(files).length) return { kept: true };
  try {
    await github.rest.issues.removeLabel({ ...context.repo, issue_number: pull.number, name: SLOWDOWN_LABEL });
    core.info(`This PR accepts no slowdown any more: the ${SLOWDOWN_LABEL} label is taken off.`);
    return { removed: true };
  } catch (e) {
    if (e.status !== 403) throw e;
    core.notice(
      `This PR accepts no slowdown any more, but the ${SLOWDOWN_LABEL} label could not be taken off (read-only token): ` +
        'a maintainer can remove it, so that it does not stand for a line a later push adds.',
    );
    return { removed: false };
  }
}

async function checkDefaults({ github, context, core }) {
  const pull = context.payload.pull_request;
  if (isBot(pull.user)) return { skipped: 'bot' };
  if (!(Date.parse(pull.created_at) >= DEFAULTS_ENFORCED_FROM)) {
    core.notice('The "Changes a default:" line is only enforced on pull requests opened on or after 2026-10-25; this one predates it. Please add the line when you next push.');
    return { skipped: 'opened before enforcement' };
  }
  const files = (await changedFiles({ github, context })).map((f) => f.filename);
  if (isDocsOnly(files)) return { skipped: 'docs only' };
  const result = parseDefaults(pull.body, { ownerApproved: hasLabel(pull, OWNER_APPROVED_LABEL) });
  if (result.status === 'missing') {
    core.setFailed(`The description has no "Changes a default:" line. ${DEFAULTS_HELP}`);
  } else if (result.status === 'malformed') {
    core.setFailed(`Could not read "Changes a default: ${result.detail}". ${DEFAULTS_HELP}`);
  } else if (result.approvedByOwner && !hasLabel(pull, OWNER_APPROVED_LABEL)) {
    core.setFailed(`approved by the owner needs the ${OWNER_APPROVED_LABEL} label. ${DEFAULTS_HELP}`);
  }
  return result;
}

// Separate job (it needs write access, which fork PRs don't get): best effort.
async function syncDefaultLabel({ github, context, core }) {
  const pull = context.payload.pull_request;
  const { status } = parseDefaults(pull.body, { ownerApproved: hasLabel(pull, OWNER_APPROVED_LABEL) });
  const has = hasLabel(pull, DEFAULT_LABEL);
  const args = { ...context.repo, issue_number: pull.number };
  try {
    if (status === 'yes' && !has) {
      await github.rest.issues.addLabels({ ...args, labels: [DEFAULT_LABEL] });
    } else if (status !== 'yes' && has) {
      await github.rest.issues.removeLabel({ ...args, name: DEFAULT_LABEL });
    }
  } catch (e) {
    // A fork PR's token is read-only: say so instead of failing the check.
    if (e.status !== 403) throw e;
    core.notice(`Could not ${status === 'yes' ? 'add' : 'remove'} the ${DEFAULT_LABEL} label (read-only token); a maintainer sets it.`);
  }
  core.info(`Defaults line: ${status}`);
}

module.exports = {
  LIMIT_WAIT, rateLimitWait, withRateLimit, changedFiles, pullsMentioning,
  DEFAULTS_ENFORCED_FROM,  SKIP_LABEL, DEFAULT_LABEL, stripNoise, parseClosing, parseDefaults, isBot, isDocsOnly,
  findDuplicates, checkDuplicate, checkDefaults, syncDefaultLabel,
  PICTURE_ENFORCED_FROM, hasPicture, needsPicture, checkPicture,
  isTestFile, isKernelSource, testChangeReason, changedTestLines, testEdits, checkTestChange,
  SLOWDOWN_LABEL, SLOWDOWNS_FILE, addedSlowdowns, checkSlowdown, syncSlowdownLabel,
};
