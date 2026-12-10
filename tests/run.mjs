// The test runner: every test has a stable ID, declares its prerequisites and its inputs, and
// keeps its result in artifacts/journal.json until one of its inputs changes.
//   node tests/run.mjs [--list] [--only <prefix>]… [--from <id|n>] [--to <id|n>] [--force] [--repeat <n>]
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, writeFileSync, renameSync, rmSync, statSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { run, compose, upBase, upApps, waitFor, session, buildImage, buildImages, images, imageTag, identityEnvironment, browserEnvironment, failure, runId, probeLabels, removeProbes, stopStatus } from './stack.mjs'
import { failureCause } from './cause.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const journalFile = path.join(root, 'artifacts', 'journal.json')
const args = process.argv.slice(2)
const option = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined }
const flag = (name) => args.includes(name)

const RUST = ['Cargo.toml', 'Cargo.lock', 'Dockerfile', '.dockerignore', 'crates/', 'vendor/']
const STACK = [...RUST, 'docker-compose.yml', 'compose/', 'tests/compose.yml', 'tests/stack.mjs', 'tests/authentik/']

function files () {
  const listed = spawnSync('git', ['ls-files', '-co', '--exclude-standard'], { cwd: root, encoding: 'utf8' })
  if (listed.status !== 0) throw new Error(`git ls-files failed: ${listed.error?.message ?? listed.stderr}`)
  return listed.stdout.split('\n').filter((f) => f && existsSync(path.join(root, f))).sort()
}

const covers = (inputs) => (file) => inputs.some((i) => (i.endsWith('/') ? file.startsWith(i) : file === i))

/** The source of each listed test, read from the files as they are now, and the stamp of every input file. */
function snapshot (list) {
  const all = files()
  const read = new Map()
  const content = (file) => {
    if (!read.has(file)) {
      try {
        const { mtimeMs, size } = statSync(path.join(root, file))
        read.set(file, { data: readFileSync(path.join(root, file)), stamp: `${mtimeMs}:${size}` })
      } catch (e) {
        if (e.code !== 'ENOENT') throw e
        read.set(file, null)
      }
    }
    return read.get(file)
  }
  const sources = new Map()
  for (const c of list) {
    const hash = createHash('sha256')
    for (const file of all.filter(covers(c.inputs))) {
      const entry = content(file)
      if (entry) hash.update(file).update('\0').update(entry.data).update('\0')
    }
    sources.set(c.id, hash.digest('hex').slice(0, 16))
  }
  const stamps = new Map([...read].map(([file, e]) => [file, e ? `${e.stamp}:${createHash('sha256').update(e.data).digest('hex')}` : 'absent']))
  return { sources, stamps }
}

function readJournal () {
  return existsSync(journalFile) ? JSON.parse(readFileSync(journalFile, 'utf8')) : { results: {} }
}

function writeJournal (journal) {
  mkdirSync(path.dirname(journalFile), { recursive: true })
  const temporary = `${journalFile}.${runId}.tmp`
  writeFileSync(temporary, JSON.stringify(journal, null, 2))
  renameSync(temporary, journalFile)
}

const ok = async (command, commandArgs, options) => (await run(command, commandArgs, options)).code === 0

async function composeContract () {
  const profiles = ['--profile', 'store', '--profile', 'contract', '--profile', 'oidc', '--profile', 'negative']
  const test = await run('docker', ['compose', '-f', 'tests/compose.yml', ...profiles, 'config', '--format', 'json'], { quiet: true, env: identityEnvironment('contract') })
  if (test.code !== 0) throw new Error(`the compose file of the test stack is invalid: ${failure(test)}`)
  const model = JSON.parse(test.output)
  const own = new Set(Object.keys(images).map(imageTag))
  for (const [name, service] of Object.entries(model.services)) {
    // every image the tests build is a tag of this checkout, never the published image
    if (/meiertobler/.test(service.image) && !own.has(service.image)) throw new Error(`service ${name} runs ${service.image}, which is no image of this checkout`)
    if (service.labels?.['meiertobler-ui.run'] !== 'contract' || service.labels?.['meiertobler-ui.owner'] !== identityEnvironment('contract').TEST_OWNER) throw new Error(`service ${name} carries no owner labels`)
  }
  for (const [name, volume] of Object.entries(model.volumes ?? {})) {
    if (volume.labels?.['meiertobler-ui.run'] !== 'contract') throw new Error(`volume ${name} carries no owner labels`)
  }
  if (model.networks?.default?.labels?.['meiertobler-ui.run'] !== 'contract') throw new Error('the default network carries no owner labels')
  const used = new Set(Object.values(model.services).map((s) => s.image))
  for (const tag of own) if (!used.has(tag)) throw new Error(`no service of the test stack runs ${tag}`)
  const config = await run('docker', ['compose', 'config'], { quiet: true, env: { PORT: '', BIND_ADDRESS: '' } })
  if (config.code !== 0) throw new Error(`the delivered compose file is invalid: ${failure(config)}`)
  // the host port of the delivered compose file: 8467 by default, onto 8080 in the container
  if (!/target: 8080\s+published: "?8467"?/.test(config.output)) throw new Error(`the default host port is not 8467:\n${config.output}`)
  const sample = await run(process.execPath, ['--test', 'tests/sample-compose.test.mjs'], { quiet: true })
  if (sample.code !== 0) throw new Error(sample.output)
  return true
}

async function imageContract (state) {
  const image = imageTag('app')
  const inspect = await run('docker', ['image', 'inspect', image, '--format', '{{.Config.User}}|{{json .Config.Entrypoint}}|{{.Size}}'], { quiet: true })
  if (inspect.code !== 0) throw new Error(`image ${image} missing: ${failure(inspect)}`)
  const [user, entrypoint, size] = inspect.output.trim().split('|')
  console.log(`image user=${user} entrypoint=${entrypoint} size=${(Number(size) / 1024 / 1024).toFixed(1)}MB`)
  if (!user || user === 'root' || user === '0') throw new Error('the image runs as root')
  if (entrypoint !== '["/usr/bin/meiertobler-ui"]') throw new Error(`unexpected entrypoint ${entrypoint}`)
  // docker answers 127 when the command is missing in the image; 125 and 126 are failures of docker or of the start
  const shell = await run('docker', ['run', '--rm', ...probeLabels(), '--entrypoint', '/bin/sh', image, '-c', 'true'], { quiet: true })
  const left = await removeProbes()
  if (left.length) throw new Error(`${left.join('; ')}; the shell probe ended with ${failure(shell)}`)
  if (shell.spawnError) throw new Error(`the shell probe did not run: ${shell.spawnError}`)
  if (shell.code === 0) throw new Error('the image contains a shell')
  if (shell.code !== 127 || !shell.output.includes('/bin/sh')) throw new Error(`the shell probe ended with ${failure(shell)}, which does not show that /bin/sh is missing`)
  const start = await compose(state, ['--profile', 'contract', 'up', '-d', '--no-deps', 'app-nopin'], { quiet: true })
  if (start.code !== 0) throw new Error(`the app does not start without a certificate setting: ${failure(start)}`)
  const address = `http://127.0.0.1:${state.ports.nopin}`
  await waitFor('app-nopin', async () => (await fetch(`${address}/healthz`)).ok, 60)
  const page = await fetch(`${address}/`)
  if (!page.ok || !(await page.text()).includes('<html')) throw new Error(`the login page is not served on 8080: status ${page.status}`)
  const login = await fetch(`${address}/api/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: state.username, password: state.password })
  })
  if (login.status !== 200) throw new Error(`the login against the SmartGuard with an untrusted certificate answers ${login.status}`)
  const logs = await compose(state, ['--profile', 'contract', 'logs', '--no-color', 'app-nopin'], { quiet: true })
  if (logs.code !== 0) throw new Error(`reading the start log of app-nopin failed: ${failure(logs)}`)
  if (!logs.output.includes('is not checked') || !logs.output.includes('SMARTGUARD_CERT_SHA256')) {
    throw new Error(`the start log does not say that the certificate is not checked: ${logs.output}`)
  }
  return { evidence: `size ${size}` }
}

async function storeTests (variant, state) {
  const result = await compose(state, ['--profile', 'store', 'run', '--rm', `store-tests-${variant}`], { quiet: true })
  console.log(result.output.split('\n').filter((l) => /^test |test result/.test(l)).join('\n'))
  const summary = result.output.match(/test result: ok\. (\d+) passed; 0 failed/)
  if (result.code !== 0 || !summary || Number(summary[1]) === 0) throw new Error(`store tests against ${variant} failed: ${result.spawnError ?? failureCause(result)}\n${result.output.slice(-3000)}`)
  return { evidence: summary[0] }
}

const browserId = (project, file, title) => `e2e:${project}:${file}:${title}`

/** Calls `visit(spec, test, titles)` for every test of a Playwright JSON report; titles are the describe blocks and the test. */
function eachTest (report, visit) {
  const walk = (suites, chain) => {
    for (const suite of suites ?? []) {
      // Anonymous describe blocks set options without adding a title to Playwright's test path.
      const titles = chain === null ? [] : suite.title === '' ? chain : [...chain, suite.title]
      for (const spec of suite.specs ?? []) for (const test of spec.tests ?? []) visit(spec, test, [...titles, spec.title])
      walk(suite.suites, titles)
    }
  }
  walk(report.suites, null)
}

function browserCases () {
  const listed = spawnSync('npx', ['playwright', 'test', '--list', '--reporter=json'], { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
  if (listed.status !== 0) throw new Error(`playwright --list failed: ${listed.error?.message ?? listed.stderr}`)
  const cases = []
  eachTest(JSON.parse(listed.stdout), (spec, test, titles) => {
    cases.push({ id: browserId(test.projectName, spec.file, spec.title), title: spec.title, titles, file: spec.file, project: test.projectName, requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs', 'tests/e2e/', 'playwright.config.ts', 'package-lock.json'], browser: true })
  })
  if (!cases.length) throw new Error('the browser inventory is empty')
  return cases
}

/** The line of Playwright's --test-list that names exactly this test in its project. */
const testListLine = (c) => [`[${c.project}]`, c.file, ...c.titles].join(' › ')

/** Fails before anything runs when a line of the test list would select another test as well. */
function checkSelection (browsers, inventory) {
  for (const c of browsers) {
    const parts = [c.project, c.file, ...c.titles]
    if (parts.some((p) => p.includes('›') || p !== p.trim() || !p)) throw new Error(`${c.id} cannot be named exactly in a Playwright test list`)
    // the rule of Playwright's --test-list: the project, the file, and the titles as a prefix
    const selected = inventory.filter((t) => t.project === c.project && t.file === c.file && c.titles.every((title, i) => t.titles[i] === title))
    if (selected.length !== 1) throw new Error(`${c.id} selects ${selected.length} browser tests: ${selected.map((t) => t.id).join(', ')}`)
  }
}

/** One Playwright call over exactly the given tests; returns each test's outcome and what failed in the call itself. */
async function browserRun (runnable) {
  const report = path.join(root, 'artifacts', `playwright-${runId}.json`)
  const list = path.join(root, 'artifacts', `playwright-${runId}.list`)
  mkdirSync(path.dirname(report), { recursive: true })
  rmSync(report, { force: true })
  writeFileSync(list, `${runnable.map(testListLine).join('\n')}\n`)
  const repeat = Number(option('--repeat') ?? 1)
  try {
    // --repeat <n> runs every selected browser test n times in this one run; one failed repetition fails the test
    const result = await run('npx', ['playwright', 'test', '--reporter=list,json', '--test-list', list, ...(option('--repeat') ? ['--repeat-each', option('--repeat')] : [])],
      { env: { PLAYWRIGHT_JSON_OUTPUT_FILE: report, ...browserEnvironment() } })
    const problems = []
    if (result.spawnError) problems.push(result.spawnError)
    else if (result.code !== 0) problems.push(`playwright exited with ${result.code}`)
    let parsed = null
    if (!existsSync(report)) problems.push('playwright wrote no report')
    else {
      try {
        parsed = JSON.parse(readFileSync(report, 'utf8'))
      } catch (e) {
        problems.push(`the Playwright report is unreadable: ${e.message}`)
      }
    }
    for (const e of parsed?.errors ?? []) problems.push(`playwright: ${String(e.message ?? e.value ?? '').split('\n')[0]}`)
    const tally = new Map()
    if (parsed) {
      eachTest(parsed, (spec, test) => {
        const id = browserId(test.projectName, spec.file, spec.title)
        const t = tally.get(id) ?? { passed: 0, failed: 0 }
        if (test.status === 'expected' && test.results?.at(-1)?.status === 'passed') t.passed++
        else t.failed++
        tally.set(id, t)
      })
    }
    const anyFailed = runnable.some((c) => tally.get(c.id)?.failed)
    const outcomes = new Map()
    for (const c of runnable) {
      const t = tally.get(c.id)
      // a failed call that no failed test explains approves none of its tests
      if (problems.length && !anyFailed) outcomes.set(c.id, { outcome: 'failed', error: problems.join('; ') })
      else if (!t) outcomes.set(c.id, { outcome: 'failed', error: `no result in the Playwright report${problems.length ? `; ${problems.join('; ')}` : ''}` })
      else if (t.failed) outcomes.set(c.id, { outcome: 'failed', error: `${t.failed} of ${t.failed + t.passed} runs failed` })
      else if (t.passed !== repeat) outcomes.set(c.id, { outcome: 'failed', error: `${t.passed} of ${repeat} repetitions ran` })
      else outcomes.set(c.id, { outcome: 'passed' })
    }
    return { outcomes, problems }
  } finally {
    rmSync(list, { force: true })
    rmSync(report, { force: true })
  }
}

const cases = [
  { id: 'docs', always: true, inputs: ['README.md', 'FEATURES.md', 'TESTS.md', 'ARCHITECTURE.md', 'CHANGELOG.md', 'SECURITY-WORKAROUNDS.md', 'crates/server/src/settings.rs', 'crates/server/src/operating.rs', 'crates/server/src/lib.rs', 'crates/fake/src/main.rs', 'tests/docs.mjs'], run: async () => ok('node', ['tests/docs.mjs']) },
  { id: 'runner', inputs: ['tests/cause.mjs', 'tests/cause.test.mjs', 'tests/runner.test.mjs', 'tests/runner/', 'tests/run.mjs', 'tests/stack.mjs', 'tests/compose.yml'], run: async () => ok('node', ['--test', 'tests/cause.test.mjs', 'tests/runner.test.mjs']) },
  { id: 'ci', inputs: ['tests/ci.mjs', 'tests/ci/', '.github/workflows/docker.yml'], run: async () => ok('node', ['--test', 'tests/ci/protocol.test.mjs']) },
  { id: 'ci:registry', inputs: ['tests/ci/registry.test.mjs', 'tests/ci/install-publication-tool.py', 'tests/ci/publication.mjs', 'tests/ci/pipeline.mjs'], run: async () => ok('node', ['--test', 'tests/ci/registry.test.mjs']) },
  { id: 'ci:metadata', inputs: ['tests/ci/metadata.py', 'tests/ci/metadata_test.py'], run: async () => ok('python3', ['tests/ci/metadata_test.py']) },
  { id: 'ci:audit-tool', inputs: ['audit-tool.py', 'tests/ci/audit_tool_test.py'], run: async () => ok('python3', ['tests/ci/audit_tool_test.py']) },
  { id: 'i18n', inputs: ['crates/i18n/', 'crates/frontend/', 'tests/i18n.mjs'], run: async () => ok('node', ['tests/i18n.mjs']) },
  { id: 'compose', inputs: ['docker-compose.yml', 'compose/', 'tests/sample-compose.test.mjs', 'tests/compose.yml', 'tests/run.mjs', 'tests/stack.mjs'], run: composeContract },
  { id: 'audit:npm', inputs: ['package.json', 'package-lock.json'], run: async () => ok('npm', ['audit']), always: true },
  { id: 'audit:cargo', inputs: ['Cargo.lock', 'Dockerfile', 'audit-tool.py'], run: async () => (await buildImage(['--target', 'audit', '--build-arg', `AUDIT_RUN=${Date.now()}`, '.'])).code === 0, always: true },
  { id: 'rust:unit', inputs: RUST, run: async () => (await buildImage(['--target', 'test', '.'])).code === 0 },
  { id: 'image:build', inputs: STACK, run: () => buildImages(Object.keys(images)), support: true },
  { id: 'image:contract', requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs'], run: imageContract, stack: 'base' },
  { id: 'store:postgres', requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs'], run: (state) => storeTests('postgres', state), stack: 'base' },
  { id: 'store:mariadb', requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs'], run: (state) => storeTests('mariadb', state), stack: 'base' },
  { id: 'store:mysql', requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs'], run: (state) => storeTests('mysql', state), stack: 'base' },
  ...browserCases()
]

const position = (value, fallback) => {
  if (value === undefined) return fallback
  if (/^\d+$/.test(value)) return Number(value) - 1
  const index = cases.findIndex((c) => c.id === value)
  if (index < 0) throw new Error(`unknown test ${value}`)
  return index
}
const from = position(option('--from'), 0)
const to = position(option('--to'), cases.length - 1)
// --only takes an ID prefix and may be given several times
const prefixes = args.flatMap((a, i) => (a === '--only' && args[i + 1] !== undefined ? [args[i + 1]] : []))
const exact = args.flatMap((a, i) => (a === '--exact' && args[i + 1] !== undefined ? [args[i + 1]] : []))
for (const id of exact) if (!cases.some((c) => c.id === id)) throw new Error(`unknown test ${id}`)
const selected = cases.filter((c, i) => i >= from && i <= to && (!prefixes.length || prefixes.some((p) => c.id.startsWith(p))) && (!exact.length || exact.includes(c.id)))
if (!selected.length) throw new Error('the selection is empty')
const byId = new Map(cases.map((c) => [c.id, c]))
const requirementsOf = (c) => (c.requires ?? []).map((id) => byId.get(id))

// the journal and the stack belong to the one call that holds the lock; --list only reads
const { cleanup } = flag('--list') || flag('--inventory-json') ? { cleanup: async () => [] } : session('tests')
const start = snapshot(cases)
for (const c of cases) c.source = start.sources.get(c.id)
const journal = readJournal()
const passed = (c) => !flag('--force') && !c.always && journal.results[c.id]?.outcome === 'passed' && journal.results[c.id]?.source === c.source

if (flag('--inventory-json') || flag('--list')) {
  const output = flag('--inventory-json')
    ? JSON.stringify(cases.map(({ id, source, browser, project, requires }) => ({ id, source, browser: Boolean(browser), project, requires: requires ?? [] })))
    : cases.map((c, i) => `${String(i + 1).padStart(3)} ${passed(c) ? 'passed ' : 'pending'} ${c.id}${c.requires ? `  (needs ${c.requires.join(', ')})` : ''}`).join('\n')
  await new Promise(resolve => process.stdout.write(output + '\n', resolve))
  process.exit(0)
}

/** Reads the inputs of the tests again, so a result is recorded on the source the test ran on. */
const refresh = (list) => {
  const now = snapshot(list)
  for (const c of list) c.source = now.sources.get(c.id)
  return now
}

const record = (c, outcome, extra = {}) => {
  // a test the signal ended has no result of its own
  if (stopStatus() && outcome !== 'passed') outcome = 'interrupted'
  journal.results[c.id] = { outcome, source: c.source, at: new Date().toISOString(), ...extra }
  writeJournal(journal)
}

/** Records the result; a pass whose own input files changed while it ran, even back to the same bytes, measured nothing and runs again. */
const settle = (c, outcome, extra, before, after) => {
  const own = covers(c.inputs)
  const moved = [...new Set([...before.stamps.keys(), ...after.stamps.keys()])].filter((f) => own(f) && before.stamps.get(f) !== after.stamps.get(f)).sort()
  if (moved.length && outcome === 'passed') record(c, 'invalidated', { ...extra, error: `its inputs changed while it ran: ${moved.join(', ')}` })
  else record(c, outcome, extra)
}

const callErrors = []
try {
  const todo = selected.filter((c) => !passed(c))
  const needed = new Set(todo.flatMap((c) => c.requires ?? []))
  for (const id of needed) {
    const support = byId.get(id)
    if (support && !todo.includes(support) && !passed(support)) todo.unshift(support)
  }
  // a support step that passed on its inputs is still needed when its product is gone
  if (needed.has('image:build')) {
    const image = await run('docker', ['image', 'inspect', ...Object.keys(images).map(imageTag)], { quiet: true })
    const build = byId.get('image:build')
    if (image.code !== 0 && !todo.includes(build)) todo.unshift(build)
  }
  const browsers = todo.filter((c) => c.browser)
  checkSelection(browsers, cases.filter((c) => c.browser))
  const identity = browsers.some((c) => c.file === 'oidc.spec.ts')

  const blockedBy = (c) => requirementsOf(c).find((r) => journal.results[r.id]?.outcome !== 'passed' || journal.results[r.id]?.source !== r.source)?.id
  let base = null
  let setupError = null
  const stack = async () => {
    if (setupError) throw setupError
    if (!base) {
      try {
        base = await upBase({ identity })
      } catch (e) {
        setupError = e
        throw e
      }
    }
    return base
  }

  for (const c of todo.filter((c) => !c.browser)) {
    const before = refresh([c, ...requirementsOf(c)])
    const blocker = blockedBy(c)
    if (blocker) { record(c, 'blocked', { by: blocker }); continue }
    console.log(`\n=== ${c.id}`)
    record(c, 'running')
    const started = Date.now()
    try {
      const result = await c.run(c.stack ? await stack() : null)
      const outcome = result === false ? 'failed' : 'passed'
      settle(c, outcome, { seconds: (Date.now() - started) / 1000, ...(typeof result === 'object' ? result : {}) }, before, snapshot([c]))
    } catch (e) {
      console.error(e.message)
      record(c, 'failed', { seconds: (Date.now() - started) / 1000, error: e.message.slice(0, 2000) })
    }
  }

  const before = refresh([...browsers, byId.get('image:build')])
  const runnable = browsers.filter((c) => {
    const blocker = blockedBy(c)
    if (blocker) record(c, 'blocked', { by: blocker })
    return !blocker
  })
  if (runnable.length) {
    const started = Date.now()
    let outcomes = new Map()
    let setup = null
    try {
      await upApps(await stack(), { identity })
      const call = await browserRun(runnable)
      outcomes = call.outcomes
      callErrors.push(...call.problems)
    } catch (e) {
      setup = e.message
      console.error(setup)
    }
    const after = snapshot(runnable)
    for (const c of runnable) {
      const result = outcomes.get(c.id) ?? { outcome: 'failed', error: setup ?? 'no result' }
      settle(c, result.outcome, { seconds: (Date.now() - started) / 1000 / runnable.length, ...(result.error ? { error: result.error.slice(0, 2000) } : {}) }, before, after)
    }
  }
} catch (e) {
  console.error(e.message)
  callErrors.push(e.message)
} finally {
  callErrors.push(...await cleanup())
}

const final = snapshot(cases)
const effective = covers([...new Set([...selected, ...selected.flatMap(requirementsOf)].flatMap((c) => c.inputs))])
const changed = [...new Set([...start.stamps.keys(), ...final.stamps.keys()])].filter((f) => effective(f) && start.stamps.get(f) !== final.stamps.get(f)).sort()
const count = { passed: 0, failed: 0, blocked: 0, pending: 0 }
for (const c of selected) {
  const r = journal.results[c.id]
  const outcome = r?.source === final.sources.get(c.id) ? r.outcome : 'pending'
  count[outcome in count ? outcome : 'pending']++
  if (outcome !== 'passed') console.log(`${outcome.padEnd(8)} ${c.id}${r?.error ? `: ${r.error.split('\n')[0]}` : ''}`)
}
if (changed.length) console.log(`\nthe inputs changed during this call, so it approves nothing: ${changed.join(', ')}`)
for (const e of callErrors) console.log(`error    ${e.split('\n')[0]}`)
console.log(`\n${selected.length} tests: ${count.passed} passed, ${count.failed} failed, ${count.blocked} blocked, ${count.pending} pending`)
process.exit(stopStatus() ?? (count.passed === selected.length && !changed.length && !callErrors.length ? 0 : 1))
