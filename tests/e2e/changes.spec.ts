import { test, expect, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { accountMenu, base, chooseLevel, closeAccountMenu, csrf, fake, loggedIn, openPage, reset, settingField, username, writeValue, type Level } from './stack'
import { helpBlocks, helpParts } from './help'

test.beforeEach(async () => { await reset() })

/** The account menu opens all settings at every display level. */
async function settingsDialog (page: Page): Promise<void> {
  await openPage(page, 'Einstellungen')
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
}

const field = settingField

test('F20 scrolling through all settings keeps the main menu visible', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1300 })
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/settings?all`)
  const area = page.locator('main.app-main')
  await expect(area.getByRole('region', { name: 'Energiekosten' }).getByRole('button', { name: 'Tarifperiode hinzufügen' })).toBeVisible()
  await expect.poll(() => area.evaluate(main => main.scrollHeight - main.clientHeight)).toBeGreaterThan(0)

  await area.hover()
  await page.mouse.wheel(0, 1800)
  await expect.poll(() => area.evaluate(main => main.scrollTop)).toBeGreaterThan(0)
  const remaining = () => area.evaluate(main => main.scrollHeight - main.clientHeight - main.scrollTop)
  await page.mouse.wheel(0, await remaining() + 100)
  await expect.poll(remaining).toBeLessThanOrEqual(1)
  await expect(page.locator('header.top')).toBeInViewport({ ratio: 1 })
  expect(await page.evaluate(() => window.scrollY)).toBe(0)
})

test('F20 the navigation opens Settings on the first click while device and recorder details arrive on System', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await chooseLevel(page, 'expert')
  const paths = new Set(['/api/device/identity', '/api/device/versions', '/api/recorder'])
  const received = new Set<string>()
  let release!: () => void
  const held = new Promise<void>(resolve => { release = resolve })
  let ready!: () => void
  const complete = new Promise<void>(resolve => { ready = resolve })
  await page.route(url => paths.has(url.pathname), async route => {
    const response = await route.fetch()
    received.add(new URL(response.url()).pathname)
    if (received.size === paths.size) ready()
    await held
    await route.fulfill({ response })
  })
  try {
    await page.goto(`${base('postgres')}/system`)
    await expect(page.locator('section.system > h1')).toBeVisible()
    const link = (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })
    await expect(link).toBeVisible()
    await complete
    await link.scrollIntoViewIfNeeded()
    const box = (await link.boundingBox())!
    const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
    await page.mouse.move(point.x, point.y)
    await page.mouse.down()
    release()
    await expect(page.locator('.system .document:not(.recorder) dl')).toHaveCount(2)
    await expect(page.locator('.recorder [data-field="last_round"]')).toBeVisible()
    expect(await link.evaluate((a, p) => a.contains(document.elementFromPoint(p.x, p.y)), point)).toBe(true)
    await page.mouse.up()
    await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  } finally {
    release()
    await page.mouse.up()
  }
})

test('F20 users reach Settings from System through the account menu at every level on phone and desktop', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const profile = await page.request.get(`${base('postgres')}/api/view`)
  expect(profile.ok()).toBe(true)
  const { level } = await profile.json() as { level: Level | null }
  try {
    for (const width of [390, 1280]) {
      await page.setViewportSize({ width, height: 844 })
      for (const level of ['expert', 'standard', 'beginner'] as const) {
        await chooseLevel(page, level)
        await page.goto(`${base('postgres')}/system`)
        await expect(page.locator('section.system > h1')).toHaveText('System')
        await expect(page.locator('section.system').getByRole('link', { name: /Einstellungen/ })).toHaveCount(0)
        await settingsDialog(page)
        await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
        const account = await accountMenu(page)
        await expect(account.locator(`input[name="level-menu"][value="${level}"]`)).toBeChecked()
        await closeAccountMenu(page)
      }
    }
  } finally {
    await chooseLevel(page, level ?? 'standard')
  }
})

/** Changes a simulated panel value after a recorded baseline and waits for its audit entry. */
async function changeSettingAtPanel (page: Page, unit: string, id: number, value: number): Promise<void> {
  const root = base('postgres')
  const settingsRound = async (): Promise<number> => {
    const response = await page.request.get(`${root}/api/recorder`)
    return (await response.json()).status.last_settings_round ?? 0
  }
  // The current round may have started before the fixture reset.
  for (let round = 0; round < 2; round++) {
    const previous = await settingsRound()
    await expect.poll(settingsRound, { timeout: 60_000 }).toBeGreaterThan(previous)
  }
  const changedAt = Math.floor(Date.now() / 1000)
  await fake('panel', 'POST', { unit, id, value })
  await expect.poll(async () => {
    const response = await page.request.get(`${root}/api/changes?scope=device&unit=${unit}&datapoint=${id}&origin=outside`)
    expect(response.ok()).toBe(true)
    return (await response.json()).entries.find((entry: { at: number }) => entry.at >= changedAt)
  }, { timeout: 60_000 }).toMatchObject({ origin: 'outside', new: value })
}

test('F19 a write through the interface appears in the changes with its user', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // two writes: the second differs from the stored value whatever the earlier tests left
  await writeValue(page, '/unit/1/1', 5201, '21', '21.0 °C', base('postgres'))
  await writeValue(page, '/unit/1/1', 5201, '22.5', '22.5 °C', base('postgres'))
  // «Verlauf» beside the value names the last change in its tip and leads to the log of the datapoint
  const row = page.locator('tr[data-datapoint="5201"]')
  const history = row.getByRole('link', { name: /^Verlauf von «/ })
  await expect(history.locator('.tip')).toContainText(`von ${username()}`)
  await history.click()
  await expect(page).toHaveURL(/\/changes\?unit=1\/1&datapoint=5201$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry).toHaveAttribute('data-origin', 'tool')
  await expect(entry).toHaveAttribute('data-scope', 'device')
  await expect(entry.locator('.change')).toHaveText('21.0 °C → 22.5 °C')
  await expect(entry.locator('.user .actor')).toHaveText(username())
  await expect(entry.locator('.user .sign-in')).toHaveText('SmartGuard-Anmeldung')
  await expect(entry.getByRole('rowheader')).toContainText('Raumtemperatur SOLL Heizen')
  await expect(entry.locator('.id')).toHaveText('5201')
  await expect(page.getByLabel('Bereich')).toHaveValue('1/1')
  await expect(page.locator('nav.pages button')).toHaveText(['Neuere', 'Ältere'])
  await expect(page.locator('nav.pages button').last()).toBeDisabled()
})

test('F19 F33 a change on the device appears as <external> after the next settings round', async ({ page }, testInfo) => {
  test.setTimeout(240_000)
  await loggedIn(page, 'postgres')
  // a value of its own per browser, so the run of the other browser left no equal stored value
  const value = testInfo.project.name === 'firefox' ? 10.5 : 9.5
  // the panel of the device changes the value, not this interface
  await changeSettingAtPanel(page, '1/1', 5202, value)
  await page.goto(`${base('postgres')}/changes?unit=1/1&datapoint=5202`)
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry.locator('.change')).toHaveText(new RegExp(` → ${value.toFixed(1).replace('.', '\\.')} °C$`))
  await expect(entry).toHaveAttribute('data-origin', 'outside')
  await expect(entry).toHaveAttribute('data-scope', 'device')
  await expect(entry.locator('.user .actor')).toHaveText('<external>')
  await expect(entry.locator('.user .sign-in')).toHaveCount(0)
  // only the span between the two reads is known
  await expect(entry.locator('.time')).toContainText('zwischen')
})

test('F20 F33 the settings page automatically saves a group of edits, refuses all or nothing, and logs one entry per save', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await settingsDialog(page)
  const status = page.locator('form.settings-form > [role="status"]')
  const interval = field(page, 'RECORDER_INTERVAL')
  const idle = field(page, 'SESSION_IDLE_TIMEOUT')
  const retention = field(page, 'CHANGES_RETENTION')
  await expect(interval.locator('[data-field="source"]')).toHaveText('aus der Umgebungsvariable')
  await expect(retention.locator('[data-field="source"]')).toHaveText('Vorgabe')
  await expect(retention.locator('input')).toHaveValue('')
  await expect(retention.locator('input')).toHaveAttribute('placeholder', 'unbefristet')
  // a duration that must be set shows the value in effect as its hint; a session has no limit by default
  await expect(interval.locator('input')).toHaveAttribute('placeholder', '3s')
  for (const name of ['SESSION_IDLE_TIMEOUT', 'SESSION_MAX_AGE']) {
    await expect(field(page, name).locator('input')).toHaveValue('')
    await expect(field(page, name).locator('input')).toHaveAttribute('placeholder', 'unbefristet')
    await expect(field(page, name).locator('[data-field="source"]')).toHaveText('Vorgabe')
  }
  // every setting has its help: what it does, its format, range, default and effect
  const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
  const settings = await page.locator('.operating-field[data-setting]').evaluateAll((fields) => fields.map((f) => f.getAttribute('data-setting') ?? ''))
  // the groups of the page in their order; «Grafiken» holds CHART_TOGETHER_THRESHOLD of F30
  expect(settings).toEqual([
    'RECORDER_INTERVAL', 'RECORDER_KEEPALIVE', 'SETTINGS_INTERVAL',
    'RECORDER_RAW_RETENTION', 'RECORDER_AGGREGATE_RETENTION', 'CHANGES_RETENTION',
    'HISTORY_MAX_POINTS', 'CHART_TOGETHER_THRESHOLD',
    'SMARTGUARD_MIN_GAP', 'SMARTGUARD_TIMEOUT',
    'SESSION_IDLE_TIMEOUT', 'SESSION_MAX_AGE'
  ])
  await expect(page.locator('section.operating-group > h2')).toHaveText(['Aufzeichnung', 'Aufbewahrung', 'Grafiken', 'Verbindung zum SmartGuard', 'Anmeldung in dieser Oberfläche'])
  await expect(field(page, 'CHART_TOGETHER_THRESHOLD').locator('[data-field="source"]')).toHaveText('Vorgabe')
  for (const name of settings) {
    await field(page, name).locator('button.help').click()
    await expect(helpBlocks(page.locator('.popover:not([hidden])')), name).toHaveText(helpParts(german[`help.operating.${name}`]))
    await page.keyboard.press('Escape')
    await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)
  }

  await expect(page.locator('form.settings-form').getByRole('button', { name: /^(Speichern|Abbrechen)$/ })).toHaveCount(0)
  await expect(status).toHaveAttribute('data-state', 'clean')

  // one valid and two refused values: nothing is stored, each refused field is named and marked, the draft stays
  await idle.locator('input').fill('30m')
  await interval.locator('input').fill('0s')
  await retention.locator('input').fill('1s')
  await expect(interval.getByRole('alert')).toContainText('«Intervall der Aufzeichnung» muss mindestens 1s betragen.')
  await expect(retention.getByRole('alert')).toContainText('«Aufbewahrung der Änderungen» muss mindestens 1d betragen.')
  await expect(idle.getByRole('alert')).toHaveCount(0)
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('Nichts gespeichert')
  await expect(interval.locator('input')).toHaveAttribute('aria-invalid', 'true')
  await expect(interval.locator('input')).toBeFocused()
  await expect(idle.locator('input')).toHaveValue('30m')
  await expect(idle.locator('[data-field="source"]')).toHaveText('Vorgabe')
  await expect(status).toHaveAttribute('data-state', 'unsaved')
  // the corrected draft is saved as a whole
  await interval.locator('input').fill('5s')
  await retention.locator('input').fill('2d')
  await expect(status).toHaveText('Gespeichert.')
  await expect(page.locator('form.settings-form [role="alert"]')).toHaveCount(0)
  for (const setting of [interval, idle, retention]) await expect(setting.locator('[data-field="source"]')).toHaveText('im Dialog gespeichert')
  await expect(interval.locator('.source')).toContainText('Variable: 3s')
  await expect(retention.getByRole('button', { name: 'Umgebungsvariable verwenden' })).toHaveCount(0)

  // Wait for the first reset to be recorded before choosing the second.
  await idle.getByRole('button', { name: 'Vorgabe verwenden' }).click()
  await expect(idle.locator('[data-field="source"]')).toHaveText('Vorgabe')
  await retention.getByRole('button', { name: 'Vorgabe verwenden' }).click()
  await expect(idle.locator('input')).toHaveValue('')
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
  await expect(idle.locator('[data-field="source"]')).toHaveText('Vorgabe')
  await expect(retention.locator('[data-field="source"]')).toHaveText('Vorgabe')
  // Start from the visible System entry in the account menu.
  await page.setViewportSize({ width: 1440, height: 900 })
  const systemLink = (await accountMenu(page)).getByRole('link', { name: 'System', exact: true })
  await expect(systemLink).toBeVisible()
  await page.addLocatorHandler(systemLink, async () => {
    await page.setViewportSize({ width: 390, height: 844 })
    await expect(page.locator('header.top .menu-button')).toBeVisible()
  }, { times: 1, noWaitAfter: true })
  await openPage(page, 'System')
  await expect(page).toHaveURL(/\/system$/)
  await expect(page.locator('header.top .menu-button')).toBeVisible()
  await expect(page.locator('section.recorder')).toContainText('5 Sekunden')

  await settingsDialog(page)
  await field(page, 'RECORDER_INTERVAL').getByRole('button', { name: 'Umgebungsvariable verwenden' }).click()
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
  await expect(field(page, 'RECORDER_INTERVAL').locator('[data-field="source"]')).toHaveText('aus der Umgebungsvariable')
  await expect(field(page, 'RECORDER_INTERVAL').locator('input')).toHaveValue('3s')

  // The local audit API retains one entry per save and every change in its group.
  const audit = await page.request.get(`${base('postgres')}/api/changes?scope=local&unit=settings`)
  expect(audit.ok()).toBe(true)
  const { entries } = await audit.json()
  expect(entries[0]).toMatchObject({ scope: 'local', username: username() })
  const item = (setting: string, old: string, value: string) => ({ part: 'service', setting, old, new: value, secret: false })
  expect(entries.slice(0, 4).map((entry: { items: unknown }) => entry.items)).toEqual([
    [item('RECORDER_INTERVAL', '5s', '3s')],
    [item('CHANGES_RETENTION', '2d', '')],
    [item('SESSION_IDLE_TIMEOUT', '30m', '')],
    [item('RECORDER_INTERVAL', '3s', '5s'), item('CHANGES_RETENTION', '', '2d'), item('SESSION_IDLE_TIMEOUT', '', '30m')]
  ])
  expect(entries.flatMap((entry: { items: { new: unknown }[] }) => entry.items).some((change: { new: unknown }) => change.new === '0s')).toBe(false)
})

test('F19 F33 heating changes show exact values and origins while local settings stay in the audit API', async ({ page }) => {
  test.setTimeout(240_000)
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  // a write through the interface, a change on the panel, and a save of a local setting
  await writeValue(page, '/unit/1/1', 5201, '21', '21.0 °C', base('postgres'))
  await writeValue(page, '/unit/1/1', 5201, '22', '22.0 °C', base('postgres'))
  const writeStarted = Math.floor(Date.now() / 1000)
  await writeValue(page, '/unit/1/2', 5201, '23', '23.0 °C', base('postgres'))
  await changeSettingAtPanel(page, '1/1', 5202, 11.5)
  await page.goto(`${base('postgres')}/settings`)
  await field(page, 'HISTORY_MAX_POINTS').locator('input').fill('900')
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
  const shown = page.waitForResponse(response => {
    const url = new URL(response.url())
    return url.pathname === '/api/changes' && url.searchParams.get('scope') === 'device' && response.ok()
  })
  await page.goto(`${root}/changes`)
  const device = await (await shown).json()
  const rows = page.locator('table.changes tbody tr')
  await expect(rows.first()).toBeVisible()
  await expect(page.locator('.changes-page select')).toHaveCount(3)
  await expect(page.getByRole('combobox', { name: 'Art', exact: true })).toHaveCount(0)
  await expect(page.getByLabel('Herkunft').locator('option')).toHaveText(['Alle', '<external>', 'In dieser Oberfläche'])
  await expect(page.getByLabel('Bereich')).toHaveValue('')
  await expect(page.getByLabel('Datenpunkt')).toHaveValue('')
  const pages = Math.max(1, Math.ceil(device.total / device.page_size))
  await expect(page.locator('nav.pages span')).toHaveText(`Seite 1 von ${pages}, ${device.total} Einträge`)
  await expect(rows.first()).toHaveAttribute('data-scope', 'device')
  await expect(page.locator('table.changes tbody tr[data-scope="local"]')).toHaveCount(0)
  await expect(page.getByLabel('Bereich').locator('option[value="settings"]')).toHaveCount(0)
  await expect(page.getByLabel('Datenpunkt').locator('option[value="0"]')).toHaveCount(0)
  const tool = rows.filter({ has: page.getByText('21.0 °C → 22.0 °C', { exact: true }) }).first()
  await expect(tool.getByRole('rowheader')).toContainText('Raumtemperatur SOLL Heizen')
  await expect(tool.locator('.id')).toHaveText('5201')
  await expect(tool.locator('.actor')).toHaveText(username())
  await expect(tool.locator('.sign-in')).toHaveText('SmartGuard-Anmeldung')
  const filtered = page.waitForResponse(response => {
    const url = new URL(response.url())
    return response.ok() && url.pathname === '/api/changes' &&
      url.searchParams.get('unit') === '1/2' && url.searchParams.get('datapoint') === '5201'
  })
  await page.getByLabel('Datenpunkt').selectOption('1/2/5201')
  const { entries } = await (await filtered).json()
  const written = entries.find((entry: { at: number, origin: string }) => entry.at >= writeStarted && entry.origin === 'tool')
  expect(written).toMatchObject({ unit: '1/2', datapoint: 5201, new: 23, outcome: 'confirmed' })
  await expect(rows.first()).toHaveAttribute('data-unit', '1/2')
  await expect(rows.first()).toHaveAttribute('data-datapoint', '5201')
  await expect(rows.first().locator('.change')).toHaveText(/ → 23\.0 °C$/)
  await expect(page.locator('table.changes tbody tr:not([data-unit="1/2"][data-datapoint="5201"])')).toHaveCount(0)
  await page.getByLabel('Datenpunkt').selectOption('')
  // changes outside this interface only
  await page.getByLabel('Herkunft').selectOption('outside')
  await expect(rows.first()).toHaveAttribute('data-origin', 'outside')
  await expect(page.locator('table.changes tbody tr[data-origin="tool"]')).toHaveCount(0)
  await expect(rows.first().locator('.user .actor')).toHaveText('<external>')
  await expect(page.locator('table.changes tbody tr[data-datapoint="5202"]').first().locator('.change')).toHaveText(/ → 11\.5 °C$/)
  await page.getByLabel('Herkunft').selectOption('tool')
  await expect(rows.first()).toHaveAttribute('data-origin', 'tool')
  await expect(page.locator('table.changes tbody tr[data-origin="outside"], table.changes tbody tr[data-scope="local"]')).toHaveCount(0)
  const audit = await page.request.get(`${root}/api/changes?scope=local&unit=settings`)
  expect(audit.ok()).toBe(true)
  expect((await audit.json()).entries[0]).toMatchObject({
    scope: 'local',
    username: username(),
    items: [{ part: 'service', setting: 'HISTORY_MAX_POINTS', new: '900' }]
  })
  await page.goto(`${root}/changes?scope=local&unit=settings&datapoint=0`)
  await expect(tool.locator('.actor')).toHaveText(username())
  await expect(page.getByLabel('Herkunft')).toHaveValue('')
  await expect(page.getByLabel('Bereich')).toHaveValue('')
  await expect(page.getByLabel('Datenpunkt')).toHaveValue('')
  await expect(page.locator('table.changes tbody tr[data-scope="local"]')).toHaveCount(0)
  // the service refuses an unknown filter
  const refused = await page.request.get(`${base('postgres')}/api/changes?origin=somewhere`)
  expect(refused.status()).toBe(400)
  // the setting goes back to its default with the next save
  await page.goto(`${base('postgres')}/settings`)
  await field(page, 'HISTORY_MAX_POINTS').getByRole('button', { name: 'Vorgabe verwenden' }).click()
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
})

test('F33 service settings save pending edits in order while personal controls stay available', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/settings?all`)
  const name = 'HISTORY_MAX_POINTS'
  const points = field(page, name)
  const limit = points.locator('input')
  const status = page.locator('form.settings-form > [role="status"]')
  const menu = await accountMenu(page)
  const language = menu.locator('select[name="language-menu"]')
  const originalLanguage = await language.inputValue()
  const newLanguage = originalLanguage === 'en' ? 'de' : 'en'
  const level = (choice: Level) => menu.locator(`input[name="level-menu"][value="${choice}"]`)
  const originalLevel = await menu.locator('input[name="level-menu"]:checked').inputValue() as Level
  const newLevel = originalLevel === 'expert' ? 'standard' : 'expert'
  await closeAccountMenu(page)

  const expected = [{ operating: { [name]: '800' } }, { operating: { [name]: '850' } }]
  const writes: unknown[] = []
  let releaseFirst!: () => void
  let releaseSecond!: () => void
  const gates = [
    new Promise<void>(resolve => { releaseFirst = resolve }),
    new Promise<void>(resolve => { releaseSecond = resolve })
  ]
  const settingsPath = '**/api/settings'
  await page.route(settingsPath, async route => {
    const request = route.request()
    if (request.method() === 'POST') {
      writes.push(request.postDataJSON())
      await gates[writes.length - 1]
    }
    await route.continue()
  })
  const storedLimit = async () => {
    const answer = await page.request.get(`${base('postgres')}/api/operating`)
    expect(answer.ok()).toBe(true)
    const { fields } = await answer.json() as { fields: { name: string, value: string }[] }
    return fields.find(field => field.name === name)?.value
  }
  try {
    await limit.fill('800')
    await expect.poll(() => writes).toEqual(expected.slice(0, 1))
    await expect(limit).toBeEnabled()
    await limit.fill('825')
    await limit.fill('850')
    // Leaving the service form requests another save while the first write is still held.
    await accountMenu(page)
    await language.selectOption(newLanguage)
    await expect(page.locator('html')).toHaveAttribute('lang', newLanguage)
    await level(newLevel).check()
    await expect(level(newLevel)).toBeChecked()
    await closeAccountMenu(page)
    await expect(status).toHaveAttribute('data-state', 'unsaved')
    expect(writes).toEqual(expected.slice(0, 1))

    releaseFirst()
    await expect.poll(() => writes).toEqual(expected)
    await expect.poll(storedLimit).toBe('800')
    await expect(limit).toHaveValue('850')
    await expect(status).toHaveAttribute('data-state', 'unsaved')
    releaseSecond()
    await expect(status).toHaveAttribute('data-state', 'saved')
    await expect.poll(storedLimit).toBe('850')
    expect(writes).toEqual(expected)
  } finally {
    releaseFirst()
    releaseSecond()
    await page.unroute(settingsPath)
    await accountMenu(page)
    await language.selectOption(originalLanguage)
    await expect(page.locator('html')).toHaveAttribute('lang', originalLanguage)
    await chooseLevel(page, originalLevel)
  }
  await points.locator('button.reset').click()
  await expect(status).toHaveAttribute('data-state', 'saved')
})

test('F20 with SETTINGS_DIALOG=false the dialog is hidden and the API refuses changes', async ({ page }) => {
  await loggedIn(page, 'mysql')
  await openPage(page, 'System')
  await expect(page.locator('section.system [data-operating="off"]')).toContainText('SETTINGS_DIALOG=false')
  await expect(page.getByRole('link', { name: 'Einstellungen öffnen' })).toHaveCount(0)
  await settingsDialog(page)
  await expect(page.locator('[data-operating="off"][data-reason="dialog_off"]')).toBeVisible()
  await expect(page.locator('.operating-field[data-setting]')).toHaveCount(0)
  // the energy costs are no operating setting: their group stays with the dialog off
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  for (const data of [{ name: 'RECORDER_INTERVAL', value: '5s' }, { operating: { RECORDER_INTERVAL: '5s' } }]) {
    const path = 'name' in data ? '/api/operating' : '/api/settings'
    const answer = await page.request.post(`${base('mysql')}${path}`, { headers: { 'x-csrf-token': await csrf(page, base('mysql')) }, data })
    expect(answer.status(), path).toBe(403)
    expect((await answer.json()).code, path).toBe('settings_dialog_off')
  }
})
