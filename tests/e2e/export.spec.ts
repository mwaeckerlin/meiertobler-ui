import { test, expect, request, type Page } from '@playwright/test'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { base, browserViewKey, chooseLanguage, chooseLevel, csrf, fake, loggedIn, observedDatapoint, openPage, posts, reset, useHttpReadings, writeValue } from './stack'
import { CONFIG_TABLES, LOG_TABLES, SERIES_TABLES, csvRecords, tableRows, unzip } from './archive'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

const de: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))

type Database = 'mariadb' | 'postgres' | 'recording'
type Area = 'current' | 'series' | 'log' | 'config'

/** The answer of one statement in the database of a variant, as the database client of its container prints it. */
async function sql (database: Database, statement: string): Promise<string> {
  const args = database === 'postgres'
    ? ['exec', '-T', 'postgres', 'psql', '-U', 'recorder', '-d', 'history', '-tA', '-c', statement]
    : ['exec', '-T', 'mariadb', 'mariadb', '-u', 'recorder', '-plocal-test-database', database === 'recording' ? 'recording' : 'history', '-N', '-B', '-e', statement]
  const result = await compose(stackState(), args, { quiet: true })
  if (result.code !== 0) throw new Error(`${statement} failed: ${result.spawnError ?? result.output}`)
  return result.output.trim().split('\n').at(-1) ?? ''
}

async function counts (database: Database, tables: string[]): Promise<Record<string, number>> {
  const counted: Record<string, number> = {}
  for (const table of tables) counted[table] = Number(await sql(database, `SELECT COUNT(*) FROM ${table}`))
  return counted
}

/** The secrets of the test stack: what a file of the export must never hold. */
function stackSecrets (): Record<string, string> {
  const state = JSON.parse(readFileSync(process.env.TEST_STACK_STATE ?? '', 'utf8'))
  return {
    'the password of the test user': state.password,
    'the pin of the device certificate': state.pin,
    'the secret of the identity provider': state.oidcSecret,
    'the token of the metrics': state.metricsToken,
    'the password of the database': 'local-test-database'
  }
}

const section = (page: Page) => page.locator('section.export')
const choice = (page: Page, key: Area | 'csv') => section(page).locator(`[data-export-choice="${key}"]`)

/** Ticks exactly the given choices, as a user does, and leaves the others as they are. */
async function choose (page: Page, ...keys: Array<Area | 'csv'>): Promise<void> {
  for (const key of keys) await choice(page, key).check()
}

/** Clicks the download button and returns the downloaded file. */
async function download (page: Page): Promise<{ name: string, bytes: Buffer }> {
  const link = section(page).getByRole('button', { name: de['system.export.download'] })
  const [file] = await Promise.all([page.waitForEvent('download'), link.click()])
  expect(await file.failure(), 'the download ends without a failure').toBeNull()
  return { name: file.suggestedFilename(), bytes: readFileSync(await file.path()) }
}

async function systemPage (page: Page, variant: Parameters<typeof loggedIn>[1]): Promise<void> {
  await reset()
  await loggedIn(page, variant)
  await openPage(page, 'System')
  await expect(section(page).getByRole('heading', { level: 2, name: de['system.export.title'] })).toBeVisible()
}

const NAME = /^meiertobler-export-\d{4}-\d{2}-\d{2}-\d{6}\.(json|zip)$/

test('F34 the System export fits the page at double text size', async ({ page }) => {
  await systemPage(page, 'mariadb')
  const panel = section(page)
  await expect(panel.getByRole('button', { name: de['system.export.download'] })).toBeDisabled()
  for (const width of [768, 320, 1280]) {
    await page.setViewportSize({ width, height: 900 })
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    const widths = await panel.evaluate(section => {
      const root = document.documentElement
      const panel = section.getBoundingClientRect()
      const controls = Array.from(section.querySelectorAll('label, label span, button'), el => el.getBoundingClientRect())
      return { full: root.scrollWidth, viewport: root.clientWidth, inside: controls.every(r => r.left >= panel.left - 1 && r.right <= panel.right + 1) }
    })
    expect(widths.full, `document width at ${width}`).toBe(widths.viewport)
    expect(widths.inside, `complete labels and download button at ${width}`).toBe(true)
  }
  await choice(page, 'current').check()
  await expect(panel.getByRole('button', { name: de['system.export.download'] })).toBeEnabled()
})

test('F34 Download stays under the pointer while the device identity and versions load', async ({ page }) => {
  await clickWhileLoading(page, 'healthy')
})

test('F34 an arriving fault stays visible while Download accepts a click and respects a cancelled press', async ({ page }) => {
  await clickWhileLoading(page, 'fault')
})

test('F34 dragging off Download after a fault arrives at 200% text size cancels the press', async ({ page }) => {
  await clickWhileLoading(page, 'cancel')
})

async function clickWhileLoading (page: Page, scenario: 'healthy' | 'fault' | 'cancel'): Promise<void> {
  const fault = scenario !== 'healthy'
  const enlarged = scenario === 'cancel'
  await page.setViewportSize({ width: enlarged ? 320 : 390, height: 844 })
  await reset()
  await useHttpReadings(page)
  if (fault) await fake('values', 'POST', { unit: 'controller', id: 1004, value: true })
  let release!: () => void
  const held = new Promise<void>(resolve => { release = resolve })
  let observed!: () => void
  const alarmReady = new Promise<void>(resolve => { observed = resolve })
  // Hold the actual observation in the browser once the server has collected it.
  await page.route(url => url.pathname === '/api/units/controller/datapoints/1004', async route => {
    let response = await route.fetch()
    await expect.poll(async () => {
      if (response.ok() && (await response.json()).reading?.value === fault) return true
      response = await route.fetch()
      return false
    }).toBe(true)
    observed()
    await held
    await route.fulfill({ response })
  })
  await page.route(/\/api\/device\/(identity|versions)$/, async route => { await held; await route.continue() })
  let starts = 0
  let pointerDown = false
  page.on('request', req => { if (req.method() === 'POST' && req.url().endsWith('/api/export/jobs')) starts++ })
  try {
    await loggedIn(page, 'mariadb')
    if (fault) {
      await page.emulateMedia({ reducedMotion: 'reduce' })
      await page.evaluate(enlarged => {
        document.documentElement.style.fontFamily = '"DejaVu Sans", system-ui, sans-serif'
        document.documentElement.style.scrollbarGutter = 'stable'
        if (enlarged) document.documentElement.style.fontSize = '200%'
      }, enlarged)
    }
    await openPage(page, 'System')
    const button = section(page).getByRole('button', { name: de['system.export.download'] })
    await expect(button).toBeDisabled()
    if (!enlarged) await expect(button).toBeInViewport({ ratio: 1 })
    await expect(section(page).locator('[data-export="details"]')).toHaveCount(0)
    await choose(page, 'log')
    await expect(button).toBeEnabled()
    await expect(page.locator('.system .document:not(.recorder) [role="status"]')).toHaveCount(2)
    await alarmReady
    const status = page.locator('header.top .status')
    await expect(status).toHaveAttribute('data-state', 'loading')
    await expect(status).toHaveAccessibleName(/Wird gelesen/)
    // Hover waits for a stable, unobstructed button after the browser scrolls it into view.
    await button.hover()
    const position = () => button.evaluate(el => {
      const header = document.querySelector('header.top')!
      const { x, y, width, height } = el.getBoundingClientRect()
      const actions = el.closest<HTMLElement>('.export-actions')!
      return { x, y, width, height, header: header.getAttribute('data-layout'),
        headerHeight: header.getBoundingClientRect().height, exportTop: el.closest('section.export')!.getBoundingClientRect().top,
        held: actions.hasAttribute('data-pressed'), pressTop: actions.style.getPropertyValue('--press-top'), scrollY }
    })
    const before = await position()
    await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2)
    if (scenario === 'fault') {
      await page.mouse.down()
      await page.mouse.move(before.x - 4, before.y + before.height / 2)
      await page.mouse.up()
      await expect(button).toBeEnabled()
      expect(starts, 'dragging out of the button cancels the press').toBe(0)
      await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2)
    }
    await page.mouse.down()
    pointerDown = true
    const atPress = await position()
    expect(atPress.held, 'the native button received the press before the device answered').toBe(true)
    release()
    await expect(page.locator('.system .document:not(.recorder) dl')).toHaveCount(2)
    await expect(status).toHaveAttribute('data-state', fault ? 'error' : 'ok')
    if (fault) {
      await expect(status.locator('.text')).toHaveText(de['status.faults'].replace('{count}', '1'))
      await expect(status.locator('.text')).toBeVisible()
      await expect(page.locator('header.top .account-button')).toHaveAccessibleName(/\S+/)
    }
    const after = await position()
    expect(Math.abs(after.y - before.y), `location while device details and status load: ${JSON.stringify({ before, atPress, after })}`).toBeLessThan(1)
    expect(Math.abs(after.x - before.x)).toBeLessThan(1)
    if (scenario === 'cancel') {
      await page.mouse.move(before.x - 4, before.y + before.height / 2)
      await page.mouse.up()
      pointerDown = false
      await expect(button).toBeEnabled()
      expect(starts, 'releasing outside the button during the new alarm starts no job').toBe(0)
    }
    const [file] = await Promise.all([page.waitForEvent('download'), pointerDown ? page.mouse.up() : button.click()])
    pointerDown = false
    expect(await file.failure()).toBeNull()
    expect(JSON.parse(readFileSync(await file.path(), 'utf8')).header.selection.areas).toEqual(['log'])
    expect(starts).toBe(1)
    await expect(page.locator('section.system > h1 + .system-tools section.export')).toHaveCount(1)
  } finally {
    release()
    if (pointerDown) await page.mouse.up()
  }
}

test('F34 System spaces its export and equipment panels by the same gutter as the page edges', async ({ page }) => {
  await systemPage(page, 'postgres')
  await expect(page.locator('.system .document:not(.recorder) dl')).toHaveCount(2)
  await expect(page.locator('.system .recorder [data-field="last_round"]')).toBeVisible()
  const formats = [
    { width: 390, sideBySide: false, choiceRows: 4 },
    { width: 840, sideBySide: false, choiceRows: 2 },
    { width: 1280, sideBySide: false, choiceRows: 1 },
    { width: 1720, sideBySide: true, choiceRows: 2 },
    { width: 3440, sideBySide: true, choiceRows: 1 }
  ]
  for (const { width, sideBySide, choiceRows } of formats) {
    await page.setViewportSize({ width, height: 900 })
    const layout = await page.locator('section.system').evaluate(system => {
      const bounds = (selector: string) => {
        const { left, right, top, bottom } = system.querySelector(selector)!.getBoundingClientRect()
        return { left, right, top, bottom }
      }
      const main = system.closest('main')!
      const left = main.getBoundingClientRect().left + main.clientLeft
      const choices = [...system.querySelectorAll('.export-choices label')].slice(0, 4).map(label => label.getBoundingClientRect())
      return {
        left,
        right: left + main.clientWidth,
        title: bounds(':scope > h1'),
        exportBox: bounds('.export'),
        exportTitle: bounds('#export-title'),
        exportChoices: bounds('.export-choices'),
        facts: bounds('.system-facts'),
        units: bounds(':scope > .system-inventory'),
        models: bounds('.system-models'),
        catalogue: bounds('.system-catalogue'),
        equipment: ['[data-document="system.identity"]', '[data-document="system.versions"]', '.recorder'].map(bounds),
        choiceRows: new Set(choices.map(box => Math.round(box.top))).size
      }
    })
    const { exportBox, facts, units, models, catalogue, equipment } = layout
    const edge = exportBox.left - layout.left
    const gaps = [exportBox.top - layout.title.bottom, layout.right - catalogue.right]
    expect(edge, `${width}px: page gutter`).toBeGreaterThan(0)
    expect(layout.exportTitle.bottom, `${width}px: export title above its choices`).toBeLessThan(layout.exportChoices.top)
    expect(layout.choiceRows, `${width}px: rows of export choices`).toBe(choiceRows)
    for (const [index, panel] of equipment.entries()) {
      expect(panel.left, `${width}px: device information stays inside its region`).toBeGreaterThanOrEqual(facts.left - 0.5)
      expect(panel.right).toBeLessThanOrEqual(facts.right + 0.5)
      const previous = equipment[index - 1]
      if (previous) gaps.push(panel.top === previous.top ? panel.left - previous.right : panel.top - previous.bottom)
    }
    if (sideBySide) {
      expect(models.top).toBeCloseTo(exportBox.top)
      expect(units.left).toBeCloseTo(exportBox.left)
      expect(units.right).toBeCloseTo(models.right)
      expect(facts.left).toBeCloseTo(exportBox.left)
      expect(facts.right).toBeCloseTo(exportBox.right)
      expect(catalogue.left).toBeCloseTo(models.left)
      expect(catalogue.right).toBeCloseTo(models.right)
      gaps.push(models.left - exportBox.right, facts.top - exportBox.bottom,
        catalogue.top - models.bottom, units.top - Math.max(facts.bottom, catalogue.bottom))
    } else {
      const panels = [exportBox, facts, models, catalogue, units]
      for (const [index, panel] of panels.entries()) {
        expect(panel.left, `${width}px: System sections stack in one column`).toBeCloseTo(exportBox.left)
        expect(panel.right).toBeCloseTo(exportBox.right)
        if (index > 0) gaps.push(panel.top - panels[index - 1].bottom)
      }
    }
    for (const gap of gaps) expect(Math.abs(gap - edge), `${width}px: gap ${gap}, page edge ${edge}`).toBeLessThan(1)
  }
})

test('F34 the choices of the page System: nothing chosen gives an instruction and no download, CSV belongs to the time series, the button follows the selection', async ({ page }) => {
  await systemPage(page, 'mariadb')
  const panel = section(page)
  await expect(panel.locator('[data-export="details"]')).toHaveCount(0)
  for (const key of ['current', 'series', 'log', 'config', 'csv'] as const) {
    await expect(panel.locator(`label:has([data-export-choice="${key}"])`)).toContainText(de[`system.export.${key}`])
    await expect(choice(page, key)).not.toBeChecked()
  }
  await expect(panel.locator('[data-export="format"]')).toHaveText(de['system.export.json'])
  // the choices are the shared group of the interface: a fieldset.choices labelled by the heading, with no legend of its own
  const group = panel.locator('fieldset.choices')
  await expect(group).toHaveCount(1)
  await expect(group).toHaveAttribute('aria-labelledby', 'export-title')
  await expect(panel.locator('#export-title')).toHaveText(de['system.export.title'])
  await expect(group.locator('legend')).toHaveCount(0)
  const tiles = await group.locator('label').evaluateAll(labels => labels.map(label => {
    const bounds = label.getBoundingClientRect()
    const input = label.querySelector('input')!.getBoundingClientRect()
    const text = label.querySelector('span')!.getBoundingClientRect()
    return { height: bounds.height, inside: input.left >= bounds.left && text.right <= bounds.right + 1, separated: text.left >= input.right }
  }))
  for (const tile of tiles) {
    expect(tile.height, 'tap target').toBeGreaterThanOrEqual(32)
    expect(tile.inside, 'checkbox and complete label fit their card').toBe(true)
    expect(tile.separated, 'the label is beside the checkbox').toBe(true)
  }
  const placement = await group.evaluate(element => {
    const container = element.closest('.export-choices')!
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
    const top = Array.from(element.querySelectorAll('label')).slice(0, 4).map(label => label.offsetTop)
    return { widthInRem: container.getBoundingClientRect().width / rem, top }
  })
  if (placement.widthInRem >= 58) {
    expect(new Set(placement.top).size).toBe(1)
  } else if (placement.widthInRem > 24) {
    expect(placement.top[0]).toBe(placement.top[1])
    expect(placement.top[2]).toBeGreaterThan(placement.top[0])
    expect(placement.top[2]).toBe(placement.top[3])
  } else {
    expect(new Set(placement.top).size).toBe(4)
  }
  // The download button stays in place while the selection changes.
  await expect(panel.locator('[data-export="empty"]')).toHaveText(de['system.export.empty'])
  const link = panel.getByRole('button', { name: de['system.export.download'] })
  await expect(link).toBeVisible()
  await expect(link).toBeDisabled()
  const buttonTop = () => link.evaluate((button) => button.getBoundingClientRect().top - button.closest('section.export')!.getBoundingClientRect().top)
  const originalTop = await buttonTop()
  await expect(choice(page, 'csv')).toBeDisabled()
  // the download is one action: a button of the form, with no address that a new tab or a middle click could open without the settings of the browser
  await choose(page, 'log')
  await expect(link).toBeVisible()
  await expect(link).toBeEnabled()
  expect(await buttonTop(), 'the download button keeps its position').toBe(originalTop)
  await expect(link).not.toHaveAttribute('href')
  await expect(panel.getByRole('link')).toHaveCount(0)
  await expect(panel.locator('[data-export="empty"]')).toHaveCount(0)
  await choose(page, 'current', 'config')
  await expect(link).toBeEnabled()
  await expect(choice(page, 'csv')).toBeDisabled()
  await choose(page, 'series')
  await expect(choice(page, 'csv')).toBeEnabled()
  await choose(page, 'csv')
  await expect(panel.locator('[data-export="format"]')).toHaveText(de['system.export.zip'])
  await expect(link).toBeEnabled()
  // without the time series the CSV choice goes away with them
  await choice(page, 'series').uncheck()
  await expect(choice(page, 'csv')).toBeDisabled()
  await expect(choice(page, 'csv')).not.toBeChecked()
  await expect(panel.locator('[data-export="format"]')).toHaveText(de['system.export.json'])
  await expect(link).toBeEnabled()
  for (const key of ['current', 'log', 'config'] as const) await choice(page, key).uncheck()
  await expect(panel.locator('[data-export="empty"]')).toBeVisible()
  await expect(link).toBeVisible()
  await expect(link).toBeDisabled()
  expect(await buttonTop(), 'clearing the selection keeps the button in place').toBe(originalTop)
})

for (const variant of ['mariadb', 'postgres'] as const) {
  test(`F34 on ${variant} every area is in one JSON file whose tables have the rows of the database`, async ({ page }) => {
    test.setTimeout(300_000)
    await reset()
    await loggedIn(page, variant)
    await fake('values', 'POST', { unit: '1007/1', id: 1114, value: 73 })
    // The simulator reset does not clear earlier observations of either server or browser.
    await expect.poll(() => observedDatapoint(page, variant, '1/1', 5201), { timeout: 60_000 })
      .toMatchObject({ status: 200, body: { raw: 17.5 } })
    const unit = '/unit/1/1'
    await page.goto(`${base(variant)}${unit}`)
    await expect(page.locator('tr[data-datapoint="5201"] .reading[data-state="ok"]')).toHaveText('17.5 °C', { timeout: 60_000 })
    await writeValue(page, unit, 5201, '21', '21.0 °C', base(variant))
    const writes = (await posts()).filter((request) => request.path.endsWith('/1/1/datapoints/5201'))
    expect(writes.map((request) => JSON.parse(request.body ?? 'null')), 'the write that supplies the audit row').toEqual([{ value: 21 }])
    await expect.poll(async () => Number(await sql(variant, 'SELECT COUNT(*) FROM history_raw')), { timeout: 90_000 }).toBeGreaterThan(40)
    await expect.poll(async () => Number(await sql(variant, "SELECT COUNT(*) FROM history_raw WHERE series = '1007/1/1114' AND v = 73")), { timeout: 90_000 }).toBeGreaterThan(0)
    await openPage(page, 'System')
    await choose(page, 'current', 'series', 'log', 'config')
    const tables = [...SERIES_TABLES, ...LOG_TABLES, ...CONFIG_TABLES]
    const before = await counts(variant, tables)
    const missingBefore = Number(await sql(variant, 'SELECT COUNT(*) FROM history_raw WHERE v IS NULL'))
    const file = await download(page)
    const after = await counts(variant, tables)
    const missingAfter = Number(await sql(variant, 'SELECT COUNT(*) FROM history_raw WHERE v IS NULL'))

    expect(file.name, 'one file, no archive, whatever the number of areas').toMatch(NAME)
    expect(file.name.endsWith('.json')).toBe(true)
    const exported = JSON.parse(file.bytes.toString('utf8'))
    expect(Object.keys(exported).sort()).toEqual(['config', 'current', 'format', 'header', 'integrity', 'log', 'schema_version', 'series'])
    const header = exported.header
    expect([exported.format, exported.schema_version, exported.integrity.complete]).toEqual(['meiertobler-ui-export', 4, true])
    expect([header.time_zone, header.utc_offset, header.database]).toEqual(['UTC', '+00:00', variant === 'postgres' ? 'PostgreSQL' : 'MariaDB or MySQL'])
    expect(header.selection).toEqual({ areas: ['current', 'series', 'log', 'config'], csv: false })
    expect(header.snapshot).toContain('REPEATABLE READ')
    expect(header.catalogue.sha256).toMatch(/^[0-9a-f]{64}$/)
    expect(header.device_serial).toBe(42424242)
    expect([header.retention.raw_seconds, header.retention.aggregate_seconds, header.retention.changes_seconds], 'kept without limit by default').toEqual([null, null, null])
    const areaOf = (table: string): Area => (SERIES_TABLES.includes(table) ? 'series' : LOG_TABLES.includes(table) ? 'log' : 'config')
    for (const name of tables) {
      const listed = header.tables.find((t: { name: string }) => t.name === name)
      const rows = tableRows(exported, areaOf(name), name)
      expect(rows.length, `${name} in the file`).toBe(listed.rows)
      expect(exported.integrity.rows[name]).toBe(listed.rows)
      if (name === 'user_view') expect(listed.rows).toBeLessThanOrEqual(1)
      else {
        expect(listed.rows, `${name} against the database before the export`).toBeGreaterThanOrEqual(before[name])
        expect(listed.rows, `${name} against the database after the export`).toBeLessThanOrEqual(after[name])
      }
    }
    // the first and the last time of the readings are the ones of the rows
    const raw = tableRows(exported, 'series', 'history_raw')
    expect(raw.some((row) => row.series === '1007/1/1114' && row.v === 73), 'the real recorder stores the uninterpreted device mode').toBe(true)
    const listed = header.tables.find((t: { name: string }) => t.name === 'history_raw')
    expect(listed.earliest).toBe(Number(await sql(variant, 'SELECT MIN(t) FROM history_raw')))
    expect([Math.min(...raw.map((r) => r.t)), Math.max(...raw.map((r) => r.t))]).toEqual([listed.earliest, listed.latest])
    expect(listed.earliest_iso).toBe(new Date(listed.earliest * 1000).toISOString().replace('.000Z', '+00:00'))
    // a missing reading is a null, as many as the database holds
    const empty = raw.filter((r) => r.v === null).length
    expect(empty).toBeGreaterThan(0)
    expect(empty).toBeGreaterThanOrEqual(missingBefore)
    expect(empty).toBeLessThanOrEqual(missingAfter)
    // Fresh device reads and the earlier recorder round have their own times.
    const observations: Array<Record<string, any>> = exported.current.observations
    expect(exported.current.recorder_snapshot.round.state, 'the recorder has run a round').toBe('read')
    expect(exported.current.recorder_snapshot.round.last_successful_round).toBeGreaterThan(0)
    const mode = observations.find((o) => o.series === '1007/1/1114')!
    expect([mode.raw.value, mode.raw_value, mode.reading.value, mode.value, mode.state], 'fresh mode is the device integer, with no invented mode label').toEqual([73, 73, 73, 73, 'value'])
    expect(exported.current.all_attempted).toBe(true)
    expect(exported.current.capture_finished_at).toBeGreaterThanOrEqual(exported.current.capture_started_at)
    const enabled = ['controller', ...exported.current.discovery.units.filter((unit: any) => unit.config?.enabled && unit.key !== 'controller').map((unit: any) => unit.key)]
    expect(observations.every((o) => enabled.includes(o.part))).toBe(true)
    expect(new Set(observations.map((o) => o.series)).size).toBe(observations.length)
    const outdoor = observations.find((o) => o.series === 'controller/1115')!
    expect([outdoor.unit, outdoor.state, outdoor.catalogue_known]).toEqual(['°C', 'value', true])
    expect(typeof outdoor.value).toBe('number')
    expect(observations.every((o) => ['value', 'missing', 'invalid', 'failed', 'not_attempted'].includes(o.state)), 'every observation keeps its state').toBe(true)
    expect(observations.some((o) => o.unit === null && o.state === 'value'), 'a value without a physical unit is a value').toBe(true)
    // the log holds the write with its user, its origin and the way he signed in
    const write = tableRows(exported, 'log', 'change_log').find((r) => r.unit === '1/1' && r.datapoint === 5201 && r.outcome === 'confirmed')
    expect([write?.username, write?.origin, write?.actor_identity]).toEqual(['installer', 'tool', 'device:installer'])
    // the configuration: the effective operating settings with their sources, and no credential
    expect(exported.config.effective_operating.length).toBeGreaterThan(5)
    expect(exported.config.browser_preferences, 'the service keeps the view, so the browser passes only its language').toEqual({ source: 'browser', language: 'de', view: null })
    const { excluded, ...visibleHeader } = header
    expect(excluded).toContainEqual(expect.objectContaining({ table: 'recorder_login', column: 'sealed_password' }))
    const containsCredentialColumn = JSON.stringify({ ...exported, header: visibleHeader }).includes('sealed_password"')
    expect(containsCredentialColumn, 'the excluded credential column is named only in the exclusion list').toBe(false)
  })
}

test('F34 a single area is one JSON file without the others, and the time series with CSV are the one archive', async ({ page }) => {
  test.setTimeout(300_000)
  await systemPage(page, 'mariadb')
  await expect.poll(async () => Number(await sql('mariadb', 'SELECT COUNT(*) FROM history_raw')), { timeout: 90_000 }).toBeGreaterThan(10)
  // the current readings alone: one small JSON file
  await choose(page, 'current')
  const current = await download(page)
  expect(current.name).toMatch(/\.json$/)
  const alone = JSON.parse(current.bytes.toString('utf8'))
  expect(Object.keys(alone).sort()).toEqual(['current', 'format', 'header', 'integrity', 'schema_version'])
  expect(alone.header.tables).toEqual([])
  // the configuration alone, with the current readings: still one JSON file
  await choose(page, 'config')
  const both = await download(page)
  expect(both.name).toMatch(/\.json$/)
  expect(Object.keys(JSON.parse(both.bytes.toString('utf8'))).sort()).toEqual(['config', 'current', 'format', 'header', 'integrity', 'schema_version'])
  // the time series with CSV: the one archive
  await choice(page, 'current').uncheck()
  await choice(page, 'config').uncheck()
  await choose(page, 'series', 'csv')
  const archive = await download(page)
  expect(archive.name).toMatch(/\.zip$/)
  const files = unzip(archive.bytes)
  const json = [...files.keys()].find((n) => n.endsWith('.json'))!
  expect(json).toBe(archive.name.replace(/\.zip$/, '.json'))
  expect([...files.keys()].sort()).toEqual([json, ...SERIES_TABLES.map((t) => `${t}.csv`)].sort())
  expect([...files.keys()].some((n) => /readme/i.test(n)), 'no description file').toBe(false)
  const exported = JSON.parse(files.get(json)!.toString('utf8'))
  expect(exported.integrity.complete).toBe(true)
  expect(Object.keys(exported).sort()).toEqual(['format', 'header', 'integrity', 'schema_version', 'series'])
  for (const table of SERIES_TABLES) {
    const csv = csvRecords(files.get(`${table}.csv`)!)
    expect(csv.length - 1, `${table}.csv against the JSON file`).toBe(exported.series.tables[table].rows.length)
  }
  expect(csvRecords(files.get('history_raw.csv')!)[0]).toEqual(['series', 't', 't_iso', 'v'])
  expect(csvRecords(files.get('energy_quarter.csv')!)[0]).toEqual(['bucket', 'bucket_iso', 'consumer', 'amount', 'amount_unit', 'covered'])
  expect(csvRecords(files.get('energy_pause.csv')!)[0]).toEqual(['t', 't_iso', 'a', 'b', 'c'])
  expect(csvRecords(files.get('energy_model_topology.csv')!)[0]).toEqual(['signature', 'since_time'])
  // the log with the time series and CSV stays in the JSON file
  await choose(page, 'log')
  const withLog = unzip((await download(page)).bytes)
  expect([...withLog.keys()].length).toBe(SERIES_TABLES.length + 1)
  const jsonWithLog = JSON.parse(withLog.get([...withLog.keys()].find((n) => n.endsWith('.json'))!)!.toString('utf8'))
  expect(Array.isArray(jsonWithLog.log.tables.change_log.rows)).toBe(true)
})

test('F34 the export holds no secret of the stack, and the credential table is excluded completely', async ({ page }) => {
  test.setTimeout(300_000)
  await reset()
  // no variable gives this variant a login: the first sign-in becomes the login of the recorder, stored encrypted
  await loggedIn(page, 'recording')
  await expect.poll(async () => Number(await sql('recording', 'SELECT COUNT(*) FROM history_raw')), { timeout: 90_000 }).toBeGreaterThan(5)
  const sealed = await sql('recording', 'SELECT sealed_password FROM recorder_login')
  expect(sealed.length, 'the sign-in stored the encrypted password').toBeGreaterThan(20)
  const directory = mkdtempSync(path.join(tmpdir(), 'meiertobler-ui-key-'))
  let key: string
  try {
    const copy = await compose(stackState(), ['cp', 'app-recording:/data/recorder.key', path.join(directory, 'recorder.key')], { quiet: true })
    expect(copy.code, copy.output).toBe(0)
    key = readFileSync(path.join(directory, 'recorder.key'), 'utf8').trim()
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
  expect(key.length).toBeGreaterThan(20)
  const answer = await page.request.get(`${base('recording')}/api/export?areas=current,series,log,config&csv=1`)
  expect(answer.status()).toBe(200)
  expect(answer.headers()['content-type']).toBe('application/zip')
  const files = unzip(await answer.body())
  const secrets = { ...stackSecrets(), 'the encrypted password of the recorder': sealed, 'the key of the data directory': key }
  for (const [name, content] of files) {
    const text = content.toString('utf8')
    for (const [what, secret] of Object.entries(secrets)) expect(text.includes(secret), `${what} in ${name}`).toBe(false)
  }
  const exported = JSON.parse(files.get([...files.keys()].find((n) => n.endsWith('.json'))!)!.toString('utf8'))
  for (const area of ['series', 'log', 'config']) expect(Object.keys(exported[area].tables)).not.toContain('recorder_login')
  expect([...files.keys()].some((n) => n.includes('recorder_login'))).toBe(false)
  expect(exported.header.excluded.map((e: { table: string, column: string }) => `${e.table}.${e.column}`)).toEqual([
    'recorder_login.slot', 'recorder_login.username', 'recorder_login.sealed_password', 'recorder_login.changed_at', 'user_view.user_key'
  ])
  // the login of the recorder is in the log as a changed password, never as a value
  const logged = tableRows(exported, 'log', 'change_log').find((r) => r.unit === 'service')
  expect(JSON.stringify(logged?.items)).toContain('"secret":true')
})

test('F34 without a database the page greys out the areas that need one, exports the current readings and the configuration, and the service refuses only a choice without any other area', async ({ page }) => {
  await systemPage(page, 'live')
  const panel = section(page)
  const databaseNotice = panel.locator('[data-export="needs-database"]')
  await expect(databaseNotice).toHaveText(de['system.export.needs_database'])
  const csv = panel.locator('label:has([data-export-choice="csv"]) abbr', { hasText: /^CSV$/ })
  const json = panel.locator('[data-export="format"] abbr', { hasText: /^JSON$/ })
  await expect(csv).toHaveAttribute('title', de['abbr.CSV'])
  await expect(json).toHaveAttribute('title', de['abbr.JSON'])
  for (const key of ['series', 'log', 'csv'] as const) await expect(choice(page, key)).toBeDisabled()
  for (const key of ['current', 'config'] as const) await expect(choice(page, key)).toBeEnabled()
  // the settings this browser keeps: the level, and the language of the page
  await chooseLevel(page, 'expert')
  // A local overview larger than 8192 bytes and the stored-view limit: 1500 hidden cards and 1000 custom charts.
  const hidden = Array.from({ length: 1500 }, (_, n) => `card-${String(n).padStart(4, '0')}-of-the-overview`)
  const custom = Object.fromEntries(Array.from({ length: 1000 }, (_, n) => [`chart-${String(n).padStart(4, '0')}`, ['controller/1115', '1/1/5003', '1/1/1002']]))
  const layout = { version: 1, hidden, custom }
  expect(JSON.stringify(hidden).length, 'larger than 8192 bytes').toBeGreaterThan(8192)
  expect(JSON.stringify(layout).length, 'larger than a stored view').toBeGreaterThan(65_000)
  await page.evaluate(({key, view}) => localStorage.setItem(key, JSON.stringify(view)), { key: await browserViewKey(page), view: { level: 'expert', layout } })
  const exportRequests: Array<{ url: string, method: string, body: string | null }> = []
  page.on('request', (request) => {
    if (request.url().includes('/api/export')) exportRequests.push({ url: request.url(), method: request.method(), body: request.postData() })
  })
  // the two areas without a database are one JSON file
  await choose(page, 'current', 'config')
  const posted = page.waitForRequest((request) => request.method() === 'POST' && request.url() === `${base('live')}/api/export/jobs`)
  const file = await download(page)
  const sent = await posted
  expect(sent.url(), 'the address holds no part of the overview').toBe(`${base('live')}/api/export/jobs`)
  expect((sent.postData() ?? '').length, 'the overview travels in the body').toBeGreaterThan(8192)
  expect(file.name).toMatch(/\.json$/)
  const exported = JSON.parse(file.bytes.toString('utf8'))
  expect(Object.keys(exported).sort()).toEqual(['config', 'current', 'format', 'header', 'integrity', 'schema_version'])
  expect(exported.integrity.complete).toBe(true)
  expect(exported.header.database ?? null).toBeNull()
  expect(exported.current.recorder_snapshot.round.state, 'no recorder runs without a database, so there is no round yet').toBe('none')
  expect(exported.current.recorder_snapshot.observations).toEqual([])
  expect(exported.current.observations.some((point: any) => point.series === '1007/1/1114')).toBe(true)
  expect(exported.config.stored).toBe('no_database')
  expect(exported.config.effective_operating.length).toBeGreaterThan(5)
  expect(exported.config.browser_preferences, 'the page passes the language and the level the browser keeps').toMatchObject({ source: 'browser', language: 'de', view: { level: 'expert' } })
  expect(exported.config.browser_preferences.view.layout.hidden, 'the file holds the complete overview that was set').toEqual(hidden)
  expect(exported.config.browser_preferences.view.layout.custom, 'value by value, with every custom chart').toEqual(custom)
  expect(Object.keys(exported.config.browser_preferences.view.layout.custom)).toHaveLength(1000)
  // another language in the browser is another language in the file
  await chooseLanguage(page, 'fr')
  const [french] = await Promise.all([page.waitForEvent('download'), section(page).locator('[data-export="download"]').click()])
  const inFrench = JSON.parse(readFileSync(await french.path(), 'utf8'))
  // neither the check nor the download sent the overview or its content in an address
  const jobs = exportRequests.filter((r) => r.method === 'POST')
  expect(jobs).toHaveLength(2)
  for (const r of exportRequests) {
    const address = new URL(r.url)
    expect(address.search, r.url).toBe('')
    expect(address.pathname, r.url).not.toMatch(/prefs|card-/)
    if (r.method !== 'POST') expect(r.body).toBeNull()
  }
  expect(inFrench.config.browser_preferences).toMatchObject({ source: 'browser', language: 'fr', view: { level: 'expert' } })
  // an API call without the settings of a browser invents none
  const direct = await (await page.request.get(`${base('live')}/api/export?areas=config`)).json()
  expect(direct.config.browser_preferences).toEqual({ source: 'not_provided' })
  // the same call as a POST of a form with the session and its token
  const token = await csrf(page, base('live'))
  const post = (route: string, form: Record<string, string>, headers: Record<string, string> = {}) => page.request.post(`${base('live')}/${route}`, { form, headers })
  const prefs = (value: unknown): string => (typeof value === 'string' ? value : JSON.stringify(value))
  // A 64000-character layout value, close to the 65000-byte stored-view limit, is accepted by both export routes.
  const near = { language: 'it', view: { level: 'beginner', layout: { version: 1, hidden: ['x'.repeat(64_000)] } } }
  for (const route of ['api/export', 'api/export/check']) {
    const answer = await post(route, { areas: 'config', prefs: prefs(near), csrf: token })
    expect(answer.status(), route).toBe(200)
    if (route === 'api/export') expect((await answer.json()).config.browser_preferences).toMatchObject({ source: 'browser', language: 'it', view: { level: 'beginner', layout: { hidden: ['x'.repeat(64_000)] } } })
  }
  // a POST is checked like the other POST requests: no token, a wrong token, a request the browser marks as cross-site, and no session are refused
  const refusals: Array<[string, Record<string, string>, Record<string, string>]> = [
    ['no token', { areas: 'config' }, {}],
    ['a wrong token', { areas: 'config', csrf: 'not-the-token' }, {}],
    ['cross-site with the token', { areas: 'config', csrf: token }, { 'sec-fetch-site': 'cross-site', origin: 'https://evil.example' }]
  ]
  for (const route of ['api/export', 'api/export/check']) {
    for (const [what, form, headers] of refusals) {
      const answer = await post(route, form, headers)
      expect([answer.status(), (await answer.json()).code], `${route} ${what}`).toEqual([403, 'csrf'])
    }
    const nobody = await request.newContext()
    const answer = await nobody.post(`${base('live')}/${route}`, { form: { areas: 'config', csrf: token } })
    expect([answer.status(), (await answer.json()).code], `${route} without a session`).toEqual([401, 'no_session'])
    await nobody.dispose()
  }
  // a manipulated parameter is refused on both routes and exports nothing raw
  for (const bad of [
    'not json', '[]', { language: 'xx' }, { language: 5 }, { token: 'secret' }, { view: [] }, { view: { level: 'god' } }, { view: { level: 'expert', layout: [] } },
    { view: { level: 'expert', layout: {}, extra: 1 } }
  ]) {
    for (const route of ['api/export', 'api/export/check']) {
      const answer = await post(route, { areas: 'config', prefs: prefs(bad), csrf: token })
      expect([answer.status(), (await answer.json()).code], `${route} ${JSON.stringify(bad).slice(0, 60)}`).toEqual([400, 'export_bad_preferences'])
    }
  }
  // the service: a choice with an area that needs a database and one that does not delivers the second, the database areas alone are refused
  const mixed = await page.request.get(`${base('live')}/api/export?areas=current,series,log`)
  expect(mixed.status()).toBe(200)
  const body = await mixed.json()
  expect(body.header.unavailable).toEqual([{ area: 'series', reason: 'no_database' }, { area: 'log', reason: 'no_database' }])
  for (const route of ['api/export', 'api/export/check']) {
    for (const query of ['areas=series', 'areas=log', 'areas=series,log&csv=1']) {
      const answer = await page.request.get(`${base('live')}/${route}?${query}`)
      expect([answer.status(), (await answer.json()).code], `${route}?${query}`).toEqual([409, 'export_no_database'])
    }
    expect((await page.request.get(`${base('live')}/${route}?areas=current,config`)).status(), route).toBe(200)
  }
})

test('F34 a download that the browser refuses to start is shown as an error of the browser, and another attempt downloads', async ({ page }) => {
  test.setTimeout(180_000)
  // Refuse the first automatic link activation, then exercise the real file transfer.
  await page.addInitScript(() => {
    const original = HTMLAnchorElement.prototype.click
    HTMLAnchorElement.prototype.click = function () {
      const flags = window as unknown as { refuseSubmit?: boolean }
      if (flags.refuseSubmit) {
        flags.refuseSubmit = false
        throw new Error('the download was refused by the browser')
      }
      return original.call(this)
    }
  })
  await systemPage(page, 'mariadb')
  await choose(page, 'log')
  let downloads = 0
  page.on('download', () => { downloads++ })
  await page.evaluate(() => { (window as unknown as { refuseSubmit: boolean }).refuseSubmit = true })
  const button = section(page).getByRole('button', { name: de['system.export.download'] })
  await button.click()
  const failed = section(page).locator('[data-export="failed"]')
  await expect(failed, 'the exception is shown with its cause').toContainText('the download was refused by the browser')
  await expect(failed, 'named as an error of the browser').toContainText(de['system.export.browser_error'].split('{detail}')[0].trim())
  await expect(failed, 'the service answered the check').not.toContainText(de['error.service_unreachable'])
  expect(downloads).toBe(0)
  // nothing stays locked: the choice and the button work, and the second attempt downloads
  await expect(section(page).locator('fieldset.choices')).not.toHaveAttribute('disabled')
  await expect(button).toBeEnabled()
  await choose(page, 'config')
  await expect(failed, 'changing a choice keeps the failure available to copy').toBeVisible()
  const file = await download(page)
  expect(JSON.parse(file.bytes.toString('utf8')).integrity.complete).toBe(true)
  await expect(failed).toHaveCount(0)
})

test('F34 transient gateway responses keep the running export locked and the confirmed job still downloads', async ({ page }) => {
  await systemPage(page, 'mariadb')
  await choose(page, 'log')
  let starts = 0
  const outages = [502, 503, 504]
  let resume!: () => void
  const withheld = new Promise<void>(resolve => { resume = resolve })
  await page.route('**/api/export/jobs', async route => {
    if (route.request().method() === 'POST') {
      starts++
    } else if (starts) {
      const status = outages.shift()
      if (status) return route.fulfill({ status, body: 'Temporary gateway failure' })
      await withheld
    }
    return route.continue()
  })
  try {
    const panel = section(page)
    const button = panel.locator('[data-export="download"]')
    await button.click()
    const progress = panel.getByRole('progressbar')
    await progress.focus()
    await expect(progress).toBeFocused()
    await expect(progress).toHaveAttribute('aria-labelledby', 'export-phase')
    const phase = panel.getByRole('status')
    await expect(phase).toHaveText(de['system.export.reconnecting'])
    await expect(phase.locator('progress, .export-count')).toHaveCount(0)
    await expect.poll(() => outages.length).toBe(0)
    await expect(progress, 'polling leaves keyboard focus on the progress bar').toBeFocused()
    await expect(button).toBeDisabled()
    await expect(panel.locator('[role="alert"]')).toHaveCount(0)
    const done = page.waitForEvent('download')
    resume()
    const file = await done
    expect(await file.failure()).toBeNull()
    expect(JSON.parse(readFileSync(await file.path(), 'utf8')).header.selection.areas).toEqual(['log'])
    expect(starts).toBe(1)
  } finally {
    resume()
    await page.unrouteAll({ behavior: 'wait' })
  }
})

test('F34 a lost start confirmation recovers the job and its file without replaying the request', async ({ page }) => {
  await systemPage(page, 'mariadb')
  await choose(page, 'log')
  const starts: URLSearchParams[] = []
  let acceptedId = ''
  let automaticDownloads = 0
  page.on('download', () => { automaticDownloads++ })
  await page.route('**/api/export/jobs', async route => {
    if (route.request().method() !== 'POST') return route.continue()
    starts.push(new URLSearchParams(route.request().postData() ?? ''))
    if (starts.length !== 1) return route.continue()
    const actual = await route.fetch()
    expect(actual.status()).toBe(202)
    acceptedId = (await actual.json()).id
    await route.fulfill({ status: 504, body: 'The gateway lost the confirmation' })
  })
  const panel = section(page)
  await panel.locator('[data-export="download"]').click()
  const link = panel.locator('[data-export="retrieve"]')
  await expect(link).toBeVisible()
  await expect(link).toHaveAttribute('href', new RegExp(`/jobs/${acceptedId}/file$`))
  await expect(panel.locator('[role="alert"]')).toHaveCount(0)
  expect(automaticDownloads).toBe(0)
  const [file] = await Promise.all([page.waitForEvent('download'), link.click()])
  expect(await file.failure()).toBeNull()
  expect(JSON.parse(readFileSync(await file.path(), 'utf8')).header.selection.areas).toEqual(['log'])
  expect(starts).toHaveLength(1)
  await choice(page, 'log').uncheck()
  await choose(page, 'config')
  const next = await download(page)
  expect(JSON.parse(next.bytes.toString('utf8')).header.selection.areas).toEqual(['config'])
  expect(starts).toHaveLength(2)
  expect(starts[0].has('previous')).toBe(false)
  expect(starts[1].get('previous')).toBe(acceptedId)
})

test('F34 when the browser silently blocks automatic downloads the finished file has a working download link', async ({ page }) => {
  await page.addInitScript(() => {
    const activate = HTMLAnchorElement.prototype.click
    HTMLAnchorElement.prototype.click = function () {
      if (!this.hasAttribute('download')) activate.call(this)
    }
  })
  await systemPage(page, 'mariadb')
  // An already-open second tab shares the session, but did not request the file.
  const other = await page.context().newPage()
  await other.goto(page.url())
  await expect(section(other).locator('[data-export="empty"]')).toBeVisible()
  let otherDownloads = 0
  let ownDownloads = 0
  other.on('download', () => { otherDownloads++ })
  page.on('download', () => { ownDownloads++ })
  const job = async () => (await page.request.get(`${base('mariadb')}/api/export/jobs`)).json()
  await choose(page, 'log')
  const panel = section(page)
  const button = panel.locator('[data-export="download"]')
  await button.click()
  const link = panel.locator('[data-export="retrieve"]')
  await expect(link).toBeVisible()
  await expect(button, 'a blocked file request does not leave the form locked').toBeEnabled()
  await expect(section(other).locator('[data-export="retrieve"]')).toBeVisible({ timeout: 15_000 })
  await expect(choice(other, 'log')).toBeChecked()
  const prepared = await job()
  expect(prepared.state, 'the server still has the file ready for the first transfer').toBe('ready')
  expect([ownDownloads, otherDownloads], 'neither tab started a download').toEqual([0, 0])
  const [file] = await Promise.all([page.waitForEvent('download'), link.click()])
  expect(await file.failure()).toBeNull()
  expect(JSON.parse(readFileSync(await file.path(), 'utf8')).integrity.complete).toBe(true)
  await expect(button).toBeEnabled()
  await expect(panel.locator('[data-export="result"]')).toContainText(de['system.export.downloaded'])
  await expect(section(other).locator('[data-export="result"]')).toContainText(de['system.export.downloaded'], { timeout: 15_000 })
  expect(otherDownloads, 'the file downloads only in the requesting tab').toBe(0)
  expect(await job(), 'the same file finished transferring').toMatchObject({ id: prepared.id, state: 'downloaded' })
  expect(ownDownloads, 'the manual click downloaded exactly one file').toBe(1)
  await other.close()
})

test('F34 a job locks the download, survives leaving the page and delivers one complete file', async ({ page }) => {
  test.setTimeout(180_000)
  await systemPage(page, 'mariadb')
  await choose(page, 'log')
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  let downloads = 0
  page.on('download', () => { downloads++ })
  let release!: () => void
  const held = new Promise<void>((resolve) => { release = resolve })
  let starts = 0
  let holdUpdates = true
  await page.route('**/api/export/jobs', async (route) => {
    if (route.request().method() === 'POST') starts++
    if (route.request().method() === 'GET' && starts && holdUpdates) await held
    await route.continue()
  })
  const link = section(page).getByRole('button', { name: de['system.export.download'] })
  try {
    await Promise.all([
      page.waitForResponse(response => response.request().method() === 'POST' && response.url().endsWith('/api/export/jobs')),
      link.click()
    ])
    await expect(section(page).locator('[data-export="preparing"]')).toBeVisible()
    await expect(link).toBeVisible()
    await expect(link).toBeDisabled()
    await expect(section(page).locator('fieldset.choices')).toHaveAttribute('disabled', '')
    for (const key of ['current', 'series', 'log', 'config', 'csv'] as const) await expect(choice(page, key), key).toBeDisabled()
    await expect(choice(page, 'log')).toBeChecked()
    expect(downloads).toBe(0)
    await openPage(page, 'Übersicht')
    await expect(section(page)).toHaveCount(0)
    const returned = page.waitForEvent('download')
    await openPage(page, 'System')
    await expect(link).toBeDisabled()
    holdUpdates = false
    release()
    const file = await returned
    expect(await file.failure()).toBeNull()
    expect(JSON.parse(readFileSync(await file.path(), 'utf8')).integrity.complete).toBe(true)
    await choose(page, 'log')
    await expect(link).toBeEnabled()
    expect(starts, 'the existing job resumes').toBe(1)
    expect(downloads).toBe(1)
    expect(errors, 'no updates on a disposed panel').toEqual([])
  } finally {
    release()
    await page.unrouteAll({ behavior: 'wait' })
  }
})

test('F34 the service refuses a request without a session, an empty choice and CSV without the time series', async ({ page, request }) => {
  for (const route of ['api/export?areas=log', 'api/export/check?areas=log']) {
    const answer = await request.get(`${base('mariadb')}/${route}`)
    expect(answer.status(), route).toBe(401)
    expect((await answer.json()).code, route).toBe('no_session')
  }
  await reset()
  await loggedIn(page, 'mariadb')
  for (const [query, code] of [['', 'export_empty_selection'], ['areas=', 'export_empty_selection'], ['areas=log,config&csv=1', 'export_csv_needs_series'], ['areas=history_raw', 'export_unknown_area']]) {
    for (const route of ['api/export', 'api/export/check']) {
      const answer = await page.request.get(`${base('mariadb')}/${route}?${query}`)
      expect([answer.status(), (await answer.json()).code], `${route}?${query}`).toEqual([400, code])
    }
  }
})

test('F34 a database that cannot be read ends the export before it starts, the page names the cause, and the export works again with the database', async ({ page }) => {
  test.setTimeout(700_000)
  await systemPage(page, 'mysql')
  await choose(page, 'config')
  const link = section(page).getByRole('button', { name: de['system.export.download'] })
  await expect(link).toBeVisible()
  let downloads = 0
  page.on('download', () => { downloads++ })
  const stopped = await compose(stackState(), ['stop', 'mysql'], { quiet: true })
  expect(stopped.code, stopped.output).toBe(0)
  try {
    const [status] = await Promise.all([
      page.waitForResponse(async response => response.url() === `${base('mysql')}/api/export/jobs`
        && response.request().method() === 'GET' && response.ok() && (await response.json()).state === 'failed', { timeout: 120_000 }),
      link.click()
    ])
    const { error } = await status.json()
    expect(error).toMatchObject({ code: 'export_database', params: { detail: expect.stringMatching(/\S/) } })
    const reason = de['error.export_database'].replace('{detail}', () => error.params.detail)
    const failed = section(page).locator('[data-export="failed"]')
    await expect(failed).toHaveText(de['system.export.failed'].replace('{reason}', () => reason))
    expect(downloads, 'no download started').toBe(0)
    // every area that reads the database names the cause; none is written as empty data
    for (const areas of ['series,log', 'config']) {
      const refused = await page.request.get(`${base('mysql')}/api/export?areas=${areas}`)
      expect([refused.status(), (await refused.json()).code], areas).toEqual([503, 'export_database'])
    }
    // Fresh current readings open no database connection and still download while the database is down.
    await choice(page, 'config').uncheck()
    await choose(page, 'current')
    const memory = await download(page)
    const readings = JSON.parse(memory.bytes.toString('utf8'))
    expect(Object.keys(readings).sort()).toEqual(['current', 'format', 'header', 'integrity', 'schema_version'])
    expect(readings.integrity.complete).toBe(true)
    expect(readings.header.database, 'no database was used').toBeNull()
    expect(['read', 'failed', 'none']).toContain(readings.current.recorder_snapshot.round.state)
    expect(readings.current.capture_finished_at).toBeGreaterThan(0)
    for (const o of readings.current.observations) expect(o.received_at).toBeGreaterThanOrEqual(o.requested_at)
    await expect(failed).toHaveCount(0)
    await choice(page, 'current').uncheck()
    await choose(page, 'config')
  } finally {
    const started = await compose(stackState(), ['up', '-d', '--wait', 'mysql'], { quiet: true })
    expect(started.code, started.output).toBe(0)
  }
  await waitFor('app-mysql', async () => (await fetch(`${base('mysql')}/healthz`)).ok, 120)
  // the database is back: the same click downloads a complete file
  const file = await download(page)
  expect(JSON.parse(file.bytes.toString('utf8')).integrity.complete).toBe(true)
  await expect(section(page).locator('[data-export="failed"]')).toHaveCount(0)
})
