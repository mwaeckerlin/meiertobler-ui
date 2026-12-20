import { spawnSync } from 'node:child_process'
import { createReadStream, mkdirSync, readFileSync, writeFileSync, readdirSync, existsSync, appendFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { architectures, imageNames, sha, readJson, sourceFingerprint, browserMatrix, browserRanges, selectBrowserRange, validateBundle, verifyArchive, verifyBuildCache, verifyJobs, verifyReceipts } from './protocol.mjs'
import { publishArchitecture } from './publication.mjs'

const root = process.cwd()
if (process.env.GITHUB_ACTIONS !== 'true' || fileURLToPath(import.meta.url) !== path.join(root, 'tests/ci/pipeline.mjs')) throw new Error('Use npm test locally; invoke test:ci from the isolated CI checkout.')
const out = path.join(root, 'artifacts/ci')
const planFile = path.join(out, 'plan.json')
const arch = process.env.CI_ARCH
const command = (name, args, options = {}) => {
  const result = spawnSync(name, args, { cwd: root, stdio: 'inherit', timeout: 19 * 60_000, ...options })
  if (result.error || result.status !== 0) throw new Error(`${name} failed (${result.status ?? result.signal}): ${result.error?.message ?? result.stderr ?? ''}`)
  return result.stdout
}
const docker = (args, quiet = false) => command('docker', args, quiet ? { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 64 * 1024 * 1024 } : {})
const jsonDocker = (args) => JSON.parse(docker(args, true))
const save = (file, value) => { mkdirSync(path.dirname(file), { recursive: true }); writeFileSync(file, JSON.stringify(value, null, 2) + '\n') }
const fileSha = async (file) => {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  return hash.digest('hex')
}
const identity = () => ({ revision: process.env.GITHUB_SHA, source: sourceFingerprint(root), arch })
const native = () => {
  if (!architectures.includes(arch) || ({ x64: 'amd64', arm64: 'arm64' })[process.arch] !== arch) throw new Error(`the runner is not native ${arch}`)
}
const currentPlan = () => {
  const plan = readJson(planFile)
  if (plan.source !== sourceFingerprint(root) || plan.revision !== process.env.GITHUB_SHA) throw new Error('the CI plan describes different source files')
  return plan
}
const emit = (key, value) => appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`)
const tag = (name) => `meiertobler-ci-${process.env.GITHUB_RUN_ID}-${arch}:${name}`
const inspectedImages = (manifest) => Object.fromEntries(imageNames.map((name) => [name, jsonDocker(['image', 'inspect', manifest.images[name].tag])[0]]))
const bundlePath = () => path.join(out, 'bundle', 'bundle.json')
const bundleArchive = () => path.join(out, 'bundle', 'images.tar')
const buildParents = (plan) => {
  const parents = JSON.parse(plan.record['org.mwaeckerlin.parents'])
  const pinned = new Set()
  const args = [...readFileSync(path.join(root, 'Dockerfile'), 'utf8').matchAll(/^ARG (\w+)=([^\s]+)$/gm)].flatMap(([, name, reference]) => {
    const normalized = reference.includes('@') || reference.split('/').at(-1).includes(':') ? reference : `${reference}:latest`
    const digest = parents[normalized]
    if (!digest) return []
    const immutable = normalized.includes('@') ? normalized : `${normalized.slice(0, normalized.lastIndexOf(':'))}@${digest}`
    if (!normalized.includes('@')) pinned.add(normalized)
    return ['--build-arg', `${name}=${immutable}`]
  })
  return { args, pinned: [...pinned] }
}

const verifyDependencies = ({ pinned }) =>
  command('python3', ['tests/ci/metadata.py', 'verify', path.join(out, 'rebuild.json'), JSON.stringify(pinned)])

async function loadBundle(plan) {
  const manifest = readJson(bundlePath())
  const expected = identity()
  for (const field of ['revision', 'source', 'arch']) if (manifest[field] !== expected[field]) throw new Error(`the bundle has a different ${field}`)
  verifyArchive(manifest, await fileSha(bundleArchive()))
  for (const name of imageNames) if (manifest.images?.[name]?.tag !== tag(name)) throw new Error('the bundle contains an unexpected image tag')
  docker(['load', '--input', bundleArchive()])
  validateBundle(manifest, expected, inspectedImages(manifest))
  if (plan.source !== manifest.source) throw new Error('the bundle does not belong to the test plan')
  return manifest
}

const cacheFolder = (stage) => path.join(out, stage, 'cache')
const cacheManifest = (stage) => path.join(out, stage, stage + '.json')

function cacheEnvironment(plan, stage = 'compiler') {
  const manifest = readJson(cacheManifest(stage))
  const cache = cacheFolder(stage)
  verifyBuildCache(manifest, { stage, revision: plan.revision, source: plan.source, arch }, sha(readFileSync(path.join(cache, 'index.json'))))
  return { TEST_BUILD_CACHE: cache, TEST_BUILD_ARGS_JSON: JSON.stringify(buildParents(plan).args) }
}

function recordCache(stage) {
  const index = readFileSync(path.join(cacheFolder(stage), 'index.json'))
  save(cacheManifest(stage), { ...identity(), stage, indexSha256: sha(index) })
}

mkdirSync(out, { recursive: true })
const mode = process.argv[2] ?? 'run'
if (mode === 'plan') {
  command('python3', ['tests/ci/metadata.py', 'plan', path.join(out, 'rebuild.json')])
  const rebuild = readJson(path.join(out, 'rebuild.json'))
  if (rebuild.publish.length !== 1) throw new Error('this pipeline requires one application image; extend its bundle before adding another')
  const inventory = JSON.parse(command('node', ['tests/run.mjs', '--inventory-json'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 * 1024 * 1024 }))
  const ranges = browserRanges(inventory, readJson(path.join(root, 'tests/ci/durations.json')).seconds, 420)
  save(planFile, { ...rebuild, source: sourceFingerprint(root), inventory, ranges })
  emit('build', String(rebuild.build))
  emit('browser', JSON.stringify(browserMatrix(ranges)))
} else if (mode === 'prepare') {
  native()
  const plan = currentPlan()
  const inputs = buildParents(plan)
  verifyDependencies(inputs)
  for (const [reference, digest] of Object.entries(JSON.parse(plan.record['org.mwaeckerlin.parents']))) {
    const pinned = reference.includes('@') ? reference : `${reference.slice(0, reference.lastIndexOf(':'))}@${digest}`
    docker(['pull', '--quiet', pinned])
    if (pinned !== reference) docker(['tag', pinned, reference])
  }
  const cache = cacheFolder('compiler')
  mkdirSync(path.dirname(cache), { recursive: true })
  docker(['buildx', 'build', ...inputs.args, '--target', 'wasm-tools', '--cache-to', `type=local,dest=${cache},mode=max`, '--load', '--tag', tag('compiler'), '.'])
  recordCache('compiler')
} else if (mode === 'frontend') {
  native()
  const plan = currentPlan()
  const compilerCache = cacheEnvironment(plan).TEST_BUILD_CACHE
  const inputs = buildParents(plan)
  verifyDependencies(inputs)
  const cache = cacheFolder('frontend')
  mkdirSync(path.dirname(cache), { recursive: true })
  docker(['buildx', 'build', ...inputs.args, '--target', 'frontend-build', '--cache-from', `type=local,src=${compilerCache}`,
    '--cache-to', `type=local,dest=${cache},mode=max`, '--output', 'type=cacheonly', '.'])
  recordCache('frontend')
} else if (mode === 'bundle') {
  native()
  const plan = currentPlan(), cache = cacheEnvironment(plan, 'frontend').TEST_BUILD_CACHE
  const inputs = buildParents(plan)
  const labels = { ...plan.record, 'org.mwaeckerlin.built': plan.built, 'org.opencontainers.image.revision': plan.revision, 'org.mwaeckerlin.source': plan.source }
  const labelArgs = Object.entries(labels).flatMap(([key, value]) => ['--label', `${key}=${value}`])
  for (const name of imageNames) docker(['buildx', 'build', '--load', ...(name === 'authentik' ? [] : inputs.args), '--cache-from', `type=local,src=${cache}`, ...labelArgs, '--tag', tag(name), ...(name === 'fake' || name === 'store-tests' ? ['--target', name] : []), name === 'authentik' ? 'tests/authentik' : '.'])
  const images = Object.fromEntries(imageNames.map((name) => [name, { tag: tag(name), id: jsonDocker(['image', 'inspect', tag(name)])[0].Id }]))
  mkdirSync(path.dirname(bundleArchive()), { recursive: true })
  docker(['save', '--output', bundleArchive(), ...imageNames.map(tag)])
  const manifest = { ...identity(), archiveSha256: await fileSha(bundleArchive()), images }
  verifyDependencies(inputs)
  validateBundle(manifest, identity(), inspectedImages(manifest))
  save(bundlePath(), manifest)
  save(path.join(out, `bundle-meta-${arch}.json`), manifest)
} else if (mode === 'run') {
  native()
  const plan = currentPlan(), task = process.env.CI_TASK
  const range = task === 'browser' ? selectBrowserRange(plan.ranges, JSON.parse(process.env.CI_RANGE ?? 'null')) : null
  let args, expected
  if (task === 'cheap') {
    const names = ['docs', 'runner', 'ci', 'ci:metadata', 'ci:audit-tool', 'ci:registry', 'i18n', 'compose', 'audit:npm']
    args = names.flatMap((id) => ['--exact', id]); expected = plan.inventory.filter((c) => names.includes(c.id))
  } else if (task === 'unit' || task === 'audit') {
    const id = task === 'unit' ? 'rust:unit' : 'audit:cargo'
    args = ['--only', id]; expected = plan.inventory.filter((c) => c.id === id)
  } else if (task === 'contract') {
    args = ['--only', 'image:contract', '--only', 'store:']; expected = plan.inventory.filter((c) => c.id === 'image:contract' || c.id.startsWith('store:'))
  } else if (task === 'browser') {
    args = range.ids.flatMap((id) => ['--exact', id]); expected = plan.inventory.filter((c) => range.ids.includes(c.id))
  } else throw new Error(`unknown test task ${task}`)
  if (!expected.length) throw new Error('the CI test selection is empty')
  const env = { ...process.env }
  if (task === 'unit' || task === 'audit') Object.assign(env, cacheEnvironment(plan))
  let bundle = null
  if (expected.some((c) => c.requires.includes('image:build'))) {
    bundle = await loadBundle(plan)
    const { imageTag } = await import(pathToFileURL(path.join(root, 'tests/stack.mjs')))
    for (const name of imageNames) docker(['tag', bundle.images[name].tag, imageTag(name)])
    Object.assign(env, { TEST_KEEP_IMAGES: '1', TEST_PREBUILT_MANIFEST: bundlePath(), TEST_IMAGE_EVIDENCE: path.join(out, 'image-evidence.jsonl'), TEST_RUNTIME_EVIDENCE: path.join(out, 'runtime-evidence.jsonl') })
  }
  if (task === 'browser') command('npx', ['playwright', 'install', range.name.startsWith('chromium-') ? 'chromium' : 'firefox', '--with-deps'])
  const result = spawnSync('npm', ['test', '--', ...args], { cwd: root, env, stdio: 'inherit', timeout: 18 * 60_000 })
  const journal = existsSync(path.join(root, 'artifacts/journal.json')) ? readJson(path.join(root, 'artifacts/journal.json')).results : {}
  const results = Object.fromEntries(expected.map((c) => [c.id, journal[c.id] ?? { outcome: 'missing' }]))
  const runtime = existsSync(env.TEST_RUNTIME_EVIDENCE ?? '') ? readFileSync(env.TEST_RUNTIME_EVIDENCE, 'utf8').trim().split('\n').filter(Boolean).flatMap(JSON.parse) : []
  let exit = result.status ?? 1
  if (result.error || plan.source !== sourceFingerprint(root) || expected.some((c) => results[c.id].outcome !== 'passed' || results[c.id].source !== c.source) || (bundle && !runtime.length)) exit = 1
  if (bundle) validateBundle(bundle, identity(), inspectedImages(bundle))
  save(path.join(out, 'receipts', `${arch}-${range?.name ?? task}.json`), { ...identity(), exit, results, runtime, images: bundle ? Object.fromEntries(imageNames.map((name) => [name, bundle.images[name].id])) : null })
  process.exitCode = exit
} else if (mode === 'gate') {
  const plan = currentPlan()
  verifyJobs(JSON.parse(process.env.CI_JOB_RESULTS ?? '{}'))
  const bundles = Object.fromEntries(architectures.map((a) => [a, readJson(path.join(out, `bundle-meta-${a}.json`))]))
  const receipts = readdirSync(path.join(out, 'receipts')).filter((n) => n.endsWith('.json')).map((n) => readJson(path.join(out, 'receipts', n)))
  verifyReceipts(plan, bundles, receipts)
  save(path.join(out, 'approved.json'), { source: plan.source, revision: plan.revision, planSha256: sha(readFileSync(planFile)), bundles })
} else if (mode === 'publish') {
  native()
  const plan = currentPlan(), approved = readJson(path.join(out, 'approved.json'))
  if (approved.planSha256 !== sha(readFileSync(planFile)) || approved.source !== plan.source || approved.revision !== plan.revision) throw new Error('the publication approval describes different source files')
  const bundle = await loadBundle(plan)
  if (JSON.stringify(bundle) !== JSON.stringify(approved.bundles[arch])) throw new Error('the publication image differs from the tested bundle')
  const entry = plan.publish[0], staging = `${entry.staging}-${arch}`
  const receipt = publishArchitecture(bundle.images.app.tag, staging, bundle.images.app.id)
  save(path.join(out, `published-${arch}.json`), { ...identity(), ...receipt })
} else if (mode === 'join') {
  const plan = currentPlan(), approved = readJson(path.join(out, 'approved.json'))
  if (approved.planSha256 !== sha(readFileSync(planFile)) || approved.source !== plan.source || approved.revision !== plan.revision) throw new Error('the join has a different test plan')
  const sources = architectures.map((a) => {
    const item = readJson(path.join(out, `published-${a}.json`))
    if (item.source !== plan.source || item.revision !== plan.revision || item.arch !== a || item.id !== approved.bundles[a].images.app.id || !item.digest.startsWith(`${plan.publish[0].repository}@sha256:`)) throw new Error('the published architecture is not the tested one')
    const manifest = jsonDocker(['buildx', 'imagetools', 'inspect', item.digest, '--raw'])
    if (manifest.config?.digest !== item.id) throw new Error('the registry serves a different image configuration')
    return item.digest
  })
  command('python3', ['tests/ci/metadata.py', 'archive', path.join(out, 'rebuild.json')])
  docker(['buildx', 'imagetools', 'create', ...plan.publish[0].tags.flatMap((tag) => ['-t', tag]), ...sources])
} else throw new Error(`unknown CI mode ${mode}`)
