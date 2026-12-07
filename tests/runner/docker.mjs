// The docker of tests/runner.test.mjs: its images, containers, volumes and networks stand in $FAKE_DIR, and it fails where the scenario says so.
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { appendLog, lockState, readScenario, readState, unlockState, writeState } from './fake.mjs'

const args = process.argv.slice(2)
const env = process.env
const scenario = readScenario()
lockState()
const state = { networks: [], ids: {}, ...readState() }
appendLog({ tool: 'docker', args, env: Object.fromEntries(Object.entries(env).filter(([k]) => k.startsWith('TEST_'))) })

const out = (text) => { process.stdout.write(text.endsWith('\n') ? text : `${text}\n`) }
const finish = (code) => { writeState(state); process.exit(code) }
const valueOf = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined }
const valuesOf = (name) => args.flatMap((a, i) => (a === name ? [args[i + 1]] : []))
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const SERVICES = ['fake', 'postgres', 'mariadb', 'mysql', 'identity-database', 'authentik', 'authentik-worker', 'app-postgres', 'app-mariadb', 'app-mysql', 'app-recording', 'app-recording-nokey', 'app-live', 'app-expiry', 'app-badtrust', 'app-down', 'app-oidc', 'app-oidc-group', 'app-nopin', 'store-tests-postgres', 'store-tests-mariadb', 'store-tests-mysql']
const VOLUMES = ['trust', 'postgres', 'mariadb', 'mysql', 'recording-data', 'recording-nokey-data', 'identity-database', 'identity-media']

// the compose file decides which of its resources carry the owner labels
function labelsOf (file) {
  const text = existsSync(file) ? readFileSync(file, 'utf8') : ''
  const owned = text.includes('meiertobler-ui.owner') ? { 'meiertobler-ui.owner': env.TEST_OWNER ?? '', 'meiertobler-ui.run': env.TEST_RUN ?? '' } : {}
  return { resources: owned, network: /^networks:\n {2}default:\n {4}labels:/m.test(text) ? owned : {} }
}

/** Starts the services of the project once; false when they do not listen. */
async function startServices (project) {
  const marker = path.join(env.FAKE_DIR, `running-${project}`)
  if (existsSync(marker)) return true
  writeFileSync(marker, '')
  const ports = Object.entries(env).filter(([k]) => /^TEST_(FAKE_)?PORT/.test(k)).map(([, v]) => v)
  const server = spawn(process.execPath, [path.join(path.dirname(fileURLToPath(import.meta.url)), 'services.mjs'), marker, ...ports], { detached: true, stdio: ['ignore', 'pipe', 'ignore'] })
  let said = ''
  const ready = await new Promise((resolve) => {
    server.stdout.on('data', (d) => { said += d; if (said.includes('\n')) resolve(said.startsWith('ready')) })
    server.on('close', () => resolve(false))
  })
  server.stdout.destroy()
  server.unref()
  if (!ready) {
    process.stderr.write(`the fake services of ${project} do not listen: ${said}`)
    rmSync(marker, { force: true })
  }
  return ready
}

function render (format, resource) {
  return format
    .replaceAll(/\{\{\.Names?\}\}/g, resource.name)
    .replaceAll(/\{\{\.Label "([^"]+)"\}\}/g, (_, key) => resource.labels[key] ?? '')
}

/** Docker's label filters: `key=value` matches the value, `key` the presence of the label. */
const matches = (resource) => valuesOf('--filter').every((f) => {
  const [key, ...value] = f.replace(/^label=/, '').split('=')
  return value.length ? resource.labels[key] === value.join('=') : key in resource.labels
})

if (args[0] === 'compose') {
  const file = valueOf('-f')
  const test = file?.endsWith(path.join('tests', 'compose.yml'))
  const project = test ? env.TEST_PROJECT : 'meiertobler-ui'
  const flagsWithValue = new Set(['-f', '--profile', '--format', '--timeout'])
  const words = args.slice(1).filter((a, i, all) => !flagsWithValue.has(all[i - 1]) && !a.startsWith('-'))
  const [sub, ...names] = words
  if (sub === 'config') {
    if (!test) {
      out('services:\n  meiertobler-ui:\n    ports:\n      - target: 8080\n        published: "8467"')
      finish(0)
    }
    if (valueOf('--format') !== 'json') finish(0)
    const labels = labelsOf(path.resolve(file))
    const image = (service) => service.startsWith('app-') ? env.TEST_IMAGE_APP : service === 'fake' ? env.TEST_IMAGE_FAKE : service.startsWith('store-tests') ? env.TEST_IMAGE_STORE_TESTS : service.startsWith('authentik') ? env.TEST_IMAGE_AUTHENTIK : `${service.replace('identity-database', 'postgres')}:latest`
    out(JSON.stringify({
      services: Object.fromEntries(SERVICES.map((s) => [s, { image: image(s), labels: labels.resources }])),
      volumes: Object.fromEntries(VOLUMES.map((v) => [v, { labels: labels.resources }])),
      networks: { default: { labels: labels.network } }
    }))
    finish(0)
  }
  if (sub === 'up') {
    const failing = scenario.failUp && (scenario.failUp === true || names.includes(scenario.failUp))
    const labels = labelsOf(path.resolve(file))
    const tagged = (own) => ({ ...own, 'com.docker.compose.project': project })
    if (!state.networks.some((n) => n.name === `${project}_default`)) state.networks.push({ name: `${project}_default`, project, labels: tagged(labels.network) })
    for (const name of names) {
      if (!state.containers.some((c) => c.project === project && c.service === name)) state.containers.push({ name: `${project}-${name}-1`, service: name, project, labels: tagged(labels.resources) })
    }
    for (const volume of VOLUMES) {
      if (!state.volumes.some((v) => v.name === `${project}_${volume}`)) state.volumes.push({ name: `${project}_${volume}`, project, labels: tagged(labels.resources) })
    }
    if (failing) finish(1)
    finish(scenario.services === false || await startServices(project) ? 0 : 1)
  }
  if (sub === 'down') {
    if (scenario.failDown) finish(1)
    state.containers = state.containers.filter((c) => c.project !== project)
    state.volumes = state.volumes.filter((v) => v.project !== project)
    // a network that compose down leaves behind, without an error
    if (!scenario.keepNetwork) state.networks = state.networks.filter((n) => n.project !== project)
    rmSync(path.join(env.FAKE_DIR, `running-${project}`), { force: true })
    finish(0)
  }
  if (sub === 'build') {
    // the image each built service names in its compose file
    const text = readFileSync(file ? path.resolve(file) : 'docker-compose.yml', 'utf8')
    const services = names.length ? names : [...text.matchAll(/^ {2}([\w-]+):\n(?: {4}.*\n)*? {4}build:/gm)].map((m) => m[1])
    for (const name of services) {
      const image = text.match(new RegExp(`^ {2}${name}:\\n(?: {4}.*\\n)*? {4}image: "?([^"\\s]+)`, 'm'))?.[1]
      if (image && !state.images.includes(image)) state.images.push(image)
    }
    finish(0)
  }
  if (sub === 'run') {
    out(scenario.storeOutput ?? 'test store_round_trip ... ok\ntest result: ok. 3 passed; 0 failed')
    finish(scenario.storeExit ?? 0)
  }
  if (sub === 'logs') {
    out('the certificate of the SmartGuard is not checked: set SMARTGUARD_CERT_SHA256')
    finish(scenario.failLogs ? 1 : 0)
  }
  finish(0)
}

if (args[0] === 'build') {
  const target = valueOf('--target') ?? 'default'
  if (scenario.failBuild === target) finish(1)
  const tag = valueOf('--tag')
  if (scenario.slowBuild === target) {
    // the tag appears only once the build ends, after buildSeconds; with ignoreTerm the build does not stop on SIGTERM
    if (scenario.ignoreTerm) {
      process.removeAllListeners('SIGTERM')
      process.on('SIGTERM', () => appendLog({ tool: 'docker', event: 'build ignored SIGTERM', pid: process.pid }))
    }
    appendLog({ tool: 'docker', event: 'build started', tag, pid: process.pid })
    unlockState()
    await sleep((scenario.buildSeconds ?? 3) * 1000)
    lockState()
    const now = { networks: [], ids: {}, ...readState() }
    if (tag && !now.images.includes(tag)) now.images.push(tag)
    now.ids[tag] = `sha256:${randomBytes(32).toString('hex')}`
    writeState(now)
    process.exit(0)
  }
  if (tag && !state.images.includes(tag)) state.images.push(tag)
  if (tag) state.ids[tag] = `sha256:${randomBytes(32).toString('hex')}`
  finish(0)
}

if (args[0] === 'image') {
  if (args[1] === 'inspect' && valueOf('--format') === '{{.Id}}') {
    const tag = args.at(-1)
    if (scenario.failInspectAfterBuild || !state.images.includes(tag)) finish(1)
    out(state.ids[tag] ?? `sha256:${'0'.repeat(64)}`)
    finish(0)
  }
  if (args[1] === 'inspect') {
    const names = args.slice(2).filter((a, i, all) => a !== '--format' && all[i - 1] !== '--format')
    if (!names.every((n) => state.images.includes(n))) finish(1)
    if (valueOf('--format')) out(scenario.inspect ?? 'somebody|["/usr/bin/meiertobler-ui"]|1048576')
    finish(0)
  }
  if (args[1] === 'ls') {
    if (scenario.failImageList) finish(1)
    const reference = valueOf('--filter').replace(/^reference=/, '')
    if (state.images.includes(reference)) out(state.ids[reference] ?? `sha256:seeded-${reference}`)
    finish(0)
  }
  if (args[1] === 'rm') {
    if (scenario.failImageRemove) finish(1)
    state.images = state.images.filter((i) => i !== args[2])
    finish(0)
  }
}

if (['container', 'volume', 'network'].includes(args[0]) && args[1] === 'ls') {
  const list = state[`${args[0]}s`]
  const found = list.filter(matches)
  const failing = args[0] === 'network' ? scenario.failNetworkListing : scenario.failListing
  if (failing === 'always' || (failing === 'populated' && found.length)) finish(1)
  for (const r of found) out(args.includes('--quiet') ? r.id ?? r.name : render(valueOf('--format'), r))
  finish(0)
}

if (args[0] === 'container' && args[1] === 'rm') {
  if (scenario.failContainerRemove) finish(1)
  const ids = args.slice(2).filter((a) => !a.startsWith('-'))
  state.containers = state.containers.filter((c) => !ids.includes(c.id ?? c.name))
  finish(0)
}

if (args[0] === 'run') {
  // the shell probe of the image contract: a container with the given labels, removed on exit unless the scenario keeps it
  const id = randomBytes(6).toString('hex')
  const labels = Object.fromEntries(valuesOf('--label').map((l) => [l.split('=')[0], l.split('=').slice(1).join('=')]))
  state.containers.push({ name: `probe-${id}`, id, project: '', labels })
  writeState(state)
  if (scenario.slowProbe) {
    appendLog({ tool: 'docker', event: 'probe started', id })
    unlockState()
    await sleep(3000)
    lockState()
  }
  const now = { networks: [], ids: {}, ...readState() }
  if (!scenario.probeLeaves) now.containers = now.containers.filter((c) => c.id !== id)
  writeState(now)
  process.stderr.write('exec: "/bin/sh": stat /bin/sh: no such file or directory: unknown\n')
  process.exit(scenario.probe ?? 127)
}

finish(0)
