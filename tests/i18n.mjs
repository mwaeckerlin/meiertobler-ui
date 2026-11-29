// Every translation key the frontend uses, and every error code the backend sends, exists in
// both languages; the key sets of both files are equal.
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const read = (file) => readFileSync(path.join(root, file), 'utf8')
const de = JSON.parse(read('crates/i18n/de.json'))
const en = JSON.parse(read('crates/i18n/en.json'))
const problems = []

for (const key of Object.keys(de)) if (!(key in en)) problems.push(`missing in en: ${key}`)
for (const key of Object.keys(en)) if (!(key in de)) problems.push(`missing in de: ${key}`)

const frontend = readdirSync(path.join(root, 'crates/frontend/src')).map((f) => read(`crates/frontend/src/${f}`)).join('\n')
const used = new Set([...frontend.matchAll(/"([a-z][a-z_]*\.[a-z_]+)"/g)].map((m) => m[1]))
for (const key of used) if (!(key in de)) problems.push(`used by the frontend, missing: ${key}`)

const backend = ['crates/server/src/error.rs', 'crates/server/src/app.rs'].map(read).join('\n')
const codes = new Set([...backend.matchAll(/(?:StatusCode::[A-Z_]+|gateway),\s*"([a-z_]+)"/g)].map((m) => m[1]))
if (codes.size < 15) problems.push(`only ${codes.size} error codes found in the backend`)
for (const code of [...codes, 'offline', 'service_unreachable']) if (!(`error.${code}` in de)) problems.push(`error code without text: ${code}`)
const signIn = [...read('crates/server/src/oidc.rs').matchAll(/=> "(oidc_[a-z_]+)"/g)].map((m) => m[1])
if (signIn.length < 5) problems.push(`only ${signIn.length} sign-in codes found in oidc.rs`)
for (const code of ['no_session', 'session_expired', 'device_login_refused', ...signIn]) if (!(`reason.${code}` in de)) problems.push(`login reason without text: ${code}`)
for (const reason of ['read_only', 'wrong_type', 'not_finite', 'below_minimum', 'above_maximum', 'not_an_option']) if (!(`refusal.${reason}` in de)) problems.push(`refusal without text: ${reason}`)
for (const field of ['deviceType', 'globalDeviceId', 'serialNumber', 'hardware', 'firmware', 'parameters']) if (!(`field.${field}` in de)) problems.push(`field without text: ${field}`)
for (const [key, value] of Object.entries(de)) if (value.includes('ß')) problems.push(`ß in de ${key}`)

if (problems.length) {
  console.error(problems.join('\n'))
  process.exit(1)
}
console.log(`i18n: ${Object.keys(de).length} keys in both languages, ${used.size} used by the frontend, ${codes.size} backend error codes`)
