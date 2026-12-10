// The runner in a throwaway checkout below build/runner-tests whose PATH holds only node, git and the counterparts of tests/runner.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { appendFileSync, chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createHash, randomBytes } from 'node:crypto'
import { hostname } from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const project = path.dirname(here)
const fakes = path.join(here, 'runner')
const workspace = path.join(project, 'build', 'runner-tests')

const INVENTORY = [
  { project: 'chromium', file: 'login.spec.ts', title: 'signs in' },
  { project: 'firefox', file: 'login.spec.ts', title: 'signs in' },
  { project: 'chromium', file: 'pages.spec.ts', title: 'signs in' },
  { project: 'firefox', file: 'pages.spec.ts', title: 'signs in' },
  { project: 'chromium', file: 'login.spec.ts', title: 'signs in twice' },
  { project: 'firefox', file: 'login.spec.ts', title: 'signs in twice' }
]
const e2e = (t) => `e2e:${t.project}:${t.file}:${t.title}`

function which (name) {
  for (const dir of (process.env.PATH ?? '').split(path.delimiter)) {
    if (dir && existsSync(path.join(dir, name))) return path.join(dir, name)
  }
  throw new Error(`${name} is not on the PATH`)
}

const STUB_TEST = "import { test } from 'node:test'\ntest('stub', () => {})\n"
// runs after the case `runner` and changes its inputs: an edited file and a new one;
// or edits an input of its own and restores the same bytes before it ends
const I18N = `import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
const marker = process.env.FAKE_DIR + '/edit-during-i18n'
if (existsSync(marker)) {
  rmSync(marker)
  appendFileSync('tests/cause.test.mjs', '// edited\\n')
  mkdirSync('tests/runner', { recursive: true })
  writeFileSync('tests/runner/extra.mjs', '\\n')
}
const restore = process.env.FAKE_DIR + '/restore-during-i18n'
if (existsSync(restore)) {
  rmSync(restore)
  const original = readFileSync('crates/i18n/de.json')
  writeFileSync('crates/i18n/de.json', '{"edited":true}\\n')
  writeFileSync('crates/i18n/de.json', original)
}
`
const SIGNAL_PROBE = `const stack = await import('./stack.mjs')
if (stack.session) stack.session('probe')
if (stack.buildImages) await stack.buildImages(['fake'])
await stack.upBase({ identity: false })
process.emit('SIGTERM')
setTimeout(() => process.exit(0), 3000)
`
// the build of tests/screenshots.mjs
const CAPTURE_PROBE = `const stack = await import('./stack.mjs')
const { cleanup } = stack.session('capture')
await stack.buildImages(['app', 'fake'], 'capture')
process.exit((await cleanup()).length ? 1 : 0)
`

/** A checkout with the runner under test, stub tests, and a PATH of node, git and the counterparts. */
function fixture (t, scenario = {}) {
  const base = path.join(workspace, randomBytes(6).toString('hex'))
  const repo = path.join(base, 'repo')
  const bin = path.join(base, 'bin')
  const fake = path.join(base, 'fake')
  for (const dir of [path.join(repo, 'tests', 'e2e'), path.join(repo, 'tests', 'authentik'), path.join(repo, 'tests', 'ci'), path.join(repo, 'crates', 'i18n'), path.join(repo, 'crates', 'frontend'), bin, fake]) mkdirSync(dir, { recursive: true })
  t.after(() => rmSync(base, { recursive: true, force: true }))
  symlinkSync(process.execPath, path.join(bin, 'node'))
  symlinkSync(which('git'), path.join(bin, 'git'))
  symlinkSync(which('python3'), path.join(bin, 'python3'))
  for (const tool of ['docker', 'npx', 'npm']) {
    writeFileSync(path.join(bin, tool), `#!/usr/bin/env node\nimport(${JSON.stringify(pathToFileURL(path.join(fakes, `${tool}.mjs`)).href)})\n`)
    chmodSync(path.join(bin, tool), 0o755)
  }
  for (const file of ['run.mjs', 'stack.mjs', 'cause.mjs', 'compose.yml']) copyFileSync(path.join(here, file), path.join(repo, 'tests', file))
  copyFileSync(path.join(project, 'docker-compose.yml'), path.join(repo, 'docker-compose.yml'))
  const files = {
    '.gitignore': 'artifacts/\n',
    'Cargo.toml': '[workspace]\n',
    'Cargo.lock': '',
    Dockerfile: 'FROM scratch\n',
    'README.md': '# fixture\n',
    'crates/i18n/de.json': '{}\n',
    'crates/frontend/main.rs': '\n',
    'tests/authentik/Dockerfile': 'FROM scratch\n',
    'tests/e2e/login.spec.ts': '\n',
    'playwright.config.ts': '\n',
    'package.json': '{}\n',
    'package-lock.json': '{}\n',
    'tests/docs.mjs': '\n',
    'tests/i18n.mjs': I18N,
    'tests/cause.test.mjs': STUB_TEST,
    'tests/runner.test.mjs': STUB_TEST,
    'tests/sample-compose.test.mjs': STUB_TEST,
    'tests/ci/protocol.test.mjs': STUB_TEST,
    'tests/ci/registry.test.mjs': STUB_TEST,
    'tests/ci/metadata_test.py': 'pass\n',
    'tests/ci/audit_tool_test.py': 'pass\n',
    'tests/signal-probe.mjs': SIGNAL_PROBE,
    'tests/capture-probe.mjs': CAPTURE_PROBE
  }
  for (const [file, content] of Object.entries(files)) writeFileSync(path.join(repo, file), content)
  const env = { PATH: bin, FAKE_DIR: fake, HOME: base }
  assert.equal(spawnSync('git', ['init', '-q'], { cwd: repo, env }).status, 0)
  const fx = {
    repo,
    fake,
    env,
    owner: createHash('sha256').update(repo).digest('hex').slice(0, 8),
    tag: (name) => `meiertobler-ui-test:${name}-${fx.owner}`,
    scenario: (value) => writeFileSync(path.join(fake, 'scenario.json'), JSON.stringify({ inventory: INVENTORY, ...value })),
    state: () => existsSync(path.join(fake, 'state.json')) ? JSON.parse(readFileSync(path.join(fake, 'state.json'), 'utf8')) : { images: [], containers: [], volumes: [], networks: [] },
    seed: (state) => writeFileSync(path.join(fake, 'state.json'), JSON.stringify({ images: [], containers: [], volumes: [], ...state })),
    log: () => existsSync(path.join(fake, 'log.jsonl')) ? readFileSync(path.join(fake, 'log.jsonl'), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [],
    journal: () => existsSync(path.join(repo, 'artifacts', 'journal.json')) ? JSON.parse(readFileSync(path.join(repo, 'artifacts', 'journal.json'), 'utf8')).results : {},
    artifact: (name) => path.join(repo, 'artifacts', name),
    run: (...args) => call(process.execPath, [path.join(repo, 'tests', 'run.mjs'), ...args], repo, env),
    runWith: (extra, ...args) => call(process.execPath, [path.join(repo, 'tests', 'run.mjs'), ...args], repo, { ...env, ...extra }),
    start: (args, extra = {}) => spawn(process.execPath, [path.join(repo, 'tests', 'run.mjs'), ...args], { cwd: repo, env: { ...env, ...extra }, stdio: ['ignore', 'pipe', 'pipe'] }),
    node: (...args) => call(process.execPath, args, repo, env)
  }
  fx.scenario(scenario)
  return fx
}

function call (command, args, cwd, env) {
  return new Promise((resolve) => {
    const child = spawn(command, args, { cwd, env, stdio: ['ignore', 'pipe', 'pipe'] })
    let output = ''
    child.stdout.on('data', (d) => { output += d })
    child.stderr.on('data', (d) => { output += d })
    child.on('close', (code) => resolve({ code, output }))
  })
}

const dockerCalls = (fx) => fx.log().filter((e) => e.tool === 'docker')
const composeCalls = (fx) => dockerCalls(fx).filter((e) => e.args[0] === 'compose' && e.args.includes(path.join(fx.repo, 'tests', 'compose.yml')))
const leftovers = (fx) => ({ containers: fx.state().containers, volumes: fx.state().volumes, networks: fx.state().networks ?? [] })
const NOTHING = { containers: [], volumes: [], networks: [] }

test('exact IDs select only their cases across interleaved projects and shared title prefixes', async (t) => {
  const fx = fixture(t)
  const ids = [e2e(INVENTORY[0]), e2e(INVENTORY[3])]
  const result = await fx.run(...ids.flatMap((id) => ['--exact', id]))
  assert.equal(result.code, 0, result.output)
  assert.deepEqual(Object.keys(fx.journal()).sort(), ['image:build', ...ids].sort())
  const unknown = await fx.run('--exact', 'e2e:missing')
  assert.notEqual(unknown.code, 0)
  assert.match(unknown.output, /unknown test e2e:missing/)
})

test('an exact ID selects the test inside an anonymous Playwright describe block', async (t) => {
  const fx = fixture(t, { anonymousDescribe: true })
  const id = e2e(INVENTORY[0])
  const result = await fx.run('--exact', id)
  assert.equal(result.code, 0, result.output)
  assert.deepEqual(fx.log().filter(entry => entry.tool === 'npx').map(entry => entry.ran), [[id]])
})

test('both piped inventories include every browser case beyond the pipe buffer', async (t) => {
  const inventory = Array.from({ length: 512 }, (_, i) => ({
    project: 'chromium', file: 'login.spec.ts', title: `case ${i} ${'in a wide test inventory '.repeat(48)}end`
  }))
  const fx = fixture(t, { inventory })
  const machine = await fx.run('--inventory-json')
  assert.equal(machine.code, 0, machine.output)
  const expected = inventory.map(e2e).sort()
  assert.deepEqual(JSON.parse(machine.output).filter(c => c.browser).map(c => c.id).sort(), expected)
  const human = await fx.run('--list')
  assert.equal(human.code, 0, human.output)
  const ids = human.output.split('\n').map(line => line.match(/pending (e2e:.+?)  \(needs /)?.[1]).filter(Boolean)
  assert.deepEqual(ids.sort(), expected)
})

/** Waits until the counterparts logged the event, 20 seconds at most. */
async function logged (fx, event) {
  const end = Date.now() + 20_000
  while (!fx.log().some((e) => e.event === event)) {
    if (Date.now() > end) throw new Error(`no «${event}» within 20 s`)
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
}

function ended (child) {
  let output = ''
  child.stdout.on('data', (d) => { output += d })
  child.stderr.on('data', (d) => { output += d })
  // the moment the runner exits: a command it left running can hold its output open far longer
  return new Promise((resolve) => child.on('exit', (code, signal) => setTimeout(() => resolve({ code, signal, output }), 300)))
}

test('the test images carry the private tag of the checkout, and a failed build removes only what this run built', async (t) => {
  const fx = fixture(t, { failBuild: 'store-tests' })
  fx.seed({ images: ['mwaeckerlin/meiertobler-ui', fx.tag('authentik')] })
  const result = await fx.run('--only', 'image:build')
  const builds = dockerCalls(fx).filter((e) => e.args[0] === 'build' && !['audit', 'test'].includes(e.args[e.args.indexOf('--target') + 1]))
  assert.deepEqual(builds.map((e) => e.args[e.args.indexOf('--tag') + 1]), [fx.tag('app'), fx.tag('fake'), fx.tag('store-tests')], result.output)
  assert.ok(dockerCalls(fx).every((e) => !e.args.includes('mwaeckerlin/meiertobler-ui')), 'no call names the published image')
  assert.notEqual(result.code, 0)
  assert.equal(fx.journal()['image:build']?.outcome, 'failed')
  assert.deepEqual(fx.state().images.sort(), ['mwaeckerlin/meiertobler-ui', fx.tag('authentik')].sort())
})

test('a green run removes its stack, its images, its state and its lock; every stack call names the private images', async (t) => {
  const fx = fixture(t)
  const result = await fx.run('--only', 'store:postgres')
  assert.ok(composeCalls(fx).length > 0)
  for (const e of composeCalls(fx)) {
    assert.equal(e.env.TEST_IMAGE_APP, fx.tag('app'))
    assert.equal(e.env.TEST_IMAGE_STORE_TESTS, fx.tag('store-tests'))
    assert.equal(e.env.TEST_OWNER, fx.owner)
  }
  const ports = Object.entries(composeCalls(fx)[0].env).filter(([k]) => /PORT/.test(k)).map(([, v]) => v)
  // the host-port variables the compose file names are the ports the stack hands out
  const named = new Set(readFileSync(path.join(here, 'compose.yml'), 'utf8').match(/\$\{TEST_(?:FAKE_)?PORT[A-Z_]*/g))
  assert.equal(new Set(ports).size, ports.length, `every service of the stack has a host port of its own: ${ports}`)
  assert.equal(ports.length, named.size, `the stack hands out one port for every host-port variable of tests/compose.yml (${[...named]}): ${ports}`)
  assert.equal(result.code, 0, result.output)
  assert.deepEqual(leftovers(fx), NOTHING)
  assert.deepEqual(fx.state().images, [])
  assert.equal(existsSync(fx.artifact('stack.json')), false)
  assert.equal(existsSync(fx.artifact('run.lock')), false)
})

test('a selection without OIDC runs the store and browser cases without starting Authentik', async (t) => {
  const fx = fixture(t, { failUp: 'authentik' })
  const id = e2e(INVENTORY[0])
  const result = await fx.run('--exact', 'store:postgres', '--exact', id)
  assert.equal(result.code, 0, result.output)
  assert.equal(fx.journal()['store:postgres']?.outcome, 'passed')
  assert.equal(fx.journal()[id]?.outcome, 'passed')
  const starts = composeCalls(fx).filter((e) => e.args.includes('up'))
  assert.ok(starts.some((e) => e.args.includes('app-postgres')))
  const identity = ['identity-database', 'authentik', 'authentik-worker', 'app-oidc', 'app-oidc-group']
  assert.ok(starts.every((e) => identity.every((service) => !e.args.includes(service))))
})

const oidc = { project: 'chromium', file: 'oidc.spec.ts', title: 'signs in through the provider' }
for (const failUp of ['fake', 'authentik']) {
  test(`a start that fails after creating containers (${failUp}) leaves nothing and keeps its failure`, async (t) => {
    const fx = fixture(t, { failUp, inventory: [...INVENTORY, oidc] })
    const id = failUp === 'fake' ? 'store:postgres' : e2e(oidc)
    const result = await fx.run('--exact', id)
    assert.deepEqual(leftovers(fx), NOTHING, result.output)
    assert.equal(existsSync(fx.artifact('stack.json')), false)
    assert.notEqual(result.code, 0)
    assert.match(fx.journal()[id]?.error ?? '', failUp === 'fake' ? /base stack does not start/ : /Authentik does not start/)
  })
}

const ownership = {
  'a foreign run': (fx) => [{ 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'someone-else' }],
  'no labels': () => [{}],
  'mixed runs': (fx) => [{ 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'r-dead' }, { 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'someone-else' }],
  'a state without owner': () => [{}],
  'only a network of a foreign run': (fx) => [{ 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'someone-else' }]
}
for (const [variant, labels] of Object.entries(ownership)) {
  test(`a stack a run left with ${variant} stays, with its state, and fails the call`, async (t) => {
    const fx = fixture(t)
    // the project name the runner before the run owner derived from the checkout path
    let h = 0
    for (const c of fx.repo) h = (h * 31 + c.charCodeAt(0)) >>> 0
    const projectName = `meiertobler-ui-test-${h.toString(36)}`
    const ports = Object.fromEntries(['fake', 'postgres', 'mariadb', 'mysql', 'recording', 'live', 'expiry', 'badtrust', 'nopin', 'down', 'authentik', 'oidc', 'oidcgroup'].map((p, i) => [p, 20000 + i]))
    const state = variant === 'a state without owner'
      ? { project: projectName, ports, username: 'installer', password: 'x', oidcSecret: 'y' }
      : { project: projectName, owner: fx.owner, run: 'r-dead', ports, username: 'installer', password: 'x', oidcSecret: 'y' }
    mkdirSync(path.join(fx.repo, 'artifacts'), { recursive: true })
    writeFileSync(fx.artifact('stack.json'), JSON.stringify(state))
    const resources = labels(fx).map((l, i) => ({ name: `${projectName}-r${i}`, service: `r${i}`, project: projectName, labels: { ...l, 'com.docker.compose.project': projectName } }))
    const networks = variant === 'only a network of a foreign run' ? resources : []
    const others = networks.length ? [] : resources
    fx.seed({ containers: others, volumes: others, networks })
    const result = await fx.run('--only', 'store:postgres')
    assert.deepEqual(leftovers(fx), { containers: others, volumes: others, networks }, result.output)
    assert.deepEqual(JSON.parse(readFileSync(fx.artifact('stack.json'), 'utf8')), state)
    assert.notEqual(result.code, 0)
    assert.equal(fx.journal()['store:postgres']?.outcome, 'failed')
  })
}

test('cleanup removes an owned stack whose saved state lacks newer service ports', async (t) => {
  const fx = fixture(t)
  const projectName = `meiertobler-ui-test-${fx.owner}-r-dead`
  const ports = Object.fromEntries(['fake', 'postgres', 'mariadb', 'mysql', 'recording', 'live', 'expiry', 'badtrust', 'nopin', 'down', 'authentik', 'oidc', 'oidcgroup'].map((p, i) => [p, 20000 + i]))
  const state = { project: projectName, owner: fx.owner, run: 'r-dead', ports, username: 'installer', password: 'x', oidcSecret: 'y' }
  mkdirSync(path.join(fx.repo, 'artifacts'), { recursive: true })
  writeFileSync(fx.artifact('stack.json'), JSON.stringify(state))
  const resources = [{ name: `${projectName}-r0`, service: 'r0', project: projectName, labels: { 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'r-dead', 'com.docker.compose.project': projectName } }]
  fx.seed({ containers: resources, volumes: resources, networks: [] })
  const result = await fx.run('--only', 'store:postgres')
  assert.ok(composeCalls(fx).length > 0, result.output)
  for (const e of composeCalls(fx)) {
    for (const [name, value] of Object.entries(e.env).filter(([k]) => /PORT/.test(k))) assert.notEqual(value, 'undefined', `${name} of ${e.args.join(' ')}`)
  }
  assert.equal(result.code, 0, result.output)
  assert.deepEqual(leftovers(fx), NOTHING)
  assert.equal(fx.journal()['store:postgres'].outcome, 'passed')
  assert.equal(existsSync(fx.artifact('stack.json')), false)
})

test('a lock held by a running process fails the call before it starts anything; the lock of an ended process is taken over', async (t) => {
  const fx = fixture(t)
  const lock = fx.artifact('run.lock')
  mkdirSync(lock, { recursive: true })
  const start = readFileSync('/proc/self/stat', 'utf8').split(') ').at(-1).split(' ')[19]
  const holder = { run: 'r-holder', pid: process.pid, start, host: hostname(), purpose: 'tests', at: new Date().toISOString() }
  writeFileSync(path.join(lock, 'holder.json'), JSON.stringify(holder))
  const held = await fx.run('--only', 'store:postgres')
  assert.equal(composeCalls(fx).length, 0, held.output)
  assert.notEqual(held.code, 0)
  assert.match(held.output, /r-holder/)
  assert.deepEqual(JSON.parse(readFileSync(path.join(lock, 'holder.json'), 'utf8')), holder)
  const ended = spawnSync(process.execPath, ['-e', '0']).pid
  writeFileSync(path.join(lock, 'holder.json'), JSON.stringify({ ...holder, run: 'r-ended', pid: ended }))
  const taken = await fx.run('--only', 'store:postgres')
  assert.equal(taken.code, 0, taken.output)
  assert.equal(existsSync(lock), false)
  assert.ok(existsSync(`${lock}.dead-r-ended`))
})

const cleanupFailures = {
  'a failed listing': { scenario: { failListing: 'populated' }, keepsStack: true },
  'a failed network listing': { scenario: { failNetworkListing: 'populated' }, keepsStack: true },
  'a failed compose down': { scenario: { failDown: true }, keepsStack: true },
  'a network compose down leaves behind': { scenario: { keepNetwork: true }, keepsStack: true },
  'a failed image removal': { scenario: { failImageRemove: true }, keepsStack: false }
}
for (const [variant, { scenario, keepsStack }] of Object.entries(cleanupFailures)) {
  test(`${variant} turns a green run red and keeps what it could not confirm`, async (t) => {
    const fx = fixture(t, scenario)
    const result = await fx.run('--only', 'store:postgres')
    assert.notEqual(result.code, 0, result.output)
    assert.match(result.output, /cleanup failed/)
    assert.equal(fx.journal()['store:postgres']?.outcome, 'passed')
    assert.equal(existsSync(fx.artifact('stack.json')), keepsStack)
    if (keepsStack) assert.notDeepEqual(leftovers(fx), NOTHING)
    else assert.ok(fx.state().images.length > 0)
  })
}

test('a failed cleanup after a failed test keeps the test failure and reports the cleanup', async (t) => {
  const fx = fixture(t, { storeExit: 1, storeOutput: 'test result: FAILED. 0 passed; 1 failed', failDown: true })
  const result = await fx.run('--only', 'store:postgres')
  assert.notEqual(result.code, 0)
  assert.match(fx.journal()['store:postgres']?.error ?? '', /store tests against postgres failed/)
  assert.match(result.output, /cleanup failed: removing the stack/)
  assert.ok(existsSync(fx.artifact('stack.json')))
})

test('the browser call after a failed Chromium case runs that case alone, against the stack of its own run', async (t) => {
  const fx = fixture(t, { results: { 'e2e:chromium:login.spec.ts:signs in': 'failed' } })
  const first = await fx.run('--only', 'e2e')
  assert.notEqual(first.code, 0, first.output)
  fx.scenario({})
  const second = await fx.run('--only', 'e2e')
  const calls = fx.log().filter((e) => e.tool === 'npx' && !e.args.includes('--list'))
  assert.deepEqual(calls.at(-1).ran, ['e2e:chromium:login.spec.ts:signs in'], second.output)
  assert.equal(calls.at(-1).stackOfRun, true)
  assert.equal(second.code, 0, second.output)
  for (const c of INVENTORY) assert.equal(fx.journal()[e2e(c)]?.outcome, 'passed')
})

const failedCalls = {
  'a report of an earlier call and a crashed call': { scenario: { npxCrash: true }, stale: true },
  'a call that exits 1 with every test passed': { scenario: { npxExit: 1 } },
  'a call whose report names a global error': { scenario: { reportErrors: [{ message: 'Error: globalSetup failed' }] } }
}
for (const [variant, { scenario, stale }] of Object.entries(failedCalls)) {
  test(`${variant} approves no browser test`, async (t) => {
    const fx = fixture(t, scenario)
    if (stale) {
      mkdirSync(path.join(fx.repo, 'artifacts'), { recursive: true })
      const passed = { suites: [...new Set(INVENTORY.map((c) => c.file))].map((file) => ({ title: file, file, suites: [], specs: [...new Set(INVENTORY.filter((c) => c.file === file).map((c) => c.title))].map((title) => ({ title, file, tests: INVENTORY.filter((c) => c.file === file && c.title === title).map((c) => ({ projectName: c.project, status: 'expected', results: [{ status: 'passed' }] })) })) })), errors: [] }
      writeFileSync(fx.artifact('playwright.json'), JSON.stringify(passed))
    }
    const result = await fx.run('--only', 'e2e')
    assert.notEqual(result.code, 0, result.output)
    for (const c of INVENTORY) assert.notEqual(fx.journal()[e2e(c)]?.outcome, 'passed', e2e(c))
  })
}

test('a source edit during a call approves nothing, and the next call catches up only the tests without a pass on the final source', async (t) => {
  const fx = fixture(t)
  writeFileSync(path.join(fx.fake, 'edit-during-i18n'), '')
  const first = await fx.run()
  assert.notEqual(first.code, 0, first.output)
  assert.match(first.output, /the inputs changed during this call.*tests\/cause\.test\.mjs/)
  assert.match(first.output, /the inputs changed during this call.*tests\/runner\/extra\.mjs/)
  const afterFirst = fx.journal()
  assert.ok(Object.values(afterFirst).every((r) => r.outcome === 'passed'), first.output)
  const second = await fx.run()
  assert.equal(second.code, 0, second.output)
  const rerun = Object.entries(fx.journal()).filter(([id, r]) => r.at !== afterFirst[id].at).map(([id]) => id).sort()
  assert.deepEqual(rerun, ['audit:cargo', 'audit:npm', 'docs', 'runner'])
})

test('an edit during a case that restores the same bytes approves nothing, and the next call runs that case again', async (t) => {
  const fx = fixture(t)
  writeFileSync(path.join(fx.fake, 'restore-during-i18n'), '')
  const first = await fx.run()
  assert.notEqual(first.code, 0, first.output)
  assert.match(first.output, /the inputs changed during this call.*crates\/i18n\/de\.json/)
  const afterFirst = fx.journal()
  const second = await fx.run()
  assert.equal(second.code, 0, second.output)
  const rerun = Object.entries(fx.journal()).filter(([id, r]) => r.at !== afterFirst[id]?.at).map(([id]) => id).sort()
  assert.deepEqual(rerun, ['audit:cargo', 'audit:npm', 'docs', 'i18n'])
})

for (const [probe, passes] of [[125, false], [126, false], [127, true]]) {
  test(`the shell probe that docker ends with ${probe} ${passes ? 'shows' : 'does not show'} that /bin/sh is missing`, async (t) => {
    const fx = fixture(t, { probe })
    const result = await fx.run('--only', 'image:contract')
    const contract = fx.journal()['image:contract'] ?? {}
    if (passes) {
      assert.equal(contract.outcome, 'passed', result.output)
      assert.equal(result.code, 0)
    } else {
      assert.equal(contract.outcome, 'failed', result.output)
      assert.match(contract.error, new RegExp(`shell probe ended with exit ${probe}`))
    }
  })
}

test('a command that cannot start fails as such and never as exit status 127', async () => {
  const { run } = await import(pathToFileURL(path.join(here, 'stack.mjs')).href)
  const result = await run('meiertobler-ui-no-such-command', [], { quiet: true })
  assert.notEqual(result.code, 127)
  assert.match(result.spawnError ?? '', /ENOENT/)
})

test('SIGTERM removes the stack, the images and the lock of the run and ends with 143', async (t) => {
  const fx = fixture(t)
  const result = await fx.node('tests/signal-probe.mjs')
  assert.deepEqual(leftovers(fx), NOTHING, result.output)
  assert.deepEqual(fx.state().images, [])
  assert.equal(existsSync(fx.artifact('stack.json')), false)
  assert.equal(readdirSync(path.join(fx.repo, 'artifacts')).includes('run.lock'), false)
  assert.equal(result.code, 143)
})

const interrupted = {
  'a build': { scenario: { slowBuild: 'fake' }, only: 'image:build', event: 'build started' },
  'the shell probe': { scenario: { slowProbe: true }, only: 'image:contract', event: 'probe started' }
}
for (const [variant, { scenario, only, event }] of Object.entries(interrupted)) {
  test(`a SIGTERM to the runner during ${variant} stops it, removes what it created, and nothing appears later`, async (t) => {
    const fx = fixture(t, scenario)
    const child = fx.start(['--only', only])
    const result = ended(child)
    await logged(fx, event)
    child.kill('SIGTERM')
    const { code, output } = await result
    const now = { leftovers: leftovers(fx), images: fx.state().images }
    assert.deepEqual(now, { leftovers: NOTHING, images: [] }, output)
    assert.equal(existsSync(fx.artifact('run.lock')), false)
    assert.equal(existsSync(fx.artifact('stack.json')), false)
    assert.equal(code, 143, output)
    assert.equal(fx.journal()[only]?.outcome, 'interrupted')
    // the stopped command would have finished three seconds after it started
    await new Promise((resolve) => setTimeout(resolve, 4000))
    assert.deepEqual({ leftovers: leftovers(fx), images: fx.state().images }, { leftovers: NOTHING, images: [] })
  })
}

test('a build that ignores SIGTERM has ended before the runner cleans up and frees its lock', async (t) => {
  // the build outlives the 30 seconds after which the runner used to clean up regardless
  const fx = fixture(t, { slowBuild: 'fake', ignoreTerm: true, buildSeconds: 35 })
  const child = fx.start(['--only', 'image:build'], { TEST_STOP_SECONDS: '1' })
  const result = ended(child)
  await logged(fx, 'build started')
  const build = fx.log().find((e) => e.event === 'build started').pid
  child.kill('SIGTERM')
  const { code, output } = await result
  const alive = existsSync(`/proc/${build}/stat`) && !/^\d+ \(.*\) Z/.test(readFileSync(`/proc/${build}/stat`, 'utf8'))
  assert.equal(alive, false, `the build ${build} still runs after the runner ended:\n${output}`)
  assert.ok(fx.log().some((e) => e.event === 'build ignored SIGTERM'))
  assert.match(output, /still runs 1 seconds after the SIGTERM/)
  assert.deepEqual(fx.state().images, [])
  assert.equal(existsSync(fx.artifact('run.lock')), false)
  assert.equal(code, 143, output)
})

test('a change of the runner runs again the store and browser cases its code measures, and keeps the other passes', async (t) => {
  const fx = fixture(t)
  const first = await fx.run('--only', 'i18n', '--only', 'store:postgres', '--only', 'e2e')
  assert.equal(first.code, 0, first.output)
  const before = fx.journal()
  appendFileSync(path.join(fx.repo, 'tests', 'run.mjs'), '// changed\n')
  const second = await fx.run('--only', 'i18n', '--only', 'store:postgres', '--only', 'e2e')
  assert.equal(second.code, 0, second.output)
  const rerun = new Set(Object.entries(fx.journal()).filter(([id, r]) => r.at !== before[id]?.at).map(([id]) => id))
  for (const id of ['store:postgres', ...INVENTORY.map(e2e)]) assert.ok(rerun.has(id), `${id} ran again`)
  assert.equal(rerun.has('i18n'), false)
})

test('a failed read of the start log fails the image contract, whatever the output says', async (t) => {
  const fx = fixture(t, { failLogs: true })
  const result = await fx.run('--only', 'image:contract')
  assert.equal(fx.journal()['image:contract']?.outcome, 'failed', result.output)
  assert.match(fx.journal()['image:contract']?.error ?? '', /reading the start log of app-nopin failed: exit 1/)
  assert.notEqual(result.code, 0)
})

const evidence = (fx) => existsSync(path.join(fx.fake, 'evidence.jsonl')) ? readFileSync(path.join(fx.fake, 'evidence.jsonl'), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []

test('a green build records the image ID of every private image in TEST_IMAGE_EVIDENCE before the cleanup removes it', async (t) => {
  const fx = fixture(t)
  const result = await fx.runWith({ TEST_IMAGE_EVIDENCE: path.join(fx.fake, 'evidence.jsonl') }, '--only', 'image:build')
  assert.equal(result.code, 0, result.output)
  const lines = evidence(fx)
  assert.deepEqual(lines.map((l) => [l.kind, l.image, l.tag]), ['app', 'fake', 'store-tests', 'authentik'].map((i) => ['build', i, fx.tag(i)]))
  for (const l of lines) {
    assert.equal(l.id, fx.state().ids[l.tag])
    assert.match(l.id, /^sha256:[0-9a-f]{64}$/)
    assert.match(l.run, /^[0-9a-z]+-[0-9a-f]{8}$/)
    assert.equal(l.run, lines[0].run)
    assert.ok(!Number.isNaN(Date.parse(l.at)))
  }
  assert.deepEqual(fx.state().images, [])
})

test('with TEST_KEEP_IMAGES the images stay after a call and the next call uses them without a build, with their IDs as reused evidence', async (t) => {
  const fx = fixture(t)
  const keep = { TEST_KEEP_IMAGES: '1', TEST_IMAGE_EVIDENCE: path.join(fx.fake, 'evidence.jsonl') }
  const first = await fx.runWith(keep, '--only', 'image:build')
  assert.equal(first.code, 0, first.output)
  const tags = ['app', 'fake', 'store-tests', 'authentik'].map((i) => fx.tag(i))
  assert.deepEqual(fx.state().images.sort(), [...tags].sort(), 'the call leaves its images')
  const builds = () => dockerCalls(fx).filter((e) => e.args[0] === 'build' && !['audit', 'test'].includes(e.args[e.args.indexOf('--target') + 1])).length
  assert.equal(builds(), 4)
  const second = await fx.runWith(keep, '--force', '--only', 'image:build')
  assert.equal(second.code, 0, second.output)
  assert.equal(builds(), 4, 'the second call builds nothing')
  const lines = evidence(fx)
  assert.deepEqual(lines.map((l) => [l.image, l.reused === true]), ['app', 'fake', 'store-tests', 'authentik'].flatMap((i) => [[i, false]]).concat(['app', 'fake', 'store-tests', 'authentik'].map((i) => [i, true])))
  for (const l of lines.slice(4)) assert.equal(l.id, lines.find((b) => b.image === l.image).id, `the reused ${l.image} is the built one`)
  assert.deepEqual(fx.state().images.sort(), [...tags].sort())
})

test('the images of the screenshots are recorded as kind capture', async (t) => {
  const fx = fixture(t)
  const result = await call(process.execPath, ['tests/capture-probe.mjs'], fx.repo, { ...fx.env, TEST_IMAGE_EVIDENCE: path.join(fx.fake, 'evidence.jsonl') })
  assert.equal(result.code, 0, result.output)
  assert.deepEqual(evidence(fx).map((l) => [l.kind, l.image, l.tag]), [['capture', 'app', fx.tag('app')], ['capture', 'fake', fx.tag('fake')]])
})

test('a browser worker that imports the stack module again finds the stack of the run it names, and only that one', async (t) => {
  const fx = fixture(t)
  mkdirSync(path.join(fx.repo, 'artifacts'), { recursive: true })
  writeFileSync(fx.artifact('stack.json'), JSON.stringify({ project: 'p', owner: fx.owner, run: 'r-owner', ports: {}, username: 'u', password: 'x', oidcSecret: 'y' }))
  writeFileSync(path.join(fx.repo, 'tests', 'state-probe.mjs'), "import { stackState } from './stack.mjs'\nconsole.log(`run=${stackState()?.run ?? 'none'}`)\n")
  const probe = async (env) => (await call(process.execPath, ['tests/state-probe.mjs'], fx.repo, { ...fx.env, ...env })).output.trim()
  assert.equal(await probe({ TEST_RUN: 'r-owner', TEST_STACK_STATE: fx.artifact('stack.json') }), 'run=r-owner', 'the worker finds the stack of the run it names')
  assert.equal(await probe({ TEST_RUN: 'r-other', TEST_STACK_STATE: fx.artifact('stack.json') }), 'run=none', 'a run that does not own the state file finds nothing')
  assert.equal(await probe({ TEST_RUN: 'r-owner', TEST_STACK_STATE: path.join(fx.fake, 'stack.json') }), 'run=none', 'no other state file counts')
  assert.equal(await probe({}), 'run=none', 'without the names of a run the module has a run of its own, which owns nothing')
})

test('a failed inspect after a build fails the build, records nothing, and removes the built tag', async (t) => {
  const fx = fixture(t, { failInspectAfterBuild: true })
  const result = await fx.runWith({ TEST_IMAGE_EVIDENCE: path.join(fx.fake, 'evidence.jsonl') }, '--only', 'image:build')
  assert.match(fx.journal()['image:build']?.error ?? '', /inspecting meiertobler-ui-test:app-[0-9a-f]{8} after its build failed/, result.output)
  assert.deepEqual(evidence(fx), [])
  assert.deepEqual(fx.state().images, [])
  assert.notEqual(result.code, 0)
})

test('the shell probe carries the labels of its run, and a container it leaves is removed by its ID, not one of another run', async (t) => {
  const fx = fixture(t, { probeLeaves: true })
  const foreign = { name: 'probe-foreign', id: 'f0f0f0f0f0f0', project: '', labels: { 'meiertobler-ui.owner': fx.owner, 'meiertobler-ui.run': 'someone-else', 'meiertobler-ui.probe': 'shell' } }
  fx.seed({ containers: [foreign] })
  const result = await fx.run('--only', 'image:contract')
  const probe = dockerCalls(fx).find((e) => e.args[0] === 'run')
  const labels = probe.args.flatMap((a, i, all) => (all[i - 1] === '--label' ? [a.split('=')[0]] : []))
  assert.deepEqual(labels.sort(), ['meiertobler-ui.owner', 'meiertobler-ui.probe', 'meiertobler-ui.run'], probe.args.join(' '))
  const removals = dockerCalls(fx).filter((e) => e.args[0] === 'container' && e.args[1] === 'rm').map((e) => e.args.at(-1))
  assert.equal(removals.length, 1)
  assert.match(removals[0], /^[0-9a-f]{12}$/)
  assert.notEqual(removals[0], foreign.id)
  assert.deepEqual(fx.state().containers, [foreign])
  assert.equal(fx.journal()['image:contract']?.outcome, 'passed', result.output)
  assert.equal(result.code, 0)
})

test('a probe container that cannot be removed fails the image contract', async (t) => {
  const fx = fixture(t, { probeLeaves: true, failContainerRemove: true })
  const result = await fx.run('--only', 'image:contract')
  assert.equal(fx.journal()['image:contract']?.outcome, 'failed', result.output)
  assert.match(fx.journal()['image:contract']?.error ?? '', /removing the probe container [0-9a-f]{12} failed/)
  assert.notEqual(result.code, 0)
})
