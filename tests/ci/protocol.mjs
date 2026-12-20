import { createHash } from 'node:crypto'
import { readFileSync, lstatSync, readlinkSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import path from 'node:path'

export const architectures = ['amd64', 'arm64']
export const imageNames = ['app', 'fake', 'store-tests', 'authentik']
export const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')
export const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'))

export function sourceFingerprint(root) {
  const names = execFileSync('git', ['ls-files', '-z', '--cached'], { cwd: root, encoding: 'utf8' }).split('\0').filter(Boolean).sort()
  const hash = createHash('sha256')
  for (const name of names) {
    if (/(^|\/)(?:\.env(?:\..*)?|.*\.(?:key|pem|p12|pfx))$/.test(name) && !name.endsWith('.sample')) continue
    const file = path.join(root, name)
    const info = lstatSync(file)
    hash.update(name).update('\0').update(String(info.mode)).update('\0')
    hash.update(info.isSymbolicLink() ? readlinkSync(file) : readFileSync(file)).update('\0')
  }
  if (!names.length) throw new Error('the source inventory is empty')
  return hash.digest('hex')
}

export function browserRanges(inventory, durations, budget = 600, fallback = 300) {
  if (budget <= 0 || fallback <= 0 || !Number.isFinite(budget + fallback)) throw new Error('invalid CI duration budget')
  const ranges = { chromium: [], firefox: [] }
  for (const project of Object.keys(ranges)) {
    const cases = inventory.filter((c) => c.browser && c.project === project)
    if (!cases.length) throw new Error(`no browser cases for ${project}`)
    let group = [], seconds = 0
    const finish = () => {
      if (group.length) ranges[project].push({ name: `${project}-${ranges[project].length + 1}`, ids: group.map((c) => c.id), from: group[0].id, to: group.at(-1).id, seconds })
      group = []; seconds = 0
    }
    for (const c of cases) {
      const duration = Math.max(1, durations[c.id] ?? fallback)
      if (!Number.isFinite(duration) || duration > budget) throw new Error(`${c.id} exceeds the ${budget}s shard budget`)
      if (seconds + duration > budget) finish()
      group.push(c); seconds += duration
    }
    finish()
  }
  if (Object.values(ranges).flat().length > 256) throw new Error('the browser ranges exceed the per-architecture workflow matrix limit')
  const expected = inventory.filter((c) => c.browser).map((c) => c.id).sort()
  const actual = Object.values(ranges).flatMap((groups) => groups.flatMap((g) => g.ids)).sort()
  if (JSON.stringify(expected) !== JSON.stringify(actual) || new Set(actual).size !== actual.length) throw new Error('the browser ranges do not cover the inventory exactly')
  return ranges
}

export function browserMatrix(ranges) {
  return Object.values(ranges).flat().map(({ name }) => ({ name }))
}

export function selectBrowserRange(ranges, entry) {
  if (entry && Object.keys(entry).length === 1 && typeof entry.name === 'string') {
    const selected = Object.values(ranges).flat().find((range) => range.name === entry.name)
    if (selected) return selected
  }
  throw new Error('the browser range is not in the source plan')
}

export function verifyBuildCache(manifest, expected, indexSha256) {
  for (const field of ['stage', 'revision', 'source', 'arch']) {
    if (manifest[field] !== expected[field]) throw new Error(`the build cache has a different ${field}`)
  }
  if (manifest.indexSha256 !== indexSha256) throw new Error('the build cache index differs')
}

export function validateBundle(manifest, expected, inspected) {
  for (const field of ['revision', 'source', 'arch']) if (manifest[field] !== expected[field]) throw new Error(`the image bundle has a different ${field}`)
  if (!architectures.includes(manifest.arch) || !/^[a-f0-9]{64}$/.test(manifest.archiveSha256 ?? '')) throw new Error('invalid bundle architecture or archive digest')
  if (JSON.stringify(Object.keys(manifest.images ?? {}).sort()) !== JSON.stringify([...imageNames].sort())) throw new Error('the image bundle has an incomplete image inventory')
  for (const name of imageNames) {
    const image = manifest.images[name]
    const actual = inspected[name]
    if (!/^sha256:[a-f0-9]{64}$/.test(image.id ?? '') || actual?.Id !== image.id) throw new Error(`${name} has a different image ID`)
    if (actual.Architecture !== manifest.arch || actual.Os !== 'linux') throw new Error(`${name} has a different architecture`)
    if (actual.Config?.Labels?.['org.opencontainers.image.revision'] !== manifest.revision || actual.Config?.Labels?.['org.mwaeckerlin.source'] !== manifest.source) throw new Error(`${name} has different source labels`)
  }
}

export function verifyArchive(manifest, digest) {
  if (!/^[a-f0-9]{64}$/.test(manifest.archiveSha256 ?? '') || digest !== manifest.archiveSha256) throw new Error('the image archive checksum differs')
}

export function verifyJobs(jobs) {
  const required = ['plan', 'bundle', 'source', 'core', 'contract', ...architectures.map(arch => `browser_${arch}`)]
  if (JSON.stringify(Object.keys(jobs).sort()) !== JSON.stringify(required.sort()) || Object.values(jobs).some((job) => job.result !== 'success')) throw new Error('a required CI job did not succeed')
}

export function verifyReceipts(plan, bundles, receipts) {
  const cases = plan.inventory.filter((c) => c.id !== 'image:build')
  const expected = new Map(cases.map((c) => [c.id, c.source]))
  if (!expected.size || expected.size !== cases.length) throw new Error('the test inventory is empty or duplicated')
  for (const arch of architectures) {
    if (!bundles[arch] || bundles[arch].source !== plan.source || bundles[arch].revision !== plan.revision || bundles[arch].arch !== arch) throw new Error(`missing or foreign ${arch} bundle`)
    const seen = new Set()
    for (const receipt of receipts.filter((r) => r.arch === arch)) {
      if (receipt.source !== plan.source || receipt.revision !== plan.revision || receipt.exit !== 0) throw new Error(`failed or foreign ${arch} receipt`)
      for (const [id, result] of Object.entries(receipt.results)) {
        if (id === 'image:build') continue
        if (!expected.has(id) || seen.has(id) || result.outcome !== 'passed' || result.source !== expected.get(id)) throw new Error(`missing, duplicate, failed or foreign test ${arch}:${id}`)
        const c = cases.find((c) => c.id === id)
        if (c.requires.includes('image:build')) {
          for (const name of imageNames) if (receipt.images?.[name] !== bundles[arch].images[name].id) throw new Error(`${arch}:${id} used a different ${name} image`)
          if (!receipt.runtime?.length || receipt.runtime.some((entry) => !imageNames.includes(entry.name) || entry.id !== bundles[arch].images[entry.name].id || !entry.project || !entry.run)) throw new Error(`${arch}:${id} has no matching running image evidence`)
        }
        seen.add(id)
      }
    }
    if (seen.size !== expected.size) throw new Error(`${arch}: ${expected.size - seen.size} tests have no passing result`)
  }
  if (receipts.some((r) => !architectures.includes(r.arch))) throw new Error('a receipt names an unknown architecture')
  return true
}
