import { execFileSync } from 'node:child_process'

export function pushedReference(staging, output) {
  const colon = staging.lastIndexOf(':')
  const prefix = staging.slice(colon + 1) + ': digest: '
  const receipts = output.split(/[\r\n]+/).map((line) => line.trim()).filter((line) => line.startsWith(prefix))
  const match = receipts.length === 1 && /^(sha256:[0-9a-f]{64}) size: [1-9][0-9]*$/.exec(receipts[0].slice(prefix.length))
  if (!match) throw new Error(`Docker did not confirm a unique manifest digest for ${staging}`)
  return staging.slice(0, colon) + '@' + match[1]
}

export function publishArchitecture(localTag, staging, expectedId) {
  execFileSync('docker', ['tag', localTag, staging], { stdio: 'inherit' })
  const id = execFileSync('docker', ['image', 'inspect', '--format', '{{.Id}}', staging], { encoding: 'utf8' }).trim()
  if (id !== expectedId) throw new Error('the image tagged for publication differs from the approved image')
  const output = execFileSync('docker', ['push', staging], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 * 1024 * 1024 })
  const digest = pushedReference(staging, output)
  console.log(`Pushed ${staging} as ${digest}`)
  return { id, digest }
}
