import test from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { browserMatrix, browserRanges, selectBrowserRange, sourceFingerprint, validateBundle, verifyArchive, verifyBuildCache, verifyJobs, verifyReceipts, imageNames, architectures } from './protocol.mjs'
import { pushedReference } from './publication.mjs'

const id = (value) => `sha256:${value.repeat(64)}`
const fixture = () => {
  const inventory = [
    { id: 'docs', source: 'docs-source', requires: [] },
    { id: 'image:build', source: 'build-source', requires: [] },
    { id: 'e2e:chromium:a', source: 'browser-source', browser: true, project: 'chromium', requires: ['image:build'] },
    { id: 'e2e:firefox:b', source: 'browser-source', browser: true, project: 'firefox', requires: ['image:build'] }
  ]
  const plan = { revision: 'revision', source: 'source', inventory }
  const bundles = Object.fromEntries(architectures.map((arch) => [arch, { revision: plan.revision, source: plan.source, arch, archiveSha256: 'a'.repeat(64), images: Object.fromEntries(imageNames.map((name, i) => [name, { id: id(String(i + 1)), tag: name }])) }]))
  const receipts = architectures.map((arch) => ({ ...plan, arch, exit: 0, images: Object.fromEntries(imageNames.map((name) => [name, bundles[arch].images[name].id])), runtime: [{ name: 'app', id: bundles[arch].images.app.id, project: 'private-project', run: 'private-run' }], results: Object.fromEntries(inventory.filter((c) => c.id !== 'image:build').map((c) => [c.id, { source: c.source, outcome: 'passed' }])) }))
  return { plan, bundles, receipts }
}

test('F14 CI ranges preserve every browser case and reject impossible durations and duplicate IDs', () => {
  const cases = [
    { id: 'c1', browser: true, project: 'chromium' },
    { id: 'c2', browser: true, project: 'chromium' },
    { id: 'c3', browser: true, project: 'chromium' },
    { id: 'f1', browser: true, project: 'firefox' }
  ]
  const ranges = browserRanges(cases, { c1: 100, c2: 400, c3: 500, f1: 200 }, 600)
  assert.deepEqual(ranges.chromium.map((r) => r.ids), [['c1', 'c2'], ['c3']])
  assert.deepEqual(ranges.firefox[0].ids, ['f1'])
  assert.throws(() => browserRanges(cases, { c1: 601 }, 600), /exceeds/)
  assert.throws(() => browserRanges([...cases, cases[0]], {}), /exactly/)
  assert.throws(() => browserRanges(cases, {}, 0), /budget/)
})

test('F14 each architecture runs a complete browser matrix of up to 256 ranges', () => {
  const cases = Array.from({ length: 256 }, (_, i) => ({ id: String(i), browser: true, project: i < 128 ? 'chromium' : 'firefox' }))
  const ranges = browserRanges(cases, {}, 300)
  const entries = browserMatrix(ranges)
  assert.equal(entries.length, 256)
  assert.deepEqual(entries.flatMap(entry => selectBrowserRange(ranges, entry).ids), cases.map(c => c.id))
  assert.throws(() => browserRanges([...cases, { id: 'extra', browser: true, project: 'firefox' }], {}, 300), /matrix limit/)
})

test('F14 GitHub matrix jobs select the ordered browser cases from the saved plan when GitHub rounds a duration', () => {
  const chromium = ['first', 'middle', 'last'].map((id) => ({ id, browser: true, project: 'chromium' }))
  const firefox = { id: 'other', browser: true, project: 'firefox' }
  const ranges = browserRanges([chromium[0], firefox, ...chromium.slice(1)], { first: 194.2, middle: 194.2, last: 189.7, other: 10 })
  const saved = ranges.chromium[0]
  // In run 47722758852 the plan held 578.0999999999999 and GitHub passed 578.1.
  assert.equal(saved.seconds, 578.0999999999999)
  const oldMatrixEntry = { ...saved, seconds: 578.1 }
  assert.notEqual(JSON.stringify(oldMatrixEntry), JSON.stringify(saved))

  const matrix = JSON.parse(JSON.stringify(browserMatrix(ranges)))
  assert.deepEqual(matrix, [{ name: 'chromium-1' }, { name: 'firefox-1' }])
  for (const entry of matrix) {
    const selected = selectBrowserRange(ranges, entry)
    assert.equal(selected, entry.name === 'chromium-1' ? saved : ranges.firefox[0])
  }
  assert.deepEqual(saved.ids, ['first', 'middle', 'last'])
  for (const entry of [null, {}, { name: 'unplanned' }, oldMatrixEntry, { name: saved.name, from: 'other' },
    { name: saved.name, to: 'first' }, { name: saved.name, ids: ['last', 'middle', 'first'] },
    { name: saved.name, ids: ['first', 'other', 'last'] }]) {
    assert.throws(() => selectBrowserRange(ranges, entry), /browser range/)
  }
})

test('F14 the frontend build cache is bound to its stage, revision, source and architecture', () => {
  const expected = { stage: 'frontend', revision: 'revision', source: 'source', arch: 'arm64' }
  const indexSha256 = 'a'.repeat(64)
  const manifest = { ...expected, indexSha256 }
  verifyBuildCache(manifest, expected, indexSha256)
  for (const [field, value] of Object.entries({ stage: 'compiler', revision: 'other', source: 'other', arch: 'amd64' })) {
    assert.throws(() => verifyBuildCache({ ...manifest, [field]: value }, expected, indexSha256), new RegExp(field))
  }
  assert.throws(() => verifyBuildCache(manifest, expected, 'b'.repeat(64)), /index/)
})

test('F14 CI imports accept the recorded image IDs and refuse another architecture, source or image', () => {
  const { plan, bundles } = fixture()
  const manifest = bundles.amd64
  const inspected = Object.fromEntries(imageNames.map((name) => [name, { Id: manifest.images[name].id, Architecture: 'amd64', Os: 'linux', Config: { Labels: { 'org.opencontainers.image.revision': plan.revision, 'org.mwaeckerlin.source': plan.source } } }]))
  const expected = { ...plan, arch: 'amd64' }
  validateBundle(manifest, expected, inspected)
  assert.throws(() => validateBundle(manifest, { ...expected, arch: 'arm64' }, inspected), /arch/)
  assert.throws(() => validateBundle(manifest, { ...expected, source: 'other' }, inspected), /source/)
  const wrong = structuredClone(inspected)
  wrong.app.Id = id('f')
  assert.throws(() => validateBundle(manifest, expected, wrong), /image ID/)
  const wrongArch = structuredClone(inspected)
  wrongArch.app.Architecture = 'arm64'
  assert.throws(() => validateBundle(manifest, expected, wrongArch), /architecture/)
  assert.throws(() => validateBundle({ ...manifest, images: { app: manifest.images.app } }, expected, inspected), /inventory/)
})

test('F14 CI publication requires the entire inventory on both architectures and the exact tested images', () => {
  const good = fixture()
  assert.equal(verifyReceipts(good.plan, good.bundles, good.receipts), true)
  for (const alter of [
    (f) => { f.receipts.pop() },
    (f) => { delete f.receipts[0].results.docs },
    (f) => { f.receipts[0].results.docs.outcome = 'failed' },
    (f) => { f.receipts[0].results.docs.source = 'older' },
    (f) => { f.receipts.push(structuredClone(f.receipts[0])) },
    (f) => { f.receipts[0].images.app = id('f') },
    (f) => { f.receipts[0].runtime = [] },
    (f) => { f.receipts[0].runtime[0].id = id('f') },
    (f) => { f.receipts[0].runtime[0].name = 'foreign' },
    (f) => { f.receipts[0].exit = 1 },
    (f) => { f.bundles.arm64.revision = 'older' }
  ]) {
    const bad = fixture()
    alter(bad)
    assert.throws(() => verifyReceipts(bad.plan, bad.bundles, bad.receipts))
  }
})

test('F14 CI archive checks and required job results refuse altered archives and incomplete jobs', () => {
  const manifest = { archiveSha256: 'a'.repeat(64) }
  verifyArchive(manifest, manifest.archiveSha256)
  assert.throws(() => verifyArchive(manifest, 'b'.repeat(64)), /checksum/)
  assert.throws(() => verifyArchive({ archiveSha256: 'short' }, 'short'), /checksum/)
  const jobs = Object.fromEntries(['plan', 'bundle', 'source', 'core', 'contract', 'browser_amd64', 'browser_arm64'].map((name) => [name, { result: 'success' }]))
  verifyJobs(jobs)
  for (const arch of architectures) {
    for (const result of ['failure', 'cancelled', 'skipped']) assert.throws(() => verifyJobs({ ...jobs, [`browser_${arch}`]: { result } }), /did not succeed/)
  }
  const missing = { ...jobs }
  delete missing.core
  assert.throws(() => verifyJobs(missing), /did not succeed/)
})

test('F14 the actual publication check writes approval only for complete current-source results', (t) => {
  const here = path.dirname(fileURLToPath(import.meta.url))
  const workspace = path.join(path.dirname(path.dirname(here)), 'build', 'ci-tests')
  mkdirSync(workspace, { recursive: true })
  for (const variant of ['valid', 'missing result', 'changed source', 'failed job', 'different running image']) {
    const root = mkdtempSync(path.join(workspace, 'gate-'))
    t.after(() => rmSync(root, { recursive: true, force: true }))
    const scripts = path.join(root, 'tests', 'ci'), out = path.join(root, 'artifacts', 'ci')
    mkdirSync(scripts, { recursive: true })
    mkdirSync(path.join(out, 'receipts'), { recursive: true })
    for (const name of ['pipeline.mjs', 'protocol.mjs', 'publication.mjs']) copyFileSync(path.join(here, name), path.join(scripts, name))
    for (const args of [['init', '-q'], ['add', 'tests']]) assert.equal(spawnSync('git', args, { cwd: root }).status, 0)
    const data = fixture(), source = sourceFingerprint(root)
    data.plan.source = source
    for (const item of [...Object.values(data.bundles), ...data.receipts]) item.source = source
    if (variant === 'missing result') delete data.receipts[0].results.docs
    if (variant === 'different running image') data.receipts[0].runtime[0].id = id('f')
    writeFileSync(path.join(out, 'plan.json'), JSON.stringify(data.plan))
    for (const arch of architectures) writeFileSync(path.join(out, `bundle-meta-${arch}.json`), JSON.stringify(data.bundles[arch]))
    for (const receipt of data.receipts) writeFileSync(path.join(out, 'receipts', `${receipt.arch}.json`), JSON.stringify(receipt))
    const jobs = Object.fromEntries(['plan', 'bundle', 'source', 'core', 'contract', 'browser_amd64', 'browser_arm64'].map((name) => [name, { result: 'success' }]))
    if (variant === 'failed job') jobs.browser_arm64.result = 'failure'
    if (variant === 'changed source') appendFileSync(path.join(scripts, 'protocol.mjs'), '// changed source\n')
    const result = spawnSync(process.execPath, [path.join(scripts, 'pipeline.mjs'), 'gate'], { cwd: root, env: { ...process.env, GITHUB_ACTIONS: 'true', GITHUB_SHA: data.plan.revision, CI_JOB_RESULTS: JSON.stringify(jobs) }, encoding: 'utf8' })
    assert.equal(result.status === 0, variant === 'valid', `${variant}: ${result.stderr}`)
    if (variant === 'changed source') assert.match(result.stderr, /different source files/)
    assert.equal(existsSync(path.join(out, 'approved.json')), variant === 'valid', variant)
  }
})

test('F14 publication accepts only the Docker push receipt for the exact staging tag', () => {
  const staging = 'localhost:5000/heating:latest-run47981242641-amd64'
  const hash = id('a')
  const receipt = `latest-run47981242641-amd64: digest: ${hash} size: 1562`
  const layers = '164f59: Layer already exists\r\n1ab544: Pushed'
  assert.equal(pushedReference(staging, `${layers}\n${receipt}\n`), 'localhost:5000/heating@' + hash)
  for (const wrong of [
    layers, receipt.replace('amd64', 'arm64'), receipt.replace('size: 1562', 'size: 0'),
    receipt.replace(hash, 'sha256:1234'), receipt + '\n' + receipt.replace(hash, id('b'))
  ]) assert.throws(() => pushedReference(staging, wrong), /digest/)
})
