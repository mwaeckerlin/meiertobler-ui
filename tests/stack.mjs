// The compose test stack: the fake SmartGuard, PostgreSQL, MariaDB and the app variants,
// under a project name and ports of its own. `node tests/stack.mjs down` removes it.
import { spawn } from 'node:child_process'
import { createServer } from 'node:net'
import { randomBytes } from 'node:crypto'
import { mkdirSync, readFileSync, writeFileSync, existsSync, rmSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const stateFile = path.join(root, 'artifacts', 'stack.json')
const composeFile = path.join(root, 'tests', 'compose.yml')
const project = `meiertobler-ui-test-${createHashOf(root)}`

function createHashOf (text) {
  let h = 0
  for (const c of text) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return h.toString(36)
}

export function run (command, args, { env = {}, quiet = false, input } = {}) {
  return new Promise((resolve) => {
    const child = spawn(command, args, { cwd: root, env: { ...process.env, ...env }, stdio: [input ? 'pipe' : 'ignore', quiet ? 'pipe' : 'inherit', quiet ? 'pipe' : 'inherit'] })
    let output = ''
    if (quiet) {
      child.stdout.on('data', (d) => { output += d })
      child.stderr.on('data', (d) => { output += d })
    }
    if (input) child.stdin.end(input)
    child.on('error', (e) => resolve({ code: 127, output: String(e) }))
    child.on('exit', (code) => resolve({ code: code ?? 1, output }))
  })
}

function freePort () {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      server.close(() => resolve(port))
    })
    server.on('error', reject)
  })
}

export function stackState () {
  return existsSync(stateFile) ? JSON.parse(readFileSync(stateFile, 'utf8')) : null
}

function environment (state) {
  return {
    TEST_PROJECT: state.project,
    TEST_USERNAME: state.username,
    TEST_PASSWORD: state.password,
    TEST_PIN: state.pin ?? '',
    TEST_FAKE_PORT: String(state.ports.fake),
    TEST_PORT_POSTGRES: String(state.ports.postgres),
    TEST_PORT_MARIADB: String(state.ports.mariadb),
    TEST_PORT_MYSQL: String(state.ports.mysql),
    TEST_PORT_LIVE: String(state.ports.live),
    TEST_PORT_EXPIRY: String(state.ports.expiry),
    TEST_PORT_BADTRUST: String(state.ports.badtrust),
    TEST_PORT_DOWN: String(state.ports.down),
    TEST_PORT_AUTHENTIK: String(state.ports.authentik),
    TEST_PORT_OIDC: String(state.ports.oidc),
    TEST_PORT_OIDC_GROUP: String(state.ports.oidcgroup),
    TEST_OIDC_SECRET: state.oidcSecret,
    TEST_DATABASE_URL_POSTGRES: 'postgres://recorder:local-test-database@postgres/history',
    TEST_DATABASE_PASSWORD: 'local-test-database'
  }
}

export function compose (state, args, options = {}) {
  return run('docker', ['compose', '-f', composeFile, ...args], { ...options, env: { ...environment(state), ...(options.env ?? {}) } })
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
  throw new Error(`${what} not ready within ${seconds}s${last ? `: ${last.message}` : ''}`)
}

// Phase 1: the fake and both databases; the fake's certificate gives the pin of the app variants.
export async function upBase ({ identity = true } = {}) {
  const ports = {}
  for (const name of ['fake', 'postgres', 'mariadb', 'mysql', 'live', 'expiry', 'badtrust', 'down', 'authentik', 'oidc', 'oidcgroup']) ports[name] = await freePort()
  const state = {
    project,
    ports,
    username: 'installer',
    password: `Test-${randomBytes(9).toString('base64url')}-1!`,
    oidcSecret: randomBytes(24).toString('base64url')
  }
  mkdirSync(path.dirname(stateFile), { recursive: true })
  writeFileSync(stateFile, JSON.stringify(state, null, 2))
  const up = await compose(state, ['up', '-d', '--wait', 'fake', 'postgres', 'mariadb', 'mysql'])
  if (up.code !== 0) throw new Error('the base stack does not start')
  // Authentik needs a minute or two; it starts now and is waited for in upApps
  if (identity) {
    const started = await compose(state, ['--profile', 'oidc', 'up', '-d', 'identity-database', 'authentik', 'authentik-worker'])
    if (started.code !== 0) throw new Error('Authentik does not start')
  }
  const trust = await waitFor('fake trust', async () => {
    const response = await fetch(`http://127.0.0.1:${ports.fake}/_fake/trust`)
    return response.ok ? response.json() : null
  }, 60)
  state.pin = trust.leaf_sha256
  writeFileSync(stateFile, JSON.stringify(state, null, 2))
  return state
}

// Phase 2: every app variant, each waited for on its health address.
export async function upApps (state) {
  const services = ['app-postgres', 'app-mariadb', 'app-mysql', 'app-live', 'app-expiry', 'app-badtrust', 'app-down', 'app-oidc', 'app-oidc-group']
  const up = await compose(state, ['--profile', 'oidc', 'up', '-d', ...services])
  if (up.code !== 0) throw new Error('the app variants do not start')
  for (const name of ['postgres', 'mariadb', 'mysql', 'live', 'expiry', 'badtrust', 'down', 'oidc', 'oidcgroup']) {
    await waitFor(`app-${name}`, async () => (await fetch(`http://127.0.0.1:${state.ports[name]}/healthz`)).ok, 120)
  }
  // the blueprint is applied once both applications answer their discovery document
  for (const slug of ['meiertobler', 'meiertobler-open']) {
    await waitFor(`Authentik application ${slug}`, async () =>
      (await fetch(`http://127.0.0.1:${state.ports.authentik}/application/o/${slug}/.well-known/openid-configuration`)).ok, 600)
  }
}

export async function down () {
  const state = stackState()
  if (!state) return
  await compose(state, ['--profile', 'store', '--profile', 'contract', '--profile', 'oidc', 'down', '--volumes', '--remove-orphans', '--timeout', '5'])
  rmSync(stateFile, { force: true })
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === 'down') await down()
  else console.error('usage: node tests/stack.mjs down')
}
