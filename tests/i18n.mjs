// Every translation key the frontend uses, and every error code the backend sends, exists in
// every language; the key sets of all files are equal.
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { crateDirectory } from './library-path.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const read = (file) => readFileSync(path.join(root, file), 'utf8')
function rustSources(directory) {
  return readdirSync(path.join(root, directory), { recursive: true })
    .filter((name) => name.endsWith('.rs'))
    .map((name) => read(path.join(directory, name)))
}
const de = JSON.parse(read('crates/i18n/de.json'))
const languages = Object.fromEntries(['de', 'fr', 'it', 'en'].map((code) => [code, JSON.parse(read(`crates/i18n/${code}.json`))]))
const problems = []

for (const [code, table] of Object.entries(languages)) {
  for (const key of Object.keys(de)) if (!(key in table)) problems.push(`missing in ${code}: ${key}`)
  for (const key of Object.keys(table)) if (!(key in de)) problems.push(`only in ${code}: ${key}`)
}

const frontend = rustSources('crates/frontend/src').join('\n')
const used = new Set([...frontend.matchAll(/"([a-z][a-z_]*\.[a-z_]+)"/g)].map((m) => m[1]))
for (const key of used) if (!(key in de)) problems.push(`used by the frontend, missing: ${key}`)

// the keys of ui-kit (`ui.…`): the kit lists them in KEYS; every key its sources or the pages use
// is listed there, and every listed key has a text
const uiSource = path.relative(root, path.join(crateDirectory('mrw-ui', root), 'src'))
const kitSources = rustSources(uiSource)
const deviceKeys = read(path.join(uiSource, 'lib.rs')).split('pub const DEVICE_KEYS')[1].split('];')[0]
for (const [, key] of deviceKeys.matchAll(/"([a-z_.]+)"/g)) {
  for (const [code, dictionary] of Object.entries(languages)) {
    if (!dictionary[key]?.trim()) problems.push(`shared device key without text in ${code}: ${key}`)
  }
}
const kitKeys = new Set([...read(path.join(uiSource, 'lib.rs')).split('pub const KEYS')[1].matchAll(/"(ui\.[a-z_.]+)"/g)].map((m) => m[1]))
if (kitKeys.size < 40) problems.push(`only ${kitKeys.size} keys in ui-kit KEYS`)
for (const key of kitKeys) if (!(key in de)) problems.push(`ui-kit key without text: ${key}`)
const kitUsed = new Set([...[...kitSources, frontend].join('\n').matchAll(/"(ui\.[a-z_]+\.[a-z_]+)"/g)].map((m) => m[1]))
for (const key of kitUsed) if (!kitKeys.has(key)) problems.push(`ui key used but not in ui-kit KEYS: ${key}`)
// keys built at run time: the names and sentences of the levels and the sizes
for (const level of ['beginner', 'standard', 'expert']) for (const key of [`ui.level.${level}`, `ui.level.${level}_text`]) if (!kitKeys.has(key)) problems.push(`level key not in KEYS: ${key}`)

// the glossary: ui-kit looks up `abbr.<word>` for every word the frontend installs from the keys of the dictionaries
const glossary = Object.keys(de).filter((key) => key.startsWith('abbr.'))
if (glossary.length === 0) problems.push('no abbreviation has a key abbr.<word>')
if (!read('crates/frontend/src/main.rs').includes('install_glossary(i18n::abbreviations())')) problems.push('the frontend does not install the glossary of the dictionaries')
if (!read(path.join(uiSource, 'text.rs')).includes('format!("abbr.{word}")')) problems.push('ui-kit does not look up the expansion under abbr.<word>')
for (const [code, table] of Object.entries(languages)) {
  for (const key of glossary) if (table[key] === key.slice('abbr.'.length)) problems.push(`${code} ${key} repeats the abbreviation`)
}

const backend = ['crates/server/src/error.rs', 'crates/server/src/app.rs', 'crates/server/src/energy_api.rs', 'crates/server/src/view_api.rs', 'crates/server/src/settings_api.rs', 'crates/server/src/export.rs', 'crates/server/src/export/jobs.rs'].map(read).join('\n')
const codes = new Set([...backend.matchAll(/(?:StatusCode::[A-Z_]+|gateway),\s*"([a-z_]+)"/g)].map((m) => m[1]))
// the refusals of the energy settings name their code in the catalogue
for (const m of read('crates/catalogue/src/energy.rs').matchAll(/=> "(energy_[a-z_]+)"/g)) codes.add(m[1])
if (codes.size < 15) problems.push(`only ${codes.size} error codes found in the backend`)
for (const code of [...codes, 'offline', 'service_unreachable']) if (!(`error.${code}` in de)) problems.push(`error code without text: ${code}`)
const signIn = [...read(path.relative(root, path.join(crateDirectory('mrw-web', root), 'src/oidc.rs'))).matchAll(/=> "(oidc_[a-z_]+)"/g)].map((m) => m[1])
if (signIn.length < 5) problems.push(`only ${signIn.length} sign-in codes found in oidc.rs`)
for (const code of ['session_expired', 'device_login_refused', ...signIn]) if (!(`reason.${code}` in de)) problems.push(`login reason without text: ${code}`)
for (const reason of ['read_only', 'wrong_type', 'not_finite', 'below_minimum', 'above_maximum', 'not_an_option']) if (!(`refusal.${reason}` in de)) problems.push(`refusal without text: ${reason}`)
for (const field of ['deviceType', 'globalDeviceId', 'serialNumber', 'hardware', 'firmware', 'parameters']) if (!(`field.${field}` in de)) problems.push(`field without text: ${field}`)
for (const [code, table] of Object.entries(languages)) {
  for (const [key, value] of Object.entries(table)) if (value.includes('ß')) problems.push(`ß in ${code} ${key}`)
}

if (problems.length) {
  console.error(problems.join('\n'))
  process.exit(1)
}
console.log(`i18n: ${Object.keys(de).length} keys in ${Object.keys(languages).length} languages, ${used.size} used by the frontend, ${codes.size} backend error codes`)
