import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import test from 'node:test'

// Resolve the same Compose file as npm start, without creating containers or contacting a device.
test('sample startup selects the device in the environment or the simulator and its own storage', t => {
  const directory = mkdtempSync(path.join(tmpdir(), 'smartguard-compose-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const envFile = path.join(directory, '.env')
  const device = 'https://controller.example.invalid'
  const pin = '12'.repeat(32)
  const project = 'smartguard-start-contract'
  const config = (dotenv, deviceOverride) => {
    writeFileSync(envFile, dotenv)
    const env = { ...process.env, SMARTGUARD_CERT_SHA256: pin }
    delete env.SMARTGUARD_URL
    if (deviceOverride !== undefined) env.SMARTGUARD_URL = deviceOverride
    const args = ['compose', '-p', project, '--env-file', envFile, '-f', 'docker-compose.yml', 'config', '--format', 'json']
    return JSON.parse(execFileSync('docker', args, { encoding: 'utf8', env }))
  }
  const sources = model => [
    ['meiertobler-ui', '/data'],
    ['meiertobler-ui-db', '/var/lib/mysql']
  ].map(([service, target]) => model.volumes[model.services[service].volumes.find(mount => mount.target === target).source].name)

  for (const real of [config('', device), config(`SMARTGUARD_URL=${device}\n`)]) {
    assert.deepEqual(Object.keys(real.services).sort(), ['meiertobler-ui', 'meiertobler-ui-db'])
    assert.equal(real.services['meiertobler-ui'].environment.SMARTGUARD_URL, device)
    assert.equal(real.services['meiertobler-ui'].environment.SMARTGUARD_CERT_SHA256, pin)
    assert.deepEqual(sources(real), [`${project}_data`, `${project}_db-data`])
  }
  for (const demo of [config(''), config(`SMARTGUARD_URL=${device}\n`, '')]) {
    const app = demo.services['meiertobler-ui']
    const simulator = demo.services['smartguard-simulator']
    assert.equal(app.environment.SMARTGUARD_URL, 'https://smartguard-simulator:8443')
    assert.equal(app.environment.SMARTGUARD_CERT_SHA256, '')
    assert.ok(app.depends_on['smartguard-simulator'])
    assert.ok(app.depends_on['meiertobler-ui-db'])
    assert.equal(simulator.build.target, 'fake')
    assert.deepEqual(simulator.ports ?? [], [])
    assert.equal(simulator.environment.FAKE_USERNAME, 'demo')
    assert.equal(simulator.environment.FAKE_PASSWORD, 'demo')
    assert.deepEqual(sources(demo), [`${project}_simulator-data`, `${project}_simulator-db-data`])
    assert.deepEqual(Object.keys(demo.volumes).sort(), ['simulator-data', 'simulator-db-data', 'simulator-trust'])
  }
})
