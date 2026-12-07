import { test, expect, type Locator, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import {
  accountMenu, base, card, cardRows, chooseLanguage, chooseLevel, closeAccountMenu, csrf, entryOf, fake, login, loggedIn, navigation,
  overviewReady, reset, resetView, saveSettings, settingsActions, settled, writeLevels, type Level, type Variant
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

/** The rows of the board with their headings and the keys of their cards, in their order; the cards of the editor are not a row. */
const boardRows = (page: Page): Promise<Array<{ title: string, row: string | null, cards: Array<string | null>, sizes: Array<string | null> }>> =>
  page.locator('section.board').evaluate((section) => Array.from(section.querySelectorAll(':scope > h2.board-row')).map((h2) => {
    const row = h2.nextElementSibling as HTMLElement
    const slots = Array.from(row.querySelectorAll(':scope > .slot'))
    return { title: (h2.textContent ?? '').trim(), row: row.getAttribute('data-row'), cards: slots.map((s) => s.getAttribute('data-card')), sizes: slots.map((s) => s.getAttribute('data-size')) }
  }))

/** The default of the level «Standard» on the fake: two circuits, the heating buffer, hot water and one heat pump in use. */
const STANDARD: Array<{ title: string, row: string, cards: string[], sizes: string[] }> = [
  { title: 'Jetzt', row: 'now', cards: ['outdoor', 'hot_water', 'cost', 'pump:1007/1'], sizes: ['s', 's', 's', 's'] },
  { title: 'Räume', row: 'rooms', cards: ['circuit:1/1', 'circuit:1/2', 'grid'], sizes: ['m', 'm', 'm'] },
  { title: 'Temperaturen', row: 'temperatures', cards: ['chart:outdoor', 'chart:circuit:1/1', 'chart:circuit:1/2', 'chart:hot_water', 'chart:buffers'], sizes: ['m', 'm', 'm', 'm', 'm'] },
  { title: 'Leistung', row: 'power', cards: ['chart:power:1007/1', 'chart:cop:1007/1'], sizes: ['m', 'm'] },
  { title: 'Verdichter: Laufzeit und Schaltungen pro Tag', row: 'compressor', cards: ['chart:hours:1007/1', 'chart:cycles:1007/1'], sizes: ['m', 'm'] },
  { title: 'Heizkurve', row: 'curve', cards: ['chart:curve:1/1', 'chart:curve:1/2'], sizes: ['m', 'm'] },
  { title: 'Zustände', row: 'states', cards: ['chart:timeline'], sizes: ['l'] }
]

/** The default of the level «Einsteiger»: outdoor, hot water, costs, the circuits and two charts. */
const BEGINNER: Array<{ title: string, row: string, cards: string[] }> = [
  { title: 'Jetzt', row: 'now', cards: ['outdoor', 'hot_water', 'cost'] },
  { title: 'Räume', row: 'rooms', cards: ['circuit:1/1', 'circuit:1/2'] },
  { title: 'Temperaturen', row: 'temperatures', cards: ['chart:outdoor', 'chart:hot_water'] }
]

/** The overview with every row of its level drawn: the charts follow the cards of current values. */
async function boardDrawn (page: Page, rows: number): Promise<void> {
  await overviewReady(page)
  await expect(page.locator('section.board > h2.board-row')).toHaveCount(rows, { timeout: 60_000 })
}

/** The rows the user sees, with the keys only. */
const keysOf = async (page: Page): Promise<Array<{ title: string, row: string | null, cards: Array<string | null> }>> => (await boardRows(page)).map(({ title, row, cards }) => ({ title, row, cards }))

/** The stored view of the signed-in user, as the service answers it. */
async function storedView (page: Page, variant: Variant): Promise<{ stored: boolean, user: string, level: string | null, layout: Record<string, any> | null }> {
  return (await page.request.get(`${base(variant)}/api/view`)).json()
}

/** The view this browser keeps where the service has no database. */
const browserView = (page: Page): Promise<{ level?: string, layout?: Record<string, any> } | null> => page.evaluate(() => JSON.parse(window.localStorage.getItem('meiertobler-ui.view') ?? 'null'))

const lineChart = (page: Page, title: string): Locator => page.locator('figure.line-chart').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

/**
 * Acts in the list «Datenreihen» of a chart. The overview draws its charts anew with every round of readings, which closes the list:
 * the list is opened and the action done in one step, repeated while a new drawing closed it in between, under the bound of 30 s.
 */
async function inSeries (chart: Locator, act: (list: Locator) => Promise<void>): Promise<void> {
  await expect(async () => {
    const details = chart.locator('details.series')
    if (!(await details.evaluate((d) => (d as HTMLDetailsElement).open))) await details.locator('summary').click({ timeout: 2000 })
    await act(details.locator('.series-list'))
  }).toPass({ timeout: 30_000 })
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
  await expect(status.locator('.text')).toHaveText('Keine Störung gemeldet')
  await expect(status.locator('.short')).toBeHidden()
  await expect(status).toHaveAttribute('aria-label', 'Zustand der Anlage: Keine Störung gemeldet')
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
  // the level «Profi» adds a page, and the header keeps its line
  await chooseLevel(page, 'expert')
  await expect(header.locator('.account-button')).toHaveText('installer · Profi')
  const expert = navigation(page).locator(':scope > ul > li')
  await expect(expert).toHaveCount(8)
  const menu = header.locator('.menu-button')
  if (await menu.isVisible()) await menu.click()
  await expect(navigation(page).getByRole('link', { name: 'Einstellungen', exact: true })).toBeVisible()
  if (await menu.isVisible()) {
    await page.keyboard.press('Escape')
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
  } else {
    const tops = await expert.evaluateAll(items => items.map(item => Math.round(item.getBoundingClientRect().top)))
    expect(new Set(tops).size, 'eight visible pages share one line').toBe(1)
  }
})

test('F27 the status panel names every group with its rows and leads to the pages «Fehler» and «Einstellungen»', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const status = page.locator('header.top button.status')
  await status.click()
  await expect(status).toHaveAttribute('aria-expanded', 'true')
  const panel = page.locator('.popover:not([hidden]) .status-panel')
  await expect(panel).toBeVisible()
  await expect(panel.locator('section > h2')).toHaveText(['Störungen', 'Verbindung zum SmartGuard', 'Aufzeichnung', 'Stromnetz'])
  const rows = (index: number): Locator => panel.locator('section').nth(index).locator('p.dot')
  await expect(rows(0)).toHaveText(['Keine Störung gemeldet.'])
  await expect(rows(0)).toHaveAttribute('data-state', 'ok')
  await expect(rows(1)).toHaveText([/^Letzte Antwort .+ \(.+\)\.$/])
  await expect(rows(1)).toHaveAttribute('data-state', 'ok')
  // the variant without a database records nothing and says so
  await expect(rows(2)).toHaveText(['Für die Aufzeichnung ist keine Datenbank eingerichtet.'])
  await expect(rows(2)).toHaveAttribute('data-state', 'info')
  await expect(rows(3)).toHaveText(['EVU-Sperre Status: Deaktiviert · keine EVU-Sperre gemeldet', 'Smart Grid Status: Kein Signal'])
  for (const state of await rows(3).evaluateAll((ps) => ps.map((p) => p.getAttribute('data-state')))) expect(state).toBe('ok')
  await expect(panel.locator('p.links a')).toHaveText(['Fehler', 'Einstellungen'])
  expect(await panel.locator('p.links a').evaluateAll((links) => links.map((a) => new URL((a as HTMLAnchorElement).href).pathname))).toEqual(['/errors', '/settings'])
  // Escape closes the panel; the link leads to its page and closes it too
  await page.keyboard.press('Escape')
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  await expect(panel).toHaveCount(0)
  await status.click()
  await page.locator('.popover:not([hidden]) .status-panel').getByRole('link', { name: 'Fehler', exact: true }).click()
  await expect(page).toHaveURL(/\/errors$/)
  await expect(status).toHaveAttribute('aria-expanded', 'false')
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
  await expect(status.locator('.text')).toHaveText('Störungen: 2', { timeout: 30_000 })
  await expect(banner.locator('p')).toHaveText('Aktive Störung: Sammelstörung Prio 1 (Eingang); Wärmepumpe 1 (Panasonic Aquarea): Alarm 5')
  await status.click()
  const faults = page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')
  await expect(faults).toHaveText(['Aktive Störung: Sammelstörung Prio 1 (Eingang); Wärmepumpe 1 (Panasonic Aquarea): Alarm 5'])
  await expect(faults).toHaveAttribute('data-state', 'error')
  await page.keyboard.press('Escape')
  // the faults end: the banner leaves, the status is in order again
  await fake('values', 'POST', { unit: 'controller', id: 1005, value: false })
  await fake('values', 'POST', { unit: '1007/1', id: 1168, value: 0 })
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await expect(status.locator('.text')).toHaveText('Keine Störung gemeldet')
  await expect(banner).toHaveCount(0)
})

test('F27 a fault message that cannot be read never shows as all-clear', async ({ page }) => {
  // every read of the controller's fault input 1004 runs into the timeout of the service, from the first one on
  await fake('faults', 'POST', { kind: 'slow', path: '10614918/datapoints/1004', method: 'GET' })
  await loggedIn(page, 'live')
  const status = page.locator('header.top button.status')
  await expect(status).toHaveAttribute('data-state', 'warning', { timeout: 60_000 })
  await expect(status.locator('.text')).toHaveText(/^(Störmeldungen nicht lesbar|Keine Verbindung)$/)
  await status.click()
  const faults = page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')
  await expect(faults).toHaveAttribute('data-state', 'warning', { timeout: 30_000 })
  await expect(faults).toHaveText(/^Die Störmeldungen konnten nicht gelesen werden: .*3 Sekunden/)
  await expect(page.locator('.popover:not([hidden]) .status-panel')).not.toContainText('Keine Störung gemeldet.')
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
  await expect(card(page, 'grid').locator('article.card.grid')).toHaveAttribute('data-state', 'info')
  // the button opens the status panel at its group «Stromnetz»
  await commands.click()
  await expect(page.locator('header.top button.status')).toHaveAttribute('aria-expanded', 'true')
  const grid = page.locator('.popover:not([hidden]) .status-panel section').nth(3).locator('p.dot')
  await expect(grid.first()).toHaveText(`EVU-Sperre Status: Aktiviert · ${plain}`)
  await expect(grid.first()).toHaveAttribute('data-state', 'info')
  await page.keyboard.press('Escape')
  // a Smart Grid signal that asks something of the heat pump has a button of its own
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 2 })
  await expect(commands).toHaveText([/^EVU-Sperre bereits gemeldet: \d/, 'Smart Grid Status: Betriebsart «Push»'], { timeout: 30_000 })
  // «Normalbetrieb» asks nothing: no button
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
  await expect(commands).toHaveCount(1, { timeout: 30_000 })
  // the lock ends: no button is left
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: false })
  await expect(commands).toHaveCount(0, { timeout: 30_000 })
})

test('F27 a lock signal whose start the recorder saw names that time on its button', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // earlier cases left locks of their own in the shared recorder: only a reading of this lock counts
  const before = Math.floor(Date.now() / 1000)
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  // the recorder stores the change; the status reads the history when it first sees the lock
  const now = Math.floor(Date.now() / 1000)
  await expect.poll(async () => {
    const answer = await (await page.request.get(`${base('postgres')}/api/history?series=controller/2053&from=${now - 86400}&to=${now + 3600}`)).json()
    return (answer.series?.['controller/2053'] ?? []).some((p: { t: number, v: number | null }) => p.v === 1 && p.t >= before)
  }, { timeout: 60_000 }).toBe(true)
  await page.reload()
  const command = page.locator('header.top .status-area button.command')
  await expect(command).toHaveText(/^EVU-Sperre aufgezeichnet: \d{2}:\d{2}$/, { timeout: 30_000 })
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
  await expect(panel.getByRole('link', { name: 'Alle Einstellungen', exact: true })).toHaveAttribute('href', '/settings?all')
  await expect(panel.locator('button.logout')).toHaveText('Abmelden')
  await closeAccountMenu(page)
  // the level: the user name names it beside «Standard», and the navigation follows
  await chooseLevel(page, 'expert')
  await expect(button).toHaveText('installer · Profi')
  expect(await topLevel(page)).toContain('Einstellungen')
  await chooseLevel(page, 'beginner')
  await expect(button).toHaveText('installer · Einsteiger')
  // the language: the page and the menu follow, the level keeps its choice
  await chooseLanguage(page, 'fr')
  await expect(page.getByRole('heading', { level: 1, name: 'Aperçu' })).toBeVisible()
  await expect(button).toHaveText('installer · Débutant')
  const french = await accountMenu(page)
  await expect(french.locator('fieldset.levels label')).toHaveText(['Débutant', 'Standard', 'Expert'])
  await expect(french.locator('input[name="level-menu"][value="beginner"]')).toBeChecked()
  await closeAccountMenu(page)
  await chooseLanguage(page, 'de')
  await chooseLevel(page, 'standard')
  await expect(button).toHaveText('installer')
  // «Alle Einstellungen» leads to every setting at every level and closes the menu
  await (await accountMenu(page)).getByRole('link', { name: 'Alle Einstellungen', exact: true }).click()
  await expect(page).toHaveURL(/\/settings\?all$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  await expect(button).toHaveAttribute('aria-expanded', 'false')
})

// F28 configurable overview

test('F28 the overview shows the rows and cards of the level Standard in their default order and size', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  expect(await boardRows(page)).toEqual(STANDARD)
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  await expect(page.locator('.page-head button.customize')).toHaveText('Übersicht anpassen')
  await expect(page.locator('.page-head button.customize')).toHaveAttribute('aria-pressed', 'false')
  await expect(page.locator('.edit-bar')).toHaveCount(0)
  await expect(page.locator('.slot[data-new]')).toHaveCount(0)
  // the cards of current values: the outdoor temperature names its period, hot water its setpoint, the heat pump and the circuit their rows
  await expect(card(page, 'outdoor').locator('article.card.figure h3')).toHaveText('Aussentemperatur IST')
  await expect(card(page, 'hot_water').locator('article.card.figure h3')).toHaveText('Warmwasser')
  await expect(card(page, 'hot_water').locator('p.context')).toHaveText(/^Warmwassertemperatur IST B40 · Vorgabe der Wärmepumpe /)
  await expect(card(page, 'cost').locator('article.card.figure h3')).toHaveText('Energiekosten')
  await expect(card(page, 'circuit:1/1').locator('p.actions a')).toHaveText('Raumtemperatur anpassen')
  await expect(card(page, 'grid').locator('dt')).toHaveText(['EVU-Sperre Status', 'Smart Grid Status'])
})

test('F28 a card is moved, hidden, shown again, sized, added and an own chart made; the stored arrangement stays after a reload', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await page.locator('.page-head button.customize').click()
  await expect(page.locator('.page-head button.customize')).toHaveAttribute('aria-pressed', 'true')
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'true')
  const bar = page.locator('.edit-bar')
  await expect(bar.locator('p').first()).toHaveText('Die Anordnung gilt bei Anmeldung als «installer» auf jedem Gerät.')
  await expect(bar.locator(':scope > button')).toHaveText(['Standard wiederherstellen', 'Abbrechen', 'Speichern'])
  // the tools of a card: forward, back, hide and the size; the first card of a row has no forward, the last no back
  const tools = (key: string): Locator => card(page, key).locator('div.edit')
  await expect(tools('outdoor').locator('button')).toHaveText(['Eine Position früher', 'Eine Position später', 'Ausblenden'])
  await expect(tools('outdoor').locator('label.size > span')).toHaveText('Grösse')
  await expect(tools('outdoor').locator('select option')).toHaveText(['Klein', 'Mittel', 'Ganze Breite'])
  await expect(tools('outdoor').locator('select')).toHaveValue('s')
  await expect(tools('outdoor').getByRole('button', { name: 'Eine Position früher' })).toBeDisabled()
  await expect(tools('pump:1007/1').getByRole('button', { name: 'Eine Position später' })).toBeDisabled()
  await expect(tools('grid').locator('select')).toHaveValue('m')
  // move: hot water to the front
  await tools('hot_water').getByRole('button', { name: 'Eine Position früher' }).click()
  await expect.poll(async () => (await keysOf(page))[0].cards).toEqual(['hot_water', 'outdoor', 'cost', 'pump:1007/1'])
  // hide, show again, hide: the hidden card leaves its row and stands in «Ausgeblendet»
  await tools('cost').getByRole('button', { name: 'Ausblenden' }).click()
  await expect(card(page, 'cost')).toHaveCount(0)
  const hidden = page.locator('.editor-cards .hidden-cards')
  await expect(hidden.locator('h3')).toHaveText('Ausgeblendet')
  await expect(hidden.locator('li span')).toHaveText(['Energiekosten'])
  await hidden.getByRole('button', { name: 'Einblenden' }).click()
  await expect(card(page, 'cost')).toHaveCount(1)
  await expect(page.locator('.editor-cards .hidden-cards')).toHaveCount(0)
  await tools('cost').getByRole('button', { name: 'Ausblenden' }).click()
  await expect(card(page, 'cost')).toHaveCount(0)
  // size: the card «Stromnetz» over the whole width
  await tools('grid').locator('select').selectOption({ label: 'Ganze Breite' })
  await expect(card(page, 'grid')).toHaveAttribute('data-size', 'l')
  // add a value card: the return temperature of circuit 50; the list names the part of each value
  const add = page.locator('.editor-cards .add-cards')
  await expect(add.locator('h3')).toHaveText('Karte hinzufügen')
  const returnCard = add.locator('li').filter({ hasText: 'Rücklauftemperatur IST' }).filter({ hasText: 'Heiz-/Kühlkreis 50 · Wert' })
  await expect(returnCard).toHaveCount(1)
  // a part not in use is no choice at the level «Standard»
  await expect(add.locator('li small').filter({ hasText: /^Heiz-\/Kühlkreis 70 · Wert$/ })).toHaveCount(0)
  await returnCard.getByRole('button', { name: 'Hinzufügen' }).click()
  await expect(card(page, 'value:1/1/1002')).toHaveCount(1)
  await expect(card(page, 'value:1/1/1002').locator('article.card.figure h3')).toHaveText('Rücklauftemperatur IST')
  // an own chart: two flow temperatures; a value of another unit cannot join them, and the chart appears once stored
  const custom = page.locator('.editor-cards .custom-chart')
  const originalSize = page.viewportSize()!
  await page.setViewportSize({ width: 568, height: 320 })
  const panels = await page.locator('.editor-cards > .card').evaluateAll(cards => cards.map(card => ({ top: card.getBoundingClientRect().top, bottom: card.getBoundingClientRect().bottom })))
  expect(panels.length).toBeGreaterThanOrEqual(2)
  for (let i = 1; i < panels.length; i++) expect(panels[i].top).toBeGreaterThanOrEqual(panels[i - 1].bottom)
  await page.setViewportSize(originalSize)
  await expect(custom.locator('h3')).toHaveText('Eigene Grafik')
  await expect(custom.locator('p.context')).toHaveText('Wähle bis zu 4 aufgezeichnete Datenreihen mit derselben Einheit.')
  const option = (name: string, part: string): Locator => custom.locator('label').filter({ hasText: name }).filter({ hasText: `${part} ·` }).locator('input[type="checkbox"]')
  const addChart = custom.getByRole('button', { name: 'Grafik hinzufügen' })
  await expect(addChart).toBeDisabled()
  await option('Vorlauftemperatur IST', 'Heiz-/Kühlkreis 50').check()
  const search = custom.getByRole('searchbox', { name: 'Datenreihen suchen' })
  await search.fill('kreis 60')
  await expect(option('Vorlauftemperatur IST', 'Heiz-/Kühlkreis 50')).toBeHidden()
  await expect(option('Vorlauftemperatur IST', 'Heiz-/Kühlkreis 60')).toBeVisible()
  await option('Vorlauftemperatur IST', 'Heiz-/Kühlkreis 60').check()
  await search.fill('keine-solche-datenreihe')
  await expect(custom.getByRole('status')).toContainText('Keine passende Datenreihe')
  await search.fill('')
  await expect(option('Vorlauftemperatur IST', 'Heiz-/Kühlkreis 50')).toBeChecked()
  await expect(custom.getByRole('status')).toContainText('2 von 4')
  await expect(option('Elektrische Leistung Wärmepumpe', 'Wärmepumpe 1 (Panasonic Aquarea)'), 'a value in kW beside values in °C').toBeDisabled()
  await expect(addChart).toBeEnabled()
  await addChart.click()
  await expect(card(page, 'custom:1')).toHaveCount(1)
  await expect(card(page, 'custom:1')).toContainText('Erscheint nach dem Speichern.')
  await expect(page.locator('h2#row-custom')).toHaveText('Eigene Grafiken')
  // save: the service stores the arrangement
  const saved = page.waitForResponse((r) => new URL(r.url()).pathname === '/api/view' && r.request().method() === 'POST')
  await bar.getByRole('button', { name: 'Speichern' }).click()
  expect((await saved).status()).toBe(200)
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  await expect(page.locator('.edit-bar')).toHaveCount(0)
  const stored = await storedView(page, 'postgres')
  expect(stored.stored).toBe(true)
  expect(stored.layout?.order?.now).toEqual(['hot_water', 'outdoor', 'cost', 'pump:1007/1'])
  expect(stored.layout?.hidden).toEqual(['cost'])
  expect(stored.layout?.size).toEqual({ grid: 'full' })
  expect(stored.layout?.added).toEqual(['value:1/1/1002', 'custom:1'])
  expect(stored.layout?.custom).toEqual({ 'custom:1': ['1/1/1001', '1/2/1001'] })
  // the reload reads the stored arrangement: order, hidden card, size, added value and the own chart with its two lines
  await page.reload()
  await boardDrawn(page, STANDARD.length + 1)
  const rows = await boardRows(page)
  expect(rows[0].cards).toEqual(['hot_water', 'outdoor', 'pump:1007/1', 'value:1/1/1002'])
  expect(rows.find((r) => r.row === 'rooms')?.sizes).toEqual(['m', 'm', 'l'])
  expect(rows.at(-1)).toEqual({ title: 'Eigene Grafiken', row: 'custom', cards: ['custom:1'], sizes: ['m'] })
  const own = card(page, 'custom:1').locator('figure.line-chart')
  await expect(own.locator('h3')).toHaveText('Heiz-/Kühlkreis 50 · Vorlauftemperatur IST, Heiz-/Kühlkreis 60 · Vorlauftemperatur IST')
  await expect(own.locator('label.series-row')).toHaveCount(2)
  await expect(own.locator('path.series[data-series="1/1/1001"]')).toHaveCount(1, { timeout: 60_000 })
  await expect(own.locator('path.series[data-series="1/2/1001"]')).toHaveCount(1)
  await expect(page.locator('.slot[data-new]')).toHaveCount(0)
})

test('F28 «Abbrechen» drops the draft and the stored arrangement stays', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  await page.locator('.page-head button.customize').click()
  await card(page, 'outdoor').locator('div.edit').getByRole('button', { name: 'Ausblenden' }).click()
  await card(page, 'grid').locator('div.edit select').selectOption('l')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await page.locator('.edit-bar').getByRole('button', { name: 'Abbrechen', exact: true }).click()
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  expect(await boardRows(page)).toEqual(STANDARD)
  // a new edit starts from the stored arrangement, without the dropped draft
  await page.locator('.page-head button.customize').click()
  await expect(page.locator('.editor-cards .hidden-cards')).toHaveCount(0)
  await expect(card(page, 'grid').locator('div.edit select')).toHaveValue('m')
  // the browser keeps the visits of the overview, and no change of the arrangement
  const kept = await browserView(page)
  expect([kept?.layout?.hidden ?? [], kept?.layout?.size ?? {}], 'no change is stored').toEqual([[], {}])
})

test('F28 a failed save keeps the draft open with the reason, and the next save stores it', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  // the service answers the next stores with an error, as a database that fails
  await page.route('**/api/view', async (route) => {
    if (route.request().method() === 'POST') await route.fulfill({ status: 500, contentType: 'application/json', body: JSON.stringify({ code: 'internal', message: 'the database does not answer', params: {} }) })
    else await route.continue()
  })
  await page.locator('.page-head button.customize').click()
  await card(page, 'outdoor').locator('div.edit').getByRole('button', { name: 'Ausblenden' }).click()
  const bar = page.locator('.edit-bar')
  await bar.getByRole('button', { name: 'Speichern' }).click()
  const failure = bar.locator('.message.error[role="alert"]')
  await expect(failure).toHaveText(/^Speichern fehlgeschlagen\. Deine Änderungen bleiben im Editor erhalten\. Grund: .+$/)
  // the draft stays: still editing, the card still hidden, Save usable again
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'true')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await expect(page.locator('.editor-cards .hidden-cards li span')).toHaveText(['Aussentemperatur IST'])
  await expect(bar.getByRole('button', { name: 'Speichern' })).toBeEnabled()
  expect((await storedView(page, 'postgres')).layout?.hidden ?? [], 'nothing is stored').toEqual([])
  // the service answers again: the same draft is stored
  await page.unroute('**/api/view')
  await bar.getByRole('button', { name: 'Speichern' }).click()
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  await expect(failure).toHaveCount(0)
  await expect(card(page, 'outdoor')).toHaveCount(0)
  expect((await storedView(page, 'postgres')).layout?.hidden).toEqual(['outdoor'])
})

test('F28 «Standard wiederherstellen» asks in place, and the settings count the own changes, open the arrangement and reset it', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  await page.locator('.page-head button.customize').click()
  await card(page, 'outdoor').locator('div.edit').getByRole('button', { name: 'Ausblenden' }).click()
  await page.locator('.edit-bar').getByRole('button', { name: 'Speichern' }).click()
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  // the reset of the edit bar asks in place; «Abbrechen» of the question keeps the draft
  await page.locator('.page-head button.customize').click()
  const bar = page.locator('.edit-bar')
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
  // replaced in the draft only: «Abbrechen» of the bar keeps the stored arrangement
  await bar.getByRole('button', { name: 'Abbrechen', exact: true }).click()
  await expect(card(page, 'outdoor')).toHaveCount(0)
  // the settings: the group «Übersicht» counts the own change, opens the arrangement, and resets it with the Save of the page
  await page.goto(`${base('live')}/settings`)
  const group = page.locator('.view-settings section').filter({ has: page.getByRole('heading', { level: 2, name: 'Übersicht' }) })
  await expect(group.locator('p').first()).toHaveText('Eigene Anpassungen: 1')
  await expect(page.locator('.view-settings section').filter({ has: page.getByRole('heading', { level: 2, name: 'Darstellung' }) }).locator('p')).toHaveText('Diese Darstellung gilt nur in diesem Browser.')
  const open = group.getByRole('link', { name: 'Übersicht anpassen' })
  await expect(open).toHaveAttribute('href', /\/#customize$/)
  await open.click()
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'true')
  await expect(page.locator('.editor-cards .hidden-cards li span')).toHaveText(['Aussentemperatur IST'])
  await page.locator('.edit-bar').getByRole('button', { name: 'Abbrechen', exact: true }).click()
  await page.goto(`${base('live')}/settings`)
  await group.getByRole('button', { name: 'Standard wiederherstellen' }).click()
  await expect(group.locator('[data-view="reset_pending"]')).toHaveText('Beim Speichern gilt die Standardanordnung für «Standard».')
  await expect(group.locator('p').first()).toHaveText('Eigene Anpassungen: 1')
  // Abbrechen drops the reset; the second reset is saved
  await settingsActions(page).getByRole('button', { name: 'Abbrechen' }).click()
  await expect(group.locator('[data-view="reset_pending"]')).toHaveCount(0)
  await expect(group.getByRole('button', { name: 'Standard wiederherstellen' })).toBeEnabled()
  await group.getByRole('button', { name: 'Standard wiederherstellen' }).click()
  await saveSettings(page)
  await expect(group.locator('p').first()).toHaveText('Eigene Anpassungen: 0')
  await expect(group.locator('[data-view="reset_pending"]')).toHaveCount(0)
  await page.goto(base('live'))
  await boardDrawn(page, STANDARD.length)
  expect(await boardRows(page)).toEqual(STANDARD)
})

test('F28 without a database the arrangement holds in this browser, and the page says so', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  let stores = 0
  page.on('request', (request) => { if (new URL(request.url()).pathname === '/api/view' && request.method() === 'POST') stores++ })
  await page.locator('.page-head button.customize').click()
  await expect(page.locator('.edit-bar p').first()).toHaveText('Diese Anordnung gilt nur in diesem Browser.')
  await card(page, 'grid').locator('div.edit select').selectOption('l')
  await page.locator('.edit-bar').getByRole('button', { name: 'Speichern' }).click()
  await expect(page.locator('section.board')).toHaveAttribute('data-editing', 'false')
  expect(stores, 'nothing is sent to the service').toBe(0)
  expect((await browserView(page))?.layout?.size).toEqual({ grid: 'full' })
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(card(page, 'grid')).toHaveAttribute('data-size', 'l')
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

test('F29 the navigation and the default cards of each level, and the end line of «Einsteiger»', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const standardPages = ['Übersicht', 'Raumtemperatur', 'Anlagenteile', 'Energiekosten', 'Änderungen', 'Fehler', 'System']
  expect(await topLevel(page)).toEqual(standardPages)
  await expect(page.locator('p.level-more')).toHaveCount(0)
  await chooseLevel(page, 'beginner')
  expect(await topLevel(page)).toEqual(['Übersicht', 'Raumtemperatur', 'Energiekosten'])
  await expect(navigation(page).locator('li.group')).toHaveCount(0)
  await boardDrawn(page, BEGINNER.length)
  expect(await keysOf(page)).toEqual(BEGINNER)
  // the action of a circuit card is a button at this level
  await expect(card(page, 'circuit:1/1').locator('p.actions a.button')).toHaveText('Raumtemperatur anpassen')
  const more = page.locator('p.level-more')
  await expect(more).toContainText('Weitere Werte und Grafiken zeigt die Stufe Standard.')
  await expect(more.getByRole('button')).toHaveText('Zu Standard wechseln')
  await more.getByRole('button', { name: 'Zu Standard wechseln' }).click()
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  expect(await topLevel(page)).toEqual(standardPages)
  await boardDrawn(page, STANDARD.length)
  expect(await boardRows(page)).toEqual(STANDARD)
  await expect(page.locator('p.level-more')).toHaveCount(0)
  await expect(card(page, 'circuit:1/1').locator('p.actions a.button')).toHaveCount(0)
  // «Profi»: the page of the settings, the full overview, the lists «Datenreihen» open
  await chooseLevel(page, 'expert')
  expect(await topLevel(page)).toEqual([...standardPages, 'Einstellungen'])
  await boardDrawn(page, STANDARD.length)
  expect(await keysOf(page)).toEqual(STANDARD.map(({ title, row, cards }) => ({ title, row, cards })))
  await expect(lineChart(page, 'Aussen und Wärmepumpe').locator('details.series')).toHaveJSProperty('open', true)
  // a value card of a part not in use is a choice at «Profi» only
  await page.locator('.page-head button.customize').click()
  await expect(page.locator('.editor-cards .add-cards li small').filter({ hasText: /^Heiz-\/Kühlkreis 70 · Wert$/ }).first()).toBeAttached()
})

test('F29 the first five visits of a user who chose no level offer the other two levels', async ({ page }) => {
  await loggedIn(page, 'live')
  const hint = page.locator('p.level-hint')
  for (let visit = 1; visit <= 5; visit++) {
    if (visit > 1) await page.reload()
    await overviewReady(page)
    await expect(hint, `visit ${visit}`).toContainText('Darstellung: Standard.')
    await expect(hint.getByRole('button')).toHaveText(['Weniger zeigen: Einsteiger', 'Mehr zeigen: Profi'])
  }
  // the sixth visit: no line
  await page.reload()
  await overviewReady(page)
  await expect(hint).toHaveCount(0)
})

test('F29 a choice in the line of the first visits chooses the level, and the line leaves', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  const hint = page.locator('p.level-hint')
  await hint.getByRole('button', { name: 'Mehr zeigen: Profi' }).click()
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
  await expect(hint).toHaveCount(0)
  await page.reload()
  await overviewReady(page)
  await expect(hint).toHaveCount(0)
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
})

test('F29 a setting above the level names the level that changes it on «Bearbeiten», and that level opens its editor; «Profi» adds the address and the raw value', async ({ page }) => {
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
          expect(row.address, `${where}: the address of the datapoint`).toBe(entryOf(unit, row.id).path)
          expect(row.raw, `${where}: the raw value`).toMatch(/^Rohwert: \S/)
        } else {
          expect([row.address, row.raw], `${where}: no address and no raw value`).toEqual([null, null])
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
  await expect(row.locator('th .address')).toHaveText(entryOf('1/1', 5222).path)
  await expect(row.locator('.raw')).toHaveText(/^Rohwert: .*45/)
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
    expect(await topLevel(second)).toEqual(['Übersicht', 'Raumtemperatur', 'Energiekosten'])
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
  await expect(popover.locator('.help-facts li')).toHaveText([change, `Datenpunkt 5201, Seite ${entry.page} des Herstellerdokuments, Datentyp ${entry.type}`])
})

test('F29 F33 the settings page shows only language and level at «Einsteiger», and the level and language chosen there apply with its Save', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'beginner')
  await page.goto(`${base('live')}/settings`)
  const headings = page.locator('section.operating-page h2')
  await expect(headings).toHaveText(['Sprache', 'Darstellung'])
  await expect(page.locator('.operating-field[data-setting]')).toHaveCount(0)
  const levels = page.locator('.view-settings fieldset.levels')
  await expect(levels.locator('label .choice-name')).toHaveText(['Einsteiger', 'Standard', 'Profi'])
  await expect(levels.locator('label .choice-text')).toHaveText([german['ui.level.beginner_text'], german['ui.level.standard_text'], german['ui.level.expert_text']])
  await expect(page.locator('input[name="level-settings"][value="beginner"]')).toBeChecked()
  // the heading «Darstellung» labels the choices of the level; no legend repeats it
  await expect(levels).toHaveAttribute('aria-labelledby', 'view-level')
  await expect(levels.locator('legend')).toHaveCount(0)
  // the heading «Sprache» labels the select; no second «Sprache» stands beside it
  const languageSelect = page.locator('.view-settings select[name="language-settings"]')
  await expect(languageSelect.locator('option')).toHaveText(['Deutsch', 'Français', 'Italiano', 'English'])
  await expect(languageSelect).toHaveAttribute('aria-labelledby', 'view-language')
  await expect(page.locator('.view-settings').getByRole('combobox', { name: 'Sprache', exact: true })).toHaveAttribute('name', 'language-settings')
  await expect(page.locator('.view-settings .language-choice > label')).toHaveCount(0)
  await page.locator('input[name="level-settings"][value="standard"]').check()
  // a choice is a change of the draft: the level in effect stays until Save
  await expect(page.locator('.view-settings h2')).toHaveText(['Sprache', 'Darstellung'])
  await saveSettings(page)
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  await expect(headings.first()).toHaveText('Sprache')
  await expect(page.locator('.view-settings h2')).toHaveText(['Sprache', 'Darstellung', 'Übersicht'])
  // the whole page at «Standard»; without a database it explains why the settings dialog is off
  await expect(page.locator('p[data-operating="off"][data-reason="no_database"]')).toBeVisible()
  await expect(page.locator('#energy').getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  expect(await topLevel(page)).toContain('Anlagenteile')
  // the language chosen on the page applies to the page and to the menu once saved; Cancel drops a choice
  await languageSelect.selectOption('fr')
  await settingsActions(page).getByRole('button', { name: 'Abbrechen' }).click()
  await expect(languageSelect).toHaveValue('de')
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
  await languageSelect.selectOption('en')
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
  await saveSettings(page)
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await expect(page).toHaveURL(/\/settings/)
  await expect((await accountMenu(page)).locator('select[name="language-menu"]')).toHaveValue('en')
})

test('F20 F33 language and level chosen on «Einstellungen» change nothing before «Speichern», while the account menu applies them at once', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'standard')
  await page.goto(`${base('live')}/settings`)
  const actions = settingsActions(page)
  const languageSelect = page.locator('.view-settings select[name="language-settings"]')
  const level = (value: Level): Locator => page.locator(`input[name="level-settings"][value="${value}"]`)
  await expect(actions).toHaveAttribute('data-state', 'clean')
  // a choice on the page is a draft: the language and the level in effect stay until «Speichern»
  await languageSelect.selectOption('en')
  await level('expert').check()
  await expect(actions).toHaveAttribute('data-state', 'unsaved')
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  let menu = await accountMenu(page)
  await expect(menu.locator('select[name="language-menu"]')).toHaveValue('de')
  await expect(menu.locator('input[name="level-menu"][value="standard"]')).toBeChecked()
  await closeAccountMenu(page)
  await saveSettings(page)
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  menu = await accountMenu(page)
  await expect(menu.locator('select[name="language-menu"]')).toHaveValue('en')
  await expect(menu.locator('input[name="level-menu"][value="expert"]')).toBeChecked()
  // the account menu applies its choices at once, also while «Einstellungen» is open, and the page follows them
  await menu.locator('select[name="language-menu"]').selectOption('de')
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
  await menu.locator('input[name="level-menu"][value="standard"]').check()
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  await closeAccountMenu(page)
  await expect(languageSelect).toHaveValue('de')
  await expect(level('standard')).toBeChecked()
  await expect(actions).not.toHaveAttribute('data-state', 'unsaved')
})

// F30 chart labels and folding

for (const width of [1280, 400]) {
  test(`F30 each line has an endpoint value and a full name below its full-width plot, with no overlapping values, at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'live')
    await boardDrawn(page, STANDARD.length)
    await expect(lineChart(page, 'Aussen und Wärmepumpe').locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
    await expect(page.locator('figure.chart .legend')).toHaveCount(0)
    // one step per measurement: the board draws its charts anew with every round
    const charts = await page.locator('section.board figure.line-chart:has(svg)').evaluateAll((figures) => figures.map((figure) => {
      const svg = figure.querySelector('svg[data-drawing]')!.getBoundingClientRect()
      const plot = figure.querySelector('rect.plot-ground')!.getBoundingClientRect()
      // The leader lines of two equal readings meet at the same measured height.
      // Text boxes must remain separate even when their leaders touch.
      const labels = Array.from(figure.querySelectorAll('g.end-label text')).map((label) => {
        const r = label.getBoundingClientRect()
        return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, text: (label.textContent ?? '').trim() }
      })
      return {
        title: figure.querySelector('h3')?.textContent ?? '?',
        lines: figure.querySelectorAll('svg path.series[data-series]').length,
        dots: figure.querySelectorAll('svg circle.dot.end').length,
        labels,
        svg: { left: svg.left, right: svg.right, top: svg.top, bottom: svg.bottom },
        plotRight: plot.right, plotLeft: plot.left, rem: parseFloat(getComputedStyle(document.documentElement).fontSize),
        names: Array.from(figure.querySelectorAll('svg path.series[data-series]')).map(path => {
          const key = path.getAttribute('data-series')
          const name = figure.querySelector(`.chart-ends li[data-series="${key}"]`)!
          const source = figure.querySelector(`label.series-row[data-series="${key}"]`)!
          return { name: name.querySelector(':scope > span')?.textContent, expected: source.querySelector('.series-name')?.textContent, value: name.querySelector('.series-value')?.textContent, expectedValue: source.querySelector('.series-value')?.textContent }
        })
      }
    }))
    // outdoor, two circuits, hot water, buffers, power and coefficient of performance
    expect(charts.length).toBeGreaterThanOrEqual(7)
    for (const chart of charts) {
      expect(chart.lines, `${chart.title}: drawn lines`).toBeGreaterThan(0)
      expect([chart.dots, chart.labels.length], `${chart.title}: a dot and a label per drawn line`).toEqual([chart.lines, chart.lines])
      expect(chart.svg.right - chart.plotRight, `${chart.title}: the plot uses the width beside its axis`).toBeLessThanOrEqual(chart.rem + 0.5)
      for (const name of chart.names) {
        expect(name.name, `${chart.title}: the full name remains below the plot`).toBe(name.expected)
        expect(name.value, `${chart.title}: its last value remains with its name`).toBe(name.expectedValue)
      }
      for (const label of chart.labels) {
        expect(label.text, `${chart.title}: the last value and unit`).toMatch(/^[−-]?\d/)
        expect(label.left, `${chart.title} «${label.text}» inside the plot`).toBeGreaterThanOrEqual(chart.plotLeft - 0.5)
        expect(label.right, `${chart.title} «${label.text}» inside the drawing`).toBeLessThanOrEqual(chart.svg.right + 0.5)
        expect(label.top, `${chart.title} «${label.text}» inside the drawing`).toBeGreaterThanOrEqual(chart.svg.top - 0.5)
        expect(label.bottom, `${chart.title} «${label.text}» inside the drawing`).toBeLessThanOrEqual(chart.svg.bottom + 0.5)
      }
      for (let i = 0; i < chart.labels.length; i++) {
        for (let j = i + 1; j < chart.labels.length; j++) {
          expect(apart(chart.labels[i], chart.labels[j]), `${chart.title}: «${chart.labels[i].text}» and «${chart.labels[j].text}» overlap`).toBe(true)
        }
      }
    }
  })
}

test('F30 long series names wrap in their controls and five endpoint values fit the full-width plot at 400 px', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  // the recording draws 5222, 5201 and 5202 as lines: each follows the flow with an offset of its own, inside the scale of the chart
  let fixtureServed = false
  await page.route(url => url.pathname === '/api/history', async (route) => {
    const response = await route.fetch()
    const answer = await response.json()
    const params = new URL(route.request().url()).searchParams
    if (params.get('series')?.split(',').includes('1/1/1001')) {
      const from = Number(params.get('from'))
      const flow = [30, 33, 31].map((v, i) => ({ t: from + (i + 1) * 1200, v }))
      for (const [key, offset] of [['1/1/1001', 0], ['1/1/1002', -1], ['1/1/5222', 2], ['1/1/5201', -3], ['1/1/5202', -6]] as const) {
        answer.series[key] = flow.map(p => ({ t: p.t, v: p.v + offset }))
      }
      fixtureServed = true
    }
    await route.fulfill({ response, json: answer })
  })
  await loggedIn(page, 'postgres')
  await boardDrawn(page, STANDARD.length)
  await expect.poll(() => fixtureServed).toBe(true)
  const chart = lineChart(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  for (const id of [5201, 5202]) {
    await inSeries(chart, async (list) => { await list.locator(`label.series-row[data-series="1/1/${id}"] input[role="switch"]`).check({ timeout: 2000 }) })
  }
  await expect(chart.locator('path.series[data-series="1/1/5222"], path.series[data-series="1/1/5201"], path.series[data-series="1/1/5202"]')).toHaveCount(3, { timeout: 60_000 })
  const drawing = await chart.evaluate((figure) => {
    const svg = figure.querySelector('svg[data-drawing]')!
    const box = svg.getBoundingClientRect()
    return {
      height: Number(svg.getAttribute('viewBox')!.split(' ')[3]),
      names: Array.from(figure.querySelectorAll('label.series-row .series-name')).map(name => {
        const box = name.getBoundingClientRect()
        const row = name.closest('label')!.getBoundingClientRect()
        return { text: name.textContent ?? '', size: parseFloat(getComputedStyle(name).fontSize), height: box.height, inside: box.left >= row.left && box.right <= row.right }
      }),
      svg: { left: box.left, right: box.right, top: box.top, bottom: box.bottom },
      labels: Array.from(figure.querySelectorAll('g.end-label text')).map((label) => {
        const r = label.getBoundingClientRect()
        return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, text: (label.textContent ?? '').trim() }
      })
    }
  })
  expect(drawing.labels.length, 'a label per drawn line').toBeGreaterThanOrEqual(5)
  for (const label of drawing.labels) {
    const what = `«${label.text}»`
    expect(label.right, `${what} inside the drawing`).toBeLessThanOrEqual(drawing.svg.right + 0.5)
    expect(label.top, `${what} inside the drawing`).toBeGreaterThanOrEqual(drawing.svg.top - 0.5)
    expect(label.bottom, `${what} inside the drawing`).toBeLessThanOrEqual(drawing.svg.bottom + 0.5)
  }
  for (let i = 0; i < drawing.labels.length; i++) {
    for (let j = i + 1; j < drawing.labels.length; j++) {
      expect(apart(drawing.labels[i], drawing.labels[j]), `«${drawing.labels[i].text}» and «${drawing.labels[j].text}» overlap`).toBe(true)
    }
  }
  expect(drawing.names.length).toBeGreaterThanOrEqual(5)
  for (const name of drawing.names) expect(name.inside, name.text).toBe(true)
  const design = drawing.names.find(name => name.text.replace(/\u00ad/g, '').includes('Auslegungstemperatur'))
  expect(design, 'the full design-temperature name remains available').toBeDefined()
  expect(design!.height, 'the long full name wraps within its control').toBeGreaterThan(design!.size)
  const controls = chart.locator('details.series')
  await expect(controls).toHaveJSProperty('open', true)
  await controls.locator('summary').click()
  await expect(controls).toHaveJSProperty('open', false)
  const plot = chart.locator('svg[data-drawing]')
  expect(await plot.evaluate(svg => (svg as SVGSVGElement).viewBox.baseVal.height), 'closing the series controls preserves the height of the same plot').toBe(drawing.height)
  await controls.locator('summary').click()
  await expect(controls).toHaveJSProperty('open', true)
  expect(await plot.evaluate(svg => (svg as SVGSVGElement).viewBox.baseVal.height), 'reopening the long series names preserves the drawing height').toBe(drawing.height)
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
async function localClock (page: Page): Promise<(seconds: number) => string> {
  const timeZone = await page.evaluate(() => Intl.DateTimeFormat().resolvedOptions().timeZone)
  const formatter = new Intl.DateTimeFormat('de-CH', { timeZone, hour: '2-digit', minute: '2-digit' })
  return seconds => formatter.format(seconds * 1000)
}

test('F27 a lock that started more than two days ago names the time of its start, found in the averages of seven days and the single readings around it', async ({ page }) => {
  // Three days and two hours ago, so the clock time differs from a live reading today.
  const start = Math.floor((Date.now() / 1000 - 3 * 86400 - 2 * 3600) / 60) * 60
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, start))
  await loggedIn(page, 'postgres')
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  const time = await localClock(page)
  await expect(lockButton(page)).toHaveText(`EVU-Sperre aufgezeichnet: ${time(start)}`, { timeout: 60_000 })
  // the first request spans seven days, the second at most two around the start
  expect(requests[0].to - requests[0].from, 'seven days of averages').toBe(7 * 86400)
  expect(requests[1].to - requests[1].from, 'single readings of at most two days').toBeLessThanOrEqual(2 * 86400)
  expect(requests[1].from <= start && start < requests[1].to, 'around the start').toBe(true)
})

test('F27 a lock that started in the newest quarter hour names its start once the recorder stored it, and is looked up until then', async ({ page }) => {
  // the clock of the page stands five minutes into a quarter hour that has passed, and the lock started a minute before that:
  // the newest average of the history holds values without and with the lock
  const now = Math.floor((Date.now() / 1000 - 600) / 900) * 900 + 300
  await page.clock.setFixedTime(new Date(now * 1000))
  const start = now - 60
  let stored = false
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, stored ? start : null))
  await loggedIn(page, 'postgres')
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  // the first lookup finds no change: the button names the first reading, and the next round looks again
  await expect(lockButton(page)).toHaveText(/^EVU-Sperre bereits gemeldet: /, { timeout: 60_000 })
  await expect.poll(() => requests.length, { timeout: 30_000 }).toBeGreaterThanOrEqual(4)
  stored = true
  const time = await localClock(page)
  await expect(lockButton(page)).toHaveText(`EVU-Sperre aufgezeichnet: ${time(start)}`, { timeout: 60_000 })
  // once found, nothing is looked up any more
  const count = requests.length
  await page.waitForTimeout(10_000)
  expect(requests.length, 'no lookup after the start was found').toBe(count)
})

test('F27 averages alone name no exact start of a lock: the button keeps the first reading and nothing is looked up again', async ({ page }) => {
  const start = Math.floor((Date.now() / 1000 - 3 * 86400) / 60) * 60
  // the service answers averages also for the span of the single readings, as where the raw retention lies before it
  const requests = await mockLockHistory(page, (from, to) => lockHistory(from, to, start, false))
  await loggedIn(page, 'postgres')
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  await expect(lockButton(page)).toHaveText(/^EVU-Sperre bereits gemeldet: /, { timeout: 60_000 })
  await expect.poll(() => requests.length, { timeout: 30_000 }).toBe(2)
  await page.waitForTimeout(10_000)
  expect(requests.length, 'no lookup again without single readings').toBe(2)
  await expect(lockButton(page)).not.toHaveText(/aufgezeichnet/)
})

test('F27 a lock recorded only in the running quarter hour, whose average lies after now, names no time from that average', async ({ page }) => {
  const begin = Math.floor(Date.now() / 1000)
  // the running bucket alone, every value with the lock, its middle five minutes after now; no span has single readings
  const middle = begin + 300
  const requests = await mockLockHistory(page, () => ({ active: true, resolution: 'aggregate', series: { 'controller/2053': [{ t: middle, v: 1, min: 1, max: 1 }] } }))
  await loggedIn(page, 'postgres')
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  const button = lockButton(page)
  await expect(button).toHaveText(/^EVU-Sperre bereits gemeldet: \d{2}\.\d{2}\.\d{4},\s\d{2}:\d{2}$/, { timeout: 60_000 })
  await expect.poll(() => requests.length, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  // the time is that of a reading of this page, between the start of the case and now: never the middle of the average
  const end = Math.floor(Date.now() / 1000)
  const minutes = new Set<string>()
  const time = await localClock(page)
  for (let t = begin - 60; t <= end + 60; t += 30) minutes.add(time(t))
  const shown = ((await button.textContent()) ?? '').trim().slice(-5)
  expect(minutes.has(shown), `«${shown}» is a time between the start of the case and now`).toBe(true)
  if (!minutes.has(time(middle))) expect(shown, 'not the middle of the average').not.toBe(time(middle))
})

test('F30 an unchanged limit far outside the measured values is named below the drawing until «Alle Grenzen zeigen» draws it as a reference line', async ({ page }) => {
  const start = Date.now()
  await page.clock.setFixedTime(new Date(start))
  await fake('values', 'POST', { unit: '1/1', id: 1001, value: 30 })
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const chart = lineChart(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  const flow = chart.locator('label.series-row[data-series="1/1/1001"] .series-value')
  await expect(chart.locator('label.series-row[data-series="1/1/5222"] .series-value')).toHaveText(/45/, { timeout: 60_000 })
  await expect(flow).toHaveText(/^30\.0\s°C$/, { timeout: 30_000 })
  // Four equal intervals cover the entire observed period without a gap over one quarter.
  // Each changed value confirms the real browser poll before advancing the sample clock.
  for (const [i, value] of [31, 30, 31, 30].entries()) {
    await page.clock.setFixedTime(new Date(start + (i + 1) * 60_000))
    await fake('values', 'POST', { unit: '1/1', id: 1001, value })
    await expect(flow).toHaveText(new RegExp(`^${value}\\.0\\s°C$`), { timeout: 30_000 })
  }
  const outside = chart.locator('p.facts[data-facts="outside"]')
  await expect(outside).toHaveText(/^Oberhalb der Skala: .+Alle Grenzen zeigen$/, { timeout: 30_000 })
  for (const name of ['Vorlauf bei Auslegungstemperatur 45.0', 'Vorlauf Min. normal 55.0', 'Vorlauf Max. 55.0', 'Vorlauf Min. reduziert 52.5']) await expect(outside).toContainText(new RegExp(`${name}\\s°C`))
  await expect(chart.locator('line.series.ref[data-series^="1/1/52"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series^="1/1/52"]')).toHaveCount(0)
  await outside.getByRole('button', { name: 'Alle Grenzen zeigen' }).click()
  await expect(chart.locator('p.facts[data-facts="outside"]')).toHaveCount(0)
  const references = chart.locator('line.series.ref.dashed[data-series^="1/1/52"]')
  await expect(references).toHaveCount(4)
  expect((await references.evaluateAll((lines) => lines.map((l) => l.getAttribute('data-series')))).sort()).toEqual(['1/1/5222', '1/1/5223', '1/1/5224', '1/1/5225'])
  const limits = [
    ['5222', 'Vorlauf bei Auslegungstemperatur', '45.0'], ['5223', 'Vorlauf Min. normal', '55.0'],
    ['5224', 'Vorlauf Max.', '55.0'], ['5225', 'Vorlauf Min. reduziert', '52.5']
  ]
  // Check both supported presentations. Every line stays at its temperature; in a crowded plot
  // the visible legend names it and gives its value. Labels inside the plot must never touch.
  for (const [family, percent, width] of [
    ['', 100, 1280], ['', 100, 400], ['', 100, 390], ['', 100, 320],
    ['DejaVu Sans', 100, 400], ['DejaVu Sans', 200, 768], ['DejaVu Sans', 200, 320]
  ] as const) {
    await page.evaluate(([font, zoom]) => {
      document.body.style.fontFamily = font
      document.documentElement.style.fontSize = `${zoom}%`
    }, [family, percent] as const)
    await page.setViewportSize({ width, height: 900 })
    await expect(async () => {
      const { placed, heights, positions } = await chart.evaluate((figure) => {
        const ground = figure.querySelector('rect.plot-ground')!
        const plot = ground.getBoundingClientRect()
        const geometry = ground.closest('svg')!.querySelectorAll('line.series, path.series, circle.dot')
        const protectedLabels = Array.from(figure.querySelectorAll('text.label')).every(t => {
          const backgrounds = Array.from(t.parentElement!.querySelectorAll(':scope > rect.label-background'))
          return backgrounds.length > 0 && backgrounds.every(background =>
            getComputedStyle(background).fill === getComputedStyle(ground).fill &&
            getComputedStyle(background).stroke === 'none' &&
            Boolean(background.compareDocumentPosition(t) & Node.DOCUMENT_POSITION_FOLLOWING) &&
            Array.from(geometry).every(series => Boolean(series.compareDocumentPosition(background) & Node.DOCUMENT_POSITION_FOLLOWING)))
        })
        const placed = Array.from(figure.querySelectorAll('text.ref-label')).map((t) => {
          const r = t.getBoundingClientRect()
          const lines = Array.from(t.querySelectorAll('tspan')).map((s) => (s.textContent ?? '').trim())
          // a line that ends in a hyphen continues its word on the next line
          const text = lines.reduce((all, line) => all === '' ? line : all.endsWith('-') ? `${all.slice(0, -1)}${line}` : `${all} ${line}`, '')
          const fontSize = parseFloat(getComputedStyle(t).fontSize) * (t as SVGTextElement).getScreenCTM()!.d
          return { text, fontSize, box: { left: r.left, right: r.right, top: r.top, bottom: r.bottom }, inside: r.left >= plot.left - 0.5 && r.right <= plot.right + 0.5 && r.top >= plot.top - 0.5 && r.bottom <= plot.bottom + 0.5 }
        })
        const lines = Array.from(figure.querySelectorAll<SVGLineElement>('line.ref[data-series^="1/1/52"]'))
        const heights = Object.fromEntries(lines.map(line => [line.dataset.series, line.y1.baseVal.value === line.y2.baseVal.value ? line.y1.baseVal.value : NaN]))
        const referenceLines = figure.querySelectorAll<SVGLineElement>('svg.plot line.ref[data-series]')
        const positions = Object.fromEntries(Array.from(referenceLines, line => [line.dataset.series,
          new DOMPoint(line.x1.baseVal.value, line.y1.baseVal.value).matrixTransform(line.getScreenCTM()!).y]))
        if (!protectedLabels) throw new Error('the chart must paint an opaque plot-colour background behind each label, after all readings')
        return { placed, heights, positions }
      })
      if (width === 1280) expect(placed.length, 'the wide plot names its reference lines').toBeGreaterThanOrEqual(limits.length)
      if (width === 390) expect(placed, 'at phone width the close but different temperatures use their complete legend').toEqual([])
      if (width === 320 && percent === 200) {
        expect(placed, 'the narrow plot at double text size uses its complete legend').toEqual([])
        const gestures = await chart.locator('svg.plot').evaluate(svg => getComputedStyle(svg).touchAction.split(' '))
        expect(gestures, 'touching the plot allows vertical scrolling and page zoom').toEqual(expect.arrayContaining(['pan-y', 'pinch-zoom']))
        const textBounds = await chart.evaluate(figure => {
          const card = figure.getBoundingClientRect()
          const elements = figure.querySelectorAll('.facts, .chart-tools summary, .chart-ends li')
          return Array.from(elements).filter(el => el.getBoundingClientRect().width > 0).flatMap(el => {
            const range = document.createRange()
            range.selectNodeContents(el)
            return Array.from(range.getClientRects()).filter(r => r.width > 0 && (r.left < card.left - 1 || r.right > card.right + 1)).map(() => el.textContent?.trim())
          })
        })
        expect(textBounds, 'chart notes, series controls and legend fit the phone card at double text size').toEqual([])
      }
      expect(heights['1/1/5223']).toBe(heights['1/1/5224'])
      expect(heights['1/1/5223']).toBeLessThan(heights['1/1/5225'])
      expect(heights['1/1/5225']).toBeLessThan(heights['1/1/5222'])
      for (const [id, name, value] of limits) {
        const key = `1/1/${id}`
        const row = chart.locator(`.chart-ends li[data-series="${key}"]:visible, details.series[open] .series-row[data-series="${key}"]:visible`)
        await expect(row).toBeVisible()
        await expect(row.locator('.key .dashed')).toHaveCount(1)
        await expect(row.locator('.series-value')).toHaveText(new RegExp(`^${value.replace('.', '\\.')}\\s°C$`))
        await expect(row).toContainText(await chart.locator(`.series-row[data-series="${key}"] .series-name`).innerText())
        if (placed.length) {
          const match = placed.filter(p => p.text === `${name} ${value}`)
          expect(match.map(p => p.inside), `${width} px: «${name}» inside the plot`).toEqual([true])
          const lineY = positions[key]
          const { box, fontSize } = match[0]
          expect(Math.max(box.top - lineY, lineY - box.bottom), `${width} px: «${name}» beside its own line`).toBeLessThan(2 * fontSize)
          const distance = (height: number) => Math.max(box.top - height, height - box.bottom, 0)
          for (const otherY of new Set(Object.values(positions))) {
            if (otherY !== lineY) expect(distance(otherY), `${width} px: a different reference is closer to «${name}» or crosses it`).toBeGreaterThan(distance(lineY))
          }
        }
      }
      for (let i = 0; i < placed.length; i++) {
        for (let j = i + 1; j < placed.length; j++) {
          expect(apart(placed[i].box, placed[j].box), `${width} px: «${placed[i].text}» and «${placed[j].text}» overlap`).toBe(true)
        }
      }
    }).toPass({ timeout: 30_000 })
  }
  // the choice is kept with the overview
  expect((await browserView(page))?.layout?.references).toEqual(['chart:circuit:1/1'])
})

test('F30 the room setpoints are off until switched on, named below the circuit chart, and the switch survives a reload', async ({ page }) => {
  // Reloading a database-free overview starts another recording. To qualify a value as
  // unchanged, no gap may exceed a quarter of that window. With 11–16 seconds between
  // readings in the Firefox trace, allow 90 seconds per window plus time for the controls.
  const recordingWindow = 90_000
  test.setTimeout(2 * recordingWindow + 30_000)
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const chart = lineChart(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  const room = chart.locator('p.facts[data-facts="other"]')
  // switched on, the setpoint is drawn as F30 draws a series: a line, or, unchanged beside a measured line, a reference line or its
  // name below the drawing; the values of the fake follow the time of day
  const heating = chart.locator('path.series[data-series="1/1/5201"], line.series.ref[data-series="1/1/5201"]')
    .or(chart.locator('p.facts[data-facts="outside"]').filter({ hasText: 'Raumtemperatur SOLL Heizen' }))
  const unchanged = /^Gewünschte Raumtemperatur, unverändert: Raumtemperatur SOLL Heizen 17\.5\s°C · Raumtemperatur SOLL Kühlen 17\.5\s°C$/
  await expect(room).toHaveText(unchanged, { timeout: recordingWindow })
  // off by default: no line, the switch off
  await expect(chart.locator('path.series[data-series="1/1/5201"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series="1/1/5202"]')).toHaveCount(0)
  await expect(chart.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]')).not.toBeChecked()
  // the table keeps every series, the room setpoints switched off included
  const names = await chart.locator('label.series-row .series-name').allTextContents()
  expect(names).toContain('Raumtemperatur SOLL Heizen')
  const table = chart.locator('details.table')
  await table.locator('summary').click()
  const headings = table.getByRole('columnheader')
  await expect(headings).toHaveCount(names.length + 1)
  await expect(headings.first()).toHaveText('Zeit')
  await expect(headings.locator('.name')).toHaveText(names)
  await expect(headings.locator('.abbr-definitions')).toHaveText(['Min. = Minimum', 'Max. = Maximum', 'Min. = Minimum'])
  await table.locator('summary').click()
  await inSeries(chart, async (list) => { await list.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]').check({ timeout: 2000 }) })
  await expect(heating).toHaveCount(1)
  await expect(chart.locator('path.series[data-series="1/1/5202"]')).toHaveCount(0)
  expect((await browserView(page))?.layout?.series_on).toEqual({ 'chart:circuit:1/1': ['1/1/5201'] })
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(chart.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]')).toBeChecked()
  await expect(heating).toHaveCount(1, { timeout: 60_000 })
  await expect(room).toHaveText(unchanged, { timeout: recordingWindow })
})

for (const width of [1280, 320]) {
  test(`F30 arriving readings preserve a native table press at ${width} CSS pixels`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    let hold = false
    let resume!: () => void
    const held = new Promise<void>(resolve => { resume = resolve })
    let received!: () => void
    const reading = new Promise<void>(resolve => { received = resolve })
    await page.route(/\/api\/units\/1\/1\/datapoints\/5201$/, async route => {
      const response = await route.fetch()
      if (hold && (await response.json()).reading.value === 21) { received(); await held }
      await route.fulfill({ response })
    })
    try {
      await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 17.5 })
      await loggedIn(page, 'live')
      await boardDrawn(page, STANDARD.length)
      const chart = lineChart(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
      const room = chart.locator('p.facts[data-facts="other"]')
      await expect(chart.locator('.series-row[data-series="1/1/5201"] .series-value')).toHaveText(/^17\.5\s°C$/)
      if (width === 320) {
        await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
        const series = chart.locator('details.series')
        if (!(await series.evaluate((el: HTMLDetailsElement) => el.open))) await series.locator('summary').click()
        await series.locator('[data-series="1/1/5222"] input').check()
        await series.locator('summary').click()
        const name = chart.locator('.chart-ends li[data-series="1/1/5222"] > span:not(.series-value)')
        await expect(name).toBeVisible()
        await expect.poll(() => name.evaluate(el => {
          const range = document.createRange()
          range.selectNodeContents(el)
          return new Set(Array.from(range.getClientRects(), rect => Math.round(rect.top))).size
        })).toBeGreaterThan(1)
      }
      const table = chart.locator('details.table')
      const summary = table.locator('summary')
      hold = true
      await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 21 })
      await reading
      await summary.scrollIntoViewIfNeeded()
      const initial = (await summary.boundingBox())!
      await page.mouse.move(initial.x + initial.width / 2, initial.y + initial.height / 2)
      await page.mouse.down()
      const scrollBefore = await page.evaluate(() => scrollY)
      await page.mouse.wheel(0, 200)
      await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(scrollBefore)
      await page.mouse.move(2, 2)
      await page.mouse.up()
      await expect(table.getByRole('columnheader')).toHaveCount(0)
      await summary.scrollIntoViewIfNeeded()
      const before = (await summary.boundingBox())!
      const point = { x: before.x + before.width / 2, y: before.y + before.height / 2 }
      expect(await summary.evaluate((el, point) => el.contains(document.elementFromPoint(point.x, point.y)), point)).toBe(true)
      await page.mouse.move(point.x, point.y)
      await page.mouse.down()
      const pressed = (await summary.boundingBox())!
      // The live reader requests one datapoint at a time. The following request starts after
      // applying the changed setpoint; the next paint includes its effects on the page.
      const nextReading = page.waitForRequest(request => request.url().endsWith('/api/units/1/1/datapoints/5202'))
      hold = false
      resume()
      await nextReading
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      const after = (await summary.boundingBox())!
      expect(Math.abs(after.y - pressed.y), `Pressed table control moved from ${pressed.y} to ${after.y}`).toBeLessThan(1)
      expect(await summary.evaluate((el, point) => el.contains(document.elementFromPoint(point.x, point.y)), point)).toBe(true)
      await page.mouse.up()
      await expect(table.getByRole('columnheader')).toHaveCount(9)
      await expect(room).toContainText(/17\.5.*21\.0/)
      await expect(table.getByRole('columnheader')).toHaveCount(9)
      await summary.focus()
      await summary.press('Space')
      await expect(table.getByRole('columnheader')).toHaveCount(0)
      await expect(summary).toBeFocused()
      await summary.press('Enter')
      await expect(table.getByRole('columnheader')).toHaveCount(9)
      const opened = (await summary.boundingBox())!
      await page.mouse.move(opened.x + opened.width / 2, opened.y + opened.height / 2)
      await page.mouse.down()
      await page.mouse.move(opened.x + opened.width / 2, opened.y - 4)
      await page.mouse.up()
      await expect(table.getByRole('columnheader')).toHaveCount(9)
    } finally {
      hold = false
      resume()
      await page.mouse.up()
    }
  })
}

test('F30 a heating setpoint changed at the panel is shown with its previous value, new value and time', async ({ page }) => {
  await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 17.5 })
  await loggedIn(page, 'live')
  const chart = lineChart(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  const setpoint = chart.locator('label.series-row[data-series="1/1/5201"]')
  await expect(setpoint.locator('.series-value')).toHaveText(/^17\.5\s°C$/, { timeout: 60_000 })
  await inSeries(chart, async list => { await list.locator('label.series-row[data-series="1/1/5201"] input[role="switch"]').check({ timeout: 2000 }) })
  await fake('panel', 'POST', { unit: '1/1', id: 5201, value: 21 })
  await expect(setpoint.locator('.series-value')).toHaveText(/^21\.0\s°C$/, { timeout: 30_000 })
  await expect(chart.locator('p.facts[data-facts="other"]').filter({ hasText: /^Gewünschte Raumtemperatur: / })).toHaveText(/^Gewünschte Raumtemperatur: Raumtemperatur SOLL Heizen von 17\.5\s°C auf 21\.0\s°C geändert, \d{2}\.\d{2}\.\d{4},?\s+\d{2}:\d{2}$/, { timeout: 30_000 })
})

test('F30 «Datenreihen» lists every series with its name and last value; a switch removes a series, the table keeps it, and the switch survives a reload', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page, STANDARD.length)
  const chart = lineChart(page, 'Aussen und Wärmepumpe')
  await expect(chart.locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
  await expect(chart.locator('details.series > summary .series-title')).toHaveText('Datenreihen')
  await expect(chart.locator('details.series > summary .series-count')).toHaveText('3/3')
  const rows = chart.locator('label.series-row')
  expect(await rows.evaluateAll((labels) => labels.map((l) => l.getAttribute('data-series')))).toEqual(['controller/1115', '1007/1/1008', '1007/1/1009'])
  await expect(rows.locator('.series-name').first()).toHaveText('Aussentemperatur IST')
  for (const value of await rows.locator('.series-value').allTextContents()) expect(value).toMatch(/^[−-]?\d+\.\d\s°C$/)
  const names = await rows.locator('.series-name').allTextContents()
  await expect(chart.locator('details.table thead th')).toHaveText(['Zeit', ...names])
  for (const input of await rows.locator('input[role="switch"]').all()) await expect(input).toBeChecked()
  await expect(chart.locator('g.end-label')).toHaveCount(3)
  // off: the line, its dot and its label leave the drawing; the table keeps the series
  await inSeries(chart, async (list) => { await list.locator('label.series-row[data-series="1007/1/1008"] input[role="switch"]').uncheck({ timeout: 2000 }) })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  await expect(chart.locator('path.series[data-series]')).toHaveCount(2)
  await expect(chart.locator('g.end-label')).toHaveCount(2)
  await expect(chart.locator('details.table thead th')).toHaveText(['Zeit', ...names])
  expect((await browserView(page))?.layout?.series_off).toEqual({ 'chart:outdoor': ['1007/1/1008'] })
  await page.reload()
  await boardDrawn(page, STANDARD.length)
  await expect(chart.locator('path.series[data-series]').first()).toBeAttached({ timeout: 60_000 })
  await expect(chart.locator('label.series-row[data-series="1007/1/1008"] input[role="switch"]')).not.toBeChecked()
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  // on again
  await inSeries(chart, async (list) => { await list.locator('label.series-row[data-series="1007/1/1008"] input[role="switch"]').check({ timeout: 2000 }) })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1)
  expect((await browserView(page))?.layout?.series_off ?? {}).toEqual({})
})

// F32 full width

/** The pages of the geometry check, each with the state that says it is drawn, and its main section. */
const WIDE_PAGES: Array<{ path: string, section: string, ready: (page: Page) => Promise<void> }> = [
  { path: '/', section: 'section.overview', ready: async (page) => { await boardDrawn(page, STANDARD.length) } },
  { path: '/energy', section: 'section.energy-page', ready: async (page) => { await expect(page.locator('section.energy-method')).toBeVisible({ timeout: 60_000 }) } },
  { path: '/settings', section: 'section.operating-page', ready: async (page) => { await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible() } },
  { path: '/system', section: 'section.system', ready: async (page) => { await expect(page.locator('[data-field="serialNumber"]')).toBeVisible() } },
  { path: '/unit/1/1', section: 'section.unit', ready: settled }
]

for (const width of [1280, 1920, 400]) {
  test(`F32 the page fills the window beside a gutter of 1rem, and every row of cards fills its width, at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'postgres')
    for (const { path, section, ready } of WIDE_PAGES) {
      await page.goto(`${base('postgres')}${path}`)
      await ready(page)
      // one step per page: the overview draws its charts anew with every round
      const geometry = await page.evaluate((selector) => {
        const viewport = document.documentElement.clientWidth
        const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
        const main = document.querySelector('main')!
        const mainBox = main.getBoundingClientRect()
        const mainStyle = getComputedStyle(main)
        const content = document.querySelector(selector)!.getBoundingClientRect()
        const rows = Array.from(document.querySelectorAll('.board-cards:not(.editor-cards)')).flatMap((row) => {
          const style = getComputedStyle(row)
          const contentWidth = row.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
          const gap = parseFloat(style.columnGap) || 0
          const lines = new Map<number, number[]>()
          for (const slot of Array.from(row.querySelectorAll(':scope > .slot'))) {
            const r = slot.getBoundingClientRect()
            lines.set(Math.round(r.top), [...(lines.get(Math.round(r.top)) ?? []), r.width])
          }
          return [...lines.values()].map((widths) => ({ row: row.getAttribute('data-row'), container: contentWidth, filled: widths.reduce((a, b) => a + b, 0) + gap * (widths.length - 1), cards: widths.length }))
        })
        const charts = Array.from(document.querySelectorAll('.slot figure.chart svg.plot[data-drawing]')).map((svg) => {
          const figure = svg.closest('figure')!
          const style = getComputedStyle(figure)
          return { title: figure.querySelector('h3')?.textContent ?? '?', svg: svg.getBoundingClientRect().width, card: figure.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) }
        })
        return { viewport, rem, main: { left: mainBox.left, right: mainBox.right, padLeft: parseFloat(mainStyle.paddingLeft), padRight: parseFloat(mainStyle.paddingRight) }, content: { left: content.left, right: content.right }, rows, charts }
      }, section)
      const where = `${path} at ${width} px`
      expect(geometry.rem).toBe(16)
      expect(Math.abs(geometry.main.left), `${where}: main starts at the window`).toBeLessThanOrEqual(1)
      expect(Math.abs(geometry.main.right - geometry.viewport), `${where}: main ends at the window`).toBeLessThanOrEqual(1)
      expect([geometry.main.padLeft, geometry.main.padRight], `${where}: the gutter of 1rem on each side`).toEqual([geometry.rem, geometry.rem])
      expect(Math.abs(geometry.content.left - geometry.rem), `${where}: ${section} starts at the gutter`).toBeLessThanOrEqual(1)
      expect(Math.abs(geometry.content.right - (geometry.viewport - geometry.rem)), `${where}: ${section} ends at the gutter`).toBeLessThanOrEqual(1)
      if (path === '/') {
        expect(geometry.rows.length, `${where}: lines of cards`).toBeGreaterThanOrEqual(STANDARD.length)
        for (const line of geometry.rows) expect(Math.abs(line.filled - line.container), `${where}: a line of ${line.cards} cards of the row ${line.row} fills its width`).toBeLessThanOrEqual(1)
        expect(geometry.charts.length).toBeGreaterThanOrEqual(10)
        for (const chart of geometry.charts) expect(Math.abs(chart.svg - chart.card), `${where}: ${chart.title} takes the width of its card`).toBeLessThanOrEqual(1)
      }
    }
    // the text of the method of the energy costs runs in columns beside each other where the width has room for two
    if (width >= 1280) {
      await page.goto(`${base('postgres')}/energy`)
      await expect(page.locator('section.energy-method')).toBeVisible({ timeout: 60_000 })
      // the summary and «Mehr dazu» are the parts of the method below its heading; each stays whole in its column
      const columns = await page.locator('section.energy-method > :not(h2)').evaluateAll((parts) => new Set(parts.map((p) => Math.round(p.getBoundingClientRect().left))).size)
      expect(columns, 'the parts of the method stand in more than one column').toBeGreaterThanOrEqual(2)
    }
  })
}
