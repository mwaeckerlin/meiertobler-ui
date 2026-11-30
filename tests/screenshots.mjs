// The screenshots of the README: the compose test stack with the fake SmartGuard and the recorder
// in PostgreSQL, three days of history seeded into the recorder's tables, then Chromium.
//   npm run screenshots   (writes doc/screenshots/*.png)
import { chromium } from '@playwright/test'
import { mkdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { run, compose, upBase, down, waitFor } from './stack.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const out = path.join(root, 'doc', 'screenshots')
const DAYS = 3
const STEP = 300
const BUCKET = 900

// the same daily curve as the fake SmartGuard, so the history and the live values meet
const curve = (t) => {
  const phase = 2 * Math.PI * t / 86400
  const outdoor = 4 + 6 * Math.sin(phase)
  const noise = (seed) => Math.sin(t / 977 + seed) * 0.3
  const r1 = (v) => Math.round(v * 10) / 10
  const dayStart = t - (t % 86400)
  const midday = (t - dayStart) > 11 * 3600 && (t - dayStart) < 14 * 3600
  return {
    'controller/1115': r1(outdoor + noise(1)),
    'controller/1106': 0,
    'controller/2053': 0,
    'controller/2703': midday ? 2 : 1,
    ...Object.fromEntries([1, 2].flatMap((i) => [
      [`1/${i}/1001`, r1(38 - 0.8 * outdoor + i + noise(i))],
      [`1/${i}/1002`, i === 2 ? null : r1(32 - 0.6 * outdoor + i + noise(i + 3))],
      [`1/${i}/5201`, 20.5], [`1/${i}/5202`, 24], [`1/${i}/5222`, 35], [`1/${i}/5223`, 25], [`1/${i}/5224`, 45], [`1/${i}/5225`, 20],
      [`1/${i}/5003`, 1], [`1/${i}/5004`, 0], [`1/${i}/5009`, 1]
    ])),
    '2/1/1001': r1(40 + 3 * Math.sin(3 * phase)),
    '3/1/1001': r1(48 + 4 * Math.sin(2 * phase)),
    '1007/1/1008': r1(30 + 2 * Math.sin(phase) + noise(7)),
    '1007/1/1009': r1(35 + 2 * Math.sin(phase) + noise(8)),
    '1007/1/1021': r1(47 + 4 * Math.sin(2 * phase)),
    '1007/1/1131': 50,
    '1007/1/1049': Math.round(11 + 2 * Math.sin(phase)),
    '1007/1/1050': Math.round(30 + 4 * Math.sin(phase)),
    '1007/1/1168': 0
  }
}

function seedSql (now) {
  const start = now - DAYS * 86400
  const values = []
  let hours = 1254 - DAYS * 16
  let cycles = 5237 - DAYS * 28
  for (let t = start - (start % STEP); t < now - 60; t += STEP) {
    // the compressor runs more when it is cold outside
    const running = (10 - (4 + 6 * Math.sin(2 * Math.PI * t / 86400))) / 20
    hours += STEP / 3600 * running
    cycles += STEP / 3600 * 1.2
    const sample = { ...curve(t), '1007/1/1033': Math.floor(hours), '1007/1/1038': Math.floor(cycles) }
    for (const [series, v] of Object.entries(sample)) values.push(`('${series}',${t},${v === null ? 'NULL' : v})`)
  }
  const current = now - (now % BUCKET)
  // the schema of the recorder (crates/server/src/recorder.rs), created before the service starts
  return [
    'BEGIN;',
    'CREATE TABLE IF NOT EXISTS history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t));',
    'CREATE TABLE IF NOT EXISTS history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket));',
    'CREATE TABLE IF NOT EXISTS history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL);',
    // version 1 has these three tables; the service adds the tables of version 2 when it starts
    "INSERT INTO history_meta (name, amount) VALUES ('schema_version', 1), ('aggregated_until', 0) ON CONFLICT (name) DO NOTHING;",
    'DELETE FROM history_raw; DELETE FROM history_aggregate;',
    ...Array.from({ length: Math.ceil(values.length / 1000) }, (_, i) =>
      `INSERT INTO history_raw (series, t, v) VALUES ${values.slice(i * 1000, (i + 1) * 1000).join(',')};`),
    `INSERT INTO history_aggregate (series, bucket, vmin, vavg, vmax, n) SELECT series, t - MOD(t, ${BUCKET}), MIN(v), AVG(v), MAX(v), COUNT(v) FROM history_raw WHERE t < ${current} GROUP BY series, t - MOD(t, ${BUCKET});`,
    `UPDATE history_meta SET amount = ${current} WHERE name = 'aggregated_until';`,
    'COMMIT;'
  ].join('\n')
}

async function shoot (page, name, target) {
  const file = path.join(out, `${name}.png`)
  await (target ?? page).screenshot({ path: file, ...(target ? {} : { fullPage: false }) })
  console.log('wrote', path.relative(root, file))
}

async function signIn (page, url, username, password) {
  await page.goto(url)
  await page.getByLabel('Benutzername').fill(username)
  await page.getByLabel('Passwort').fill(password)
  await page.getByRole('button', { name: 'Anmelden' }).click()
  await page.getByRole('heading', { level: 1, name: 'Übersicht' }).waitFor()
}

/** Waits until the overview has read every tile and drawn its graphs from the history. */
async function overviewReady (page) {
  await page.locator('.source[data-recorder="active"]').waitFor()
  await waitFor('tiles', async () => (await page.locator('.tile[data-state="loading"]').count()) === 0, 60)
  await page.locator('figure.chart svg path.series[d*="L"]').first().waitFor({ timeout: 60_000 })
  await page.locator('section.alarm[data-state="success"]').waitFor({ timeout: 60_000 })
  await page.evaluate(() => document.fonts.ready)
}

let state
try {
  mkdirSync(out, { recursive: true })
  for (const [command, args] of [['docker', ['compose', 'build']], ['docker', ['compose', '-f', 'tests/compose.yml', 'build', 'fake']]]) {
    if ((await run(command, args)).code !== 0) throw new Error(`${command} ${args.join(' ')} failed`)
  }
  state = await upBase({ identity: false })
  // the history is seeded before the service and its recorder start, so nothing writes beside it
  const seeded = await compose(state, ['exec', '-T', 'postgres', 'psql', '-q', '-v', 'ON_ERROR_STOP=1', '-U', 'recorder', '-d', 'history'],
    { input: seedSql(Math.floor(Date.now() / 1000)), quiet: true })
  if (seeded.code !== 0) throw new Error(`seeding the history failed: ${seeded.output}`)
  if ((await compose(state, ['up', '-d', 'app-postgres'])).code !== 0) throw new Error('app-postgres does not start')
  const app = `http://127.0.0.1:${state.ports.postgres}`
  await waitFor('app-postgres', async () => (await fetch(`${app}/healthz`)).ok, 120)

  const browser = await chromium.launch()
  try {
    const desktop = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'light', deviceScaleFactor: 1 })
    const page = await desktop.newPage()
    await signIn(page, app, state.username, state.password)
    await overviewReady(page)
    await shoot(page, 'overview')
    const chart = (title) => page.locator('figure.chart').filter({ has: page.getByRole('heading', { name: title, exact: true }) })
    await shoot(page, 'temperatures', chart('Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen'))
    await shoot(page, 'heating-curve', chart('Heiz-/Kühlkreis 50: Vorlauf gegen Aussentemperatur'))
    await page.getByRole('button', { name: '7 Tage' }).click()
    await page.locator('.source').filter({ hasText: 'Mittelwerte' }).waitFor()
    await chart('Laufstunden pro Tag').locator('path.fill').nth(1).waitFor()
    await shoot(page, 'compressor', page.locator('section.charts').filter({ has: page.getByRole('heading', { name: 'Verdichter pro Tag' }) }))

    await page.goto(`${app}/unit/1/1`)
    await page.locator('tr[data-datapoint="5201"] .reading').waitFor()
    await waitFor('unit page', async () => (await page.locator('tr[data-datapoint] [data-state="loading"]').count()) === 0, 60)
    const settings = page.locator('section.datapoints').filter({ has: page.getByRole('heading', { name: 'Einstellungen' }) })
    await settings.scrollIntoViewIfNeeded()
    await shoot(page, 'unit')
    const row = page.locator('tr[data-datapoint="5201"]')
    await row.locator('input[type="number"]').fill('21.5')
    await row.getByRole('button', { name: 'Speichern' }).click()
    await row.getByRole('alertdialog').waitFor()
    await shoot(page, 'write', row)
    // the change log: this write, and a change on the panel of the device that the next settings round sees
    await row.getByRole('button', { name: 'Bestätigen' }).click()
    await row.locator('.message.success').waitFor()
    const panel = await fetch(`http://127.0.0.1:${state.ports.fake}/_fake/panel`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ unit: '1/1', id: 5202, value: 23 })
    })
    if (!panel.ok) throw new Error(`the panel change of the fake failed: ${panel.status}`)
    await page.goto(`${app}/changes`)
    await waitFor('the change on the panel', async () => {
      if ((await page.locator('table.changes tr[data-origin="outside"]').count()) > 0) return true
      await page.reload()
      await page.locator('table.changes, [data-changes]').first().waitFor()
      return false
    }, 120)
    // the navigation lists the parts once the discovery of the newly loaded page has answered
    const navigation = () => page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' }).waitFor({ timeout: 60_000 })
    await navigation()
    await shoot(page, 'changes')
    await page.goto(`${app}/settings`)
    await page.locator('form[data-setting]').first().waitFor()
    await navigation()
    await page.evaluate(() => document.fonts.ready)
    await shoot(page, 'settings')
    await desktop.close()

    const dark = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'dark' })
    const night = await dark.newPage()
    await signIn(night, app, state.username, state.password)
    await overviewReady(night)
    await shoot(night, 'overview-dark')
    await dark.close()

    const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: 'de-CH', deviceScaleFactor: 2, isMobile: true, hasTouch: true })
    const small = await phone.newPage()
    await signIn(small, app, state.username, state.password)
    await overviewReady(small)
    await shoot(small, 'phone')
    await phone.close()
  } finally {
    await browser.close()
  }
} finally {
  if (state) await down()
}
