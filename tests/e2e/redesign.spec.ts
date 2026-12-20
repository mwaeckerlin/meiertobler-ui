import { test, expect, type Locator, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import {
  accountMenu, base, browserView, card, cardMenu, cardRows, chooseLanguage, chooseLevel, closeAccountMenu, csrf, entryOf, fake, login, loggedIn, navigation, observedDatapoint,
  openChartMenu, openChartTable, overviewReady, reset, resetView, saveDashboardWithoutCost, settled, uncachedSession, useHttpReadings, writeLevels, type Level, type Variant
} from './stack'
import { helpBlocks, helpParts } from './help'

test.beforeEach(async () => { await reset() })

// the cases on PostgreSQL change the view the service stores for the test user; the next case starts from a new user's
test.afterEach(async ({ page }) => {
  if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres')
})

const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))

/** The entries of the first level of the navigation: a link, or the button of a group. */
const topLevel = (page: Page): Promise<string[]> => navigation(page).locator(':scope > ul > li').evaluateAll((items) => items.map((li) => (li.querySelector(':scope > a, :scope > button.group-toggle')?.textContent ?? '').trim()))

/** Display order across the value group followed by the history group. */
const boardRows = (page: Page) => page.locator('.board-cards[data-row="dashboard"]').evaluateAll(rows => rows.map(row => {
  const cards = Array.from(row.querySelectorAll(':scope > .plot-grid > .slot'))
  return { cards: cards.map(c => c.getAttribute('data-card')), sizes: cards.map(c => c.getAttribute('data-size')) }
}))
const common = ['outdoor', 'hot_water', 'cost']
const circuits = ['circuit:1/1', 'circuit:1/2']
const chartKeys = ['chart:outdoor', 'chart:circuit:1/1', 'chart:circuit:1/2', 'chart:hot_water', 'chart:buffers', 'chart:power:1007/1', 'chart:cop:1007/1', 'chart:hours:1007/1', 'chart:cycles:1007/1', 'chart:curve:1/1', 'chart:curve:1/2', 'chart:timeline']
const standardReadings = [...common, 'pump:1007/1', ...circuits]
const standardWithGrid = [...standardReadings, 'grid']
const standardChartSizes = chartKeys.map(() => 'm')
const STANDARD = [{ cards: [...standardReadings, ...chartKeys], sizes: [...standardReadings.map(() => 's'), ...standardChartSizes] }]
const BEGINNER = [{ cards: ['outdoor', ...circuits, 'hot_water', 'chart:outdoor', 'chart:circuit:1/1', 'chart:circuit:1/2', 'chart:hot_water'] }]
const withoutCost = (rows: typeof STANDARD): typeof STANDARD => rows.map(({ cards, sizes }) => ({
  cards: cards.filter(key => key !== 'cost'), sizes: sizes.filter((_, index) => cards[index] !== 'cost')
}))
const activateGrid = () => fake('values', 'POST', { unit: 'controller', id: 2053, value: true })

async function boardDrawn (page: Page, grids: number): Promise<void> {
  await overviewReady(page)
  await expect(page.locator('.board-cards[data-row="dashboard"]')).toHaveCount(grids)
  await expect(card(page, 'hot_water')).toBeVisible()
}
const keysOf = async (page: Page) => (await boardRows(page)).map(({ cards }) => ({ cards }))

async function availableTiles (page: Page): Promise<Locator> {
  await page.getByRole('button', { name: 'Kachel hinzufügen', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
  return dialog.getByRole('combobox', { name: 'Karte auswählen' })
}

/** The stored view of the signed-in user, as the service answers it. */
async function storedView (page: Page, variant: Variant): Promise<{ stored: boolean, user: string, level: string | null, layout: Record<string, any> | null }> {
  return (await page.request.get(`${base(variant)}/api/view`)).json()
}

const lineChart = (page: Page, title: string): Locator => page.locator('.slot[data-plot]').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

async function inSeries (chart: Locator, act: (list: Locator) => Promise<void>): Promise<void> {
  await openChartMenu(chart)
  await act(chart.locator('.series-list'))
}

/** A box of the page in pixels. */
type Box = { left: number, right: number, top: number, bottom: number }
const apart = (a: Box, b: Box): boolean => a.right <= b.left + 0.5 || b.right <= a.left + 0.5 || a.bottom <= b.top + 0.5 || b.bottom <= a.top + 0.5

// F27 header and status

test('F27 the header stands in one line at 1280 px: brand, pages, status and account', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await loggedIn(page, 'live')
  await overviewReady(page)
  // Wider system fonts and a reserved scrollbar leave less space for the navigation.
  await page.evaluate(() => {
    document.documentElement.style.fontFamily = '"DejaVu Sans", system-ui, sans-serif'
    document.documentElement.style.scrollbarGutter = 'stable'
  })
  await page.setViewportSize({ width: 1280, height: 900 })
  const header = page.locator('header.top')
  await expect(header.locator('a.brand')).toHaveText('SmartGuard')
  await expect(header.locator('.menu-button')).toBeHidden()
  const status = header.locator('.status-area > button.status')
  await expect(status).toHaveAttribute('data-state', 'ok')
  await expect(status.locator('.text')).toBeVisible()
  await expect(status.locator('.text')).toHaveText('Keine Störung')
  await expect(status.locator('.short')).toBeHidden()
  await expect(status).toHaveAttribute('aria-label', 'Zustand der Anlage: Keine Störung')
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  await expect(header.locator('button.command')).toHaveCount(0)
  await expect(header.locator('.account > button.account-button')).toHaveText('installer')
  // the visible parts of the header, in their order, share one line
  const parts = await header.evaluate((h) => Array.from(h.children).filter((e) => getComputedStyle(e).display !== 'none').map((e) => {
    const r = e.getBoundingClientRect()
    return { name: e.className || e.tagName.toLowerCase(), top: r.top, bottom: r.bottom }
  }))
  expect(parts.map((p) => p.name)).toEqual(['brand', 'tabs', 'status-area', 'account'])
  const lowestTop = Math.max(...parts.map((p) => p.top))
  const highestBottom = Math.min(...parts.map((p) => p.bottom))
  expect(lowestTop, `one line: ${JSON.stringify(parts)}`).toBeLessThan(highestBottom)
  // the pages themselves stand in one line as well
  const tops = await navigation(page).locator(':scope > ul > li').evaluateAll((items) => items.map((li) => Math.round(li.getBoundingClientRect().top)))
  expect(new Set(tops).size, 'the pages of the navigation in one line').toBe(1)
  // «Profi» keeps the same header links and the settings remain in the account menu.
  await chooseLevel(page, 'expert')
  await expect(header.locator('.account-button')).toHaveText('installer · Profi')
  const expert = navigation(page).locator(':scope > ul > li')
  await expect(expert).toHaveCount(4)
  await expect(header).toHaveAttribute('data-layout', 'wide')
  const expertTops = await expert.evaluateAll(items => items.map(item => Math.round(item.getBoundingClientRect().top)))
  expect(new Set(expertTops).size, 'the expert navigation stays in one line').toBe(1)
  await expect((await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })).toBeVisible()
  await closeAccountMenu(page)
})

test('F27 the status panel shows its groups and opens Fehler, and the account menu opens Einstellungen', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const status = page.locator('header.top button.status')
  await status.click()
  await expect(status).toHaveAttribute('aria-expanded', 'true')
  const panel = page.locator('.popover:not([hidden]) .status-panel')
  await expect(panel).toBeVisible()
  const groups = panel.locator('section > h2')
  const expectedGroups = ['Störungen', 'Verbindung zum SmartGuard', 'Aufzeichnung']
  await expect(groups).toHaveText(expectedGroups)
  const rows = (index: number): Locator => panel.locator('section').nth(index).locator('p.dot')
  await expect(rows(0)).toHaveText(['Keine Störung'])
  await expect(rows(0)).toHaveAttribute('data-state', 'ok')
  await expect(rows(1)).toHaveText([/^Letzte Antwort .+ \(.+\)\.$/])
  await expect(rows(1)).toHaveAttribute('data-state', 'ok')
  // the variant without a database records nothing and says so
  await expect(rows(2)).toHaveText(['Für die Aufzeichnung ist keine Datenbank eingerichtet.'])
  await expect(rows(2)).toHaveAttribute('data-state', 'info')
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
  await expect(groups).toHaveText([...expectedGroups, 'Stromnetz'])
  await expect(rows(3)).toHaveText(['Smart Grid Status · Normalbetrieb'])
  await expect(rows(3)).toHaveAttribute('data-state', 'ok')
  await expect(panel.locator('p.links a')).toHaveText(['Fehler'])
  const faultsLink = panel.getByRole('link', { name: 'Fehler', exact: true })
  await expect(faultsLink).toHaveAttribute('href', '/errors')
  await expect(panel.getByRole('link', { name: 'Einstellungen', exact: true })).toHaveCount(0)
  // Escape closes the panel; the link leads to its page and closes it too
  await page.keyboard.press('Escape')
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  await expect(panel).toHaveCount(0)
  await status.click()
  await faultsLink.click()
  await expect(page).toHaveURL(/\/errors$/)
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  const settingsLink = (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })
  await expect(settingsLink).toHaveAttribute('href', '/settings?all')
  await settingsLink.click()
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen', exact: true })).toBeVisible()
})

test('F27 a fault the SmartGuard reports turns the status red, names it in the panel and stands as the banner of the overview while it lasts', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const status = page.locator('header.top button.status')
  const banner = page.locator('section.overview section.message.alarm.error')
  // no fault: no banner
  await expect(banner).toHaveCount(0)
  await fake('values', 'POST', { unit: 'controller', id: 1005, value: true })
  await expect(status).toHaveAttribute('data-state', 'error', { timeout: 30_000 })
  await expect(status.locator('.text')).toHaveText('Störungen: 1')
  await expect(banner).toBeVisible()
  await expect(banner.locator('h2')).toHaveText('Störungen')
  await expect(banner.locator('p')).toHaveText('Aktive Störung: Sammelstörung Prio 1 (Eingang)')
  // a second fault, an alarm of the heat pump with its number
  await fake('values', 'POST', { unit: '1007/1', id: 1168, value: 5 })
  await expect.poll(() => observedDatapoint(page, 'live', '1007/1', 1168), { timeout: 60_000 }).toMatchObject({
    status: 200, body: { reading: { value: 5 } }
  })
  await expect(status.locator('.text')).toHaveText('Störungen: 2', { timeout: 30_000 })
  await expect(banner.locator('p')).toHaveText('Aktive Störung: Sammelstörung Prio 1 (Eingang); Panasonic: Alarm 5')
  await status.click()
  const faults = page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')
  await expect(faults).toHaveText(['Aktive Störung: Sammelstörung Prio 1 (Eingang); Panasonic: Alarm 5'])
  await expect(faults).toHaveAttribute('data-state', 'error')
  await page.keyboard.press('Escape')
  // the faults end: the banner leaves, the status is in order again
  await fake('values', 'POST', { unit: 'controller', id: 1005, value: false })
  await fake('values', 'POST', { unit: '1007/1', id: 1168, value: 0 })
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await expect(status.locator('.text')).toHaveText('Keine Störung')
  await expect(banner).toHaveCount(0)
})

test('F27 a fault message that cannot be read never shows as all-clear', async ({ page }) => {
  // every read of the controller's fault input 1004 runs into the timeout of the service, from the first one on
  await fake('faults', 'POST', { kind: 'slow', path: '42424242/datapoints/1004', method: 'GET' })
  await loggedIn(page, 'live')
  const status = page.locator('header.top button.status')
  await expect(status).toHaveAttribute('data-state', 'warning', { timeout: 60_000 })
  await expect(status.locator('.text')).toHaveText('Störmeldungen nicht lesbar', { timeout: 30_000 })
  await status.click()
  const faults = page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')
  await expect(faults).toHaveAttribute('data-state', 'warning', { timeout: 30_000 })
  await expect(faults).toHaveText(/^Die Störmeldungen konnten nicht gelesen werden: .*3 Sekunden/)
  await expect(page.locator('.popover:not([hidden]) .status-panel')).not.toContainText('Keine Störung')
  await expect(page.locator('section.overview section.message.alarm')).toHaveCount(0)
})

test('F27 a running grid command has a button beside the status, from the first reading on', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const commands = page.locator('header.top .status-area button.command')
  await expect(commands).toHaveCount(0)
  // the lock signal: the variant without a recorder knows only the reading that first reported it
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  await expect(commands).toHaveCount(1, { timeout: 30_000 })
  await expect(commands).toHaveAttribute('data-state', 'info')
  await expect(commands).toHaveText(/^EVU-Sperre bereits gemeldet: \d/)
  const plain = ((await commands.textContent()) ?? '').replace(/\s+/g, ' ').trim()
  await expect.poll(async () => (await cardRows(card(page, 'grid'))).find((r) => r.name === 'EVU-Sperre Status')).toEqual({ name: 'EVU-Sperre Status', value: 'Aktiviert', small: plain })
  await expect(card(page, 'grid').locator('.card.grid')).toHaveAttribute('data-state', 'info')
  // the button opens the status panel at its group «Stromnetz»
  await commands.click()
  await expect(page.locator('header.top button.status')).toHaveAttribute('aria-expanded', 'true')
  const grid = page.locator('.popover:not([hidden]) .status-panel section').nth(3).locator('p.dot')
  await expect(grid.first()).toHaveText(`EVU-Sperre Status · Aktiviert · ${plain}`)
  await expect(grid.first()).toHaveAttribute('data-state', 'info')
  await page.keyboard.press('Escape')
  // a Smart Grid signal that asks something of the heat pump has a button of its own
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 2 })
  await expect(commands).toHaveText([/^EVU-Sperre bereits gemeldet: \d/, 'Smart Grid Status · Betriebsart «Push»'], { timeout: 30_000 })
  // «Normalbetrieb» asks nothing: no button
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
  await expect(commands).toHaveCount(1, { timeout: 30_000 })
  // the lock ends: no button is left
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: false })
  await expect(commands).toHaveCount(0, { timeout: 30_000 })
})

test('F27 a lock signal whose start the recorder saw names that time on its button', async ({ page }) => {
  test.setTimeout(180_000)
  await loggedIn(page, 'postgres')
  const key = 'controller/2053'
  const from = Math.floor(Date.now() / 1000) - 300
  const history = async (): Promise<Array<{ t: number, v: number | null }>> => {
    const to = Math.floor(Date.now() / 1000) + 1
    const response = await page.request.get(`${base('postgres')}/api/history?series=${key}&from=${from}&to=${to}`)
    expect(response.ok()).toBe(true)
    const answer = await response.json()
    expect(answer.resolution).toBe('raw')
    return answer.series[key]
  }
  // Observe the cleared lock before changing it, so earlier locks cannot satisfy the test.
  await expect.poll(async () => (await history()).at(-1)?.v, { timeout: 60_000 }).toBe(0)
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  let recordedStart = 0
  await expect.poll(async () => {
    const points = await history()
    const lastOff = points.map(point => point.v).lastIndexOf(0)
    recordedStart = lastOff < 0 ? 0 : points.find((point, index) => index > lastOff && point.v === 1)?.t ?? 0
    return recordedStart
  }, { timeout: 60_000 }).toBeGreaterThan(0)
  await page.reload()
  const command = page.locator('header.top .status-area').getByRole('button', { name: /^EVU-Sperre / })
  const time = await localClock(page)
  await expect(command).toHaveText(`EVU-Sperre aufgezeichnet: ${time(recordedStart)}`, { timeout: 30_000 })
})

test('F27 F29 the account menu names the user and switches the language and the level', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const button = page.locator('header.top .account-button')
  await expect(button).toHaveText('installer')
  const panel = await accountMenu(page)
  // the inventory of the menu, in its order: the language is one select labelled «Sprache»
  const select = panel.getByLabel('Sprache', { exact: true })
  await expect(select).toHaveAttribute('name', 'language-menu')
  await expect(select).toHaveValue('de')
  await expect(select.locator('option')).toHaveText(['Deutsch', 'Français', 'Italiano', 'English'])
  expect(await select.locator('option').evaluateAll((options) => options.map((o) => [o.getAttribute('lang'), (o as HTMLOptionElement).value]))).toEqual([['de', 'de'], ['fr', 'fr'], ['it', 'it'], ['en', 'en']])
  // label and select stay inside the panel
  const [panelBox, selectBox] = [await panel.boundingBox(), await select.boundingBox()]
  expect((selectBox?.x ?? 0) + (selectBox?.width ?? 0)).toBeLessThanOrEqual((panelBox?.x ?? 0) + (panelBox?.width ?? 0) + 1)
  await expect(panel.locator('fieldset.levels > legend')).toHaveText('Darstellung')
  await expect(panel.locator('fieldset.levels label')).toHaveText(['Einsteiger', 'Standard', 'Profi'])
  expect(await panel.locator('fieldset.levels input').evaluateAll((inputs) => inputs.map((i) => (i as HTMLInputElement).value))).toEqual(['beginner', 'standard', 'expert'])
  await expect(panel.locator('input[name="level-menu"][value="standard"]')).toBeChecked()
  await expect(panel.getByRole('link')).toHaveText(['Änderungen', 'Fehler', 'System', 'Einstellungen'])
  await expect(panel.getByRole('link', { name: 'Einstellungen', exact: true })).toHaveAttribute('href', '/settings?all')
  await expect(panel.locator('button.logout')).toHaveText('Abmelden')
  await closeAccountMenu(page)
  // The account button names the chosen level and the menu shows the pages of that level.
  await chooseLevel(page, 'expert')
  await expect(button).toHaveText('installer · Profi')
  await expect((await accountMenu(page)).getByRole('link')).toHaveText(['Änderungen', 'Fehler', 'System', 'Einstellungen'])
  await closeAccountMenu(page)
  await chooseLevel(page, 'beginner')
  await expect(button).toHaveText('installer · Einsteiger')
  // the language: the page and the menu follow, the level keeps its choice
  await chooseLanguage(page, 'fr')
  await expect(page.getByRole('heading', { level: 1, name: 'Aperçu' })).toBeVisible()
  await expect(button).toHaveText('installer · Débutant')
  const french = await accountMenu(page)
  await expect(french.locator('fieldset.levels label')).toHaveText(['Débutant', 'Standard', 'Expert'])
  await expect(french.locator('input[name="level-menu"][value="beginner"]')).toBeChecked()
  await expect(french.getByRole('link')).toHaveText(['Réglages'])
  await closeAccountMenu(page)
  await chooseLanguage(page, 'de')
  await chooseLevel(page, 'standard')
  await expect(button).toHaveText('installer')
  // The settings entry opens every group and closes the menu.
  await (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true }).click()
  await expect(page).toHaveURL(/\/settings\?all$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  await expect(button).toHaveAttribute('aria-expanded', 'false')
})

// F28 configurable overview

test('F28 F32 readings and charts keep their own persistent order within each group', async ({ page }) => {
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  await page.goto(base('postgres') + '/system')
  await saveDashboardWithoutCost(page)
  await page.goto(base('postgres'))
  await overviewReady(page)
  await expect.poll(() => boardRows(page)).toEqual(withoutCost(STANDARD))
  const original = (await boardRows(page))[0].cards
  const index = original.indexOf('chart:outdoor')
  expect(index).toBeGreaterThan(0)
  expect(original.slice(0, index)).toContain('outdoor')
  expect(original[index + 1]).toMatch(/^chart:/)
  const storedLayout = async () => (await storedView(page, 'postgres')).layout
  const grip = card(page, 'chart:outdoor').locator('[data-chart-grip]')
  await grip.press('ArrowLeft')
  expect((await boardRows(page))[0].cards).toEqual(original)
  await grip.press('ArrowRight')
  const expected = original.slice()
  ;[expected[index + 1], expected[index]] = [expected[index], expected[index + 1]]
  await expect.poll(storedLayout).toMatchObject({ hidden: ['cost'], order: { dashboard: expected } })
  await page.reload()
  await overviewReady(page)
  await expect.poll(async () => (await boardRows(page))[0].cards).toEqual(expected)
  await card(page, 'chart:outdoor').locator('[data-chart-grip]').press('ArrowLeft')
  await expect.poll(storedLayout).toMatchObject({ hidden: ['cost'], order: { dashboard: original } })

  const reading = '1/1/1002'
  const unavailable = 'value:' + reading
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: 32 })
  await expect.poll(() => observedDatapoint(page, 'postgres', '1/1', 1002)).toMatchObject({
    status: 200, body: { reading: { value: 32 } }
  })
  await expect.poll(async () => {
    const inventory = await (await page.request.get(base('postgres') + '/api/units/inactive')).json()
    return Object.hasOwn(inventory, reading)
  }).toBe(false)
  const saved = (await storedLayout())!
  const withUnavailable = [original[0], unavailable, ...original.slice(1)]
  expect((await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { ...saved, added: [unavailable], order: { dashboard: withUnavailable } } }
  })).ok()).toBe(true)

  const suppliesHistory = (url: URL) => url.pathname === '/api/history' && (url.searchParams.get('series') ?? '').split(',').includes(reading)
  let start!: () => void, release!: () => void
  const waiting = new Promise<void>(done => { start = done })
  const held = new Promise<void>(done => { release = done })
  const uncached = await uncachedSession(page)
  try {
    await useHttpReadings(uncached)
    await uncached.route(suppliesHistory, async route => {
      const response = await route.fetch()
      const json = await response.json()
      json.series[reading] = []
      await route.fulfill({ response, json })
    })
    await uncached.route(url => url.pathname === '/api/units/1/1/datapoints/1002', async route => {
      const response = await route.fetch()
      expect((await response.json()).reading.value).toBe(32)
      start()
      await held
      await route.fulfill({ response })
    })
    const reopened = await uncached.newPage()
    const history = reopened.waitForResponse(response => suppliesHistory(new URL(response.url())))
    await reopened.goto(base('postgres'))
    expect((await (await history).json()).series[reading]).toEqual([])
    await waiting
    await expect(card(reopened, unavailable)).toHaveCount(0)
    await expect.poll(async () => (await boardRows(reopened))[0]?.cards).toEqual(original)
    await card(reopened, original[0]).locator('[data-chart-grip]').press('ArrowRight')
    const moved = [original[1], unavailable, original[0], ...original.slice(2)]
    await expect.poll(storedLayout).toMatchObject({ hidden: ['cost'], added: [unavailable], order: { dashboard: moved } })
    await expect.poll(async () => (await boardRows(reopened))[0]?.cards).toEqual(moved.filter(key => key !== unavailable))
  } finally {
    release()
    await uncached.unrouteAll({ behavior: 'wait' })
    await uncached.close()
  }
})

test('F28 the overview shows the rows and cards of the level Standard in their default order and size', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  await expect.poll(() => boardRows(page)).toEqual(withoutCost(STANDARD))
  await expect(page.locator('.page-head button.customize')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Kachel hinzufügen', exact: true })).toBeVisible()
  await expect(page.locator('.edit-bar')).toHaveCount(0)
  await expect(page.locator('.slot[data-new]')).toHaveCount(0)
  // Current readings show their units.
  await expect(card(page, 'outdoor').locator('.card-heading h3')).toHaveText('Aussentemperatur')
  await expect(card(page, 'hot_water').locator('.card-heading h3')).toHaveText('Warmwasser')
  await expect(card(page, 'hot_water').locator('p.value')).toContainText('°C')
  await expect(card(page, 'hot_water').locator('p.context')).toHaveCount(0)
  await expect(card(page, 'cost')).toHaveCount(0)
  await expect(card(page, 'circuit:1/1').locator('.card-body a')).toHaveCount(0)
})

test('F28 outdoor temperature shows the recorded extrema of the selected period', async ({ page }) => {
  const day = 86_400
  const outdoorHistory = (url: URL) => url.pathname === '/api/history' &&
    (url.searchParams.get('series') ?? '').split(',').includes('controller/1115')
  await page.route(outdoorHistory, async route => {
    const query = new URL(route.request().url()).searchParams
    const from = Number(query.get('from'))
    const to = Number(query.get('to'))
    const older = to < Date.now() / 1000 - day
    const samples = [
      { t: to - 3 * day, v: 5, min: older ? -9.5 : -7.2, max: 11.5 },
      { t: to - 900, v: -1.4, min: -1.6, max: -1.3 }
    ].filter(sample => sample.t >= from)
    await route.fulfill({ json: { active: true, resolution: 'aggregate', series: {
      'controller/1115': samples
    } } })
  })
  await loggedIn(page, 'postgres')
  const outdoor = card(page, 'outdoor')
  await expect(outdoor.locator('.temperature-range dl')).toHaveAccessibleName('Minimum und Maximum')
  await expect(outdoor.locator('.temperature-range dd')).toHaveText(['-1.3 °C', '-1.6 °C'])
  await expect(outdoor.locator('.temperature-range dt')).toHaveText(['↑Max.', '↓Min.'])
  for (const width of [390, 1440]) {
    await page.setViewportSize({ width, height: 900 })
    const current = await outdoor.locator('.value').boundingBox()
    const [maximum, minimum] = await outdoor.locator('.temperature-range dt').evaluateAll(nodes =>
      nodes.map(node => ({ x: node.getBoundingClientRect().x, y: node.getBoundingClientRect().y })))
    expect(current).not.toBeNull()
    expect(current!.x + current!.width).toBeLessThanOrEqual(maximum.x + 1)
    expect(minimum.x).toBeCloseTo(maximum.x, 0)
    expect(minimum.y).toBeGreaterThan(maximum.y)
  }
  await expect(outdoor.locator('.card-heading [data-chart-menu]')).toHaveAttribute('aria-expanded', 'false')
  const weekLoaded = page.waitForResponse(response => {
    const url = new URL(response.url())
    return outdoorHistory(url) && Number(url.searchParams.get('to')) - Number(url.searchParams.get('from')) >= 6 * day
  })
  await page.getByRole('button', { name: '7 Tage', exact: true }).click()
  await weekLoaded
  await expect(outdoor.locator('.temperature-range dl')).toHaveAccessibleName('Minimum und Maximum')
  await expect(outdoor.locator('.temperature-range dd')).toHaveText(['11.5 °C', '-7.2 °C'])
  await page.getByRole('button', { name: 'Früher', exact: true }).click()
  await expect(outdoor.locator('.temperature-range dd')).toHaveText(['11.5 °C', '-9.5 °C'])
  await page.getByRole('button', { name: 'Eigener Zeitraum', exact: true }).click()
  await page.locator('.period-custom input[name="from"]').fill('2024-03-31')
  const springDay = page.waitForResponse(response => {
    const url = new URL(response.url())
    return outdoorHistory(url) && url.searchParams.get('whole_intervals') === 'true' &&
      Number(url.searchParams.get('from')) === Date.parse('2024-03-31T00:00:00+01:00') / 1000 &&
      Number(url.searchParams.get('to')) === Date.parse('2024-04-01T00:00:00+02:00') / 1000
  })
  await page.locator('.period-custom input[name="to"]').fill('2024-03-31')
  await springDay
  await expect(outdoor.locator('.temperature-range dd')).toHaveText(['-1.3 °C', '-1.6 °C'])
})

test('F28 releasing the grip after a viewport resize uses the last visibly marked tile', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 1100 })
  await activateGrid()
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  const grid = page.locator('.board-cards[data-row="dashboard"] > .plot-grid[data-card-group="values"]')
  const slots = grid.locator(':scope > .slot')
  const order = () => slots.evaluateAll(items => items.map(el => el.getAttribute('data-card')!))
  const original = await order()
  expect(original.slice(0, 2)).toEqual(['outdoor', 'hot_water'])
  const source = card(page, 'outdoor')
  const target = card(page, 'hot_water')
  const grip = source.locator('[data-chart-grip]')
  await grip.hover()
  await page.mouse.down()
  try {
    const box = (await target.boundingBox())!
    const point = { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) }
    const hit = () => page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-card]')?.getAttribute('data-card'), point)
    await page.mouse.move(point.x, point.y, { steps: 6 })
    expect(await hit()).toBe('hot_water')
    await expect(target).toHaveAttribute('data-drop-target', 'after')
    // The single column becomes a grid while the user holds the pointer still.
    await page.setViewportSize({ width: 1280, height: 1100 })
    await expect.poll(() => target.boundingBox().then(box => box!.x)).toBeGreaterThan(point.x)
    expect(await hit()).not.toBe('hot_water')
    await expect(target).toHaveAttribute('data-drop-target', 'after')
  } finally {
    await page.mouse.up()
  }
  const expected = ['hot_water', 'outdoor', ...original.slice(2)]
  const existingTiles = (keys: string[]) => keys.filter(key => original.includes(key))
  await expect.poll(async () => existingTiles(await order())).toEqual(expected)
  await expect.poll(async () => existingTiles((await storedView(page, 'postgres')).layout?.order?.dashboard ?? [])).toEqual(expected)
  await page.reload()
  await expect.poll(async () => existingTiles(await order())).toEqual(expected)
})

for (const width of [1600, 390]) {
  test(`F28 the grip swaps adjacent charts in both directions and saves the result at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 1100 })
    await loggedIn(page, 'postgres')
    await resetView(page, 'postgres')
    await page.reload()
    const source = card(page, 'chart:circuit:1/1')
    const neighbor = card(page, 'chart:circuit:1/2')
    const preceding = () => source.evaluate(el => el.nextElementSibling?.getAttribute('data-card'))
    await expect.poll(preceding).toBe('chart:circuit:1/2')
    for (const forward of [true, false]) {
      const grip = source.locator('[data-chart-grip]')
      await grip.scrollIntoViewIfNeeded()
      await grip.hover()
      await page.mouse.down()
      try {
        await expect(source).toHaveAttribute('data-dragging', '')
        await expect(source).not.toHaveAttribute('data-chart-press', '')
        await neighbor.scrollIntoViewIfNeeded()
        const row = (tile: Locator) => tile.evaluate(el => (el as HTMLElement).offsetTop)
        const sameRow = Math.abs(await row(neighbor) - await row(source)) < 2
        await expect(async () => {
          const box = (await neighbor.boundingBox())!
          // Read the target again if the scroll container moves during the pointer motion.
          const x = sameRow ? (forward ? box.x - 2 : box.x + box.width + 2) : box.x + box.width / 2
          const y = box.y + (sameRow ? Math.min(box.height / 2, 120) : box.height / 2)
          if (!sameRow) {
            const hit = await neighbor.evaluate((el, point) => el.contains(document.elementFromPoint(point.x, point.y)), { x, y })
            expect(hit, 'the stacked target is visible below the sticky toolbar').toBe(true)
          }
          await page.mouse.move(x, y, { steps: 8 })
          await expect(neighbor).toHaveAttribute('data-drop-target', forward ? 'after' : 'before', { timeout: 750 })
        }).toPass({ timeout: 15_000 })
      } finally {
        await page.mouse.up()
      }
      const saved = () => storedView(page, 'postgres').then(v => v.layout?.order?.dashboard ?? [])
      await expect.poll(saved).toContain('chart:circuit:1/2')
      await expect.poll(async () => {
        const order = await saved()
        return order.indexOf('chart:circuit:1/1') - order.indexOf('chart:circuit:1/2')
      }).toBe(forward ? 1 : -1)
      await page.reload()
      await expect.poll(() => source.evaluate((el, after) => (after ? el.previousElementSibling : el.nextElementSibling)?.getAttribute('data-card'), forward)).toBe('chart:circuit:1/2')
    }
  })
}

test('F28 a chart can be renamed, dragged next to another chart and moved back by keyboard', async ({ page, browserName }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  const source = card(page, 'chart:outdoor')
  const target = card(page, 'chart:power:1007/1')
  const title = source.getByRole('heading')
  await source.locator('.card-heading [data-board-action="rename"]').click()
  const input = source.locator('[data-chart-title-input]')
  await input.fill('Meine Messwerte')
  await input.press('Enter')
  await expect(title).toHaveText('Meine Messwerte')
  const grip = source.locator('[data-chart-grip]')
  const plots = page.locator('.board-cards[data-row="dashboard"] > .plot-grid[data-card-group="history"]')
  const order = () => plots.locator(':scope > .slot').evaluateAll(slots => slots.map(slot => slot.getAttribute('data-card')))
  const distance = (keys: (string | null)[]) => Math.abs(keys.indexOf('chart:outdoor') - keys.indexOf('chart:power:1007/1'))
  expect(distance(await order())).toBeGreaterThan(1)
  await grip.dragTo(target.locator('[data-chart-grip]'))
  await expect.poll(async () => distance(await order())).toBe(1)
  await expect.poll(async () => (await storedView(page, 'postgres')).layout?.order?.dashboard?.filter((key: string) => chartKeys.includes(key))).toEqual(await order())
  await page.reload()
  await expect(title).toHaveText('Meine Messwerte')
  const before = await order()
  expect(distance(before)).toBe(1)
  const index = before.indexOf('chart:outdoor')
  await grip.focus()
  await grip.press(index ? 'ArrowLeft' : 'ArrowRight')
  await expect.poll(order).not.toEqual(before)
  await expect(grip).toBeFocused()
  if (browserName === 'chromium') {
    await page.setViewportSize({ width: 390, height: 1000 })
    const orderNow = await order()
    const first = card(page, orderNow[0]!)
    const second = card(page, orderNow[1]!)
    await first.evaluate(el => {
      const header = document.querySelector('header.top')!.getBoundingClientRect()
      const toolbar = document.querySelector('.overview .page-head')!.getBoundingClientRect()
      el.closest('main')!.scrollBy({ top: el.getBoundingClientRect().top - header.bottom - toolbar.height - 16, behavior: 'instant' })
    })
    const button = first.locator('[data-chart-grip]')
    await button.hover()
    const handle = (await button.boundingBox())!
    const start = { x: handle.x + handle.width / 2, y: handle.y + handle.height / 2 }
    const targetPoint = () => second.evaluate(slot => {
      const box = slot.getBoundingClientRect()
      const toolbar = document.querySelector('.overview .page-head')!.getBoundingClientRect()
      const main = slot.closest('main')!.getBoundingClientRect()
      const x = Math.round(box.left + box.width * 0.75)
      const y = Math.round(Math.max(box.top + 24, toolbar.bottom + 12))
      if (y >= Math.min(main.bottom, window.innerHeight) - 64 || y >= box.bottom - 4) return null
      return slot.contains(document.elementFromPoint(x, y)) ? { x, y } : null
    })
    const touch = await page.context().newCDPSession(page)
    try {
      await touch.send('Emulation.setTouchEmulationEnabled', { enabled: true })
      await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [start] })
      await expect(first).toHaveAttribute('data-dragging', '')
      let end = await targetPoint()
      if (!end) {
        const edge = await page.locator('main.app-main').evaluate(main => Math.min(main.getBoundingClientRect().bottom, window.innerHeight) - 16)
        await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: start.x, y: edge }] })
        await expect.poll(async () => (end = await targetPoint()) !== null).toBe(true)
      }
      await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [end!] })
      await expect(second).toHaveAttribute('data-drop-target', 'after')
      await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
      await expect.poll(order).toEqual([orderNow[1],orderNow[0],...orderNow.slice(2)])
      await expect.poll(async () => (await storedView(page, 'postgres')).layout?.order?.dashboard?.filter((key: string) => chartKeys.includes(key))).toEqual(await order())
    } finally {
      await touch.send('Emulation.setTouchEmulationEnabled', { enabled: false })
      await touch.detach()
    }
  }
})

async function provideRecordedEnergy (page: Page): Promise<void> {
  const root = base('postgres')
  const until = Math.floor(Date.now() / 1000)
  const response = await page.request.get(`${root}/api/energy/report?since=${until - 86_400}&until=${until}&step=hour`)
  expect(response.ok()).toBe(true)
  const answer = await response.json()
  const hour = answer.report.rows.find((row: { start: number, seconds: number }) => row.start > until - 43_200 && row.seconds === 3600)
  if (!hour) throw new Error('The dashboard report has no complete hour for the Energy card fixture.')
  // Supply a recorded installation amount even when the recorder has just started.
  const covered = Math.max(0, hour.seconds - hour.covered)
  for (const row of [hour, answer.report.total]) {
    row.kwh += 1.25
    row.chf += answer.report.tariffs ? 0.35 : 0
    row.covered += covered
  }
  await page.route(url => url.pathname === '/api/energy/report' && url.searchParams.has('since'), route => route.fulfill({ json: answer }))
}

test('F28 cards can be moved, removed and restored, and added readings and charts survive a reload', async ({ page }) => {
  await activateGrid()
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: 32 })
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await provideRecordedEnergy(page)
  try {
    await page.reload()
    await boardDrawn(page, STANDARD.length)
    await expect(card(page, 'grid').locator('.metric-pair[data-series="controller/2053"] .metric-value')).toContainText(/^Aktiviert/)
    // Readings and charts use the same handle, including keyboard movement.
    const tools = (key: string) => cardMenu(card(page, key))
    await expect((await tools('outdoor')).locator('[data-board-action="remove"]')).toBeVisible()
    await expect((await tools('outdoor')).getByRole('combobox', { name: 'Grösse' })).toHaveCount(0)
    await page.keyboard.press('Escape')
    // Hide a default tile before the first move, then restore its original slot.
    const currentAmount = card(page, 'cost').locator('.card-body p.value')
    await expect(currentAmount).toContainText(/CHF|kWh/)
    const energyTitle = (await currentAmount.innerText()).includes('kWh') ? 'Stromverbrauch' : 'Energiekosten'
    await expect(card(page, 'cost').getByRole('heading')).toHaveText(energyTitle)
    await (await tools('cost')).locator('[data-board-action="remove"]').click()
    await expect(card(page, 'cost')).toHaveCount(0)
    await card(page, 'hot_water').locator('[data-chart-grip]').press('ArrowLeft')
    const moved = ['hot_water', 'outdoor', ...standardWithGrid.slice(2), ...chartKeys]
    await expect.poll(async () => (await keysOf(page))[0].cards).toEqual(moved.filter(key => key !== 'cost'))
    const picker = await availableTiles(page)
    await expect(picker.locator('option[value="cost"]')).toHaveText(energyTitle)
    await picker.selectOption('cost')
    await page.getByRole('dialog').getByRole('button', { name: 'Hinzufügen' }).click()
    await expect.poll(async () => (await keysOf(page))[0].cards).toEqual(moved)
    await (await tools('cost')).locator('[data-board-action="remove"]').click()
    await expect(card(page, 'cost')).toHaveCount(0)
    await expect(card(page, 'grid')).toHaveAttribute('data-size', 's')
    // add a value card: the return temperature of circuit 50; the list names the part of each value
    await page.getByRole('button', { name: 'Kachel hinzufügen', exact: true }).click()
    const add = page.getByRole('dialog')
    await add.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
    const readings = add.getByRole('combobox', { name: 'Karte auswählen' })
    const group = readings.locator('optgroup[label="50 FBH Haus"]')
    await expect(group.locator('option[value="value:1/1/1002"]')).toHaveText('Rücklauftemperatur IST')
    await expect(readings.locator('option[value^="value:1/3/"]')).toHaveCount(0)
    await readings.selectOption('value:1/1/1002')
    await add.getByRole('button', { name: 'Hinzufügen' }).click()
    await expect(card(page, 'value:1/1/1002')).toHaveCount(1)
    await expect(card(page, 'value:1/1/1002').locator('.card-heading h3')).toHaveText('Rücklauftemperatur IST')
    const originalSize = page.viewportSize()!
    await page.setViewportSize({ width: 568, height: 320 })
    await page.locator('button[data-board-action="add"]').click()
    const dialog = page.locator('dialog.chart-editor')
    await expect(dialog).toBeVisible()
    expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    const option = (name: string, part: string) => dialog.getByRole('group', { name: part, exact: true }).getByRole('checkbox', { name: new RegExp(name) })
    const create = dialog.getByRole('button', { name: 'Grafik hinzufügen' })
    await expect(create).toBeDisabled()
    await dialog.getByRole('textbox', { name: 'Titel' }).fill('Vorlauf der beiden Heizkreise')
    await dialog.locator('[data-series-group="1/1"] button[aria-expanded]').click()
    await option('Vorlauftemperatur IST', '50 FBH Haus').check()
    const search = dialog.getByRole('searchbox')
    await search.fill('radiatoren')
    await expect(option('Vorlauftemperatur IST', '50 FBH Haus')).toBeHidden()
    await option('Vorlauftemperatur IST', '60 Radiatoren').check()
    await search.fill('keine-solche-datenreihe')
    await expect(dialog.getByRole('status')).toContainText('Keine passende Datenreihe')
    await search.fill('')
    await expect(option('Vorlauftemperatur IST', '50 FBH Haus')).toBeChecked()
    await expect(dialog.locator('[data-chosen-series]')).toHaveCount(2)
    await expect(dialog.locator('input[value="1007/1/1049"]'), 'power can be combined with temperatures').toBeEnabled()
    await create.click()
    await expect(dialog).toHaveCount(0)
    await page.setViewportSize(originalSize)
    await expect(card(page, 'custom:1')).toHaveCount(1)
    await expect(page.locator('.board-cards[data-row="dashboard"] [data-card="custom:1"]')).toBeVisible()
    await expect.poll(async () => (await storedView(page, 'postgres')).layout?.custom?.['custom:1']).toEqual(['1/1/1001', '1/2/1001'])
    await expect(page.locator('.edit-bar')).toHaveCount(0)
    const stored = await storedView(page, 'postgres')
    expect(stored.stored).toBe(true)
    expect(stored.layout?.order?.dashboard).toEqual(moved)
    expect(stored.layout?.hidden).toEqual(['cost'])
    expect(stored.layout?.size ?? {}).toEqual({})
    expect(stored.layout?.added).toEqual(['value:1/1/1002', 'custom:1'])
    expect(stored.layout?.custom).toEqual({ 'custom:1': ['1/1/1001', '1/2/1001'] })
    // the reload reads the stored arrangement: order, hidden card, size, added value and the own chart with its two lines
    await page.reload()
    await boardDrawn(page, STANDARD.length)
    const rows = await boardRows(page)
    expect(rows[0].cards).toEqual(['hot_water', 'outdoor', ...standardWithGrid.slice(3), 'value:1/1/1002', ...chartKeys, 'custom:1'])
    expect(rows[0].sizes[rows[0].cards.indexOf('grid')]).toBe('s')
    const own = card(page, 'custom:1')
    await expect(own.locator('h3')).toHaveText('Vorlauf der beiden Heizkreise')
    await openChartMenu(own)
    await expect(own.locator('label.series-row')).toHaveCount(2)
    expect((await storedView(page, 'postgres')).layout?.titles?.['custom:1']).toBe('Vorlauf der beiden Heizkreise')
    await expect(own.locator('path.series[data-series="1/1/1001"]')).toHaveCount(1, { timeout: 60_000 })
    await expect(own.locator('path.series[data-series="1/2/1001"]')).toHaveCount(1)
    await expect(page.locator('.slot[data-new]')).toHaveCount(0)
  } finally {
    await page.unrouteAll({ behavior: 'wait' })
  }
})

test('F28 card menus preserve personal names and hidden readings after reload', async ({ page }) => {
  await activateGrid()
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  const grid = card(page, 'grid')
  await grid.locator('.card-heading [data-board-action="rename"]').click()
  await grid.locator('[data-chart-title-input]').fill('Stromversorgung')
  await grid.locator('[data-chart-title-input]').press('Enter')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await expect.poll(async () => (await browserView(page))?.layout?.titles?.grid).toBe('Stromversorgung')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await expect((await availableTiles(page)).locator('option[value="outdoor"]')).toHaveText('Aussentemperatur')
  await page.keyboard.press('Escape')
  await expect(grid.getByRole('heading')).toHaveText('Stromversorgung')
})

test('F28 automatic saving reports its failure, and a retry stores the same arrangement', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  // the service answers the next stores with an error, as a database that fails
  await page.route('**/api/view', async (route) => {
    if (route.request().method() === 'POST') await route.fulfill({ status: 500, contentType: 'application/json', body: JSON.stringify({ code: 'internal', message: 'the database does not answer', params: {} }) })
    else await route.continue()
  })
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  const failure = page.locator('p.view-note[role="alert"]')
  await expect(failure).toContainText('Deine Ansicht ist nicht gespeichert.')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  expect((await storedView(page, 'postgres')).layout?.hidden ?? []).toEqual([])
  await page.unroute('**/api/view')
  await page.getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect.poll(async () => (await storedView(page, 'postgres')).layout?.hidden).toEqual(['outdoor'])
  await expect(failure).toHaveCount(0)
  await expect(card(page, 'outdoor')).toHaveCount(0)
  expect((await storedView(page, 'postgres')).layout?.hidden).toEqual(['outdoor'])
})

test('F28 the dashboard add dialog lets the user restore or keep the personal dashboard', async ({ page }) => {
  await activateGrid()
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  await expect(card(page, 'outdoor')).toHaveCount(0)
  // Cancelling the reset keeps the saved personal layout.
  await page.getByRole('button', { name: 'Kachel hinzufügen', exact: true }).click()
  const bar = page.getByRole('dialog')
  await bar.getByRole('button', { name: 'Standard wiederherstellen' }).click()
  const question = bar.locator('.confirm[role="alertdialog"]')
  await expect(question).toContainText('Die eigene Anordnung durch die Vorgabe für Standard ersetzen?')
  await expect(question.locator('button')).toHaveText(['Ersetzen', 'Abbrechen'])
  await question.getByRole('button', { name: 'Abbrechen' }).click()
  await expect(question).toHaveCount(0)
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await bar.getByRole('button', { name: 'Standard wiederherstellen' }).click()
  await bar.locator('.confirm[role="alertdialog"]').getByRole('button', { name: 'Ersetzen' }).click()
  await expect(card(page, 'outdoor')).toHaveCount(1)
  await expect.poll(async () => (await browserView(page))?.layout?.hidden ?? []).toEqual([])
  await expect.poll(() => boardRows(page)).toEqual(withoutCost([{ cards: [...standardWithGrid, ...chartKeys], sizes: [...standardWithGrid.map(() => 's'), ...standardChartSizes] }]))
  if (await bar.isVisible()) await page.keyboard.press('Escape')
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  await page.goto(`${base('live')}/settings`)
  const settings = page.locator('.operating-page')
  await expect(settings.getByRole('heading', { name: 'Übersicht', exact: true })).toHaveCount(0)
  await expect(settings.getByText('Kachel hinzufügen', { exact: true })).toHaveCount(0)
  await expect(settings.getByText('Standard wiederherstellen', { exact: true })).toHaveCount(0)
  await page.goto(base('live'))
  await boardDrawn(page, STANDARD.length)
  await expect((await availableTiles(page)).locator('option[value="outdoor"]')).toHaveText('Aussentemperatur')
  await page.keyboard.press('Escape')
  await expect.poll(async () => (await browserView(page))?.layout?.hidden).toEqual(['outdoor'])
})

test('F28 without a database the arrangement holds in this browser', async ({ page }) => {
  await activateGrid()
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  let stores = 0
  page.on('request', (request) => { if (new URL(request.url()).pathname === '/api/view' && request.method() === 'POST') stores++ })
  const grid = card(page, 'grid')
  await expect(grid.locator('.card-body > .card')).toHaveAttribute('data-state', 'info')
  await expect(grid.locator('.metric-pair[data-series="controller/2053"] .metric-value')).toContainText(/^Aktiviert/)
  await grid.locator('.card-heading [data-board-action="rename"]').click()
  const title = grid.locator('[data-chart-title-input]')
  await expect(title, 'the grid title editor opens after the click').toBeVisible()
  await title.fill('Stromnetz zu Hause')
  await title.press('Enter')
  expect(stores, 'nothing is sent to the service').toBe(0)
  expect((await browserView(page))?.layout?.titles?.grid).toBe('Stromnetz zu Hause')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(grid.getByRole('heading')).toHaveText('Stromnetz zu Hause')
  // the service of this variant keeps no view and refuses to store one
  const view = await storedView(page, 'live')
  expect([view.stored, view.user, view.level, view.layout]).toEqual([false, 'installer', null, null])
  const refused = await page.request.post(`${base('live')}/api/view`, { headers: { 'x-csrf-token': await csrf(page, base('live')) }, data: { level: 'standard', layout: {} } })
  expect(refused.status()).toBe(409)
  expect((await refused.json()).code).toBe('view_no_database')
})

test('F28 the service refuses a view with an unknown level, an overview that is no object, one that is too large and one without its token', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // away from the overview, which stores its visits when it opens
  await page.goto(`${base('postgres')}/system`)
  await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
  await resetView(page, 'postgres')
  const viewOf = async (): Promise<unknown> => {
    const { level, layout } = await storedView(page, 'postgres')
    return { level, layout }
  }
  const before = await viewOf()
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  const send = async (data: unknown, withToken = true): Promise<[number, string]> => {
    const answer = await page.request.post(`${base('postgres')}/api/view`, { headers: withToken ? headers : {}, data })
    return [answer.status(), (await answer.json()).code]
  }
  expect(await send({ level: 'guru', layout: {} })).toEqual([400, 'view_bad_level'])
  expect(await send({ level: 'standard', layout: [] })).toEqual([400, 'view_bad_layout'])
  expect(await send({ level: 'standard', layout: { hidden: ['x'.repeat(70_000)] } })).toEqual([413, 'view_too_large'])
  const [status] = await send({ level: 'expert', layout: {} }, false)
  expect(status, 'a store without the CSRF token').toBe(403)
  expect(await viewOf(), 'every refusal leaves the stored view').toEqual(before)
})

for (const variant of ['postgres', 'mariadb', 'mysql'] as const) {
  test(`F28 ${variant} stores an overview of exactly 65000 bytes and refuses one byte more`, async ({ page }) => {
    await loggedIn(page, variant)
    await page.goto(`${base(variant)}/system`)
    await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
    await resetView(page, variant)
    const headers = { 'x-csrf-token': await csrf(page, base(variant)) }
    const send = async (layout: unknown): Promise<[number, string | undefined]> => {
      const answer = await page.request.post(`${base(variant)}/api/view`, { headers, data: { level: 'standard', layout } })
      return [answer.status(), (await answer.json()).code]
    }
    // {"hidden":["…"]} takes 15 bytes around the text; the limit counts UTF-8 bytes, so it stays
    // inside the 65535 bytes of a MySQL TEXT column
    const exact = { hidden: ['x'.repeat(65_000 - 15)] }
    expect(new TextEncoder().encode(JSON.stringify(exact)).length).toBe(65_000)
    const over = { hidden: ['x'.repeat(65_000 - 14)] }
    expect(await send(over)).toEqual([413, 'view_too_large'])
    // 32493 times «ä» are 64986 bytes but only 32493 characters: a limit counted in characters would take it
    const wide = { hidden: ['ä'.repeat(32_493)] }
    expect(new TextEncoder().encode(JSON.stringify(wide)).length).toBe(65_001)
    expect(await send(wide)).toEqual([413, 'view_too_large'])
    const [accepted] = await send(exact)
    expect(accepted).toBe(200)
    const stored = await storedView(page, variant)
    expect(stored.layout?.hidden, 'the database returns the whole overview').toEqual(exact.hidden)
  })
}

// F29 display levels

test('F29 beginners see outdoor, each active circuit flow and hot water as current readings and histories', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const standardPages = ['Übersicht', 'Temperaturanpassung', 'Anlagenteile', 'Energiekosten']
  expect(await topLevel(page)).toEqual(standardPages)
  await expect(page.locator('p.level-more')).toHaveCount(0)
  await chooseLevel(page, 'beginner')
  expect(await topLevel(page)).toEqual(['Übersicht', 'Temperaturanpassung', 'Energiekosten'])
  await expect(navigation(page).locator('li.group')).toHaveCount(0)
  await boardDrawn(page, BEGINNER.length)
  await expect.poll(() => keysOf(page), { timeout: 60_000 }).toEqual(BEGINNER)
  for (const unit of ['1/1', '1/2']) {
    const tile = card(page, `circuit:${unit}`)
    const flow = tile.locator(`.metric-pair[data-series="${unit}/1001"]`)
    await expect(flow.locator(':scope > dt')).toHaveText('Vorlauftemperatur')
    const reading = flow.locator(':scope > dd > .metric-quantity')
    await expect(reading).toHaveText(/\d+[.,]\d+\s*°C/)
    await expect(flow.getByRole('link')).toHaveCount(0)
    await expect(card(page, `chart:circuit:${unit}`).locator(`li[data-series="${unit}/1001"]`)).toBeVisible()
  }
  await expect(card(page, 'circuit:1/3')).toHaveCount(0)
  await expect(card(page, 'chart:circuit:1/3')).toHaveCount(0)
  await expect(card(page, 'chart:outdoor').locator('li[data-series="controller/1115"]')).toBeVisible()
  await expect(card(page, 'chart:hot_water').locator('li[data-series="3/1/1001"]')).toBeVisible()
  for (const key of ['outdoor', 'hot_water', 'circuit:1/1']) {
    await expect(card(page, key).locator('.card-body a')).toHaveCount(0)
  }
  await expect(page.locator('p.level-more')).toHaveCount(0)
  await chooseLevel(page, 'standard')
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  expect(await topLevel(page)).toEqual(standardPages)
  await boardDrawn(page, STANDARD.length)
  await expect.poll(() => boardRows(page), { timeout: 60_000 }).toEqual(withoutCost(STANDARD))
  await expect(page.locator('p.level-more')).toHaveCount(0)
  await expect(card(page, 'circuit:1/1').locator('p.actions a.button')).toHaveCount(0)
  // «Profi» keeps the chosen charts compact until their controls are requested.
  await chooseLevel(page, 'expert')
  expect(await topLevel(page)).toEqual(standardPages)
  await boardDrawn(page, STANDARD.length)
  expect(await keysOf(page)).toEqual(withoutCost(STANDARD).map(({ cards }) => ({ cards })))
  await expect(lineChart(page, 'Aussen und Wärmepumpe').locator('[data-chart-menu]')).toHaveAttribute('aria-expanded', 'false')
  // A unit out of service stays out of the available cards at «Profi» too.
  await page.getByRole('button', { name: 'Kachel hinzufügen', exact: true }).click()
  await page.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
  await expect(page.getByRole('dialog').locator('option[value^="value:1/3/"]')).toHaveCount(0)
})

test('F29 the first overview opens directly on the user’s cards', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const redundant = page.getByRole('button', { name: /Weniger zeigen|Mehr zeigen/ })
  await expect(redundant).toHaveCount(0)
  await page.reload()
  await overviewReady(page)
  await expect(redundant).toHaveCount(0)
})

test('F29 a level chosen from the account menu persists after reload', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  await chooseLevel(page, 'expert')
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
  await page.reload()
  await overviewReady(page)
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
})

test('local operating settings persist after typing and reset without a save button', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/settings?all`)
  const field = page.locator('[data-setting="HISTORY_MAX_POINTS"]')
  const input = field.locator('input')
  await expect(input).toBeEnabled()
  const original = await input.inputValue()
  const source = await field.getAttribute('data-source')
  const next = original === '900' ? '901' : '900'
  const later = next === '901' ? '902' : '901'
  const persisted = () => page.waitForResponse(response => response.url().endsWith('/api/settings') && response.request().method() === 'POST' && response.ok())
  try {
    await expect(page.locator('.settings-form').getByRole('button', { name: /^(Speichern|Abbrechen)$/ })).toHaveCount(0)
    let release!: () => void
    let started!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    const pending = new Promise<void>(resolve => { started = resolve })
    await page.route('**/api/settings', async route => {
      started()
      await gate
      await route.continue()
    }, { times: 1 })
    const originalNode = await input.elementHandle()
    await input.fill(next)
    await pending
    try {
      await expect(input).toBeFocused()
      await expect(input).toBeEnabled()
      await input.fill(later)
    } finally { release() }
    await expect(page.locator('.settings-form .form-state')).toHaveAttribute('data-state', 'saved')
    await expect(input).toBeFocused()
    expect(await originalNode!.evaluate(node => node === document.activeElement)).toBe(true)
    await page.reload()
    await expect(input).toHaveValue(later)
  } finally {
    if (source === 'dialog') await Promise.all([persisted(), input.fill(original)])
    else await Promise.all([persisted(), field.locator('button.reset').click()])
    await expect(field).toHaveAttribute('data-source', source!)
    await expect(input).toHaveValue(original)
  }
})

test('typing in an energy setting preserves focus and saves the newest edit after an in-flight save', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/settings#energy`)
  const input = page.locator('[data-field="assignment/hot_water_rise"] input')
  const original = await input.inputValue()
  const next = original === '3' ? '4' : '3'
  const state = page.locator('.settings-form .form-state')
  const originalNode = await input.elementHandle()
  let release!: () => void
  let start!: () => void
  const gate = new Promise<void>(resolve => { release = resolve })
  const pending = new Promise<void>(resolve => { start = resolve })
  await page.route('**/api/settings', async route => { start(); await gate; await route.continue() }, { times: 1 })
  try {
    await input.fill(next)
    await pending
    await expect(input).toBeEnabled()
    await input.fill('5')
    release()
    await expect(state).toHaveAttribute('data-state', 'saved')
    expect(await originalNode!.evaluate(node => node === document.activeElement)).toBe(true)
    await page.reload()
    await expect(input).toHaveValue('5')
  } finally {
    release()
    if (original !== '5') {
      await input.fill(original)
      await expect(state).toHaveAttribute('data-state', 'saved')
    }
  }
})

test('F29 a setting above the level names the level that changes it on «Bearbeiten», and that level opens its editor; «Profi» adds the numeric identifier', async ({ page }) => {
  await loggedIn(page, 'live')
  const names: Record<Level, string> = { beginner: 'Einsteiger', standard: 'Standard', expert: 'Profi' }
  const order: Level[] = ['beginner', 'standard', 'expert']
  for (const level of order) {
    await chooseLevel(page, level)
    for (const [path, unit] of [['/controller', 'controller'], ['/unit/1/1', '1/1'], ['/unit/2/1', '2/1'], ['/unit/1007/1', '1007/1']]) {
      await page.goto(`${base('live')}${path}`)
      await settled(page)
      const levels = writeLevels(unit)
      // the rows stand compact: no editor and no sentence of the level until «Bearbeiten» asks for one
      const rows = await page.locator('tr[data-datapoint]').evaluateAll((trs) => trs.map((tr) => ({
        id: Number(tr.getAttribute('data-datapoint')),
        editable: tr.getAttribute('data-editable'),
        edit: tr.querySelector('button[data-action="edit"]')?.getAttribute('aria-label') ?? null,
        tip: tr.querySelector('button[data-action="edit"] .tip')?.textContent ?? null,
        editor: tr.querySelector('td.value .editor') !== null,
        // the text a user sees in the cell of the value: a tip that only hover or focus shows is not part of it
        note: /änderbar|wechseln|Verlauf|Keine Änderung/.test((tr.querySelector('td.value') as HTMLElement | null)?.innerText ?? ''),
        address: tr.querySelector('th .address')?.textContent ?? null,
        displayedId: tr.querySelector('th .id')?.textContent ?? null,
        raw: tr.querySelector('.raw')?.textContent ?? null
      })))
      expect(rows.length, `${path} at ${level}`).toBeGreaterThan(0)
      for (const row of rows) {
        const needed = levels.get(row.id)
        const where = `${path} ${row.id} at ${level}`
        expect([row.editor, row.note], `${where}: compact`).toEqual([false, false])
        if (needed === undefined) {
          expect([row.editable, row.edit], `${where}: read-only`).toEqual([null, null])
        } else if (order.indexOf(needed) <= order.indexOf(level)) {
          expect([row.editable, row.tip], `${where}: changed from ${needed}`).toEqual(['true', 'Bearbeiten'])
        } else {
          expect([row.editable, row.tip], `${where}: changed from ${needed}`).toEqual(['false', `Ab Stufe ${names[needed]} änderbar.`])
        }
        if (level === 'expert') {
          expect(row.displayedId, `${where}: the numeric identifier`).toBe(String(row.id))
          expect([row.address, row.raw], `${where}: the table omits manufacturer data`).toEqual([null, null])
        } else {
          expect([row.displayedId, row.address, row.raw], `${where}: technical details`).toEqual([null, null, null])
        }
      }
    }
  }
  // «Bearbeiten» below the level offers the level; its button chooses it and opens the editor of the same setting
  await chooseLevel(page, 'standard')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="5222"]')
  await row.locator('button[data-action="edit"]').click()
  const offer = page.locator('.popover:not([hidden])')
  await expect(offer.locator('.level-note')).toHaveText('Ab Stufe Profi änderbar.')
  // at «Standard» the button names the user alone (F27)
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  await offer.getByRole('button', { name: 'Zu Profi wechseln' }).click()
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
  await expect(page.locator('.popover:not([hidden]) .level-note')).toHaveCount(0)
  await expect(row.locator('.editor input')).toBeVisible()
  await expect(row.locator('.editor input')).toBeFocused()
  await expect(row.locator('th .point-label .id')).toHaveText('5222')
  await expect(row.locator('th .address, .raw')).toHaveCount(0)
})

test('F29 a level is a view: a specialist setting written through the service at «Einsteiger» is stored, and the level follows the user to another browser', async ({ page, browser }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await chooseLevel(page, 'beginner')
  const answer = await page.request.post(`${base('postgres')}/api/units/1/1/datapoints/5222`, { headers: { 'x-csrf-token': await csrf(page, base('postgres')) }, data: { value: 45 } })
  expect(answer.status()).toBe(200)
  // the level follows the user to another browser
  const other = await browser.newContext({ locale: 'de-CH' })
  try {
    const second = await other.newPage()
    await login(second, 'postgres')
    await expect(second.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
    await expect(second.locator('header.top .account-button')).toHaveText('installer · Einsteiger')
    expect(await topLevel(second)).toEqual(['Übersicht', 'Temperaturanpassung', 'Energiekosten'])
  } finally {
    await other.close()
  }
})

test('F29 the help shows its first paragraph and «Mehr dazu» at «Einsteiger», the whole text at «Standard», and the datapoint facts at «Profi»', async ({ page }) => {
  const text = german['help.circuit.5201']
  const parts = helpParts(text)
  expect(parts.length, 'help.circuit.5201 has more than one block').toBeGreaterThan(1)
  expect(text.trimStart().startsWith('- '), 'the first block is a paragraph').toBe(false)
  const entry = entryOf('1/1', 5201)
  await loggedIn(page, 'live')
  const open = async (): Promise<Locator> => {
    await page.goto(`${base('live')}/unit/1/1`)
    await settled(page)
    await page.locator('tr[data-datapoint="5201"] button.help').click()
    const popover = page.locator('.popover:not([hidden])')
    await expect(popover).toHaveCount(1)
    return popover
  }
  await chooseLevel(page, 'beginner')
  // the help of a setting says at every level how it is changed; 5201 is changed from «Einsteiger» on
  const change = 'Ändern mit dem Stift neben dem Wert, ab Stufe Einsteiger.'
  let popover = await open()
  await expect(helpBlocks(popover)).toHaveText([parts[0], 'Mehr dazu'])
  await popover.getByRole('button', { name: 'Mehr dazu' }).click()
  await expect(helpBlocks(popover)).toHaveText(parts)
  await expect(popover.locator('.help-facts li')).toHaveText([change])
  await page.keyboard.press('Escape')
  await chooseLevel(page, 'standard')
  popover = await open()
  await expect(helpBlocks(popover)).toHaveText(parts)
  await expect(popover.getByRole('button', { name: 'Mehr dazu' })).toHaveCount(0)
  await expect(popover.locator('.help-facts li')).toHaveText([change])
  await page.keyboard.press('Escape')
  await chooseLevel(page, 'expert')
  popover = await open()
  await expect(helpBlocks(popover)).toHaveText(parts)
  await expect(popover.locator('.help-facts li')).toHaveText([change, `Datenpunkt 5201 · Datentyp ${entry.type}`])
})

test('F29 F33 at «Einsteiger» equipment remains in settings and language and level change immediately in the account', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'beginner')
  await page.goto(`${base('live')}/settings`)
  const headings = page.locator('section.operating-page h2')
  await expect(headings).toHaveText(['Anlagenteile'])
  await expect(page.locator('.operating-field[data-setting]')).toHaveCount(0)
  await expect(page.locator('.operating-page select[name^="language-"], .operating-page input[name^="level-"]')).toHaveCount(0)
  const account = await accountMenu(page)
  const levels = account.getByRole('group', { name: 'Darstellung', exact: true })
  await expect(levels.locator('label .choice-name')).toHaveText(['Einsteiger', 'Standard', 'Profi'])
  await expect(levels.locator('input[value="beginner"]')).toBeChecked()
  const languageSelect = account.getByRole('combobox', { name: 'Sprache', exact: true })
  await expect(languageSelect.locator('option')).toHaveText(['Deutsch', 'Français', 'Italiano', 'English'])
  await levels.locator('input[value="standard"]').check()
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  await expect(headings.first()).toHaveText('Anlagenteile')
  // the whole page at «Standard»; without a database it explains why the settings dialog is off
  await expect(page.locator('p[data-operating="off"][data-reason="no_database"]')).toBeVisible()
  await expect(page.locator('#energy').getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  expect(await topLevel(page)).toContain('Anlagenteile')
  await languageSelect.selectOption('fr')
  await expect(page.locator('html')).toHaveAttribute('lang', 'fr')
  await account.locator('select[name="language-menu"]').selectOption('en')
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await expect(page).toHaveURL(/\/settings/)
  await expect((await accountMenu(page)).locator('select[name="language-menu"]')).toHaveValue('en')
})

test('F20 F33 language and level change immediately from the account and hold across pages', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'standard')
  await page.goto(`${base('live')}/settings`)
  let menu = await accountMenu(page)
  await menu.locator('select[name="language-menu"]').selectOption('en')
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await menu.locator('input[name="level-menu"][value="expert"]').check()
  await expect(menu.locator('select[name="language-menu"]')).toHaveValue('en')
  await expect(menu.locator('input[name="level-menu"][value="expert"]')).toBeChecked()
  await closeAccountMenu(page)
  await page.reload()
  menu = await accountMenu(page)
  await expect(menu.locator('select[name="language-menu"]')).toHaveValue('en')
  await expect(menu.locator('input[name="level-menu"][value="expert"]')).toBeChecked()
  await menu.locator('select[name="language-menu"]').selectOption('de')
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
  await menu.locator('input[name="level-menu"][value="standard"]').check()
  await closeAccountMenu(page)
  await page.goto(base('live'))
  const card = page.locator('.slot[data-card="outdoor"]')
  const cardMenu = card.locator('[data-chart-menu]')
  await cardMenu.click()
  await expect(card.locator('[data-chart-table]')).toHaveText('Tabelle')
  await cardMenu.click()
  menu = await accountMenu(page)
  await menu.locator('select[name="language-menu"]').selectOption('en')
  await closeAccountMenu(page)
  await cardMenu.click()
  await expect(card.locator('[data-chart-table]')).toHaveText('Table')
  await expect(card.locator('[data-board-action="configure"]')).toHaveText('Edit')
  await expect(card.locator('[data-board-action="remove"]')).toHaveText('Remove')
  await card.locator('[data-chart-table]').click()
  await expect(card.locator('[data-chart-download]')).toHaveAccessibleName('Download CSV')
  await expect(card.getByRole('button', { name: 'Close', exact: true })).toBeVisible()
})

// F30 chart labels and folding

for (const width of [1280, 400]) {
  test(`F30 each line has an endpoint value and a full name below its full-width plot, with no overlapping values, at ${width} px`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'live')
    await boardDrawn(page, STANDARD.length)
    await expect(lineChart(page, 'Aussen und Wärmepumpe').locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
    const charts = page.locator('section.board .slot[data-plot]:has(figure.line-chart svg[data-drawing])')
    await expect.poll(() => charts.count()).toBeGreaterThanOrEqual(7)
    const tileKeys = await charts.evaluateAll(tiles => tiles.map(tile => tile.getAttribute('data-card')!))
    for (const tileKey of tileKeys) {
      const chart = card(page, tileKey)
      const legend = chart.locator('.chart-ends')
      await expect(legend).toBeVisible()
      const rows = legend.locator('li[data-series]')
      const menu = chart.locator('[data-chart-menu]')
      await expect(menu).toHaveAttribute('aria-expanded', 'false')
      await openChartMenu(chart)
      // Each comparison reads the drawing, menu and legend before a live update can replace them.
      await expect.poll(() => chart.evaluate(tile => {
        const paths = Array.from(tile.querySelectorAll('svg path.series[data-series]'))
        if (paths.length === 0) return ['No series paths are drawn.']
        const text = (part: Element | null | undefined) => (part?.textContent ?? '').replace(/\s+/g, ' ').trim()
        return paths.flatMap(path => {
          const key = path.getAttribute('data-series')!
          const series = `[data-series="${CSS.escape(key)}"]`
          const row = tile.querySelector(`.chart-ends li${series}`)
          const option = tile.querySelector(`label.series-row${series}`)
          const name = text(option?.querySelector('.series-name'))
          const value = text(option?.querySelector('.series-value'))
          const findings = []
          if (!name || text(row?.querySelector(':scope > span:not(.series-value)')) !== name) findings.push(`${key}: legend name differs from the menu`)
          if (!/^[−-]?\d/.test(value) || text(row?.querySelector('.series-value')) !== value) findings.push(`${key}: legend amount differs from the menu`)
          return findings
        })
      }), { message: `${tileKey} at ${width} px` }).toEqual([])
      await page.keyboard.press('Escape')
      const boxes = await rows.evaluateAll(items => items.map(item => item.getBoundingClientRect().toJSON()))
      for (let i = 0; i < boxes.length; i++) for (const next of boxes.slice(i + 1)) expect(apart(boxes[i], next)).toBe(true)
      expect(await chart.locator('svg[data-drawing]').evaluate(svg => svg.getBoundingClientRect().right - svg.querySelector('rect.plot-ground')!.getBoundingClientRect().right <= parseFloat(getComputedStyle(document.documentElement).fontSize) + 0.5)).toBe(true)
    }
  })
}

test('F30 long series names wrap in their controls and five endpoint values fit the visible legend at 400 px', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  // the recording draws 5222, 5201 and 5202 as lines: each follows the flow with an offset of its own, inside the scale of the chart
  let fixtureServed = false
  await page.route(url => url.pathname === '/api/history' && (url.searchParams.get('series') ?? '').split(',').includes('1/1/1001'), async route => {
    const response = await route.fetch()
    const answer = await response.json()
    const params = new URL(route.request().url()).searchParams
    const from = Number(params.get('from'))
    const flow = [30, 33, 31].map((v, i) => ({ t: from + (i + 1) * 1200, v }))
    for (const [key, offset] of [['1/1/1001', 0], ['1/1/1002', -1], ['1/1/5222', 2], ['1/1/5201', -3], ['1/1/5202', -6]] as const) {
      answer.series[key] = flow.map(p => ({ t: p.t, v: p.v + offset }))
    }
    await route.fulfill({ response, json: answer })
    fixtureServed = true
  })
  try {
    await loggedIn(page, 'postgres')
    await boardDrawn(page, STANDARD.length)
    await expect.poll(() => fixtureServed).toBe(true)
    const chart = lineChart(page, '50 FBH Haus: Vorlauf, Rücklauf, Sollwerte und Grenzen')
    for (const id of [5201, 5202]) {
      await inSeries(chart, async (list) => { await list.locator(`label.series-row[data-series="1/1/${id}"] input[role="switch"]`).check() })
    }
    await expect(chart.locator('path.series[data-series="1/1/5222"], path.series[data-series="1/1/5201"], path.series[data-series="1/1/5202"]')).toHaveCount(3, { timeout: 60_000 })
    const drawing = await chart.evaluate((figure) => {
      const svg = figure.querySelector('svg[data-drawing]')!
      return {
        height: Number(svg.getAttribute('viewBox')!.split(' ')[3]),
        names: Array.from(figure.querySelectorAll('label.series-row .series-name')).map(name => {
          const box = name.getBoundingClientRect(), row = name.closest('label')!.getBoundingClientRect()
          return { text: name.textContent ?? '', size: parseFloat(getComputedStyle(name).fontSize), height: box.height, inside: box.left >= row.left - 1 && box.right <= row.right + 1 }
        })
      }
    })
    const legends = chart.locator('.chart-ends li[data-series]')
    expect(await legends.count()).toBeGreaterThanOrEqual(5)
    for (const row of await legends.all()) await expect(row.locator('.series-value')).toHaveText(/^[−-]?\d+(?:\.\d+)?\s°C$/)
    expect(drawing.names.length).toBeGreaterThanOrEqual(5)
    for (const name of drawing.names) expect(name.inside, name.text).toBe(true)
    const design = drawing.names.find(name => name.text.replace(/\u00ad/g, '').includes('Auslegungstemperatur'))
    expect(design, 'the full design-temperature name remains available').toBeDefined()
    expect(design!.height, 'the long full name wraps within its control').toBeGreaterThan(design!.size)
    const controls = chart.locator('[data-chart-menu]')
    await expect(controls).toHaveAttribute('aria-expanded', 'true')
    await page.keyboard.press('Escape')
    await expect(controls).toHaveAttribute('aria-expanded', 'false')
    const plot = chart.locator('svg[data-drawing]')
    expect(await plot.evaluate(svg => (svg as SVGSVGElement).viewBox.baseVal.height)).toBe(drawing.height)
    await controls.click()
    await expect(controls).toHaveAttribute('aria-expanded', 'true')
    expect(await plot.evaluate(svg => (svg as SVGSVGElement).viewBox.baseVal.height), 'reopening the long series names preserves the drawing height').toBe(drawing.height)
  } finally {
    // Finish forwarding any background history request before Playwright closes the browser context.
    await page.unrouteAll({ behavior: 'wait' })
  }
})

/**
 * The history of 2053 as the service answers it: single readings every minute for a span of up to two days (`resolution: raw`),
 * else averages of 15 minutes at the middle of their bucket, with their lowest and highest value (`aggregate`); `start` is the
 * change to 1, null where no lock is stored; `single: false` answers averages for every span, as where the raw retention lies
 * before the span.
 */
function lockHistory (from: number, to: number, start: number | null, single = true): Record<string, unknown> {
  const raw = single && to - from <= 2 * 86400
  const points: Array<Record<string, number>> = []
  if (raw) {
    for (let t = Math.ceil(from / 60) * 60; t < to; t += 60) points.push({ t, v: start !== null && t >= start ? 1 : 0 })
  } else {
    for (let bucket = Math.floor(from / 900) * 900; bucket < to; bucket += 900) {
      const share = start === null ? 0 : Math.min(1, Math.max(0, (bucket + 900 - start) / 900))
      points.push({ t: bucket + 450, v: share, min: share === 1 ? 1 : 0, max: share > 0 ? 1 : 0 })
    }
  }
  return { active: true, resolution: raw ? 'raw' : 'aggregate', series: { 'controller/2053': points } }
}

/** Answers the history requests of 2053 from `answer` and records each span; every other history request goes to the service. */
async function mockLockHistory (page: Page, answer: (from: number, to: number) => Record<string, unknown>): Promise<Array<{ from: number, to: number }>> {
  const requests: Array<{ from: number, to: number }> = []
  await page.route(url => url.pathname === '/api/history' && url.searchParams.get('series') === 'controller/2053', async (route) => {
    const url = new URL(route.request().url())
    const [from, to] = [Number(url.searchParams.get('from')), Number(url.searchParams.get('to'))]
    requests.push({ from, to })
    await route.fulfill({ json: answer(from, to) })
  })
  return requests
}

const lockButton = (page: Page): Locator => page.locator('header.top .status-area button.command')

type LockReading = { state: string, value?: unknown }

/** Start from a recorder round after opening Changes, away from dashboard history requests. */
async function activateObservedLock (page: Page, requests: readonly unknown[], observe?: (clock: number, reading: LockReading) => void): Promise<number> {
  let inactiveSamples = 0
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const frame = JSON.parse(payload)
      const reading: LockReading | undefined = frame.readings?.['controller/2053']
      if (!reading) return
      if (reading.state === 'value' && reading.value === false) inactiveSamples += 1
      observe?.(frame.at, reading)
    })
  })
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/changes`)
  await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
  // The first frame can carry the last recorder round from the preceding test.
  const beforeInactive = inactiveSamples
  await expect.poll(() => inactiveSamples, { timeout: 60_000 }).toBeGreaterThan(beforeInactive)
  await expect(lockButton(page)).toHaveCount(0)
  const beforeActivation = requests.length
  await activateGrid()
  return beforeActivation
}

/** Each later status round starts by fetching recorder metadata. */
function observeStatusRounds (page: Page): () => number {
  let rounds = 0
  page.on('response', response => {
    const url = new URL(response.url())
    if (response.ok() && url.pathname === '/api/recorder' && url.searchParams.get('renew') === 'false') rounds += 1
  })
  return () => rounds
}

async function localClock (page: Page): Promise<(seconds: number) => string> {
  const timeZone = await page.evaluate(() => Intl.DateTimeFormat().resolvedOptions().timeZone)
  const formatter = new Intl.DateTimeFormat('de-CH', { timeZone, hour: '2-digit', minute: '2-digit' })
  return seconds => formatter.format(seconds * 1000)
}

test('F27 a lock that started more than two days ago names the time of its start, found in the averages of seven days and the single readings around it', async ({ page }) => {
  // Three days and two hours ago, so the clock time differs from a live reading today.
  const start = Math.floor((Date.now() / 1000 - 3 * 86400 - 2 * 3600) / 60) * 60
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, start))
  const beforeActivation = await activateObservedLock(page, requests)
  const time = await localClock(page)
  await expect(lockButton(page)).toHaveText(`EVU-Sperre aufgezeichnet: ${time(start)}`, { timeout: 60_000 })
  // the first request spans seven days, the second at most two around the start
  const [coarse, fine] = requests.slice(beforeActivation)
  expect(coarse.to - coarse.from, 'seven days of averages').toBe(7 * 86400)
  expect(fine.to - fine.from, 'single readings of at most two days').toBeLessThanOrEqual(2 * 86400)
  expect(fine.from <= start && start < fine.to, 'around the start').toBe(true)
})

test('F27 a lock that started in the newest quarter hour names its start once the recorder stored it, and is looked up until then', async ({ page }) => {
  let recordedStart: number | null = null
  let missingSamples = 0
  const activity: Array<{ time: string, event: string, details: unknown }> = []
  const note = (event: string, details: unknown): void => {
    activity.push({ time: new Date().toISOString(), event, details })
    if (activity.length > 200) activity.shift()
  }
  const relevant = (requestUrl: string): string | undefined => {
    const url = new URL(requestUrl)
    if (url.pathname.endsWith('/datapoints/2053') || url.pathname === '/api/session') return url.pathname
    if (url.pathname === '/api/history' && url.searchParams.get('series') === 'controller/2053') return url.pathname + url.search
    return undefined
  }
  page.on('requestfailed', request => {
    const route = relevant(request.url())
    if (route) note('failed request', { route, reason: request.failure()?.errorText })
  })
  page.on('response', async response => {
    const route = relevant(response.url())
    if (!route) return
    const status = response.status()
    if (!route.endsWith('/datapoints/2053') || !response.ok()) {
      note('response', { route, status })
      return
    }
    const clock = response.headers()['x-smartguard-observed-at']
    const body = await response.json().catch(() => null)
    note('direct reading', { clock, value: body?.reading })
  })
  page.on('framenavigated', frame => {
    if (frame === page.mainFrame()) note('main frame', new URL(frame.url()).pathname)
  })
  // Install the fixture before the status component can start its first lookup.
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, recordedStart))
  const beforeActivation = await activateObservedLock(page, requests, (clock, reading) => {
    note('live reading', { clock, value: reading })
    if (reading.state === 'missing') missingSamples += 1
  })
  // the first lookup finds no change: the button names the first reading, and the next round looks again
  await expect(lockButton(page)).toHaveText(/^EVU-Sperre bereits gemeldet: /, { timeout: 60_000 })
  await expect.poll(() => requests.length - beforeActivation, { timeout: 30_000 }).toBeGreaterThanOrEqual(4)
  const start = Math.floor(Date.now() / 60_000) * 60
  recordedStart = start
  const time = await localClock(page)
  await expect(lockButton(page)).toHaveText(`EVU-Sperre aufgezeichnet: ${time(start)}`, { timeout: 60_000 })
  const count = requests.length
  note('start displayed', { start, count })
  const recorderPolls = observeStatusRounds(page)
  // Each round starts with the recorder response. The fourth response confirms that
  // three later rounds had time to look up the start again, whatever their cadence.
  await expect.poll(recorderPolls, { timeout: 30_000 }).toBeGreaterThanOrEqual(4)
  expect(requests.slice(count), `no history requests after the start was found\n${JSON.stringify(activity)}`).toEqual([])

  const beforeMissing = missingSamples
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: null })
  await expect.poll(() => missingSamples, { timeout: 30_000 }).toBeGreaterThan(beforeMissing)
  await expect(lockButton(page)).toHaveCount(0)
  const pollsAfterMissing = recorderPolls()
  await expect.poll(recorderPolls, { timeout: 30_000 }).toBeGreaterThanOrEqual(pollsAfterMissing + 2)
  await activateGrid()
  await expect(lockButton(page)).toHaveText(`EVU-Sperre aufgezeichnet: ${time(start)}`)
  const pollsAfterRecovery = recorderPolls()
  await expect.poll(recorderPolls, { timeout: 30_000 }).toBeGreaterThanOrEqual(pollsAfterRecovery + 2)
  expect(requests.slice(count), 'the same lock keeps its recorded start across a missing sample\n' + JSON.stringify(activity)).toEqual([])
})

test('F27 averages alone name no exact start of a lock: the button keeps the first reading and nothing is looked up again', async ({ page }) => {
  const start = Math.floor((Date.now() / 1000 - 3 * 86400) / 60) * 60
  // the service answers averages also for the span of the single readings, as where the raw retention lies before it
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, start, false))
  const beforeActivation = await activateObservedLock(page, requests)
  await expect(lockButton(page)).toHaveText(/^EVU-Sperre bereits gemeldet: /, { timeout: 60_000 })
  await expect.poll(() => requests.length - beforeActivation, { timeout: 30_000 }).toBe(2)
  await expect.poll(observeStatusRounds(page), { timeout: 30_000 }).toBeGreaterThanOrEqual(4)
  expect(requests.length - beforeActivation, 'no lookup again without single readings').toBe(2)
  await expect(lockButton(page)).not.toHaveText(/aufgezeichnet/)
})

test('F27 a lock recorded only in the running quarter hour, whose average lies after now, names no time from that average', async ({ page }) => {
  const begin = Math.floor(Date.now() / 1000)
  // the running bucket alone, every value with the lock, its middle five minutes after now; no span has single readings
  const middle = begin + 300
  const requests = await mockLockHistory(page, () => ({ active: true, resolution: 'aggregate', series: { 'controller/2053': [{ t: middle, v: 1, min: 1, max: 1 }] } }))
  const beforeActivation = await activateObservedLock(page, requests)
  const button = lockButton(page)
  await expect(button).toHaveText(/^EVU-Sperre bereits gemeldet: \d{2}\.\d{2}\.\d{4},\s\d{2}:\d{2}$/, { timeout: 60_000 })
  await expect.poll(() => requests.length - beforeActivation, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  // the time is that of a reading of this page, between the start of the case and now: never the middle of the average
  const end = Math.floor(Date.now() / 1000)
  const minutes = new Set<string>()
  const time = await localClock(page)
  for (let t = begin - 60; t <= end + 60; t += 30) minutes.add(time(t))
  const shown = ((await button.textContent()) ?? '').trim().slice(-5)
  expect(minutes.has(shown), `«${shown}» is a time between the start of the case and now`).toBe(true)
  if (!minutes.has(time(middle))) expect(shown, 'not the middle of the average').not.toBe(time(middle))
})

test('F30 the chart menu names limits far outside the measured values until «Alle Grenzen zeigen» draws it as a reference line', async ({ page }) => {
  const limits = [
    ['5222', /Vorlauf bei Auslegungs\u00ad?temperatur/, '45.0'], ['5223', /Vorlauf Min\. normal/, '55.0'],
    ['5224', /Vorlauf Max\./, '55.0'], ['5225', /Vorlauf Min\. reduziert/, '52.5']
  ] as const
  const readings: Record<string, number[]> = {
    '1/1/1001': [30, 30, 31, 31, 31],
    '1/1/1002': [27, 27, 28, 28, 28]
  }
  for (const [id, , value] of limits) readings[`1/1/${id}`] = Array<number>(5).fill(Number(value))
  // Deliver the complete chart interval at once while the live stack keeps its real browser-only profile.
  await page.clock.setFixedTime(new Date())
  await page.route(url => url.pathname === '/api/recorder', async route => {
    const response = await route.fetch()
    const answer = await response.json()
    await route.fulfill({ response, json: { ...answer, active: true } })
  })
  await page.route(url => url.pathname === '/api/history', async route => {
    const response = await route.fetch()
    const params = new URL(route.request().url()).searchParams
    const keys = (params.get('series') ?? '').split(',')
    const requested = Object.entries(readings).filter(([key]) => keys.includes(key))
    if (requested.length === 0) {
      await route.fulfill({ response })
      return
    }
    const answer = await response.json()
    const from = Number(params.get('from'))
    const span = Number(params.get('to')) - from
    for (const [key, values] of requested) {
      answer.series[key] = values.map((v, index) => ({ t: from + (index + 0.5) * span / values.length, v }))
    }
    await route.fulfill({ response, json: { ...answer, active: true } })
  })
  await loggedIn(page, 'live')
  const chart = card(page, 'chart:circuit:1/1')
  await expect(chart.locator('path.series[data-series="1/1/1001"]')).toBeVisible()
  await openChartMenu(chart)
  const series = limits.map(([id]) => '1/1/' + id)
  const seriesName = (key: string) => chart.locator(`.series-row[data-series="${key}"] .series-name`)
    .evaluate(label => label.textContent!.trim())
  const names = await Promise.all(series.map(seriesName))
  const outside = chart.locator('p.facts[data-facts="outside"]')
  await expect(outside).toHaveText(/^Oberhalb der Skala: .+Alle Grenzen zeigen$/, { timeout: 30_000 })
  for (const [, label, amount] of limits) await expect(outside).toContainText(new RegExp(`${label.source} ${amount.replace('.', '\\.')}\\s°C`))
  await expect(chart.locator('line.series.ref[data-series^="1/1/52"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series^="1/1/52"]')).toHaveCount(0)
  await outside.getByRole('button', { name: 'Alle Grenzen zeigen' }).click()
  await expect(chart.locator('p.facts[data-facts="outside"]')).toHaveCount(0)
  const references = chart.locator('line.series.ref.dashed[data-series^="1/1/52"]')
  await expect(references).toHaveCount(4)
  expect((await references.evaluateAll((lines) => lines.map((l) => l.getAttribute('data-series')))).sort()).toEqual(['1/1/5222', '1/1/5223', '1/1/5224', '1/1/5225'])
  await page.keyboard.press('Escape')
  for (const [family, percent, width] of [
    ['', 100, 1280], ['', 100, 400], ['', 100, 390], ['', 100, 320],
    ['DejaVu Sans', 100, 400], ['DejaVu Sans', 200, 768], ['DejaVu Sans', 200, 320]
  ] as const) {
    const format = `${family || 'default'}, ${percent}%, ${width}px`
    await page.setViewportSize({ width, height: 900 })
    const result = await chart.evaluate((element, { font, zoom, keys }) => {
      document.body.style.fontFamily = font
      document.documentElement.style.fontSize = zoom + '%'
      const card = element.getBoundingClientRect()
      const heights = Object.fromEntries([...element.querySelectorAll('line.series.ref.dashed')].map(line => {
        if (line.getAttribute('y1') !== line.getAttribute('y2')) throw Error('reference is not horizontal')
        return [line.getAttribute('data-series')!, Number(line.getAttribute('y1'))]
      }))
      const rows = keys.map(key => {
        const row = element.querySelector(`.chart-ends li[data-series="${key}"]`)
        if (!row) throw Error(`Missing legend row for ${key}`)
        const swatch = row.querySelector('.key')!, name = row.querySelector(':scope > span:not(.series-value)')!
        const value = row.querySelector('.series-value')!
        const textRects = (part: Element) => {
          const boxes: DOMRect[] = [], text = document.createTreeWalker(part, NodeFilter.SHOW_TEXT)
          while (text.nextNode()) {
            const range = document.createRange()
            range.selectNodeContents(text.currentNode)
            boxes.push(...[...range.getClientRects()].filter(box => box.width > 0 && box.height > 0))
          }
          return boxes
        }
        const labels = textRects(name), values = textRects(value), mark = swatch.getBoundingClientRect()
        const bounds = [mark, ...labels, ...values]
        const left = Math.min(...bounds.map(box => box.left)), right = Math.max(...bounds.map(box => box.right))
        return {
          key, name: name.textContent!.trim(), value: value.textContent!.replace(/\s+/g, ' ').trim(),
          visible: getComputedStyle(row).visibility === 'visible' && mark.width > 0 && mark.height > 0
            && labels.length > 0 && values.length > 0,
          dashes: swatch.querySelectorAll('.dashed').length,
          overflow: left < card.left - 1 || right > card.right + 1 ? { left, right, cardLeft: card.left, cardRight: card.right } : null
        }
      })
      return { heights, rows }
    }, { font: family, zoom: percent, keys: series })
    expect(result.heights['1/1/5223'], format).toBe(result.heights['1/1/5224'])
    expect(result.heights['1/1/5223'], format).toBeLessThan(result.heights['1/1/5225'])
    expect(result.heights['1/1/5225'], format).toBeLessThan(result.heights['1/1/5222'])
    expect(result.rows, format).toEqual(limits.map(([, , value], i) => ({
      key: series[i], name: names[i], value: value + ' °C', visible: true, dashes: 1, overflow: null
    })))
    if (width === 320 && percent === 200) {
      await expect(chart.locator('svg.plot')).toHaveCSS('touch-action', 'pan-y pinch-zoom')
    }
  }
  // the choice is kept with the overview
  expect((await browserView(page))?.layout?.references).toEqual(['chart:circuit:1/1'])
})

test('F30 the room setpoints are off until switched on, named in the chart menu, and the switch survives a reload', async ({ page }) => {
  test.setTimeout(360_000)
  await useHttpReadings(page)
  const start = Math.floor(Date.now() / 60_000) * 60_000
  await page.clock.setFixedTime(new Date(start))
  for (const id of [5201, 5202]) await fake('panel', 'POST', { unit: '1/1', id, value: 17.5 })
  await loggedIn(page, 'live')
  const chart = card(page, 'chart:circuit:1/1')
  await openChartMenu(chart)
  const room = chart.locator('p.facts[data-facts="other"]')
  // An enabled setpoint appears as a curve, a reference line or an off-scale entry.
  const heating = chart.locator('path.series[data-series="1/1/5201"], line.series.ref[data-series="1/1/5201"]')
    .or(chart.locator('p.facts[data-facts="outside"]').filter({ hasText: 'Raumtemperatur SOLL Heizen' }))
  const unchanged = /^Gewünschte Raumtemperatur, unverändert: Raumtemperatur SOLL Heizen 17\.5\s°C · Raumtemperatur SOLL Kühlen 17\.5\s°C$/
  // A reload starts a new browser recording. Advance its clock only after both actual
  // readings appear at each sample time, so four equal intervals span the whole window.
  async function recordSetpoints (since: number): Promise<void> {
    await openChartTable(chart)
    const complete = chart.locator('.chart-options .table tbody tr')
      .filter({ has: page.locator('td[data-label="Raumtemperatur SOLL Heizen"]').filter({ hasText: /^17\.5$/ }) })
      .filter({ has: page.locator('td[data-label="Raumtemperatur SOLL Kühlen"]').filter({ hasText: /^17\.5$/ }) })
    for (let minute = 0; minute <= 4; minute++) {
      await page.clock.setFixedTime(new Date(since + minute * 60_000))
      await expect(complete, `complete setpoint readings through minute ${minute}`).toHaveCount(minute + 1, { timeout: 60_000 })
    }
    await openChartMenu(chart)
  }
  await recordSetpoints(start)
  await expect(room).toHaveText(unchanged)
  // off by default: no line, the switch off
  await expect(chart.locator('path.series[data-series="1/1/5201"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series="1/1/5202"]')).toHaveCount(0)
  await expect(chart.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]')).not.toBeChecked()
  // the table keeps every series, the room setpoints switched off included
  const names = await chart.locator('label.series-row .series-name').allTextContents()
  expect(names).toContain('Raumtemperatur SOLL Heizen')
  await openChartTable(chart)
  const table = chart.locator('.chart-options .table')
  const headings = table.getByRole('columnheader')
  await expect(headings).toHaveCount(names.length + 1)
  await expect(headings.first()).toHaveText('Zeit')
  await expect(headings.locator('.name')).toHaveText(names)
  await expect(headings.locator('.abbr-definitions')).toHaveText(['Min. = Minimum', 'Max. = Maximum', 'Min. = Minimum'])
  await page.evaluate(() => window.dispatchEvent(new Event('beforeprint')))
  await page.emulateMedia({ media: 'print' })
  await expect(headings.first()).toBeVisible()
  await expect(table.locator('tbody tr').first()).toBeVisible()
  await expect(chart.locator('[data-chart-menu]')).toBeHidden()
  await page.emulateMedia({ media: 'screen' })
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')))
  await openChartMenu(chart)
  await inSeries(chart, async (list) => { await list.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]').check() })
  await expect(heating).toHaveCount(1)
  await expect(chart.locator('path.series[data-series="1/1/5202"]')).toHaveCount(0)
  expect((await browserView(page))?.layout?.series_on).toEqual({ 'chart:circuit:1/1': ['1/1/5201'] })
  const restarted = start + 5 * 60_000
  await page.clock.setFixedTime(new Date(restarted))
  await page.reload()
  await openChartMenu(chart)
  await expect(chart.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]')).toBeChecked()
  await recordSetpoints(restarted)
  await expect(heating).toHaveCount(1)
  await expect(room).toHaveText(unchanged)
})

test('F30 the chart table uses the viewport, downloads its rows and restores focus on close', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await loggedIn(page, 'postgres')
  const chart = card(page, 'chart:circuit:1/1')
  await expect(chart.locator('.chart-ends li').first()).toBeVisible()
  await openChartTable(chart)
  const panel = chart.locator('.chart-options .popover')
  const table = panel.getByRole('table')
  await expect(table.getByRole('columnheader').first()).toHaveText('Zeit')
  const box = (await panel.boundingBox())!
  expect(box.width).toBeGreaterThan(1200)
  expect(box.height).toBeGreaterThan(820)
  const csvButton = panel.getByRole('button', { name: 'CSV herunterladen' })
  const close = panel.getByRole('button', { name: 'Schliessen', exact: true })
  const toolbar = panel.locator('.chart-table-tools')
  await expect(toolbar.getByRole('button')).toHaveText(['', ''])
  await expect(toolbar.getByRole('button').first()).toHaveAccessibleName('CSV herunterladen')
  await expect(toolbar.getByRole('button').last()).toHaveAccessibleName('Schliessen')
  const [csvBounds, closeBounds] = await Promise.all([csvButton.boundingBox(), close.boundingBox()])
  expect(closeBounds!.x).toBeGreaterThan(csvBounds!.x + csvBounds!.width)
  expect(closeBounds!.y).toBe(csvBounds!.y)
  expect(closeBounds!.width).toBe(csvBounds!.width)
  expect(closeBounds!.height).toBe(csvBounds!.height)
  await expect(csvButton).toBeFocused()
  const download = page.waitForEvent('download')
  await csvButton.click()
  const csv = await download
  expect(csv.suggestedFilename()).toBe('chart.csv')
  expect(readFileSync((await csv.path())!, 'utf8')).toMatch(/^"Zeit",/)
  await close.click()
  await expect(panel).toBeHidden()
  await expect(chart.locator('[data-chart-menu]')).toBeFocused()
  await openChartTable(chart)
  await page.keyboard.press('Escape')
  await expect(panel).toBeHidden()
  await expect(chart.locator('[data-chart-menu]')).toBeFocused()
  await openChartTable(chart)
  const reopened = (await panel.boundingBox())!
  expect(reopened.x).toBeGreaterThan(1)
  await page.mouse.click(reopened.x / 2, reopened.y + reopened.height / 2)
  await expect(panel).toBeHidden()
})

test('F30 a live reading keeps the focused table button ready for the next key at 320 CSS pixels', async ({ page }) => {
  test.setTimeout(180_000)
  await page.setViewportSize({ width: 320, height: 900 })
  let streamedFlow: number | undefined
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const reading = JSON.parse(payload).readings?.['1/1/1001']
      if (reading?.state === 'value') streamedFlow = reading.value
    })
  })
  await fake('values', 'POST', { unit: '1/1', id: 1001, value: 30 })
  await loggedIn(page, 'live')
  await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
  await boardDrawn(page, STANDARD.length)
  const chart = card(page, 'chart:circuit:1/1')
  await expect(chart.locator('.chart-ends li[data-series="1/1/1001"] .series-value')).toHaveText(/^30\.0\s°C$/)
  await openChartMenu(chart)
  const flowSelector = '.series-row[data-series="1/1/1001"] .series-value'
  const flow = chart.locator(flowSelector)
  await expect(flow).toHaveText(/^30\.0\s°C$/, { timeout: 30_000 })
  const showTable = chart.locator('[data-chart-table]')
  await showTable.focus()
  await expect(showTable).toBeFocused()
  // Record focus at the mutation checkpoint that first exposes the new flow
  // temperature, whether the browser retains the menu node or replaces it.
  const witness = await chart.evaluateHandle((el, selector) => {
    const key = CSS.escape(el.getAttribute('data-card')!)
    const focusedAtUpdate = new Promise<boolean>(resolve => {
      const changes = new MutationObserver(() => {
        const card = document.querySelector('[data-card="' + key + '"]')
        const text = card?.querySelector(selector)?.textContent?.trim() ?? ''
        if (!/^31\.0\s°C$/.test(text)) return
        changes.disconnect()
        queueMicrotask(() => resolve(document.activeElement === card!.querySelector('[data-chart-table]')))
      })
      changes.observe(document.body, { subtree: true, childList: true, characterData: true })
    })
    return { focusedAtUpdate }
  }, flowSelector)
  await fake('values', 'POST', { unit: '1/1', id: 1001, value: 31 })
  await expect.poll(() => streamedFlow, { timeout: 60_000 }).toBe(31)
  await expect(flow).toHaveText(/^31\.0\s°C$/, { timeout: 30_000 })
  expect(await witness.evaluate(state => state.focusedAtUpdate)).toBe(true)
  await witness.dispose()
  await page.keyboard.press('Enter')
  await expect(chart.locator('.chart-options .table').getByRole('columnheader')).toHaveCount(9)
})

for (const width of [1280, 320]) {
  test(`F30 arriving readings preserve a native table press at ${width} CSS pixels`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await useHttpReadings(page)
    let hold = false
    let resume!: () => void
    const held = new Promise<void>(resolve => { resume = resolve })
    let received!: () => void
    const reading = new Promise<void>(resolve => { received = resolve })
    let delayNextSetpoint = false
    let releaseNextSetpoint!: () => void
    const nextSetpoint = new Promise<void>(resolve => { releaseNextSetpoint = resolve })
    await page.route(url => url.pathname === '/api/units/1/1/datapoints/5201', async route => {
      const response = await route.fetch()
      if (hold && response.ok() && (await response.json()).reading.value === 21) { received(); await held }
      await route.fulfill({ response })
    })
    await page.route(url => url.pathname === '/api/units/1/1/datapoints/5202', async route => {
      const response = await route.fetch()
      if (delayNextSetpoint) await nextSetpoint
      await route.fulfill({ response })
    })
    try {
      await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 17.5 })
      await loggedIn(page, 'live')
      await boardDrawn(page, STANDARD.length)
      const chart = lineChart(page, '50 FBH Haus: Vorlauf, Rücklauf, Sollwerte und Grenzen')
      await openChartMenu(chart)
      const room = chart.locator('p.facts[data-facts="other"]')
      await expect(chart.locator('.series-row[data-series="1/1/5201"] .series-value')).toHaveText(/^17\.5\s°C$/)
      if (width === 320) {
        await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
        await inSeries(chart, async list => { await list.locator('[data-series="1/1/5222"] input').check() })
        await page.keyboard.press('Escape')
        const name = chart.locator('.chart-ends [data-edit-label="1/1/5222"]')
        await expect(name).toContainText(/Auslegungs\u00ad?temperatur/)
        await expect(name).toBeVisible()
        await expect.poll(() => name.evaluate(el => {
          const lines = Array.from(el.getClientRects()).filter(rect => rect.width > 0 && rect.height > 0)
          return new Set(lines.map(rect => Math.round(rect.top))).size
        }), 'the visible series name wraps at twice the phone text size').toBeGreaterThan(1)
      }
      await openChartMenu(chart)
      const table = chart.locator('.chart-options .table')
      const summary = chart.locator('[data-chart-table]')
      const pointer = await page.evaluateHandle(() => {
        const position = { x: -1, y: -1 }
        document.addEventListener('pointermove', event => {
          position.x = event.clientX
          position.y = event.clientY
        }, { capture: true, passive: true })
        return position
      })
      const moveToTable = async () => {
        let point!: { x: number, y: number }
        await expect(async () => {
          // The popover can move and scroll after a wheel event. Hover finds its visible hit point.
          await summary.hover({ timeout: 5_000 })
          point = await pointer.jsonValue()
          const hit = await summary.evaluate((el, p) => {
            const target = document.elementFromPoint(p.x, p.y)
            const element = target ? `${target.tagName} ${target.getAttribute('class') ?? ''}` : 'outside the viewport'
            return { inside: el.contains(target), element }
          }, point)
          expect(hit.inside, `the table button receives the press at ${point.x}, ${point.y}; hit ${hit.element}`).toBe(true)
        }).toPass({ timeout: 15_000 })
        return point
      }
      hold = true
      await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 21 })
      await reading
      await moveToTable()
      await page.mouse.down()
      // Leave the button while held and wheel over the scrolling content, below the fixed header.
      const main = page.locator('main.app-main')
      const gutter = await main.evaluate(el => {
        const bounds = el.getBoundingClientRect()
        const x = Math.round(bounds.left + 2)
        const y = Math.round(bounds.top + bounds.height / 2)
        const hit = document.elementFromPoint(x, y)
        return { x, y, hitsMain: hit?.closest('main') === el && !hit.closest('.popover') }
      })
      expect(gutter.hitsMain, 'the wheel hits the scrollable content outside the chart menu').toBe(true)
      await page.mouse.move(gutter.x, gutter.y)
      const pageOffset = () => main.evaluate(el => el.scrollTop)
      const scrollBefore = await pageOffset()
      await page.mouse.wheel(0, scrollBefore > 180 ? -180 : 180)
      await expect.poll(pageOffset).not.toBe(scrollBefore)
      await main.evaluate(el => new Promise<void>(resolve => {
        let previous = el.scrollTop
        let unchanged = 0
        const settle = () => {
          const current = el.scrollTop
          unchanged = current === previous ? unchanged + 1 : 0
          previous = current
          if (unchanged === 4) resolve()
          else requestAnimationFrame(settle)
        }
        requestAnimationFrame(settle)
      }))
      await page.mouse.up()
      await expect(table.getByRole('columnheader')).toHaveCount(0)
      const point = await moveToTable()
      await pointer.dispose()
      await page.mouse.down()
      const pressed = (await summary.boundingBox())!
      // The live reader requests one datapoint at a time. The following request starts after
      // applying the changed setpoint; the next paint includes its effects on the page.
      const nextReading = page.waitForRequest(request => request.method() === 'GET' && new URL(request.url()).pathname === '/api/units/1/1/datapoints/5202')
      delayNextSetpoint = true
      hold = false
      resume()
      await nextReading
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      const after = await summary.evaluate((el, { x, y }) => {
        const target = document.elementFromPoint(x, y)
        return { rect: el.getBoundingClientRect().toJSON(), hit: el.contains(target),
          hitElement: target ? `${target.tagName} ${target.getAttribute('class') ?? ''}` : null }
      }, point)
      expect(Math.abs(after.rect.y - pressed.y), `Pressed table control moved from ${pressed.y} to ${after.rect.y}`).toBeLessThan(1)
      expect(after.hit, `The pressed point still hits Table: ${JSON.stringify({ point, ...after })}`).toBe(true)
      await page.mouse.up()
      await expect(table.getByRole('columnheader')).toHaveCount(9)
      const csvButton = chart.locator('[data-chart-download]')
      await csvButton.focus()
      await page.keyboard.down('Space')
      // The chart must also keep the focused button until the native Space activation on keyup.
      const afterKeyDown = page.waitForRequest(request => request.method() === 'GET' && new URL(request.url()).pathname === '/api/units/1/1/datapoints/5203')
      releaseNextSetpoint()
      await afterKeyDown
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      const download = page.waitForEvent('download')
      await page.keyboard.up('Space')
      expect((await download).suggestedFilename()).toBe('chart.csv')
      await expect(csvButton).toBeFocused()
      await expect(table).toBeVisible()
      await expect(room).toContainText(/17\.5.*21\.0/)
      await expect(table.getByRole('columnheader')).toHaveCount(9)
      let opened!: { x: number, y: number, width: number, height: number }
      await expect(async () => {
        const box = await csvButton.boundingBox()
        expect(box).not.toBeNull()
        opened = box!
        const middle = { x: opened.x + opened.width / 2, y: opened.y + opened.height / 2 }
        await page.mouse.move(middle.x, middle.y)
        expect(await csvButton.evaluate((button, p) => button.contains(document.elementFromPoint(p.x, p.y)), middle)).toBe(true)
      }).toPass()
      const activation = await chart.evaluateHandle(tile => {
        const witness = { clicked: false }
        tile.addEventListener('click', event => {
          if ((event.target as Element).closest('[data-chart-download]')) witness.clicked = true
        })
        return witness
      })
      await page.mouse.down()
      await page.mouse.move(opened.x + opened.width / 2, opened.y - 4)
      await page.mouse.up()
      expect(await activation.evaluate(witness => witness.clicked)).toBe(false)
      await activation.dispose()
      await expect(table.getByRole('columnheader')).toHaveCount(9)
    } finally {
      hold = false
      resume()
      releaseNextSetpoint()
      await page.mouse.up()
      await page.unrouteAll({ behavior: 'wait' })
    }
  })
}

test('F30 a heating setpoint changed at the panel is shown with its previous value, new value and time', async ({ page }) => {
  await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 17.5 })
  await loggedIn(page, 'live')
  const chart = lineChart(page, '50 FBH Haus: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  await openChartMenu(chart)
  const setpoint = chart.locator('label.series-row[data-series="1/1/5201"]')
  await expect(setpoint.locator('.series-value')).toHaveText(/^17\.5\s°C$/, { timeout: 60_000 })
  await inSeries(chart, async list => { await list.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]').check() })
  await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 21 })
  await expect(setpoint.locator('.series-value')).toHaveText(/^21\.0\s°C$/, { timeout: 30_000 })
  await expect(chart.locator('p.facts[data-facts="other"]').filter({ hasText: /^Gewünschte Raumtemperatur: / })).toHaveText(/^Gewünschte Raumtemperatur: Raumtemperatur SOLL Heizen von 17\.5\s°C auf 21\.0\s°C geändert, \d{2}\.\d{2}\.\d{4},?\s+\d{2}:\d{2}$/, { timeout: 30_000 })
})

test('F30 «Datenreihen» lists every series with its name and last value; a switch removes a series, the table keeps it, and the switch survives a reload', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const chart = lineChart(page, 'Aussen und Wärmepumpe')
  await expect(chart.locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
  await expect(chart.locator('.chart-ends li[data-series]')).toHaveCount(3)
  await openChartMenu(chart)
  const rows = chart.locator('label.series-row')
  expect(await rows.evaluateAll((labels) => labels.map((l) => l.getAttribute('data-series')))).toEqual(['controller/1115', '1007/1/1008', '1007/1/1009'])
  await expect(rows.locator('.series-name').first()).toHaveText('Aussentemperatur IST')
  const temperature = /^[−-]?\d+\.\d\s°C$/
  await expect(rows.locator('.series-value')).toHaveText([temperature, temperature, temperature])
  const names = await rows.locator('.series-name').allTextContents()
  await openChartTable(chart)
  await expect(chart.locator('.chart-options .table thead th')).toHaveText(['Zeit', ...names])
  await openChartMenu(chart)
  for (const input of await rows.locator('input[role="switch"]').all()) await expect(input).toBeChecked()
  await expect(chart.locator('.chart-ends li[data-series]')).toHaveCount(3)
  // Switching off a line removes its legend entry. The data table retains it.
  const switchFor = (list: Locator) => list.locator('label.series-row[data-series="1007/1/1008"]').getByRole('switch')
  await inSeries(chart, async list => {
    const toggle = switchFor(list)
    await expect(toggle).toBeChecked()
    await toggle.click()
    await expect(toggle).not.toBeChecked()
  })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series]')).toHaveCount(2)
  await expect(chart.locator('.chart-ends li[data-series]')).toHaveCount(2)
  await openChartTable(chart)
  await expect(chart.locator('.chart-options .table thead th')).toHaveText(['Zeit', ...names])
  await openChartMenu(chart)
  expect((await browserView(page))?.layout?.series_off).toEqual({ 'chart:outdoor': ['1007/1/1008'] })
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(chart.locator('path.series[data-series]').first()).toBeAttached({ timeout: 60_000 })
  await openChartMenu(chart)
  await expect(switchFor(chart)).not.toBeChecked()
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  // on again
  await inSeries(chart, async list => {
    const toggle = switchFor(list)
    await expect(toggle).not.toBeChecked()
    await toggle.click()
    await expect(toggle).toBeChecked()
  })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1)
  expect((await browserView(page))?.layout?.series_off ?? {}).toEqual({})
})

// F32 full width

/** The pages of the geometry check, each with the state that says it is drawn, and its main section. */
const WIDE_PAGES: Array<{ path: string, section: string, ready: (page: Page) => Promise<void> }> = [
  { path: '/', section: 'section.overview', ready: async (page) => { await boardDrawn(page, STANDARD.length) } },
  { path: '/energy', section: 'section.report-page', ready: async (page) => { await expect(page.locator('.report-page h1')).toHaveText('Energiekosten', { timeout: 60_000 }) } },
  { path: '/settings', section: 'section.operating-page', ready: async (page) => { await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible() } },
  { path: '/system', section: 'section.system', ready: async (page) => { await expect(page.locator('[data-field="serialNumber"]')).toBeVisible() } },
  { path: '/unit/1/1', section: 'section.unit', ready: settled }
]

test('F32 the 1720px dashboard keeps legacy small tiles and their loading labels readable', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  await activateGrid()
  await useHttpReadings(page)
  let resume!: () => void
  const hold = new Promise<void>(done => { resume = done })
  await page.route(url => url.pathname === '/api/units/1007/1/datapoints/1049', async route => {
    await hold
    await route.continue()
  })
  const cards = ['outdoor', 'hot_water', 'cost', 'pump:1007/1', ...circuits, 'grid']
  const layout = {
    chosen: true, version: 2, size: Object.fromEntries(cards.map(key => [key, 'small'])),
    circuits: {
      '1/1': { role: 'pool', name: 'Schwimmbad im Nebengebäude' },
      '1/2': { role: 'building', name: 'Gebäude mit Fussbodenheizung' }
    },
    unit_names: { '1007/1': 'Panasonic Aquarea Wärmepumpe' }
  }
  const measure = async (phase: string) => {
    const tiles = await page.locator('.plot-grid > .slot').evaluateAll(slots => slots.map(slot => {
      const title = slot.querySelector('h3')
      const rect = slot.getBoundingClientRect()
      const lines = (element: Element) => {
        const nodes = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
        const range = document.createRange()
        const rows = new Set<number>()
        while (nodes.nextNode()) {
          range.selectNodeContents(nodes.currentNode)
          for (const box of range.getClientRects()) if (box.width > 0) rows.add(Math.round(box.top))
        }
        return rows.size
      }
      const grip = slot.querySelector('[data-chart-grip]')!.getBoundingClientRect()
      return {
        key: slot.getAttribute('data-card')!, plot: slot.hasAttribute('data-plot'), width: rect.width, height: rect.height, top: rect.top,
        heading: title?.textContent, titleLines: title ? lines(title) : 0,
        labels: Array.from(slot.querySelectorAll('.metric-pair dt'), label => {
          const bounds = label.getBoundingClientRect()
          const value = label.nextElementSibling!.getBoundingClientRect()
          return {
            text: label.textContent, width: bounds.width, lines: lines(label), labelRight: bounds.right, valueLeft: value.left,
            coversValue: Math.min(grip.right, value.right) > Math.max(grip.left, value.left) &&
              Math.min(grip.bottom, value.bottom) > Math.max(grip.top, value.top)
          }
        })
      }
    }))
    await testInfo.attach('1720-' + phase + '.json', { body: JSON.stringify(tiles, null, 2), contentType: 'application/json' })
    expect(tiles.filter(tile => tile.plot).length).toBeGreaterThan(0)
    expect(tiles.filter(tile => !tile.plot).length).toBe(cards.length)
    expect(tiles.find(tile => tile.key === 'pump:1007/1')!.top).toBe(tiles.find(tile => tile.key === 'outdoor')!.top)
    for (const tile of tiles) {
      expect(tile.width, tile.key + ' during ' + phase).toBeGreaterThanOrEqual(tile.plot ? 650 : 309)
      if (tile.key === 'outdoor') expect(tile.titleLines, tile.heading ?? 'outdoor title').toBe(1)
      if (tile.key === 'pump:1007/1' || tile.key === 'grid' || tile.key.startsWith('circuit:')) {
        expect(tile.labels.length).toBeGreaterThan(0)
        for (const label of tile.labels) {
          const where = phase + ' ' + tile.key + ': ' + label.text
          expect(label.lines, where).toBeLessThanOrEqual(2)
          expect(label.coversValue, where + ' overlaps the handle').toBe(false)
          if (tile.key.startsWith('circuit:')) expect(label.valueLeft, where).toBeGreaterThanOrEqual(label.labelRight)
        }
      }
    }
  }
  try {
    await loggedIn(page, 'postgres')
    await page.goto(base('postgres') + '/controller#dp-2053')
    await expect.poll(() => observedDatapoint(page, 'postgres', 'controller', 2053), { timeout: 60_000 }).toMatchObject({
      status: 200, body: { reading: { state: 'value', value: true } }
    })
    // Keep a confirmed browser reading available while the pump request is held on the dashboard.
    await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveText('Aktiviert')
    await expect.poll(async () => {
      const response = await page.request.get(base('postgres') + '/api/units/controller/datapoints/1115?renew=false')
      return { status: response.status(), source: response.headers()['x-smartguard-source'], body: await response.json() }
    }, { timeout: 60_000 }).toMatchObject({ status: 200, source: 'live', body: { reading: { state: 'value' } } })
    const save = await page.request.post(base('postgres') + '/api/view', {
      headers: { 'x-csrf-token': await csrf(page, base('postgres')) }, data: { level: 'standard', layout }
    })
    expect(save.ok()).toBe(true)
    await expect.poll(async () => (await storedView(page, 'postgres')).layout?.size).toMatchObject(layout.size)
    await page.goto(base('postgres'))
    const gridLock = card(page, 'grid').locator('.metric-pair[data-series="controller/2053"] > dd')
    await expect(gridLock).toHaveText(/^Aktiviert(?:\s|$)/, { useInnerText: true })
    await expect(card(page, 'outdoor').locator('.card-body > .card')).toHaveAttribute('data-state', 'ok')
    await expect(card(page, 'pump:1007/1').locator('.card-body > .card')).toHaveAttribute('data-state', 'loading')
    const pump = card(page, 'pump:1007/1')
    await expect(pump.getByRole('img', { name: 'wird gelesen …' }).first()).toHaveText('…')
    await expect(pump).not.toContainText('wird gelesen')
    await measure('loading')
  } finally {
    resume()
    await page.unrouteAll({ behavior: 'wait' })
  }
  await expect(card(page, 'pump:1007/1').locator('.card-body > .card')).toHaveAttribute('data-state', 'ok')
  await expect(card(page, 'circuit:1/1').locator('.card-body > .card')).not.toHaveAttribute('data-state', 'loading')
  await measure('loaded')
  await page.setViewportSize({ width: 320, height: 800 })
  await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
  const pool = card(page, 'circuit:1/1')
  await expect(pool.locator('.metric-pair dd').first()).toBeVisible()
  await expect.poll(() => pool.evaluate(slot => {
    const value = slot.querySelector('.metric-pair dd')
    if (!slot.isConnected || !value) return false
    const tile = slot.getBoundingClientRect()
    const text = document.createRange()
    text.selectNodeContents(value)
    const lines = Array.from(text.getClientRects()).filter(rect => rect.width > 0)
    return lines.length > 0 && lines.every(rect => rect.left >= tile.left - 1 && rect.right <= tile.right + 1)
  }), 'the pool reading stays in its tile at twice the phone text size').toBe(true)
})

test('F28 F30 a chart stays in its tile when it is moved after changing its visible curves', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await loggedIn(page, 'postgres')
  const board = page.locator('.board-cards[data-row="dashboard"]')
  const slots = board.locator(':scope > [data-card-group="history"] > .slot')
  const key = 'chart:circuit:1/1'
  const tile = board.locator(`.slot[data-card="${key}"]`)
  const chart = tile
  const inspector = chart.locator('[data-inspector]')
  await inspector.press('Home')
  await expect(chart.locator('[data-chart-readout]')).toBeVisible()
  await inspector.press('Escape')
  const checkbox = chart.locator('.chart-options label[data-series="1/1/5201"] input')
  await openChartMenu(chart)
  const initial = await checkbox.isChecked()
  await checkbox.setChecked(!initial)
  await page.keyboard.press('Escape')
  await openChartMenu(chart)
  await checkbox.setChecked(initial)
  await page.keyboard.press('Escape')
  const position = await slots.evaluateAll((items, card) => items.findIndex(item => item.getAttribute('data-card') === card), key)
  expect(position).toBeGreaterThan(0)
  for (let i = position; i > 0; --i) {
    await tile.locator('[data-chart-grip]').press('ArrowLeft')
    await expect(slots.nth(i - 1)).toHaveAttribute('data-card', key)
  }
  await expect.poll(() => slots.evaluateAll(items => items.flatMap(item => {
    const frame = item.querySelector('.card-body .chart-frame, .card-body .chart')
    if (!frame) return []
    const card = item.getBoundingClientRect()
    const surface = frame.getBoundingClientRect()
    return surface.top < card.top - 1 || surface.bottom > card.bottom + 1 ? [item.getAttribute('data-card')] : []
  })), 'each chart remains inside its current tile after reordering').toEqual([])
  await expect(page.locator('.slot[data-chart-press]')).toHaveCount(0)
})

test('F32 readings stay compact and chart legends and handles stay inside their own tile with a menu open or closed', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await loggedIn(page, 'postgres')
  await boardDrawn(page, STANDARD.length)
  const grid = page.locator('.board-cards[data-row="dashboard"]')
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 })
    for (const menuOpen of [false, true]) {
      const outdoor = card(page, 'outdoor')
      if (menuOpen) await cardMenu(outdoor)
      await expect(outdoor.locator('[data-chart-menu]')).toHaveAttribute('aria-expanded', String(menuOpen))
      await expect(grid.locator('[data-card="chart:outdoor"] .chart-ends li').first()).toBeVisible()
      await expect.poll(() => grid.evaluate(element => {
        const slots = Array.from(element.querySelectorAll<HTMLElement>(':scope > .plot-grid > .slot'))
        const findings: string[] = []
        for (const group of element.querySelectorAll('.plot-grid')) {
          const heights = Array.from(group.querySelectorAll(':scope > .slot'), slot => slot.getBoundingClientRect().height)
          if (Math.max(...heights) - Math.min(...heights) > 1) findings.push('unequal card heights in ' + group.getAttribute('data-card-group'))
        }
        const boxes = slots.map(slot => slot.getBoundingClientRect())
        for (const [index, slot] of slots.entries()) {
          const box = boxes[index]
          for (let previous = 0; previous < index; previous++) {
            const other = boxes[previous]
            if (Math.min(box.right, other.right) - Math.max(box.left, other.left) > 1 &&
                Math.min(box.bottom, other.bottom) - Math.max(box.top, other.top) > 1) {
              findings.push(slot.dataset.card + ' overlaps ' + slots[previous].dataset.card)
            }
          }
          for (const child of slot.querySelectorAll<HTMLElement>(':scope > .card-body, :scope > .card-heading, .card-body .chart, .chart-ends li, [data-chart-grip]')) {
            const part = child.getBoundingClientRect()
            if (part.height && (part.bottom > box.bottom + 1 || part.top < box.top - 1 || part.right > box.right + 1)) findings.push(slot.dataset.card + ': ' + child.className)
          }
        }
        return findings
      }), 'the visible cards contain their legends, handles and edit controls at ' + width + 'px').toEqual([])
      if (menuOpen) await page.keyboard.press('Escape')
    }
  }
})

test('F32 charts, energy and settings fit a 320 px screen at double text size', async ({ page, browser }) => {
  await page.setViewportSize({ width: 320, height: 800 })
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  await provideRecordedEnergy(page)
  const cardControls = card(page, 'cost').locator('.card-heading > :is(.help, [data-chart-menu], [data-chart-grip])')
  for (const { path, ready } of WIDE_PAGES.filter(({ path }) => ['/', '/settings', '/energy'].includes(path))) {
    await page.goto(`${base('postgres')}${path}`)
    await ready(page)
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    if (path === '/') await expect(cardControls).toHaveCount(2, { timeout: 60_000 })
    const widths = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth])
    expect(widths[0], path).toBe(widths[1])
    if (path === '/') {
      const targets = await cardControls.evaluateAll(controls =>
        controls.map(control => { const { left, right, width } = control.getBoundingClientRect(); return { left, right, width } }))
      expect(targets).toHaveLength(2)
      for (const [index, target] of targets.entries()) {
        expect(target.width, 'card controls remain touch targets').toBeGreaterThanOrEqual(44)
        if (index) expect(target.left, 'adjacent card controls have separate targets').toBeGreaterThanOrEqual(targets[index - 1].right)
      }
      const legend = page.locator('[data-card="chart:timeline"] .state-legend .state-name')
      await expect(legend.first()).toBeVisible({ timeout: 60_000 })
      const clippedValues = await legend.evaluateAll(values => values.flatMap(value => {
        const range = document.createRange()
        range.selectNodeContents(value)
        const box = value.getBoundingClientRect()
        return Array.from(range.getClientRects()).some(rect => rect.right > box.right + 1) ? [value.textContent] : []
      }))
      expect(clippedValues, 'timeline states fit their legend column').toEqual([])
      const controls = page.locator('.overview .page-head button:visible, [data-card="cost"] .actions a:visible')
      for (const control of await controls.all()) {
        const rect = await control.boundingBox()
        expect(rect!.x, await control.textContent()).toBeGreaterThanOrEqual(0)
        expect(rect!.x + rect!.width, await control.textContent()).toBeLessThanOrEqual(320)
      }
      const add = page.locator('.chart-add')
      await add.click()
      await expect(page.getByRole('dialog')).toBeVisible()
      await page.keyboard.press('Escape')
    }
  }
  const live = await browser.newPage({ viewport: { width: 320, height: 800 }, locale: 'de-CH' })
  try {
    await loggedIn(live, 'live')
    await overviewReady(live)
    await expect(card(live, 'cost')).toHaveCount(0)
    await live.goto(`${base('live')}/energy`)
    await live.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    const note = live.locator('[data-energy="inactive"][data-reason="no_database"]')
    const message = german['energy.inactive_no_database']
    await expect(note).toHaveText(message)
    await expect.poll(() => note.evaluate(element => {
      const range = document.createRange()
      range.selectNodeContents(element)
      const box = element.getBoundingClientRect()
      const text = [...range.getClientRects()].filter(rect => rect.width > 0)
      return text.length > 0 && text.every(r => r.left >= box.left - 1 && r.right <= box.right + 1)
    }), 'the recorder hint fits the energy page').toBe(true)
    expect(await live.evaluate(() => document.documentElement.scrollWidth)).toBe(320)
  } finally {
    await live.close()
  }
})

for (const width of [1280, 1920, 400]) {
  test(`F32 the page and cards share one gutter and chart columns keep their width at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'postgres')
    for (const { path, section, ready } of WIDE_PAGES) {
      await page.goto(`${base('postgres')}${path}`)
      await ready(page)
      if (path === '/') {
        const history = page.locator('.board-cards[data-row="dashboard"] > .plot-grid[data-card-group="history"]')
        await expect(history.locator(':scope > .slot')).toHaveCount(12, { timeout: 60_000 })
        await expect.poll(
          () => history.locator('figure.chart svg.plot[data-drawing]').count(),
          { timeout: 60_000 }
        ).toBeGreaterThanOrEqual(10)
      }
      // one step per page: the overview draws its charts anew with every round
      const geometry = await page.evaluate((selector) => {
        const viewport = document.documentElement.clientWidth
        const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
        const main = document.querySelector('main')!
        const mainBox = main.getBoundingClientRect()
        const mainStyle = getComputedStyle(main)
        const content = document.querySelector(selector)!.getBoundingClientRect()
        const groups = Array.from(document.querySelectorAll('.board-cards[data-row="dashboard"] > .plot-grid'), group => {
          const tiles = Array.from(group.querySelectorAll(':scope > .slot'), slot => {
            const { top, bottom, left, right, width, height } = slot.getBoundingClientRect()
            return { top, bottom, left, right, width, height }
          })
          const lines = new Map<number, typeof tiles>()
          for (const tile of tiles) {
            const line = Math.round(tile.top)
            lines.set(line, [...(lines.get(line) ?? []), tile])
          }
          const bands = [...lines.values()]
          const rows = bands.map((boxes, i) => ({
            count: boxes.length,
            gutters: boxes.slice(1).map((b, j) => b.left - boxes[j].right),
            above: i ? boxes[0].top - Math.max(...bands[i - 1].map(b => b.bottom)) : null,
          }))
          return { id: group.getAttribute('data-card-group'), gap: parseFloat(getComputedStyle(group).columnGap), width: group.clientWidth, tiles, rows }
        })
        const charts = Array.from(document.querySelectorAll('.slot figure.chart svg.plot[data-drawing]')).map((svg) => {
          const figure = svg.closest('figure')!
          const style = getComputedStyle(figure)
          return { title: figure.querySelector('h3')?.textContent ?? '?', svg: svg.getBoundingClientRect().width, card: figure.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) }
        })
        const allLegendsFit = Array.from(document.querySelectorAll('.plot-grid .live-legend, .plot-grid .chart-ends')).every(el =>
          el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1)
        const controlsAlign = Array.from(document.querySelectorAll('.plot-grid > .slot[data-plot]')).every(slot => {
          const menu = slot.querySelector('[data-chart-menu]')?.getBoundingClientRect()
          const grip = slot.querySelector('[data-chart-grip]')?.getBoundingClientRect()
          return !menu || !grip || Math.abs(menu.y + menu.height / 2 - grip.y - grip.height / 2) < 1
        })
        return { viewport, rem, main: { left: mainBox.left, right: mainBox.right, padLeft: parseFloat(mainStyle.paddingLeft), padRight: parseFloat(mainStyle.paddingRight) }, content: { left: content.left, right: content.right }, groups, charts, allLegendsFit, controlsAlign }
      }, section)
      const where = `${path} at ${width} px`
      expect(geometry.rem).toBe(16)
      expect(Math.abs(geometry.main.left), `${where}: main starts at the window`).toBeLessThanOrEqual(1)
      expect(Math.abs(geometry.main.right - geometry.viewport), `${where}: main ends at the window`).toBeLessThanOrEqual(1)
      expect([geometry.main.padLeft, geometry.main.padRight], `${where}: the gutter of 1rem on each side`).toEqual([geometry.rem, geometry.rem])
      expect(Math.abs(geometry.content.left - geometry.rem), `${where}: ${section} starts at the gutter`).toBeLessThanOrEqual(1)
      expect(Math.abs(geometry.content.right - (geometry.viewport - geometry.rem)), `${where}: ${section} ends at the gutter`).toBeLessThanOrEqual(1)
      if (path === '/') {
        expect(geometry.groups.map(group => group.id)).toEqual(['values', 'history'])
        const [values, history] = geometry.groups
        const valueColumns = width === 400 ? 1 : 4
        const chartColumns = width === 400 ? 1 : 2
        const free = (valueColumns - values.tiles.length % valueColumns) % valueColumns
        const shared = Math.floor(free / 2)
        expect(history.tiles).toHaveLength(12)
        for (const [group, columns] of [[values, valueColumns], [history, chartColumns]] as const) {
          expect(group.gap).toBe(geometry.rem)
          expect(group.tiles.length).toBeGreaterThan(0)
          for (const tile of group.tiles) {
            expect(Math.abs(tile.width - (group.width - (columns - 1) * group.gap) / columns), where).toBeLessThanOrEqual(2)
            expect(Math.abs(tile.height - group.tiles[0].height), where).toBeLessThanOrEqual(1)
          }
        }
        const lastReading = values.tiles.at(-1)!
        const firstChart = history.tiles[0]
        if (shared) {
          expect(Math.abs(firstChart.top - lastReading.top), `${where}: a chart uses the free spaces in the last reading row`).toBeLessThanOrEqual(1)
          expect(Math.abs(firstChart.left - lastReading.right - geometry.rem), `${where}: the shared row keeps the gutter`).toBeLessThanOrEqual(1)
        } else {
          expect(Math.abs(firstChart.top - lastReading.bottom - geometry.rem), `${where}: the charts start after one gutter`).toBeLessThanOrEqual(1)
        }
        let remainingCharts = history.tiles.length
        for (const [index, row] of history.rows.entries()) {
          const capacity = index === 0 && shared ? shared : chartColumns
          expect(row.count, `${where}: the charts fill their available columns`).toBe(Math.min(capacity, remainingCharts))
          remainingCharts -= row.count
        }
        expect(remainingCharts).toBe(0)
        for (const row of geometry.groups.flatMap(group => group.rows)) {
          for (const gap of row.gutters) expect(Math.abs(gap - geometry.rem), `${where}: adjacent cards have one gutter`).toBeLessThanOrEqual(1)
          if (row.above !== null) expect(Math.abs(row.above - geometry.rem), `${where}: adjacent rows have one gutter`).toBeLessThanOrEqual(1)
        }
        expect(geometry.allLegendsFit, `${where}: every legend is fully visible without scrolling`).toBeTruthy()
        expect(geometry.controlsAlign, `${where}: menus and drag handles share a centre line`).toBeTruthy()
        const groups = page.locator('.board-cards[data-row="dashboard"] > .plot-grid')
        await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
        await expect.poll(() => groups.evaluateAll(grids => grids.map(el => getComputedStyle(el).gridTemplateColumns.split(' ').length)), { message: where })
          .toEqual([width === 1920 ? 2 : 1, 1])
        await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
        expect(geometry.charts.length).toBeGreaterThanOrEqual(10)
        for (const chart of geometry.charts) expect(Math.abs(chart.svg - chart.card), `${where}: ${chart.title} takes the width of its card`).toBeLessThanOrEqual(1)
      }
    }
  })
}
