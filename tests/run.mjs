// The test runner: every test has a stable ID, declares its prerequisites and its inputs, and
// keeps its result in artifacts/journal.json until one of its inputs changes.
//   node tests/run.mjs [--list] [--only <prefix>]… [--from <id|n>] [--to <id|n>] [--force]
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, writeFileSync, renameSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { run, compose, upBase, upApps, down, stackState } from './stack.mjs'
import { failureCause } from './cause.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const journalFile = path.join(root, 'artifacts', 'journal.json')
const args = process.argv.slice(2)
const option = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined }
const flag = (name) => args.includes(name)

const RUST = ['Cargo.toml', 'Cargo.lock', 'Dockerfile', '.dockerignore', 'crates/', 'vendor/']
const STACK = [...RUST, 'docker-compose.yml', 'tests/compose.yml', 'tests/stack.mjs', 'tests/authentik/']

function files () {
  const listed = spawnSync('git', ['ls-files', '-co', '--exclude-standard'], { cwd: root, encoding: 'utf8' })
  if (listed.status !== 0) throw new Error(`git ls-files failed: ${listed.stderr}`)
  return listed.stdout.split('\n').filter((f) => f && existsSync(path.join(root, f))).sort()
}

const all = files()
function inputHash (inputs) {
  const hash = createHash('sha256')
  for (const file of all.filter((f) => inputs.some((i) => (i.endsWith('/') ? f.startsWith(i) : f === i)))) {
    hash.update(file).update('\0').update(readFileSync(path.join(root, file))).update('\0')
  }
  return hash.digest('hex').slice(0, 16)
}

function readJournal () {
  return existsSync(journalFile) ? JSON.parse(readFileSync(journalFile, 'utf8')) : { results: {} }
}

function writeJournal (journal) {
  mkdirSync(path.dirname(journalFile), { recursive: true })
  writeFileSync(`${journalFile}.tmp`, JSON.stringify(journal, null, 2))
  renameSync(`${journalFile}.tmp`, journalFile)
}

const ok = async (command, commandArgs, options) => (await run(command, commandArgs, options)).code === 0

async function imageContract () {
  const inspect = await run('docker', ['image', 'inspect', 'mwaeckerlin/meiertobler-ui', '--format', '{{.Config.User}}|{{json .Config.Entrypoint}}|{{.Size}}'], { quiet: true })
  if (inspect.code !== 0) throw new Error(`image missing: ${inspect.output}`)
  const [user, entrypoint, size] = inspect.output.trim().split('|')
  console.log(`image user=${user} entrypoint=${entrypoint} size=${(Number(size) / 1024 / 1024).toFixed(1)}MB`)
  if (!user || user === 'root' || user === '0') throw new Error('the image runs as root')
  if (entrypoint !== '["/usr/bin/meiertobler-ui"]') throw new Error(`unexpected entrypoint ${entrypoint}`)
  const shell = await run('docker', ['run', '--rm', '--entrypoint', '/bin/sh', 'mwaeckerlin/meiertobler-ui', '-c', 'true'], { quiet: true })
  if (shell.code === 0) throw new Error('the image contains a shell')
  const state = stackState()
  if (!state) throw new Error('the stack is not up')
  const start = await compose(state, ['--profile', 'contract', 'run', '--rm', '--no-deps', 'app-notrust'], { quiet: true })
  if (start.code === 0) throw new Error('the app started without any certificate trust')
  if (!start.output.includes('SMARTGUARD_CA_FILE') || !start.output.includes('SMARTGUARD_CERT_SHA256')) {
    throw new Error(`the start message does not name both trust settings: ${start.output}`)
  }
  return { evidence: `size ${size}` }
}

async function storeTests (variant) {
  const state = stackState()
  const result = await compose(state, ['--profile', 'store', 'run', '--rm', `store-tests-${variant}`], { quiet: true })
  console.log(result.output.split('\n').filter((l) => /^test |test result/.test(l)).join('\n'))
  const summary = result.output.match(/test result: ok\. (\d+) passed; 0 failed/)
  if (result.code !== 0 || !summary || Number(summary[1]) === 0) throw new Error(`store tests against ${variant} failed: ${failureCause(result)}\n${result.output.slice(-3000)}`)
  return { evidence: summary[0] }
}

function browserCases () {
  const listed = spawnSync('npx', ['playwright', 'test', '--list', '--reporter=json'], { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
  if (listed.status !== 0) throw new Error(`playwright --list failed: ${listed.stderr}`)
  const report = JSON.parse(listed.stdout)
  const cases = []
  const visit = (suites) => {
    for (const suite of suites ?? []) {
      for (const spec of suite.specs ?? []) {
        for (const test of spec.tests ?? []) {
          cases.push({ id: `e2e:${test.projectName}:${spec.file}:${spec.title}`, title: spec.title, project: test.projectName, requires: ['image:build'], inputs: [...STACK, 'tests/e2e/', 'playwright.config.ts', 'package-lock.json'], browser: true })
        }
      }
      visit(suite.suites)
    }
  }
  visit(report.suites)
  if (!cases.length) throw new Error('the browser inventory is empty')
  return cases
}

const cases = [
  { id: 'docs', always: true, inputs: ['README.md', 'FEATURES.md', 'TESTS.md', 'ARCHITECTURE.md', 'CHANGELOG.md', 'SECURITY-WORKAROUNDS.md', 'crates/server/src/settings.rs', 'crates/server/src/operating.rs', 'crates/server/src/lib.rs', 'crates/fake/src/main.rs', 'tests/docs.mjs'], run: async () => ok('node', ['tests/docs.mjs']) },
  { id: 'runner', inputs: ['tests/cause.mjs', 'tests/cause.test.mjs'], run: async () => ok('node', ['--test', 'tests/cause.test.mjs']) },
  { id: 'i18n', inputs: ['crates/i18n/', 'crates/frontend/', 'tests/i18n.mjs'], run: async () => ok('node', ['tests/i18n.mjs']) },
  { id: 'compose', inputs: ['docker-compose.yml', 'tests/compose.yml'], run: async () => (await ok('docker', ['compose', 'config', '--quiet'])) && ok('docker', ['compose', '-f', 'tests/compose.yml', 'config', '--quiet']) },
  { id: 'audit:npm', inputs: ['package.json', 'package-lock.json'], run: async () => ok('npm', ['audit']), always: true },
  { id: 'audit:cargo', inputs: ['Cargo.lock', 'Dockerfile'], run: async () => ok('docker', ['build', '--target', 'audit', '--build-arg', `AUDIT_RUN=${Date.now()}`, '.']), always: true },
  { id: 'rust:unit', inputs: RUST, run: async () => ok('docker', ['build', '--target', 'test', '.']) },
  { id: 'image:build', inputs: STACK, run: async () => (await ok('docker', ['compose', 'build'])) && ok('docker', ['compose', '-f', 'tests/compose.yml', '--profile', 'store', '--profile', 'oidc', 'build', 'fake', 'store-tests-postgres', 'authentik']), support: true },
  { id: 'image:contract', requires: ['image:build'], inputs: [...STACK, 'tests/run.mjs'], run: imageContract, stack: 'base' },
  { id: 'store:postgres', requires: ['image:build'], inputs: STACK, run: () => storeTests('postgres'), stack: 'base' },
  { id: 'store:mariadb', requires: ['image:build'], inputs: STACK, run: () => storeTests('mariadb'), stack: 'base' },
  { id: 'store:mysql', requires: ['image:build'], inputs: STACK, run: () => storeTests('mysql'), stack: 'base' },
  ...browserCases()
]

for (const c of cases) c.source = inputHash(c.inputs)
const journal = readJournal()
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
const selected = cases.filter((c, i) => i >= from && i <= to && (!prefixes.length || prefixes.some((p) => c.id.startsWith(p))))
if (!selected.length) throw new Error('the selection is empty')
const passed = (c) => !flag('--force') && !c.always && journal.results[c.id]?.outcome === 'passed' && journal.results[c.id]?.source === c.source

if (flag('--list')) {
  cases.forEach((c, i) => console.log(`${String(i + 1).padStart(3)} ${passed(c) ? 'passed ' : 'pending'} ${c.id}${c.requires ? `  (needs ${c.requires.join(', ')})` : ''}`))
  process.exit(0)
}

const record = (c, outcome, extra = {}) => {
  journal.results[c.id] = { outcome, source: c.source, at: new Date().toISOString(), ...extra }
  writeJournal(journal)
}

const todo = selected.filter((c) => !passed(c))
const needed = new Set(todo.flatMap((c) => c.requires ?? []))
for (const id of needed) {
  const support = cases.find((c) => c.id === id)
  if (support && !todo.includes(support) && !passed(support)) todo.unshift(support)
}
// a support step that passed on its inputs is still needed when its product is gone
if (needed.has('image:build')) {
  const image = await run('docker', ['image', 'inspect', 'meiertobler-ui-fake:test', 'meiertobler-ui-store-tests:test', 'meiertobler-ui-authentik:test', 'mwaeckerlin/meiertobler-ui'], { quiet: true })
  const build = cases.find((c) => c.id === 'image:build')
  if (image.code !== 0 && !todo.includes(build)) todo.unshift(build)
}

const blockedBy = (c) => (c.requires ?? []).find((r) => journal.results[r]?.outcome !== 'passed' || journal.results[r]?.source !== cases.find((x) => x.id === r).source)
let base = null
try {
  for (const c of todo.filter((c) => !c.browser)) {
    const blocker = blockedBy(c)
    if (blocker) { record(c, 'blocked', { by: blocker }); continue }
    if (c.stack && !base) base = await upBase()
    console.log(`\n=== ${c.id}`)
    record(c, 'running')
    const started = Date.now()
    try {
      const result = await c.run()
      const outcome = result === false ? 'failed' : 'passed'
      record(c, outcome, { seconds: (Date.now() - started) / 1000, ...(typeof result === 'object' ? result : {}) })
    } catch (e) {
      console.error(e.message)
      record(c, 'failed', { seconds: (Date.now() - started) / 1000, error: e.message.slice(0, 2000) })
    }
  }
  const browsers = todo.filter((c) => c.browser)
  const runnable = browsers.filter((c) => {
    const blocker = blockedBy(c)
    if (blocker) record(c, 'blocked', { by: blocker })
    return !blocker
  })
  if (runnable.length) {
    if (!base) base = await upBase()
    await upApps(base)
    const output = path.join(root, 'artifacts', 'playwright.json')
    const titles = [...new Set(runnable.map((c) => c.title))]
    const grep = runnable.length === browsers.length && browsers.length === cases.filter((c) => c.browser).length
      ? []
      : ['--grep', titles.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')]
    const started = Date.now()
    // --repeat <n> runs every selected browser test n times in this one run; one failed repetition fails the test
    const repeat = option('--repeat') ? ['--repeat-each', option('--repeat')] : []
    await run('npx', ['playwright', 'test', '--reporter=list,json', ...repeat, ...grep], { env: { PLAYWRIGHT_JSON_OUTPUT_FILE: output } })
    const report = existsSync(output) ? JSON.parse(readFileSync(output, 'utf8')) : { suites: [] }
    const outcomes = new Map()
    const visit = (suites) => {
      for (const suite of suites ?? []) {
        for (const spec of suite.specs ?? []) {
          for (const test of spec.tests ?? []) {
            const result = test.results?.at(-1)
            const id = `e2e:${test.projectName}:${spec.file}:${spec.title}`
            outcomes.set(id, outcomes.get(id) !== 'failed' && test.status === 'expected' && result?.status === 'passed' ? 'passed' : 'failed')
          }
        }
        visit(suite.suites)
      }
    }
    visit(report.suites)
    for (const c of runnable) record(c, outcomes.get(c.id) ?? 'failed', { seconds: (Date.now() - started) / 1000 / runnable.length })
  }
} finally {
  if (base) await down()
}

const count = { passed: 0, failed: 0, blocked: 0, pending: 0 }
for (const c of selected) {
  const r = journal.results[c.id]
  const outcome = r?.source === c.source ? r.outcome : 'pending'
  count[outcome in count ? outcome : 'pending']++
  if (outcome !== 'passed') console.log(`${outcome.padEnd(8)} ${c.id}${r?.error ? `: ${r.error.split('\n')[0]}` : ''}`)
}
console.log(`\n${selected.length} tests: ${count.passed} passed, ${count.failed} failed, ${count.blocked} blocked, ${count.pending} pending`)
process.exit(count.passed === selected.length ? 0 : 1)
