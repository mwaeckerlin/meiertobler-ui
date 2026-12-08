import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'
import { publishArchitecture } from './publication.mjs'

const digest = data => 'sha256:' + createHash('sha256').update(data).digest('hex')
const inspect = ref => execFileSync('docker', ['buildx', 'imagetools', 'inspect', ref, '--raw'])

// The operating system assigns a private loopback port. Distribution's own
// access log provides independent evidence of the requests made by Docker.
async function addressOf(registry, log) {
  for (let attempt = 0; attempt < 150; attempt++) {
    const content = readFileSync(log, 'utf8')
    const address = /listening on (127\.0\.0\.1:\d+)/.exec(content)
    if (address) return address[1]
    if (registry.exitCode !== null) throw new Error('The local registry failed to start: ' + content)
    await delay(100)
  }
  throw new Error('The local registry did not report its loopback address')
}

test('F14 Docker publishes both approved images without a pull after push and serves their common release index', async () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'smartguard-registry-'))
  const tagsToRemove = []
  let registry
  try {
    execFileSync('python3', ['tests/ci/install-publication-tool.py', dir], { stdio: 'inherit' })
    const config = path.join(dir, 'registry.json')
    writeFileSync(config, JSON.stringify({
      version: '0.1', log: { level: 'info', formatter: 'json' },
      storage: { filesystem: { rootdirectory: path.join(dir, 'storage') } },
      http: { addr: '127.0.0.1:0' }
    }))
    const log = path.join(dir, 'access.log')
    const fd = openSync(log, 'w')
    try {
      registry = spawn(path.join(dir, 'registry'), ['serve', config], {
        stdio: ['ignore', fd, fd], env: { ...process.env, OTEL_TRACES_EXPORTER: 'none' }
      })
    } finally { closeSync(fd) }
    const host = await addressOf(registry, log)
    const repository = host + '/test-' + randomUUID()
    const emptyTar = execFileSync('tar', ['-cf', '-', '--files-from', '/dev/null'])
    const receipts = []
    for (const arch of ['amd64', 'arm64']) {
      const local = repository + ':local-' + arch
      const staging = repository + ':staging-' + arch
      execFileSync('docker', ['image', 'import', '--platform', 'linux/' + arch, '-', local], { input: emptyTar })
      tagsToRemove.push(local, staging)
      const [image] = JSON.parse(execFileSync('docker', ['image', 'inspect', local]))
      assert.equal(image.Architecture, arch)
      const receipt = publishArchitecture(local, staging, image.Id)
      assert.equal(receipt.id, image.Id)
      assert.equal(receipt.digest.split('@')[0], repository)
      assert.match(receipt.digest.split('@')[1], /^sha256:[a-f0-9]{64}$/)
      receipts.push({ arch, ...receipt })
    }
    const requests = readFileSync(log, 'utf8').trim().split('\n').filter(line => line.startsWith('{')).map(line => JSON.parse(line))
    const pushes = requests.filter(record => record['http.request.method'] === 'PUT'
      && /\/manifests\/staging-(amd64|arm64)$/.test(record['http.request.uri']))
    assert.equal(new Set(pushes.map(record => record['http.request.uri'])).size, 2)
    assert.deepEqual(requests.filter(record => record['http.request.method'] === 'GET'
      && /\/(?:manifests\/|blobs\/sha256:)/.test(record['http.request.uri'])), [])

    // The join validates native manifests by immutable digest before combining them.
    const descriptors = []
    for (const receipt of receipts) {
      const raw = inspect(receipt.digest)
      const child = JSON.parse(raw)
      assert.equal(child.config.digest, receipt.id)
      assert.equal(repository + '@' + digest(raw), receipt.digest)
      descriptors.push({ mediaType: child.mediaType, size: raw.length, digest: digest(raw),
        platform: { os: 'linux', architecture: receipt.arch } })
    }
    const references = ['latest', '1.2.3', '20260101', '1.2.3-20260101'].map(tag => repository + ':' + tag)
    execFileSync('docker', ['buildx', 'imagetools', 'create',
      ...references.flatMap(tag => ['-t', tag]), ...receipts.map(receipt => receipt.digest)])
    const index = inspect(references[0])
    for (const ref of [...references.slice(1), repository + '@' + digest(index)]) assert.deepEqual(inspect(ref), index)
    const manifest = JSON.parse(index)
    assert.equal(manifest.schemaVersion, 2)
    assert.equal(manifest.manifests.length, descriptors.length)
    for (const expected of descriptors) {
      const served = manifest.manifests.find(child => child.digest === expected.digest)
      assert.ok(served, expected.digest)
      assert.equal(served.mediaType, expected.mediaType)
      assert.equal(served.size, expected.size)
      assert.equal(served.platform.os, expected.platform.os)
      assert.equal(served.platform.architecture, expected.platform.architecture)
    }
  } finally {
    if (registry && registry.exitCode === null && registry.signalCode === null) {
      const ended = once(registry, 'close')
      registry.kill()
      await ended
    }
    try {
      if (tagsToRemove.length) execFileSync('docker', ['image', 'rm', ...tagsToRemove], { stdio: 'inherit' })
    } finally { rmSync(dir, { recursive: true, force: true }) }
  }
})
