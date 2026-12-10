// The screenshots of the README: the compose test stack with the fake SmartGuard and the recorder
// in PostgreSQL, three days of history seeded into the recorder's tables, then Chromium.
//   npm run screenshots          (writes doc/screenshots/*.png)
//   npm run screenshots -- --components   (the system component and offline controller)
//   npm run screenshots:review   (the pages of the review in both browsers, themes and widths, into
//                                 build/screenshots, with REVISION.txt; tests/review/screenshots.spec.ts)
import { chromium, expect } from '@playwright/test'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { run, compose, upBase, waitFor, session, buildImages, browserEnvironment, failure, stopStatus } from './stack.mjs'
import { captureCompressorCharts } from './compressor-screenshot.mjs'
import { withExpandedApp } from './screenshot-layout.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const review = process.argv.includes('--review')
const components = process.argv.includes('--components')
const readmeOut = path.join(root, 'doc', 'screenshots')
const previewOut = path.join(root, 'build', 'screenshots')
let out = readmeOut
let staging
const captured = new Set()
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
  // the counters of the fake at the transition: the last seeded value is exactly this, so the first live reading adds no jump
  const LIVE_HOURS = 1254
  const LIVE_CYCLES = 5237
  const times = []
  for (let t = start - (start % STEP); t < now - 60; t += STEP) times.push(t)
  // the compressor runs more when it is cold outside
  const hourStep = (t) => STEP / 3600 * ((10 - (4 + 6 * Math.sin(2 * Math.PI * t / 86400))) / 20)
  const cycleStep = STEP / 3600 * 1.2
  let hoursLeft = times.reduce((sum, t) => sum + hourStep(t), 0)
  let cyclesLeft = times.length * cycleStep
  for (const t of times) {
    hoursLeft -= hourStep(t)
    cyclesLeft -= cycleStep
    // cumulative and non-decreasing, ending at the live value; what is left of the integral is subtracted from it
    const hours = LIVE_HOURS - Math.max(0, hoursLeft)
    const cycles = LIVE_CYCLES - Math.max(0, cyclesLeft)
    const sample = { ...curve(t), '1007/1/1033': Math.floor(hours + 1e-6), '1007/1/1038': Math.floor(cycles + 1e-6) }
    for (const [series, v] of Object.entries(sample)) values.push(`('${series}',${t},${v === null ? 'NULL' : v})`)
  }
  const current = now - (now % BUCKET)
  // the schema of the recorder (crates/server/src/recorder.rs), created before the service starts
  return [
    'BEGIN;',
    'CREATE TABLE IF NOT EXISTS history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t));',
    'CREATE TABLE IF NOT EXISTS history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket));',
    'CREATE TABLE IF NOT EXISTS history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL);',
    'CREATE TABLE IF NOT EXISTS recorder_timing (since BIGINT NOT NULL PRIMARY KEY, interval_seconds BIGINT NOT NULL, keepalive_seconds BIGINT NOT NULL);',
    // version 1 has these three tables; the service adds the tables of version 2 when it starts
    "INSERT INTO history_meta (name, amount) VALUES ('schema_version', 1), ('aggregated_until', 0) ON CONFLICT (name) DO NOTHING;",
    'DELETE FROM history_raw; DELETE FROM history_aggregate;',
    `INSERT INTO recorder_timing (since,interval_seconds,keepalive_seconds) VALUES (${times[0]},${STEP},${STEP}) ON CONFLICT (since) DO NOTHING;`,
    ...Array.from({ length: Math.ceil(values.length / 1000) }, (_, i) =>
      `INSERT INTO history_raw (series, t, v) VALUES ${values.slice(i * 1000, (i + 1) * 1000).join(',')};`),
    `INSERT INTO history_aggregate (series, bucket, vmin, vavg, vmax, n) SELECT series, t - MOD(t, ${BUCKET}), MIN(v), AVG(v), MAX(v), COUNT(v) FROM history_raw WHERE t < ${current} GROUP BY series, t - MOD(t, ${BUCKET});`,
    `UPDATE history_meta SET amount = ${current} WHERE name = 'aggregated_until';`,
    'COMMIT;'
  ].join('\n')
}

async function capture (target, name, options = {}) {
  const file = path.join(out, `${name}.png`)
  await target.screenshot({ path: file, animations: 'disabled', ...options })
  captured.add(path.basename(file))
  console.log('wrote', path.relative(root, file))
}

function checkReadmeCaptures () {
  const readme = readFileSync(path.join(root, 'README.md'), 'utf8')
  const linked = [...readme.matchAll(/doc\/screenshots\/([\w.-]+\.png)/g)].map(match => match[1])
  if (linked.length === 0) throw new Error('the README contains no screenshots')
  const missing = linked.filter(name => !captured.has(name))
  if (missing.length) throw new Error(`README screenshots missing from this capture: ${missing.join(', ')}`)
  return [...new Set(linked)]
}

async function shoot (page, name, target) {
  await page.mouse.move(0, 0)
  await capture(target ?? page, name)
}

/** The area that holds all of the elements, for example a row and the popover at its button. */
async function shootArea (page, name, targets) {
  const boxes = await Promise.all(targets.map((t) => t.boundingBox()))
  const left = Math.min(...boxes.map((b) => b.x))
  const top = Math.min(...boxes.map((b) => b.y))
  const right = Math.max(...boxes.map((b) => b.x + b.width))
  const bottom = Math.max(...boxes.map((b) => b.y + b.height))
  const scroll = await page.evaluate(() => ({ x: scrollX, y: scrollY }))
  await capture(page, name, { fullPage: true, clip: { x: left + scroll.x, y: top + scroll.y, width: right - left, height: bottom - top } })
}

/** build/screenshots/REVISION.txt: the source state the screenshots show. */
function writeRevision () {
  const git = (args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' }).stdout.trim()
  const files = git(['status', '--short', '--', '.', ':!build'])
  writeFileSync(path.join(root, 'build', 'screenshots', 'REVISION.txt'), [
    `Commit: ${git(['rev-parse', '--short', 'HEAD'])}`,
    `State: ${files ? 'working tree with uncommitted changes' : 'clean working tree'}`,
    ...(process.env.CAPTURE_SKIP ? [`PARTIAL capture: the views ${process.env.CAPTURE_SKIP} were left out (CAPTURE_SKIP)`] : []),
    '',
    'Changed files (git status --short):',
    files,
    ''
  ].join('\n'))
  console.log('wrote build/screenshots/REVISION.txt')
}

async function signIn (page, url, username, password) {
  await page.goto(url)
  await page.getByLabel('Benutzername').fill(username)
  await page.getByLabel('Passwort').fill(password)
  await page.getByRole('button', { name: 'Anmelden' }).click()
  await page.getByRole('heading', { level: 1, name: 'Übersicht' }).waitFor()
}

async function componentScreenshot (page, app) {
  await page.goto(`${app}/unit/1/1`)
  await page.locator('tr[data-datapoint="5201"] .reading').waitFor()
  await waitFor('unit page', async () => (await page.locator('tr[data-datapoint] [data-state="loading"]').count()) === 0, 60)
  await expect(page.locator('header.top button.status')).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await expect(page.locator('section.unit .device-heading h1')).toBeInViewport()
  await shoot(page, 'unit')
}

async function offlineScreenshot (page, app) {
  await page.goto(`${app}/controller`)
  const outdoor = page.locator('tr[data-datapoint="1115"]')
  await expect(outdoor.locator('.reading')).toBeVisible()
  await expect(page.locator('header.top button.status')).toHaveAttribute('data-state', 'ok')
  const context = page.context()
  await context.setOffline(true)
  try {
    await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
    await expect(page.locator('header.top button.status')).toContainText('Server offline', { timeout: 30_000 })
    await expect(outdoor.locator('.reading[data-state="stale"]')).toBeVisible()
    await expect(outdoor.locator('time[datetime]')).toBeVisible()
    await page.locator('main').evaluate(main => main.scrollTo({ top: 0, behavior: 'instant' }))
    await expect(page.locator('section.unit .device-heading h1')).toBeInViewport()
    await shoot(page, 'offline')
  } finally {
    await context.setOffline(false)
  }
}

/** Waits until the overview has read every card and drawn its graphs from the history, and the status of the header is in order. */
async function overviewReady (page) {
  await expect(page.locator('.overview .period-control .period-date time')).toHaveAttribute('datetime', /^\d{4}-\d{2}-\d{2}$/, { timeout: 30_000 })
  await page.locator('section.board .slot').first().waitFor({ timeout: 60_000 })
  await waitFor('cards', async () => (await page.locator('.slot .card[data-state="loading"]').count()) === 0, 60)
  await expect(page.locator('.board').getByRole('img', { name: /wird gelesen/i })).toHaveCount(0, { timeout: 60_000 })
  await expect(page.locator('[data-card="chart:circuit:1/1"]').getByRole('heading')).toHaveText('50 FBH Haus: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  await page.locator('figure.chart svg path.series[d*="L"]').first().waitFor({ timeout: 60_000 })
  await page.locator('header.top .status[data-state="ok"]').waitFor({ timeout: 60_000 })
  await page.evaluate(() => document.fonts.ready)
}

const dashboardGroup = (page, group) => page.locator(`.board-cards[data-row="dashboard"] > .board-group[data-card-group="${group}"]`)

/** Verify the size and outer surfaces of both card groups, including each tile's heading and controls. */
async function dashboardGeometry (page) {
  const geometry = await page.locator('.board-cards[data-row="dashboard"]').evaluate(board => {
    const groups = Array.from(board.querySelectorAll(':scope > .board-group:not([hidden])'), group => ({
      key: group.dataset.cardGroup,
      slots: Array.from(group.querySelectorAll(':scope > .slot'), slot => {
        const rect = slot.getBoundingClientRect()
        const content = slot.querySelector(':scope > .card-body')
        const heading = slot.querySelector(':scope > .card-heading')
        const bottom = Math.max(rect.bottom, content.getBoundingClientRect().bottom, heading.getBoundingClientRect().bottom)
        return { key: slot.dataset.card, x: rect.left, y: rect.top, w: rect.width, h: rect.height, bottom }
      })
    }))
    const slots = groups.flatMap(group => group.slots)
    const overlaps = []
    for (const [i, a] of slots.entries()) for (const b of slots.slice(i + 1)) {
      if (Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.y, b.y) > 1) {
        overlaps.push([a.key, b.key])
      }
    }
    const examples = slots.filter(s => ['outdoor', 'circuit:1/1', 'chart:circuit:1/1'].includes(s.key))
      .map(s => `${s.key}=${Math.round(s.w)}×${Math.round(s.h)}`)
    return { width: window.innerWidth, examples, overlaps, groups }
  })
  console.log(`Dashboard ${geometry.width}px: ${geometry.examples.join(', ')}`)
  expect(geometry.overlaps, 'adjacent tile surfaces and their controls do not overlap').toEqual([])
  expect(geometry.groups.map(group => group.key)).toEqual(['values', 'history'])
  for (const { key, slots } of geometry.groups) {
    const widths = slots.map(slot => slot.w)
    const heights = slots.map(slot => slot.h)
    expect(Math.max(...widths) - Math.min(...widths), `${key} cards have the same width`).toBeLessThanOrEqual(1)
    expect(Math.max(...heights) - Math.min(...heights), `${key} cards have the same height`).toBeLessThanOrEqual(1)
  }
  if (geometry.width === 1720) {
    const [readings, charts] = geometry.groups
    expect(Math.min(...readings.slots.map(slot => slot.w)), 'every reading on the large dashboard has room for its name and value').toBeGreaterThanOrEqual(309)
    expect(Math.min(...charts.slots.map(slot => slot.w)), 'every large dashboard chart has the requested plot width').toBeGreaterThanOrEqual(650)
  }
}

/** A returning user's compact value cards, first during a device read and then with the completed readings. */
async function largeDashboard (browser, app, state) {
  const viewport = { width: 1720, height: 1440 }
  const profile = await browser.newContext({ viewport, locale: 'de-CH' })
  const customer = await browser.newContext({ viewport, locale: 'de-CH' })
  let resume
  const waiting = new Promise(resolve => { resume = resolve })
  try {
    await signIn(await profile.newPage(), app, state.username, state.password)
    const session = await (await profile.request.get(`${app}/api/session`)).json()
    const headers = { 'x-csrf-token': session.csrf }
    const original = await (await profile.request.get(`${app}/api/view`)).json()
    const compact = ['pump:1007/1', 'circuit:1/1', 'circuit:1/2', 'grid']
    const layout = {
      ...original.layout, version: 3, chosen: true,
      size: Object.fromEntries(compact.map(key => [key, 'small'])),
      order: { dashboard: ['outdoor', 'hot_water', 'cost', ...compact] },
      circuits: {
        '1/1': { name: 'Schwimmbad im Nebengebäude', role: 'pool' },
        '1/2': { name: 'Fussbodenheizung im Wohngebäude', role: 'building' }
      },
      unit_names: { '1007/1': 'Wärmepumpe im Technikraum' }
    }
    const save = data => profile.request.post(`${app}/api/view`, { headers, data })
    expect((await save({ level: 'standard', layout })).ok()).toBe(true)
    try {
      const page = await customer.newPage()
      await page.routeWebSocket('**/api/live', socket => socket.close())
      await page.route(/\/api\/units\/1\/2\/datapoints\/1001$/, async route => {
        await waiting
        await route.continue()
      })
      await signIn(page, app, state.username, state.password)
      const pool = page.locator('[data-card="circuit:1/1"]')
      const building = page.locator('[data-card="circuit:1/2"]')
      await expect(pool.getByRole('heading')).toHaveText(layout.circuits['1/1'].name)
      await expect(building.getByRole('heading')).toHaveText(layout.circuits['1/2'].name)
      await expect(pool.locator('dd').first()).toContainText(/\d[.,]\d+\s*°C/)
      await expect(building.locator('.card')).toHaveAttribute('data-state', 'loading')
      await expect(building.getByRole('img', { name: /wird gelesen/i }).first()).toHaveText('…')
      await page.locator('[data-card="chart:outdoor"] svg path.series[d*="L"]').first().waitFor({ timeout: 60_000 })
      mkdirSync(previewOut, { recursive: true })
      await dashboardGeometry(page)
      await page.screenshot({ path: path.join(previewOut, 'dashboard-1720-loading.png'), animations: 'disabled' })
      resume()
      await expect(page.locator('.board .card[data-state="loading"]')).toHaveCount(0, { timeout: 60_000 })
      await expect(page.locator('.board').getByRole('img', { name: /wird gelesen/i })).toHaveCount(0, { timeout: 60_000 })
      await dashboardGeometry(page)
      const extremes = page.locator('[data-card="outdoor"] .temperature-range dl > div')
      await expect(extremes).toHaveCount(2)
      const [low, high] = await extremes.evaluateAll(rows => rows.map(row => row.getBoundingClientRect().toJSON()))
      expect(high.top, 'maximum outdoor temperature is below the minimum').toBeGreaterThanOrEqual(low.bottom)
      expect(Math.abs(high.right - low.right), 'outdoor extremes share one right edge').toBeLessThanOrEqual(1)
      await page.screenshot({ path: path.join(previewOut, 'dashboard-1720.png'), animations: 'disabled' })
      const menu = pool.locator('.card-heading [data-chart-menu]')
      await menu.click()
      const panel = pool.locator('.chart-options .popover:not([hidden])')
      await expect(panel.getByRole('button', { name: 'Bearbeiten', exact: true })).toBeVisible()
      await expect(panel.getByRole('link')).toHaveCount(0)
      await page.screenshot({ path: path.join(previewOut, 'dashboard-pool-menu-1720.png'), animations: 'disabled' })
      await menu.click()
      await expect(panel).toHaveCount(0)
      await page.setViewportSize({ width: 1280, height: 900 })
      await dashboardGeometry(page)
      for (const card of [pool, building]) {
        const lines = await card.locator('h3 .card-name').evaluate(name => {
          const range = document.createRange()
          range.selectNodeContents(name)
          return new Set(Array.from(range.getClientRects(), r => r.top)).size
        })
        expect(lines, 'a long circuit name fits in two lines beside or below the card tools').toBeLessThanOrEqual(2)
      }
      await page.screenshot({ path: path.join(previewOut, 'dashboard-1280.png'), animations: 'disabled' })
    } finally {
      resume()
      expect((await save({ level: original.level ?? 'standard', layout: original.layout ?? {} })).ok()).toBe(true)
    }
  } finally {
    await customer.close()
    await profile.close()
  }
}

/** The energy views use the review's flat tariff and the same three-day history as the other README images. */
async function energyScreenshots (page, app) {
  const session = await page.request.get(`${app}/api/session`)
  if (!session.ok()) throw new Error(`reading the capture session failed: ${session.status()}`)
  const { csrf } = await session.json()
  if (typeof csrf !== 'string' || !csrf) throw new Error('the capture session has no CSRF token')
  const stored = await page.request.post(`${app}/api/energy/settings`, {
    headers: { 'x-csrf-token': csrf },
    data: {
      periods: [{
        valid_from: '2026-01-01', name: 'Stromtarif 2026', time_of_use: true,
        components: [{ name: 'Energie', price: 30, price_low: 30 }],
        high_windows: [{ days: [1, 2, 3, 4, 5], from: '07:00', to: '20:00' }], low_dates: [],
        fees: [{ name: 'Grundpreis', amount: 10, interval: 'month' }], vat_included: true, vat_percent: 8.1
      }],
      fee_allocation: { mode: 'energy' },
      assignment: { hot_water_rise: 3, heater_buffer_kw: null, heater_hot_water_kw: null }
    }
  })
  if (!stored.ok()) throw new Error(`storing the capture tariff failed: ${stored.status()}`)
  await waitFor('the capture tariff calculation', async () => {
    const answer = await page.request.get(`${app}/api/energy/settings`)
    if (!answer.ok()) throw new Error(`reading the capture tariff failed: ${answer.status()}`)
    return !(await answer.json()).recalculating
  }, 90)
  const [report] = await Promise.all([
    page.waitForResponse(response => response.url().startsWith(`${app}/api/energy/report?`) && new URL(response.url()).searchParams.get('step') === 'day'),
    page.goto(`${app}/energy`)
  ])
  await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten', exact: true })).toBeVisible()
  await expect(page.locator('.energy-page .period-control .period-date time')).toHaveAttribute('datetime', /^\d{4}-\d{2}-\d{2}$/)
  await expect(page.getByRole('button', { name: '30 Tage', exact: true })).toHaveAttribute('aria-pressed', 'true')
  expect(report.status(), 'the 30-day capture report succeeds').toBe(200)
  expect((await report.json()).report.total.kwh, 'the seeded history supplies recorded energy').toBeGreaterThan(0)
  const charts = page.locator('section.energy-page figure[data-chart]')
  await expect(charts).toHaveCount(2)
  for (const chart of await charts.all()) await expect(chart.locator('svg rect[data-value]').first()).toBeAttached()
  await expect(page.locator('section.energy-page .message[role="status"]')).toHaveCount(0)
  await expect(page.locator('[data-energy="recalculating"]')).toHaveCount(0)
  await page.locator('header.top .status[data-state="ok"]').waitFor()
  await page.evaluate(() => document.fonts.ready)
  // The native capture uses this same comparison of the plot and its actual card width.
  await expect(async () => {
    const boxes = await charts.locator('svg[role="img"]').evaluateAll(plots => plots.map(plot => {
      const figure = plot.closest('figure')
      const style = getComputedStyle(figure)
      const fontScale = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16
      return [plot.viewBox.baseVal.width, (figure.getBoundingClientRect().width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)) / fontScale]
    }))
    expect(boxes).toHaveLength(2)
    expect(boxes.every(([actual, wanted]) => Math.abs(actual - wanted) <= 1), 'both energy plots fit their cards').toBe(true)
  }).toPass({ timeout: 30_000 })
  await withExpandedApp(page, () => capture(page, 'energy', { fullPage: true }))
  await page.goto(`${app}/settings#energy`)
  const heading = page.getByRole('heading', { level: 2, name: 'Energiekosten', exact: true })
  await expect(heading).toBeFocused()
  const period = page.locator('fieldset.energy-period[data-period="2026-01-01"]')
  await expect(period).toBeVisible()
  await period.locator('[data-field$="/template/city"] select').selectOption('Winterthur')
  await period.locator('[data-field$="/template/tariff"] select').selectOption({ label: 'KlimaBronze, Doppeltarif' })
  const price = period.locator('[data-field$="/component/1/price"] input')
  await expect(price).toBeVisible()
  await expect(price).toHaveValue('14.25')
  await price.focus()
  await expect(page.locator('form.settings-form .form-state')).toHaveAttribute('data-state', 'saved')
  await page.evaluate(() => document.fonts.ready)
  await heading.evaluate(el => {
    const margin = parseFloat(getComputedStyle(document.documentElement).fontSize)
    const main = el.closest('main')
    main.scrollTo({ top: main.scrollTop + el.getBoundingClientRect().top - main.getBoundingClientRect().top - margin, behavior: 'instant' })
  })
  await expect(price).toBeInViewport()
  await shoot(page, 'energy-settings')
}

const { cleanup } = session(review ? 'screenshots:review' : 'screenshots')
let failed = null
let state
let readmeCaptures
try {
  if (!review && !components) {
    mkdirSync(previewOut, { recursive: true })
    staging = mkdtempSync(path.join(previewOut, 'readme-'))
    out = staging
  }
  mkdirSync(out, { recursive: true })
  // the seeded history ends at the counters of the fake; with one hour per hour its counters stay there during the capture
  process.env.TEST_FAKE_COUNTER_RATE = 'real'
  await buildImages(['app', 'fake'], 'capture')
  state = await upBase({ identity: false })
  // the history is seeded before the service and its recorder start, so nothing writes beside it
  const seeded = await compose(state, ['exec', '-T', 'postgres', 'psql', '-q', '-v', 'ON_ERROR_STOP=1', '-U', 'recorder', '-d', 'history'],
    { input: seedSql(Math.floor(Date.now() / 1000)), quiet: true })
  if (seeded.code !== 0) throw new Error(`seeding the history failed: ${failure(seeded)}`)
  const started = await compose(state, ['up', '-d', 'app-postgres'])
  if (started.code !== 0) throw new Error(`app-postgres does not start: ${failure(started)}`)
  const app = `http://127.0.0.1:${state.ports.postgres}`
  await waitFor('app-postgres', async () => (await fetch(`${app}/healthz`)).ok, 120)

  if (review) {
    // the settings page with the stored recorder login needs the variant that has no recorder variable
    const recording = await compose(state, ['up', '-d', 'app-recording'])
    if (recording.code !== 0) throw new Error(`app-recording does not start: ${failure(recording)}`)
    await waitFor('app-recording', async () => (await fetch(`http://127.0.0.1:${state.ports.recording}/healthz`)).ok, 120)
    // the status with the recording off needs the variant without a database
    const live = await compose(state, ['up', '-d', 'app-live'])
    if (live.code !== 0) throw new Error(`app-live does not start: ${failure(live)}`)
    await waitFor('app-live', async () => (await fetch(`http://127.0.0.1:${state.ports.live}/healthz`)).ok, 120)
    mkdirSync(previewOut, { recursive: true })
    const result = await run('npx', ['playwright', 'test', '--config', 'tests/review/playwright.config.ts'], { env: browserEnvironment() })
    if (result.code !== 0) throw new Error(`the review screenshots failed: ${failure(result)}`)
    writeRevision()
  } else if (components) {
    const browser = await chromium.launch()
    try {
      const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'light' })
      await signIn(page, app, state.username, state.password)
      await componentScreenshot(page, app)
      await offlineScreenshot(page, app)
    } finally {
      await browser.close()
    }
  } else {
  const browser = await chromium.launch()
  try {
    await largeDashboard(browser, app, state)
    const desktop = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'light', deviceScaleFactor: 1 })
    const page = await desktop.newPage()
    await signIn(page, app, state.username, state.password)
    await overviewReady(page)
    await dashboardGeometry(page)
    await shoot(page, 'overview')
    const circuit = page.locator('.slot[data-card="chart:circuit:1/1"]')
    const legend = circuit.locator('.live-legend')
    await expect(legend.locator('[data-series]').first()).toBeVisible()
    const inspector = circuit.locator('[data-inspector]')
    await inspector.focus()
    await inspector.press('Home')
    await expect(circuit.locator('[data-chart-readout] p')).toHaveText(/\d{2}\.\d{2}\.\d{4},?\s+\d{2}:\d{2}/)
    await capture(circuit, 'chart-legend')
    await inspector.press('Escape')
    await circuit.locator('[data-chart-menu]').click()
    const popup = circuit.locator('.chart-options .popover')
    await expect(popup.getByRole('switch').first()).toBeVisible()
    await shoot(page, 'chart-settings', popup)
    // Illustrate the two measured water temperatures in the manual.
    const measured = new Set(['1/1/1001', '1/1/1002'])
    const choices = await popup.locator('label[data-series] input').evaluateAll(inputs =>
      inputs.map(input => ({ key: input.closest('label').dataset.series, checked: input.checked })))
    const changed = choices.filter(({ key, checked }) => measured.has(key) !== checked)
    const control = key => popup.locator('label[data-series="' + key + '"] input')
    for (const { key } of changed) await control(key).setChecked(measured.has(key))
    await page.keyboard.press('Escape')
    for (const key of measured) await expect(legend.locator('[data-series="' + key + '"]')).toBeVisible()
    await expect(legend.locator('[data-series]')).toHaveCount(measured.size)
    await shoot(page, 'temperatures', circuit)
    await circuit.locator('[data-chart-menu]').click()
    for (const { key, checked } of changed) await control(key).setChecked(checked)
    await page.keyboard.press('Escape')
    const slots = dashboardGroup(page, 'history').locator(':scope > .slot')
    const key = 'chart:circuit:1/1'
    const grip = circuit.locator('.card-heading [data-chart-grip]')
    const original = await slots.evaluateAll(items => items.map(item => item.dataset.card))
    const position = original.indexOf(key)
    expect(position).toBeGreaterThan(0)
    for (let i = position; i > 0; --i) {
      await grip.press('ArrowLeft')
      await expect(slots.nth(i - 1)).toHaveAttribute('data-card', key)
    }
    await page.locator('main').evaluate(main => main.scrollTo(0, 0))
    await dashboardGeometry(page)
    await circuit.locator('.card-heading [data-chart-menu]').click()
    await popup.locator('[data-board-action="configure"]').click()
    const tileEditor = page.locator('dialog.chart-editor')
    const circuitGroup = tileEditor.locator('[data-series-group="1/1"]')
    const groupButton = circuitGroup.getByRole('button', { expanded: false })
    if (await groupButton.count()) await groupButton.click()
    const supply = circuitGroup.locator('label[data-option]').filter({ has: page.locator('input[value="1/1/1001"]') })
    await expect(supply.locator('.chart-editor-value')).toHaveText(/[\d.,]+\s*°C/)
    for (const id of [1001, 1002, 5202]) {
      await expect(tileEditor.locator(`[data-chosen-series="1/1/${id}"] .chart-editor-value`)).toHaveText(/[\d.,]+\s*°C/)
    }
    await expect(tileEditor.locator('input[value="history"]')).toBeChecked()
    await shoot(page, 'overview-customize', tileEditor)
    await page.keyboard.press('Escape')
    for (let i = 0; i < position; ++i) {
      await grip.press('ArrowRight')
      await expect(slots.nth(i + 1)).toHaveAttribute('data-card', key)
    }
    await page.goto(`${app}/system`)
    const exportSection = page.locator('section.export')
    await exportSection.locator('[data-export-choice="current"]').check()
    await exportSection.locator('[data-export-choice="series"]').check()
    await exportSection.locator('[data-export-choice="csv"]').check()
    const download = exportSection.locator('[data-export="download"]')
    const received = page.waitForEvent('download')
    await download.click()
    await expect(download).toBeDisabled()
    await expect(exportSection.getByRole('progressbar')).toBeVisible()
    await shoot(page, 'export')
    // Show a measured part of the export when the device read takes several updates.
    // A fast export may finish between updates, in which case the first capture stands.
    const progress = exportSection.getByRole('progressbar')
    for (const fraction of [0.01, 0.35]) {
      const measured = page.waitForFunction(threshold => {
        const bar = document.querySelector('section.export progress')
        return bar && !bar.hidden && bar.position >= threshold && bar.position < 1
      }, fraction).then(() => true, () => false)
      if (!await Promise.race([measured, received.then(() => false)]) || !await progress.isVisible()) break
      await shoot(page, 'export')
    }
    const file = await received
    expect(await file.failure()).toBeNull()
    await page.goto(app)
    await overviewReady(page)
    await shoot(page, 'heating-curve', page.locator('.slot[data-card="chart:curve:1/1"]'))
    await page.getByRole('button', { name: '7 Tage' }).click()
    await page.locator('.source').filter({ hasText: 'Mittelwerte' }).waitFor()
    await page.locator('[data-card^="chart:hours:"] path.fill').nth(1).waitFor()
    await captureCompressorCharts(page, targets => shootArea(page, 'compressor', targets))

    await componentScreenshot(page, app)
    const row = page.locator('tr[data-datapoint="5201"]')
    await row.locator('button[data-action="edit"]').click()
    await row.locator('.editor input:not([type="checkbox"])').fill('21.5')
    await row.getByRole('button', { name: 'Speichern' }).click()
    const confirmation = row.getByRole('alertdialog')
    await confirmation.waitFor()
    await shoot(page, 'write', confirmation)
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
    // the navigation lists the parts once the discovery of the newly loaded page has answered; the group «Anlagenteile» holds them closed
    const navigation = () => page.locator('header.top nav a[href$="/unit/1/1"]').waitFor({ state: 'attached', timeout: 60_000 })
    await navigation()
    await page.locator('header.top .status[data-state="ok"]').waitFor()
    await shoot(page, 'changes')
    await page.goto(`${app}/settings`)
    await page.locator('.operating-field[data-setting]').first().waitFor()
    await navigation()
    await page.locator('header.top .status[data-state="ok"]').waitFor()
    await page.evaluate(() => document.fonts.ready)
    await shoot(page, 'settings')
    await offlineScreenshot(page, app)
    await desktop.close()

    const dark = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'dark' })
    const night = await dark.newPage()
    await signIn(night, app, state.username, state.password)
    await overviewReady(night)
    await expect(night.locator('.slot[data-card="grid"]')).toHaveCount(0)
    await shoot(night, 'overview-dark')
    await dark.close()

    const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: 'de-CH', deviceScaleFactor: 2, isMobile: true, hasTouch: true })
    const small = await phone.newPage()
    await signIn(small, app, state.username, state.password)
    await overviewReady(small)
    const account = small.locator('header.top .account-button')
    const chooseLevel = async level => {
      await account.click()
      const option = small.locator(`.account-panel input[name="level-menu"][value="${level}"]`)
      await option.check()
      await expect(option).toBeChecked()
      await small.keyboard.press('Escape')
      await expect(account).toHaveAttribute('aria-expanded', 'false')
    }
    await chooseLevel('beginner')
    await small.locator('.page-head [data-board-action="add"]').click()
    const editor = small.locator('dialog.chart-editor')
    const reset = editor.getByRole('button', { name: 'Standard wiederherstellen' })
    if (await reset.isEnabled()) {
      await reset.click()
      await editor.getByRole('alertdialog').getByRole('button', { name: 'Ersetzen' }).click()
    } else { await small.keyboard.press('Escape') }
    await expect(editor).not.toBeVisible()
    const readings = dashboardGroup(small, 'values').locator(':scope > .slot')
    for (const [index, key] of ['outdoor', 'circuit:1/1', 'circuit:1/2', 'hot_water'].entries()) {
      await expect(readings.nth(index)).toHaveAttribute('data-card', key)
    }
    await expect(small.locator('[data-card="circuit:1/1"] .metric-pair').first().locator(':scope > dd .metric-quantity')).toHaveText(/\d+[.,]\d+\s*°C/)
    await expect(small.locator('[data-card="chart:circuit:1/2"] li[data-series="1/2/1001"]')).toBeVisible()
    await dashboardGeometry(small)
    await shoot(small, 'phone')
    await readings.first().locator('.card-heading [data-chart-menu]').click()
    await expect(readings.first().locator('[data-board-action="configure"]')).toBeVisible()
    await dashboardGeometry(small)
    await small.screenshot({ path: path.join(previewOut, 'dashboard-reading-menu-390.png'), animations: 'disabled' })
    await small.keyboard.press('Escape')
    await chooseLevel('standard')
    await small.goto(`${app}/system`)
    const phoneDownload = small.locator('section.system > section.export [data-export="download"]')
    await expect(phoneDownload).toBeDisabled()
    await expect(small.locator('section.system .document dl')).toHaveCount(2)
    await small.locator('header.top .status[data-state="ok"]').waitFor({ timeout: 60_000 })
    await expect(phoneDownload).toBeInViewport({ ratio: 1 })
    await shoot(small, 'system-phone')
    await phone.close()

    // Add the two energy views after every existing image, preserving the earlier capture states.
    const energy = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-CH', colorScheme: 'light', deviceScaleFactor: 1 })
    try {
      const page = await energy.newPage()
      await signIn(page, app, state.username, state.password)
      await energyScreenshots(page, app)
    } finally { await energy.close() }
    readmeCaptures = checkReadmeCaptures()
  } finally {
    await browser.close()
  }
  }
} catch (e) {
  failed = e
  console.error(e.stack ?? e.message)
}
const errors = await cleanup()
let status = stopStatus() ?? (failed || errors.length ? 1 : 0)
try {
  if (status === 0 && staging && readmeCaptures) {
    mkdirSync(readmeOut, { recursive: true })
    for (const name of readmeCaptures) {
      const destination = path.join(readmeOut, name)
      copyFileSync(path.join(staging, name), destination)
      console.log('wrote', path.relative(root, destination))
    }
  }
} catch (e) {
  status = 1
  console.error(e.stack ?? e.message)
} finally {
  if (staging) rmSync(staging, { recursive: true, force: true })
}
process.exit(status)
