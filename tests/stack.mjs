// The compose test stack of one run: the fake SmartGuard, the databases and the app variants; `node tests/stack.mjs down` removes what a run left.
import { spawn } from 'node:child_process'
import { createServer } from 'node:net'
import { createHash, randomBytes } from 'node:crypto'
import { appendFileSync, mkdirSync, readFileSync, writeFileSync, existsSync, rmSync, renameSync } from 'node:fs'
import { hostname } from 'node:os'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const artifacts = path.join(root, 'artifacts')
export const stateFile = path.join(artifacts, 'stack.json')
const lockDir = path.join(artifacts, 'run.lock')
const composeFile = path.join(root, 'tests', 'compose.yml')

/** The checkout: its images and the resources of its runs carry this name. */
export const owner = createHash('sha256').update(root).digest('hex').slice(0, 8)
/** This call of the runner, the screenshots or the cleanup. */
export const runId = `${Date.now().toString(36)}-${randomBytes(4).toString('hex')}`
const OWNER_LABEL = 'meiertobler-ui.owner'
const RUN_LABEL = 'meiertobler-ui.run'
const PROJECT_LABEL = 'com.docker.compose.project'
const PROBE_LABEL = 'meiertobler-ui.probe'

/** The images the tests build, each under a tag of this checkout. */
export const images = {
  app: { context: '.' },
  fake: { context: '.', target: 'fake' },
  'store-tests': { context: '.', target: 'store-tests' },
  authentik: { context: 'tests/authentik' }
}
export const imageTag = (name) => `meiertobler-ui-test:${name}-${owner}`
/** Every tag this run started to build: the image ID the tag had before, and whether the build succeeded. */
const attempts = new Map()
let probing = false

let stopping = false
const SIGNAL_STATUS = { SIGINT: 130, SIGTERM: 143 }
let stopSignal = null
/** The exit status of a run a signal stopped, else null. */
export const stopStatus = () => SIGNAL_STATUS[stopSignal] ?? null
/** The commands that run now, each with the promise of its end. */
const active = new Set()

/** Runs a command; one that cannot start has `code: null` and `spawnError`, and after a signal only `cleanup` calls start. */
export function run (command, args, { env = {}, quiet = false, input, cleanup = false } = {}) {
  return new Promise((resolve) => {
    if (stopping && !cleanup) return resolve({ code: null, spawnError: `${command}: the run is stopping`, output: '' })
    let output = ''
    let settled = false
    const child = spawn(command, args, { cwd: root, env: { ...process.env, ...env }, stdio: [input ? 'pipe' : 'ignore', quiet ? 'pipe' : 'inherit', quiet ? 'pipe' : 'inherit'] })
    const entry = { child, cleanup, name: `${command} ${args.slice(0, 2).join(' ')}` }
    // the process has ended once it exited or never started, even while another process still holds its output open
    entry.exited = new Promise((exited) => {
      child.on('exit', exited)
      child.on('error', exited)
    })
    const done = (result) => {
      if (settled) return
      settled = true
      active.delete(entry)
      resolve(result)
    }
    child.on('error', (e) => done({ code: null, spawnError: `${command}: ${e.message}`, output }))
    child.on('close', (code, signal) => done({ code: code ?? 1, signal, output }))
    active.add(entry)
    if (quiet) {
      child.stdout.on('data', (d) => { output += d })
      child.stderr.on('data', (d) => { output += d })
    }
    if (input) child.stdin.end(input)
  })
}

/** CI imports the prepared compiler layers; local builds retain their existing Docker builder. */
export const buildImage = (args, options) => run('docker', process.env.TEST_BUILD_CACHE
  ? ['buildx', 'build', '--load', '--cache-from', `type=local,src=${process.env.TEST_BUILD_CACHE}`, ...JSON.parse(process.env.TEST_BUILD_ARGS_JSON ?? '[]'), ...args]
  : ['build', ...args], options)

/** Seconds after the signal at which a run names the commands that have not ended yet. */
const STOP_SECONDS = Number(process.env.TEST_STOP_SECONDS || 10)

/** Passes the signal to every running command of the run and waits until each has exited, however long that takes. */
async function stopCommands (signal) {
  const running = [...active].filter((e) => !e.cleanup)
  for (const e of running) e.child.kill(signal)
  const exited = Promise.all(running.map((e) => e.exited))
  const late = await Promise.race([exited.then(() => false), new Promise((resolve) => setTimeout(() => resolve(true), STOP_SECONDS * 1000))])
  if (late) {
    for (const e of running.filter((e) => e.child.exitCode === null && e.child.signalCode === null)) {
      console.error(`${e.name} (pid ${e.child.pid}) still runs ${STOP_SECONDS} seconds after the ${signal}; the cleanup waits for its end`)
    }
    await exited
  }
  // the caller of each ended command runs its next step before the cleanup reads what was created
  await new Promise((resolve) => setImmediate(resolve))
}

/** What a failed command said: why it did not start, or its exit status and output. */
export const failure = (result) => result.spawnError ?? `exit ${result.code}${result.output?.trim() ? `: ${result.output.trim().slice(-2000)}` : ''}`

/** One free port per name; every probe stays open until all are taken, so no port is handed out twice. */
async function freePorts (names) {
  const servers = await Promise.all(names.map(() => new Promise((resolve, reject) => {
    const server = createServer()
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => resolve(server))
  })))
  const ports = Object.fromEntries(names.map((name, i) => [name, servers[i].address().port]))
  await Promise.all(servers.map((server) => new Promise((resolve) => server.close(resolve))))
  return ports
}

function writeJson (file, value) {
  mkdirSync(path.dirname(file), { recursive: true })
  const temporary = `${file}.${runId}.tmp`
  writeFileSync(temporary, JSON.stringify(value, null, 2))
  renameSync(temporary, file)
}

function readState () {
  return existsSync(stateFile) ? JSON.parse(readFileSync(stateFile, 'utf8')) : null
}

/**
 * The stack of this run, or null. A browser worker imports this module again and so holds a runId of
 * its own; it names the run it belongs to in TEST_RUN and the state file of this checkout in
 * TEST_STACK_STATE (`browserEnvironment`). That run counts, and no other state file does.
 */
export function stackState () {
  const state = readState()
  const run = process.env.TEST_RUN && process.env.TEST_STACK_STATE === stateFile ? process.env.TEST_RUN : runId
  return state?.run === run ? state : null
}

/** What the browser tests need to find the stack of this run. */
export const browserEnvironment = () => ({ TEST_STACK_STATE: stateFile, TEST_RUN: runId })

/** The private images and the owner labels, which tests/compose.yml requires. */
export function identityEnvironment (run, project = `meiertobler-ui-test-${owner}-${run}`) {
  return {
    TEST_PROJECT: project,
    TEST_OWNER: owner,
    TEST_RUN: run,
    TEST_IMAGE_APP: imageTag('app'),
    TEST_IMAGE_FAKE: imageTag('fake'),
    TEST_IMAGE_STORE_TESTS: imageTag('store-tests'),
    TEST_IMAGE_AUTHENTIK: imageTag('authentik')
  }
}

// Older run records may lack ports for added services. Leave missing ports unset so tests/compose.yml
// can use its defaults during cleanup.
const text = (value) => (value === undefined ? undefined : String(value))

function environment (state) {
  return {
    ...identityEnvironment(state.run, state.project),
    TEST_USERNAME: state.username,
    TEST_PASSWORD: state.password,
    TEST_PIN: state.pin ?? '',
    TEST_FAKE_PORT: text(state.ports.fake),
    TEST_PORT_POSTGRES: text(state.ports.postgres),
    TEST_PORT_MARIADB: text(state.ports.mariadb),
    TEST_PORT_MYSQL: text(state.ports.mysql),
    TEST_PORT_RECORDING: text(state.ports.recording),
    TEST_PORT_LIVE: text(state.ports.live),
    TEST_PORT_EXPIRY: text(state.ports.expiry),
    TEST_PORT_BADTRUST: text(state.ports.badtrust),
    TEST_PORT_NOPIN: text(state.ports.nopin),
    TEST_PORT_DOWN: text(state.ports.down),
    TEST_PORT_AUTHENTIK: text(state.ports.authentik),
    TEST_PORT_OIDC: text(state.ports.oidc),
    TEST_PORT_OIDC_GROUP: text(state.ports.oidcgroup),
    TEST_PORT_METRICS: text(state.ports.metrics),
    TEST_PORT_METRICS_APP: text(state.ports.metricsapp),
    TEST_PORT_METRICS_OFF: text(state.ports.metricsoff),
    TEST_PORT_PROMETHEUS: text(state.ports.prometheus),
    TEST_METRICS_TOKEN: state.metricsToken,
    TEST_OIDC_SECRET: state.oidcSecret,
    TEST_DATABASE_PASSWORD: 'local-test-database'
  }
}

export async function compose (state, args, options = {}) {
  const result = await run('docker', ['compose', '-f', composeFile, ...args], { ...options, env: { ...environment(state), ...(options.env ?? {}) } })
  if (result.code === 0 && args.includes('up') && process.env.TEST_PREBUILT_MANIFEST) {
    const manifest = JSON.parse(readFileSync(process.env.TEST_PREBUILT_MANIFEST, 'utf8'))
    const listed = await run('docker', ['container', 'ls', '--all', '--quiet', '--filter', `label=${PROJECT_LABEL}=${state.project}`], { quiet: true })
    if (listed.code !== 0) throw new Error(`reading the containers of ${state.project} failed: ${failure(listed)}`)
    const ids = listed.output.split('\n').filter(Boolean)
    if (!ids.length) throw new Error(`${state.project} started no containers`)
    const inspected = await run('docker', ['container', 'inspect', ...ids], { quiet: true })
    if (inspected.code !== 0) throw new Error(`reading the images of ${state.project} failed: ${failure(inspected)}`)
    const actual = JSON.parse(inspected.output).flatMap((container) => {
      const name = Object.keys(images).find((name) => imageTag(name) === container.Config.Image)
      if (!name) return []
      if (container.Image !== manifest.images[name]?.id) throw new Error(`${container.Name} runs an image outside the verified CI bundle`)
      return [{ name, id: container.Image, project: state.project, run: state.run }]
    })
    if (!actual.length) throw new Error(`${state.project} runs no image of the verified CI bundle`)
    appendFileSync(process.env.TEST_RUNTIME_EVIDENCE, `${JSON.stringify(actual)}\n`)
  }
  return result
}

export async function waitFor (what, check, seconds) {
  const end = Date.now() + seconds * 1000
  let last
  while (Date.now() < end) {
    try {
      const result = await check()
      if (result) return result
    } catch (e) { last = e }
    await new Promise((resolve) => setTimeout(resolve, 500))
  }
  throw new Error(`${what} not ready within ${seconds}s${last ? `: ${last.message}${last.cause ? ` (${last.cause.code ?? last.cause.message})` : ''}` : ''}`)
}

const imageId = (tag, options = {}) => run('docker', ['image', 'ls', '--quiet', '--filter', `reference=${tag}`], { quiet: true, ...options })

/** The image ID of a tag, read after a build or a reuse; a tag that cannot be inspected fails. */
async function inspectedId (tag, what) {
  const inspected = await run('docker', ['image', 'inspect', '--format', '{{.Id}}', tag], { quiet: true })
  const id = inspected.output.trim()
  if (inspected.code !== 0 || !/^sha256:[0-9a-f]{64}$/.test(id)) throw new Error(`inspecting ${tag} ${what} failed: ${failure(inspected)}`)
  return id
}

/**
 * Builds the named images under this checkout's tags; with TEST_IMAGE_EVIDENCE set, each image's ID is appended there as a JSON line.
 * With TEST_KEEP_IMAGES=1 a call of a driver that runs several calls on one source state leaves the images in place, and the
 * next call uses an image whose tag exists (the line carries `reused: true`); the driver removes the tags before its first and after its last call.
 */
export async function buildImages (names, kind = 'build') {
  const keep = process.env.TEST_KEEP_IMAGES === '1'
  for (const name of names) {
    const { context, target } = images[name]
    const tag = imageTag(name)
    const before = await imageId(tag)
    if (before.code !== 0) throw new Error(`listing ${tag} before its build failed: ${failure(before)}`)
    if (keep && before.output.trim()) {
      const id = await inspectedId(tag, 'for its reuse')
      if (process.env.TEST_IMAGE_EVIDENCE) appendFileSync(process.env.TEST_IMAGE_EVIDENCE, `${JSON.stringify({ run: runId, kind, image: name, tag, id, reused: true, at: new Date().toISOString() })}\n`)
      continue
    }
    const attempt = { prior: before.output.trim(), built: false }
    attempts.set(tag, attempt)
    const result = await buildImage([...(target ? ['--target', target] : []), '--tag', tag, context])
    if (result.code !== 0) throw new Error(`building ${tag} failed: ${failure(result)}`)
    attempt.built = true
    const id = await inspectedId(tag, 'after its build')
    // one write per line in append mode, so lines of other writers never interleave
    if (process.env.TEST_IMAGE_EVIDENCE) appendFileSync(process.env.TEST_IMAGE_EVIDENCE, `${JSON.stringify({ run: runId, kind, image: name, tag, id, at: new Date().toISOString() })}\n`)
  }
  return true
}

// a tag whose build did not end, or failed, is this run's only when it names another image than before
async function removeBuiltImages () {
  const errors = []
  // TEST_KEEP_IMAGES=1: the driver that sets it removes the tags itself, so the next call can use them
  if (process.env.TEST_KEEP_IMAGES === '1') {
    attempts.clear()
    return errors
  }
  for (const [tag, attempt] of attempts) {
    const listed = await imageId(tag, { cleanup: true })
    if (listed.code !== 0) { errors.push(`listing the image ${tag} failed, it stays: ${failure(listed)}`); continue }
    const id = listed.output.trim()
    if (id && (attempt.built || id !== attempt.prior)) {
      const removed = await run('docker', ['image', 'rm', tag], { quiet: true, cleanup: true })
      if (removed.code !== 0) { errors.push(`removing the image ${tag} failed: ${failure(removed)}`); continue }
    }
    attempts.delete(tag)
  }
  return errors
}

/** The labels of a container this run starts outside the stack; `removeProbes()` finds it by them. */
export function probeLabels () {
  probing = true
  return ['--label', `${OWNER_LABEL}=${owner}`, '--label', `${RUN_LABEL}=${runId}`, '--label', `${PROBE_LABEL}=shell`]
}

/** Removes by ID every container `probeLabels()` marked for this run; returns the failed steps. */
export async function removeProbes () {
  const listed = await run('docker', ['container', 'ls', '--all', '--quiet', '--filter', `label=${OWNER_LABEL}=${owner}`, '--filter', `label=${RUN_LABEL}=${runId}`, '--filter', `label=${PROBE_LABEL}`], { quiet: true, cleanup: true })
  if (listed.code !== 0) return [`listing the probe containers of run ${runId} failed: ${failure(listed)}`]
  const errors = []
  for (const id of listed.output.split('\n').map((l) => l.trim()).filter(Boolean)) {
    const removed = await run('docker', ['container', 'rm', '--force', id], { quiet: true, cleanup: true })
    if (removed.code !== 0) errors.push(`removing the probe container ${id} failed: ${failure(removed)}`)
  }
  if (!errors.length) probing = false
  return errors
}

/** Every container, volume and network docker lists under the project, with its owner and run labels. */
async function resources (project) {
  const found = []
  for (const kind of ['container', 'volume', 'network']) {
    const format = `{{.Name${kind === 'container' ? 's' : ''}}}\t{{.Label "${OWNER_LABEL}"}}\t{{.Label "${RUN_LABEL}"}}`
    const listed = await run('docker', [kind, 'ls', ...(kind === 'container' ? ['--all'] : []), '--filter', `label=${PROJECT_LABEL}=${project}`, '--format', format], { quiet: true, cleanup: true })
    if (listed.code !== 0) throw new Error(`listing the ${kind}s of ${project} failed: ${failure(listed)}`)
    for (const line of listed.output.split('\n').filter((l) => l.trim())) {
      const [name, labelOwner, labelRun] = line.split('\t')
      found.push({ kind, name, owner: labelOwner ?? '', run: labelRun ?? '' })
    }
  }
  return found
}

const named = (list) => list.map((r) => `${r.kind} ${r.name} (owner "${r.owner}", run "${r.run}")`).join(', ')

/** Removes the stack the state names, once docker shows that all of it belongs to that run. */
async function removeStack (state) {
  if (state.owner !== owner || !state.run || !state.project) throw new Error(`${stateFile} names no run of this checkout (owner ${state.owner}, run ${state.run}); it and its resources stay`)
  const found = await resources(state.project)
  const strangers = found.filter((r) => r.owner !== state.owner || r.run !== state.run)
  if (strangers.length) throw new Error(`project ${state.project} holds resources run ${state.run} did not create: ${named(strangers)}; nothing is removed`)
  const result = await compose(state, ['--profile', 'store', '--profile', 'contract', '--profile', 'oidc', '--profile', 'negative', 'down', '--volumes', '--remove-orphans', '--timeout', '5'], { quiet: true, cleanup: true })
  if (result.code !== 0) throw new Error(`removing the stack ${state.project} failed: ${failure(result)}`)
  const left = await resources(state.project)
  if (left.length) throw new Error(`removing the stack ${state.project} left ${named(left)}`)
  rmSync(stateFile, { force: true })
}

/** Removes the stack an earlier run of this checkout left, as its state file records it. */
export async function removeLeftover () {
  const state = readState()
  if (state && state.run !== runId) await removeStack(state)
}

async function startWithRegistryRetry (state, args) {
  const result = await compose(state, args, { quiet: true })
  const registryFailure = /(?:registry|\/manifests\/)[^\n]*(?:HTTP status: (?:429|50[234])\b|TLS handshake timeout|i\/o timeout)/i
  const pullAuthenticationFailure = /\bPulling\b/.test(result.output) && /unauthorized: authentication required/i.test(result.output)
  if (result.code === 0 || !(registryFailure.test(result.output) || pullAuthenticationFailure)) return result
  console.warn(`container registry refused the test stack, retrying once: ${failure(result)}`)
  await new Promise(resolve => setTimeout(resolve, 2_000))
  return compose(state, args, { quiet: true })
}

// Phase 1: the fake and the databases; the fake's certificate gives the pin of the app variants.
export async function upBase ({ identity = true } = {}) {
  await removeLeftover()
  const ports = await freePorts(['fake', 'postgres', 'mariadb', 'mysql', 'recording', 'live', 'expiry', 'badtrust', 'nopin', 'down', 'authentik', 'oidc', 'oidcgroup', 'metrics', 'metricsapp', 'metricsoff', 'prometheus'])
  const state = {
    project: `meiertobler-ui-test-${owner}-${runId}`,
    owner,
    run: runId,
    ports,
    username: 'installer',
    password: `Test-${randomBytes(9).toString('base64url')}-1!`,
    oidcSecret: randomBytes(24).toString('base64url'),
    metricsToken: randomBytes(24).toString('base64url')
  }
  const existing = await resources(state.project)
  if (existing.length) throw new Error(`project ${state.project} already holds ${named(existing)}; they stay`)
  // recorded before anything is created, so the cleanup finds what a failed start left
  writeJson(stateFile, state)
  const up = await startWithRegistryRetry(state, ['up', '-d', '--wait', 'fake', 'postgres', 'mariadb', 'mysql'])
  if (up.code !== 0) throw new Error(`the base stack does not start: ${failure(up)}`)
  // Authentik needs a minute or two; it starts now and is waited for in upApps
  if (identity) {
    const started = await startWithRegistryRetry(state, ['--profile', 'oidc', 'up', '-d', 'identity-database', 'authentik', 'authentik-worker'])
    if (started.code !== 0) throw new Error(`Authentik does not start: ${failure(started)}`)
  }
  const trust = await waitFor('fake trust', async () => {
    const response = await fetch(`http://127.0.0.1:${ports.fake}/_fake/trust`)
    return response.ok ? response.json() : null
  }, 60)
  state.pin = trust.leaf_sha256
  writeJson(stateFile, state)
  return state
}

// Phase 2: start the app variants and wait for their health addresses.
export async function upApps (state, { identity = true } = {}) {
  const apps = [
    ['app-postgres', 'postgres'], ['app-mariadb', 'mariadb'], ['app-mysql', 'mysql'],
    ['app-recording', 'recording'], ['app-live', 'live'], ['app-expiry', 'expiry'],
    ['app-badtrust', 'badtrust'], ['app-down', 'down'], ['app-metrics', 'metricsapp']
  ]
  if (identity) apps.push(['app-oidc', 'oidc'], ['app-oidc-group', 'oidcgroup'])
  const profiles = identity ? ['--profile', 'oidc'] : []
  const up = await compose(state, [...profiles, 'up', '-d', ...apps.map(([service]) => service), 'prometheus'])
  if (up.code !== 0) throw new Error(`the app variants do not start: ${failure(up)}`)
  for (const [service, port] of apps) {
    await waitFor(service, async () => (await fetch(`http://127.0.0.1:${state.ports[port]}/healthz`)).ok, 120)
  }
  await waitFor('prometheus', async () => (await fetch(`http://127.0.0.1:${state.ports.prometheus}/-/ready`)).ok, 120)
  if (!identity) return
  // the blueprint is applied once both applications answer their discovery document
  for (const slug of ['meiertobler', 'meiertobler-open']) {
    await waitFor(`Authentik application ${slug}`, async () =>
      (await fetch(`http://127.0.0.1:${state.ports.authentik}/application/o/${slug}/.well-known/openid-configuration`)).ok, 600)
  }
}

/** Field 22 of /proc/<pid>/stat, the start time of the process; null when it does not exist. */
function processStart (pid) {
  try {
    return readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ').at(-1).split(' ')[19]
  } catch {
    return null
  }
}

// without /proc, or on another host, a holder cannot be shown to have ended and counts as running
function alive (holder) {
  if (holder.host !== hostname() || !existsSync('/proc/self/stat')) return true
  const start = processStart(holder.pid)
  return start !== null && (!holder.start || start === holder.start)
}

let locked = false
function releaseLock () {
  if (!locked) return
  locked = false
  try {
    if (JSON.parse(readFileSync(path.join(lockDir, 'holder.json'), 'utf8')).run === runId) rmSync(lockDir, { recursive: true, force: true })
  } catch {}
}

/** Takes artifacts/run.lock for this call; a lock whose holder process ended is taken over. */
function acquireLock (purpose) {
  mkdirSync(artifacts, { recursive: true })
  const me = { run: runId, pid: process.pid, start: processStart(process.pid), host: hostname(), purpose, at: new Date().toISOString() }
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      mkdirSync(lockDir)
      writeFileSync(path.join(lockDir, 'holder.json'), JSON.stringify(me))
      locked = true
      process.on('exit', releaseLock)
      return
    } catch (e) {
      if (e.code !== 'EEXIST') throw e
    }
    let holder
    try {
      holder = JSON.parse(readFileSync(path.join(lockDir, 'holder.json'), 'utf8'))
    } catch (e) {
      throw new Error(`${lockDir} is held and names no holder (${e.message}); another call is starting, or the lock stays from a crash and is removed by hand`)
    }
    if (alive(holder)) throw new Error(`run ${holder.run} (${holder.purpose}, pid ${holder.pid}, since ${holder.at}) holds ${lockDir}`)
    // the dead holder's lock moves to a name of its own; a second taker cannot move a newer lock there
    try {
      renameSync(lockDir, `${lockDir}.dead-${holder.run}`)
    } catch (e) {
      if (!['ENOENT', 'ENOTEMPTY', 'EEXIST'].includes(e.code)) throw e
    }
  }
  throw new Error(`${lockDir} could not be taken`)
}

/** Holds the checkout's lock for this call; `cleanup()`, also run on SIGINT and SIGTERM, removes what the call created and returns the failed steps. */
export function session (purpose) {
  acquireLock(purpose)
  let cleaning = null
  const cleanup = () => (cleaning ??= (async () => {
    const errors = []
    let state = null
    try {
      state = stackState()
    } catch (e) {
      errors.push(`${stateFile} is unreadable and stays: ${e.message}`)
    }
    if (state) {
      try {
        await removeStack(state)
      } catch (e) {
        errors.push(e.message)
      }
    }
    if (probing) errors.push(...await removeProbes())
    errors.push(...await removeBuiltImages())
    for (const e of errors) console.error(`cleanup failed: ${e}`)
    return errors
  })())
  for (const [signal, code] of Object.entries(SIGNAL_STATUS)) {
    process.on(signal, () => {
      if (stopping) return
      stopping = true
      stopSignal = signal
      console.error(`${signal}: stopping the commands of run ${runId} and removing what it created`)
      stopCommands(signal)
        .then(cleanup)
        .finally(() => process.exit(code))
    })
  }
  return { cleanup }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === 'down') {
    try {
      session('down')
      await removeLeftover()
    } catch (e) {
      console.error(e.message)
      process.exitCode = 1
    }
  } else {
    console.error('usage: node tests/stack.mjs down')
    process.exitCode = 2
  }
}
