import { execFileSync } from 'node:child_process'
import path from 'node:path'

export function crateDirectory(name, cwd) {
  const { packages } = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--format-version', '1'], { cwd, encoding: 'utf8', maxBuffer: 32 * 1024 ** 2 }))
  const crate = packages.find((entry) => entry.name === name)
  if (!crate) throw new Error(`Cargo metadata does not contain ${name}`)
  return path.dirname(crate.manifest_path)
}
