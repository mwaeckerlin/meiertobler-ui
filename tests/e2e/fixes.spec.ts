import { test, expect, type Locator, type Page, type Route, type WebSocket } from '@playwright/test'
import { readFileSync } from 'node:fs'
import {
  accountMenu, base, browserView, card, cardMenu, closeAccountMenu, csrf, fake, loggedIn, logout, navigation, openPage, overviewReady, password, reset, resetView, waitForSettingsSave, settled,
  openChartMenu, openChartTable, storeEnergySettings, username, type Level, type Variant
} from './stack'
import { helpBlocks, helpParts } from './help'

test.beforeEach(async () => { await reset() })

// a held answer is dropped with its route; the cases on PostgreSQL put the stored view of the test user back to a new user's
test.afterEach(async ({ page }) => {
  await page.unrouteAll({ behavior: 'ignoreErrors' })
  if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres')
})

const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))

/** The navigation at «Einsteiger». */
const BEGINNER_PAGES = ['Übersicht', 'Temperaturanpassung', 'Energiekosten']

/** The answer of a service whose database fails. */
const FAILED = { status: 500, contentType: 'application/json', body: JSON.stringify({ code: 'internal', message: 'the database does not answer', params: {} }) }

/** The entries of the first level of the navigation: a link, or the button of a group. */
const topLevel = (page: Page): Promise<string[]> => navigation(page).locator(':scope > ul > li').evaluateAll((items) => items.map((li) => (li.querySelector(':scope > a, :scope > button.group-toggle')?.textContent ?? '').trim()))

async function boardDrawn (page: Page): Promise<void> {
  await overviewReady(page)
  await expect(page.locator('.board-cards[data-row="dashboard"]')).toHaveCount(1)
  await expect(card(page, 'hot_water')).toBeVisible()
}

/** The stored view of the signed-in user, as the service answers it. */
async function storedView (page: Page, variant: Variant): Promise<{ stored: boolean, user: string, level: string | null, layout: Record<string, any> | null }> {
  return (await page.request.get(`${base(variant)}/api/view`)).json()
}

/** Stores a view for the signed-in user through the service; `chosen` keeps the overview from counting its visits. */
async function storeView (page: Page, variant: Variant, level: Level, layout: Record<string, unknown> = { chosen: true }): Promise<void> {
  const answer = await page.request.post(`${base(variant)}/api/view`, { headers: { 'x-csrf-token': await csrf(page, base(variant)) }, data: { level, layout } })
  expect(answer.status(), 'the view is stored').toBe(200)
}

const lineChart = (page: Page, title: string): Locator => page.locator('.slot[data-plot]').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

async function inSeries (chart: Locator, act: (list: Locator) => Promise<void>): Promise<void> {
  await openChartMenu(chart)
  await act(chart.locator('.series-list'))
}

const accountButton = (page: Page): Locator => page.locator('header.top .account-button')

/** The line directly below the header that names a failed load or store of the view. */
const viewNote = (page: Page): Locator => page.locator('header.top + p.view-note[role="alert"]')

/**
 * The errors the page throws from now on. A panic of the application ends it with «unreachable»: the page stays as it was drawn and
 * answers nothing more, so a case that reads the page afterwards checks this list as well.
 */
function pageErrors (page: Page): string[] {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  return errors
}

/** Chooses a level in the account menu without waiting for the service to store it. */
async function pickLevel (page: Page, level: Level): Promise<void> {
  const radio = (await accountMenu(page)).locator(`input[name="level-menu"][value="${level}"]`)
  await radio.check()
  await expect(radio).toBeChecked()
  await closeAccountMenu(page)
}

/** Signs in on the login page the browser shows, without loading the page anew. */
async function signIn (page: Page): Promise<void> {
  await page.getByLabel('Benutzername').fill(username())
  await page.getByLabel('Passwort').fill(password())
  await page.getByRole('button', { name: 'Anmelden' }).click()
}

/** Counts the stores of the view the page sends. */
function viewStores (page: Page): () => number {
  let count = 0
  page.on('request', (request) => { if (new URL(request.url()).pathname === '/api/view' && request.method() === 'POST') count++ })
  return () => count
}

/** Holds the next request of `method` to `url` until the case answers it; every other request passes. */
async function holdRequest (page: Page, url: string, method: 'GET' | 'POST'): Promise<{ held: Promise<Route> }> {
  let take: (route: Route) => void = () => {}
  const held = new Promise<Route>((resolve) => { take = resolve })
  let taken = false
  await page.route(url, async (route) => {
    if (!taken && route.request().method() === method) {
      taken = true
      take(route)
      return
    }
    await route.continue()
  })
  return { held }
}

const holdView = (page: Page, method: 'GET' | 'POST') => holdRequest(page, '**/api/view', method)

/** Time for an answer that must change nothing to arrive and be handled by the page. */
const handled = (page: Page): Promise<void> => page.waitForTimeout(2_000)

type Point = { t: number, v: number | null }

/**
 * Answers every history request of the page with series made by `make`, one reading every 5 minutes over the requested period;
 * a series `make` leaves out alternates between 0 and 1.
 */
async function craftHistory (page: Page, make: (key: string, times: number[]) => Point[] | undefined): Promise<void> {
  await page.route((url) => url.pathname.endsWith('/api/history'), async (route) => {
    const url = new URL(route.request().url())
    const from = Number(url.searchParams.get('from'))
    const to = Number(url.searchParams.get('to')) - 1
    const times: number[] = []
    for (let t = from + 150; t <= to; t += 300) times.push(t)
    const series: Record<string, Point[]> = {}
    for (const key of (url.searchParams.get('series') ?? '').split(',').filter((k) => k !== '')) {
      series[key] = make(key, times) ?? times.map((t, i) => ({ t, v: i % 2 }))
    }
    await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ resolution: 'raw', series }) })
  })
}


/** The energy and cost of one consumer in a row of a report (`ConsumerCost` of `crates/catalogue/src/energy.rs`). */
const consumerCost = (chf: number, kwh: number, projectedChf = 0, projectedKwh = 0): Record<string, number> =>
  ({ kwh, energy_chf: chf, fee_chf: 0, chf, untariffed_kwh: 0, high_kwh: kwh, low_kwh: 0, projected_kwh: projectedKwh, projected_chf: projectedChf, projected_untariffed_kwh: 0 })

/** A row of a report (`ReportRow`), empty but for `fields`. */
const reportRow = (fields: Record<string, unknown>): Record<string, unknown> => ({
  label: '',
  start: 0,
  end: 0,
  seconds: 0,
  covered: 0,
  consumers: {},
  fees_unallocated_chf: 0,
  fees_chf: 0,
  kwh: 0,
  chf: 0,
  untariffed_kwh: 0,
  partial: false,
  projected_seconds: 0,
  forecast_seconds: 0,
  projected_kwh: 0,
  projected_chf: 0,
  projected_untariffed_kwh: 0,
  projected_fees_unallocated_chf: 0,
  assumed: false,
  ...fields
})

/** The answer of `/api/energy/report` with a report of these rows (`Report`). */
const reportAnswer = (step: 'hour' | 'day', rows: Array<Record<string, unknown>>, fields: Record<string, unknown> = {}): string => JSON.stringify({
  active: true,
  report: {
    from: '',
    to: '',
    step,
    consumers: ['circuit_1_1'],
    rows,
    total: reportRow({ label: 'total' }),
    heater_hours_without_power: {},
    tariffs: true,
    vat_unchecked: false,
    partial: [],
    assumed_from: null,
    circuits_unknown: false,
    ...fields
  }
})

/** The Swiss calendar days touched by the dashboard's half-open reporting window. */
function reportDays (params: URLSearchParams): string[] {
  if (!params.has('since') || !params.has('until')) throw new Error('A dashboard report needs both since and until')
  const format = new Intl.DateTimeFormat('sv-SE', { timeZone: 'Europe/Zurich', dateStyle: 'short' })
  const from = format.format(Number(params.get('since')) * 1000)
  const to = format.format((Number(params.get('until')) - 1) * 1000)
  const days: string[] = []
  for (let day = Date.parse(`${from}T00:00:00Z`); day <= Date.parse(`${to}T00:00:00Z`); day += 86_400_000) days.push(new Date(day).toISOString().slice(0, 10))
  return days
}

// F27 header and status

const faultyInput = '/api/units/controller/datapoints/1004'
const inputFailure = { status: 503, json: { code: 'device_unreachable', message: 'the SmartGuard does not answer', params: {} } }

test('F27 a failed re-read of a fault input turns the status to «Störmeldungen nicht lesbar» while the other reads answer, until that input answers again', async ({ page }) => {
  let partialRounds = 0
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const readings = JSON.parse(payload).readings
      if (readings?.['controller/1005'] && !readings['controller/1004']) partialRounds++
    })
  })
  await loggedIn(page, 'live')
  await overviewReady(page)
  const status = page.locator('header.top button.status')
  await expect(status.locator('.text')).toHaveText('Keine Störung')
  const input = { unit: 'controller', id: 1004 }
  await fake('status', 'POST', { ...input, status: 503 })
  try {
    await expect(status.locator('.text')).toHaveText('Störmeldungen nicht lesbar', { timeout: 30_000 })
    await expect(status).toHaveAttribute('data-state', 'warning')
    const firstWarning = partialRounds
    for (let round = 1; round <= 3; round++) {
      await expect.poll(() => partialRounds, { timeout: 30_000 }).toBeGreaterThanOrEqual(firstWarning + round)
      await expect(status).toHaveAttribute('data-state', 'warning')
    }
    await status.click()
    const panel = page.locator('.popover:not([hidden]) .status-panel')
    const faults = panel.locator('section').nth(0).locator('p.dot')
    await expect(faults).toHaveText(/^Die Störmeldungen konnten nicht gelesen werden: .+/)
    await expect(faults).toHaveAttribute('data-state', 'warning')
    await expect(panel).not.toContainText('Keine Störung')
    await page.keyboard.press('Escape')
  } finally {
    await fake('status', 'POST', input)
  }
  await expect(status.locator('.text')).toHaveText('Keine Störung', { timeout: 30_000 })
  await expect(status).toHaveAttribute('data-state', 'ok')
})

test('F27 a fresh recorder reading clears a fault input warning', async ({ page }) => {
  let recoveringSince: number | undefined
  let recoveredInput = false
  let releaseReads!: () => void
  const readsReleased = new Promise<void>(resolve => { releaseReads = resolve })
  await page.routeWebSocket('**/api/live', browser => {
    const server = browser.connectToServer()
    server.onMessage(message => {
      if (recoveringSince === undefined) return
      if (typeof message === 'string') {
        const update = JSON.parse(message)
        if (update.at > recoveringSince && update.readings?.['controller/1004']) recoveredInput = true
      }
      browser.send(message)
    })
  })
  await page.route(url => url.pathname === faultyInput, async route => {
    if (recoveringSince === undefined) return route.fulfill(inputFailure)
    await readsReleased
    await route.continue()
  })
  await loggedIn(page, 'postgres')
  const status = page.locator('header.top button.status')
  await expect(status.locator('.text')).toHaveText('Störmeldungen nicht lesbar', { timeout: 60_000 })
  await expect(status).toHaveAttribute('data-state', 'warning')

  try {
    // Keep HTTP reads pending so the recorder alone can confirm recovery.
    recoveringSince = Date.now() / 1000
    await expect.poll(() => recoveredInput, { timeout: 60_000 }).toBe(true)
    await expect(status.locator('.text')).toHaveText('Keine Störung', { timeout: 60_000 })
    await expect(status).toHaveAttribute('data-state', 'ok')
  } finally {
    releaseReads()
    await page.unrouteAll({ behavior: 'wait' })
  }
})

test('F4 F27 a unit row follows newer recorder observations after its direct read failed', async ({ page }) => {
  const unit = '1/1'
  const id = 5072
  const key = `${unit}/${id}`
  let observed: 'available' | 'unavailable' | 'omitted' | undefined
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const frame = JSON.parse(payload)
      if (!frame.readings) return
      if (Object.hasOwn(frame.readings, key)) observed = 'available'
      else if (frame.unavailable?.includes(key)) observed = 'unavailable'
      else observed = 'omitted'
    })
  })
  let releaseReads!: () => void
  const released = new Promise<void>(resolve => { releaseReads = resolve })
  let firstRead = true
  await page.route(url => url.pathname === `/api/units/${unit}/datapoints/${id}`, async route => {
    if (firstRead) {
      firstRead = false
      await route.fulfill(FAILED)
      return
    }
    await released
    await route.continue()
  })
  try {
    await fake('status', 'POST', { unit, id, status: 503 })
    await loggedIn(page, 'postgres')
    await pickLevel(page, 'expert')
    await page.goto(`${base('postgres')}/unit/${unit}`)
    const row = page.locator(`tr[data-datapoint="${id}"]`)
    const reading = row.locator('.reading[data-state="ok"]')
    const diagnostic = row.locator('button[data-reading-diagnostic="error"]')
    await expect(diagnostic).toBeVisible()

    await fake('status', 'POST', { unit, id, status: 416 })
    await expect.poll(() => observed, { timeout: 60_000 }).toBe('unavailable')
    await expect(row).toHaveCount(0, { timeout: 60_000 })
    await fake('status', 'POST', { unit, id })
    await expect.poll(() => observed, { timeout: 60_000 }).toBe('available')
    await expect(reading).toBeVisible({ timeout: 60_000 })
    const displayed = await reading.textContent()

    await fake('status', 'POST', { unit, id, status: 503 })
    await fake('values', 'POST', { unit, id: 1001, value: 48.5 })
    await expect.poll(() => observed, { timeout: 60_000 }).toBe('omitted')
    await expect(page.locator('tr[data-datapoint="1001"] .reading')).toHaveText('48.5 °C', { timeout: 60_000 })
    await expect(reading).toHaveText(displayed ?? '')
    await expect(diagnostic).toHaveCount(0)
  } finally {
    releaseReads()
    await fake('status', 'POST', { unit, id })
  }
})

test('F27 after sign-out and sign-in only the new session receives recorder updates', async ({ page }) => {
  const subscriptions: Array<{ socket: WebSocket, rounds: number }> = []
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    const subscription = { socket, rounds: 0 }
    subscriptions.push(subscription)
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload === 'string' && JSON.parse(payload).readings) subscription.rounds++
    })
  })

  await loggedIn(page, 'postgres')
  await overviewReady(page)
  await expect.poll(() => subscriptions[0]?.rounds, { timeout: 60_000 }).toBeGreaterThan(0)
  expect(subscriptions).toHaveLength(1)

  await logout(page)
  await expect.poll(() => subscriptions[0].socket.isClosed()).toBe(true)
  const previousRounds = subscriptions[0].rounds
  await signIn(page)
  await overviewReady(page)
  await expect.poll(() => subscriptions[1]?.rounds, { timeout: 60_000 }).toBeGreaterThan(1)

  expect(subscriptions).toHaveLength(2)
  expect(subscriptions[0].rounds).toBe(previousRounds)
  expect(subscriptions[1].socket.isClosed()).toBe(false)
})

test('F27 F29 «Mehr dazu» by keyboard puts the focus on the revealed text, Tab stays in the help, and Escape returns the focus to (i)', async ({ page }) => {
  const parts = helpParts(german['help.circuit.5201'])
  expect(parts.length, 'help.circuit.5201 has more than one block').toBeGreaterThan(1)
  await loggedIn(page, 'live')
  await pickLevel(page, 'beginner')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const help = page.locator('tr[data-datapoint="5201"] button.help')
  await help.focus()
  await page.keyboard.press('Enter')
  const popover = page.locator('.popover:not([hidden])')
  await expect(popover).toHaveCount(1)
  await expect(helpBlocks(popover)).toHaveText([parts[0], 'Mehr dazu'])
  await popover.getByRole('button', { name: 'Mehr dazu' }).focus()
  await page.keyboard.press('Enter')
  await expect(helpBlocks(popover)).toHaveText(parts)
  const continued = popover.locator('[data-help-continued]')
  await expect(continued).toHaveCount(1)
  await expect(continued).toBeFocused()
  // the next element of the keyboard order stands in the help
  await page.keyboard.press('Tab')
  await expect.poll(() => page.evaluate(() => document.activeElement?.closest('.popover:not([hidden])') != null)).toBe(true)
  await page.keyboard.press('Escape')
  await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)
  await expect(help).toBeFocused()
})

test('F27 F29 a help opened at the lower edge of the window and expanded with «Mehr dazu» stays inside the window, and Escape closes it', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 420 })
  await loggedIn(page, 'live')
  await pickLevel(page, 'beginner')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const help = page.locator('tr[data-datapoint="5201"] button.help')
  // the page scrolls until the (i) button stands at the lower edge of the window
  await help.evaluate(button => button.closest('main')!.scrollBy(0, button.getBoundingClientRect().bottom - window.innerHeight + 8))
  expect(await help.evaluate((button) => button.getBoundingClientRect().bottom / window.innerHeight), 'the (i) button stands low in the window').toBeGreaterThan(0.8)
  await help.click()
  const popover = page.locator('.popover:not([hidden])')
  await popover.getByRole('button', { name: 'Mehr dazu' }).click()
  await expect(popover.locator('[data-help-continued]')).toHaveCount(1)
  // the expanded help is placed anew: its box lies in the window
  await expect.poll(() => popover.evaluate((p) => {
    const r = p.getBoundingClientRect()
    return r.top >= -0.5 && r.left >= -0.5 && r.bottom <= window.innerHeight + 0.5 && r.right <= document.documentElement.clientWidth + 0.5
  }), { timeout: 10_000 }).toBe(true)
  const close = popover.getByRole('button', { name: 'Schliessen' })
  await expect(close).toBeInViewport()
  await close.click()
  await expect(popover).toHaveCount(0)
  await expect(help).toBeFocused()
  await help.click()
  await popover.getByRole('button', { name: 'Mehr dazu' }).click()
  await expect(popover.locator('[data-help-continued]')).toHaveCount(1)
  await page.keyboard.press('Escape')
  await expect(popover).toHaveCount(0)
  await expect(help).toBeFocused()
})

test('F27 F29 at «Einsteiger» a link of a help text that leads to a setting shows that setting in the window', async ({ page }) => {
  await loggedIn(page, 'live')
  await pickLevel(page, 'beginner')
  await page.goto(`${base('live')}/unit/1/1#dp-5003`)
  await page.locator('tr[data-datapoint="5003"] button.help').click()
  const popover = page.locator('.popover:not([hidden])')
  const link = popover.locator('a[data-datapoint="5004"]')
  await expect(link).toBeVisible()
  await expect(link).toHaveAttribute('href', /\/unit\/1\/1#dp-5004$/)
  await link.click()
  await expect(page).toHaveURL(/\/unit\/1\/1#dp-5004$/)
  const row = page.locator('tr[data-datapoint="5004"]')
  await expect(row).toBeVisible()
  await expect(row).toBeInViewport()
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  await page.goBack()
  await expect(page).toHaveURL(/\/unit\/1\/1#dp-5003$/)
})

// F28 the stored view

test('F28 F29 while the server view is late the page shows the cached level, stores nothing, and applies the server level when it arrives', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'expert')
  await page.reload()
  await expect(accountButton(page)).toHaveText('installer · Profi')
  await storeView(page, 'postgres', 'beginner')
  const stores = viewStores(page)
  const { held } = await holdView(page, 'GET')
  await page.reload()
  const answer = await held
  await expect(page.locator('#startup')).toBeHidden()
  await expect(accountButton(page)).toHaveText('installer · Profi')
  const outdoor = card(page, 'outdoor')
  const add = page.locator('[data-board-action="add"]')
  const rename = outdoor.locator('[data-board-action="rename"]')
  await expect(outdoor).toBeVisible()
  await expect(add).toBeDisabled()
  await expect(rename).toBeDisabled()
  await expect(outdoor.locator('[data-chart-grip]')).toBeDisabled()
  const menu = await cardMenu(outdoor)
  await expect(menu.locator('[data-board-action="configure"]')).toBeDisabled()
  await expect(menu.locator('[data-board-action="remove"]')).toBeDisabled()
  await handled(page)
  await expect(accountButton(page)).toHaveText('installer · Profi')
  expect(stores(), 'nothing is stored before the view is known').toBe(0)
  await answer.continue()
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  await expect(add).toBeEnabled()
  await expect(rename).toBeEnabled()
  expect(await topLevel(page)).toEqual(BEGINNER_PAGES)
  await expect(viewNote(page)).toHaveCount(0)
  expect(stores(), 'the stored view is not written back').toBe(0)
})

test('F28 F29 a failed read of the stored view shows the default view with the reason, stores no change, and «Erneut versuchen» loads it', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'expert')
  let failing = true
  await page.route('**/api/view', async (route) => {
    if (failing && route.request().method() === 'GET') await route.fulfill(FAILED)
    else await route.continue()
  })
  const stores = viewStores(page)
  await page.evaluate(() => {
    const keys = Array.from({ length: localStorage.length }, (_, index) => localStorage.key(index))
    for (const key of keys) if (key?.includes(':read-cache:') && key.endsWith(':/api/view')) localStorage.removeItem(key)
  })
  await page.reload()
  await boardDrawn(page)
  const note = viewNote(page)
  await expect(note).toHaveText(/^Deine gespeicherte Ansicht liess sich nicht laden\. Die Seite zeigt die Standardansicht und speichert keine Änderung\. Grund: .+Erneut versuchen$/)
  // the default: «Standard», whatever is stored
  await expect(accountButton(page)).toHaveText('installer')
  // a series switched off applies on the page and is not stored
  const chart = lineChart(page, 'Aussen und Wärmepumpe')
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1, { timeout: 60_000 })
  await inSeries(chart, async (list) => {
    const control = list.locator('label.series-row[data-series="1007/1/1008"] input[role="switch"]')
    await expect(control).toBeChecked()
    await control.click()
    await expect(control).not.toBeChecked()
  })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  // Changes remain available during this visit while loading the saved view has failed.
  const chartMenu = card(page, 'chart:outdoor').locator('[data-chart-menu]')
  await expect(chartMenu).toHaveAttribute('aria-expanded', 'true')
  const outdoorMenu = await cardMenu(card(page, 'outdoor'))
  await expect(chartMenu).toHaveAttribute('aria-expanded', 'false')
  await outdoorMenu.locator('[data-board-action="remove"]').click()
  await expect(note).toContainText('Deine gespeicherte Ansicht liess sich nicht laden.')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  // a level applies on the page and is not stored
  await pickLevel(page, 'beginner')
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  expect(await topLevel(page)).toEqual(BEGINNER_PAGES)
  await handled(page)
  expect(stores(), 'no change is sent to the service').toBe(0)
  const stored = await storedView(page, 'postgres')
  expect([stored.level, stored.layout?.series_off ?? {}, stored.layout?.hidden ?? []], 'the stored view stays').toEqual(['expert', {}, []])
  // the service answers again: «Erneut versuchen» loads the stored view
  failing = false
  await note.getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect(note).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer · Profi')
})

test('F28 F29 a level the service fails to store stays in effect until sign-out, the line below the header names the reason, and «Erneut versuchen» stores it', async ({ page }) => {
  // the answer of each store, the counted visit after sign-in included, arrives after the page was drawn anew
  const errors = pageErrors(page)
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard')
  await page.reload()
  await boardDrawn(page)
  let failing = true
  await page.route('**/api/view', async (route) => {
    if (failing && route.request().method() === 'POST') await route.fulfill(FAILED)
    else await route.continue()
  })
  await pickLevel(page, 'beginner')
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  const note = viewNote(page)
  await expect(note).toHaveText(/^Deine Ansicht ist nicht gespeichert\. Sie gilt bis zum Abmelden\. Grund: .+Erneut versuchen$/)
  expect(await topLevel(page)).toEqual(BEGINNER_PAGES)
  expect((await storedView(page, 'postgres')).level).toBe('standard')
  failing = false
  await note.getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect(note).toHaveCount(0)
  await expect.poll(async () => (await storedView(page, 'postgres')).level).toBe('beginner')
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  // the page still answers: the next level applies and is stored
  await pickLevel(page, 'standard')
  await expect(accountButton(page)).toHaveText('installer')
  await expect.poll(async () => (await storedView(page, 'postgres')).level).toBe('standard')
  await expect(note).toHaveCount(0)
  expect(errors, 'the page throws no error').toEqual([])
})

test('F28 F30 a series switch the service fails to store stays in effect, the line below the header names the reason, and «Erneut versuchen» stores it', async ({ page }) => {
  const errors = pageErrors(page)
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard')
  await page.reload()
  await boardDrawn(page)
  const chart = lineChart(page, 'Aussen und Wärmepumpe')
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1, { timeout: 60_000 })
  const seriesSwitch = chart.locator('.series-list label.series-row[data-series="1007/1/1008"] input[role="switch"]')
  let failing = true
  await page.route('**/api/view', async (route) => {
    if (failing && route.request().method() === 'POST') await route.fulfill(FAILED)
    else await route.continue()
  })
  await openChartMenu(chart)
  await expect(seriesSwitch).toBeChecked()
  await seriesSwitch.press('Space', { timeout: 15_000 })
  await expect(seriesSwitch).not.toBeChecked()
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  const note = viewNote(page)
  await expect(note).toHaveText(/^Deine Ansicht ist nicht gespeichert\. Sie gilt bis zum Abmelden\. Grund: .+Erneut versuchen$/)
  expect((await storedView(page, 'postgres')).layout?.series_off ?? {}, 'nothing is stored').toEqual({})
  failing = false
  await note.getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect(note).toHaveCount(0)
  await expect.poll(async () => (await storedView(page, 'postgres')).layout?.series_off).toEqual({ 'chart:outdoor': ['1007/1/1008'] })
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  // the page still answers: the series switches on again and that is stored
  await openChartMenu(chart)
  await seriesSwitch.press('Space', { timeout: 15_000 })
  await expect(seriesSwitch).toBeChecked()
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1)
  await expect.poll(async () => (await storedView(page, 'postgres')).layout?.series_off ?? {}).toEqual({})
  expect(errors, 'the page throws no error').toEqual([])
})

test('F28 F29 without a database a browser that refuses the entry gets the line with its reason, and the chosen level stays in effect', async ({ page }) => {
  await page.addInitScript(() => {
    const original = Storage.prototype.setItem
    Storage.prototype.setItem = function (this: Storage, key: string, value: string): void {
      if (key.startsWith('meiertobler-ui.view:')) throw new DOMException('the browser refuses the entry', 'QuotaExceededError')
      original.call(this, key, value)
    }
  })
  await loggedIn(page, 'live')
  await overviewReady(page)
  await pickLevel(page, 'beginner')
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  expect(await topLevel(page)).toEqual(BEGINNER_PAGES)
  await expect(viewNote(page)).toHaveText('Deine Ansicht ist nicht gespeichert. Sie gilt bis zum Abmelden. Grund: Dieser Browser speichert die Ansicht nicht. Erneut versuchen')
  expect(await browserView(page), 'the browser holds no view').toBeNull()
})

test('F28 an answer of the stored view that arrives after a new sign-in leaves the view of the new session', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'beginner')
  const { held } = await holdView(page, 'GET')
  await page.reload()
  const stale = await held
  await expect(page.locator('header.top')).toBeVisible()
  await expect(page.locator('#startup')).toBeHidden()
  // the session ends at the service; the next read of the page meets its end and shows the login
  const ended = await page.request.post(`${base('postgres')}/api/logout`, { headers: { 'x-csrf-token': await csrf(page, base('postgres')) }, data: {} })
  expect(ended.ok(), 'the session ends').toBe(true)
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible({ timeout: 60_000 })
  // the same user signs in again: a new session with a token of its own
  await signIn(page)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  // the answer of the earlier session arrives now and names another level
  await stale.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ stored: true, user: username(), level: 'expert', layout: {}, together_k: 0.5 }) })
  await handled(page)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  expect(await topLevel(page)).toEqual(BEGINNER_PAGES)
  await expect(viewNote(page)).toHaveCount(0)
})

test('F2 F28 a session end answered to a request of the earlier session leaves the new session signed in', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'beginner')
  const { held } = await holdView(page, 'GET')
  await page.reload()
  const stale = await held
  await expect(page.locator('header.top')).toBeVisible()
  await expect(page.locator('#startup')).toBeHidden()
  const ended = await page.request.post(`${base('postgres')}/api/logout`, { headers: { 'x-csrf-token': await csrf(page, base('postgres')) }, data: {} })
  expect(ended.ok(), 'the session ends').toBe(true)
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible({ timeout: 60_000 })
  await signIn(page)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  // the held read of the earlier session now meets the end of that session
  await stale.fulfill({ status: 401, contentType: 'application/json', body: JSON.stringify({ code: 'session_expired', message: 'the session expired', params: {} }) })
  await handled(page)
  await expect(page.getByRole('button', { name: 'Anmelden' })).toHaveCount(0)
  await expect(page.locator('[data-reason="session_expired"]')).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  expect((await page.request.get(`${base('postgres')}/api/session`)).status(), 'the new session holds at the service').toBe(200)
})

test('F28 the answer of a store sent before a new sign-in reports nothing in the new session', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard')
  // away from the overview, which stores its visits
  await page.goto(`${base('postgres')}/system`)
  await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
  const { held } = await holdView(page, 'POST')
  await pickLevel(page, 'beginner')
  const store = await held
  await logout(page)
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await signIn(page)
  await expect(accountButton(page)).toHaveText('installer')
  // the store of the earlier session fails now
  await store.fulfill(FAILED)
  await handled(page)
  await expect(viewNote(page)).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer')
  expect((await storedView(page, 'postgres')).level).toBe('standard')
})

test('F28 a second edit during a pending automatic save retains both changes, including after a retry', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard')
  await page.reload()
  await boardDrawn(page)
  const hotWater = card(page, 'hot_water')
  const title = 'Warmwasser EG'
  await expect(hotWater.getByRole('heading')).toHaveText('Warmwasser')
  const first = await holdView(page, 'POST')
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  const delayed = await first.held
  expect(delayed.request().postDataJSON().layout.hidden).toEqual(['outdoor'])
  await hotWater.locator('.card-heading [data-board-action="rename"]').click()
  const titleInput = hotWater.locator('[data-chart-title-input]')
  await titleInput.fill(title)
  await titleInput.press('Enter')
  await expect(hotWater.getByRole('heading')).toHaveText(title)
  const latest = page.waitForRequest(req => new URL(req.url()).pathname === '/api/view' && req.method() === 'POST' && req.postDataJSON().layout.titles?.hot_water === title)
  await page.route('**/api/view', async route => {
    if (route.request().method() === 'POST') await route.fulfill(FAILED)
    else await route.continue()
  })
  await delayed.continue()
  expect((await latest).postDataJSON().layout.hidden).toEqual(['outdoor'])
  await expect(viewNote(page)).toContainText('Deine Ansicht ist nicht gespeichert.')
  const before = (await storedView(page, 'postgres')).layout
  expect(before?.hidden).toEqual(['outdoor'])
  expect(before?.titles ?? {}).toEqual({})
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await expect(hotWater.getByRole('heading')).toHaveText(title)
  await page.unroute('**/api/view')
  await viewNote(page).getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect(viewNote(page)).toHaveCount(0)
  await expect.poll(async () => (await storedView(page, 'postgres')).layout).toMatchObject({
    hidden: ['outdoor'],
    titles: { hot_water: title }
  })
  await page.reload()
  await boardDrawn(page)
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await expect(hotWater.getByRole('heading')).toHaveText(title)
})

test('F28 without a database a refused automatic browser save keeps the edited board visible and reports the reason', async ({ page }) => {
  await loggedIn(page, 'live')
  await boardDrawn(page)
  // a level chosen while the browser keeps the view: the overview counts no more visits, so nothing is stored on the next load
  await pickLevel(page, 'expert')
  await expect.poll(async () => (await browserView(page))?.level).toBe('expert')
  // from the next load on, the browser refuses the entry of the view
  await page.addInitScript(() => {
    const original = Storage.prototype.setItem
    Storage.prototype.setItem = function (this: Storage, key: string, value: string): void {
      if (key.startsWith('meiertobler-ui.view:')) throw new DOMException('the browser refuses the entry', 'QuotaExceededError')
      original.call(this, key, value)
    }
  })
  await page.reload()
  await boardDrawn(page)
  await expect(accountButton(page)).toHaveText('installer · Profi')
  await expect(viewNote(page)).toHaveCount(0)
  await (await cardMenu(card(page, 'outdoor'))).locator('[data-board-action="remove"]').click()
  await expect(viewNote(page)).toHaveText('Deine Ansicht ist nicht gespeichert. Sie gilt bis zum Abmelden. Grund: Dieser Browser speichert die Ansicht nicht. Erneut versuchen')
  await expect(card(page, 'outdoor')).toHaveCount(0)
  await page.getByRole('button', { name: 'Kachel hinzufügen' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
  await expect(dialog.getByRole('combobox', { name: 'Karte auswählen' }).locator('option[value="outdoor"]')).toHaveText('Aussentemperatur')
  await page.keyboard.press('Escape')
  await expect(viewNote(page)).toBeVisible()
  expect((await browserView(page))?.layout?.hidden ?? [], 'the browser keeps the view as it was').toEqual([])
})

// F20 F29 the settings at «Einsteiger»

// the groups of the settings dialog need its database: on PostgreSQL
test('F20 F29 at «Einsteiger» the settings show equipment first and reveal all sections on request without changing the level', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await pickLevel(page, 'beginner')
  await expect.poll(async () => (await storedView(page, 'postgres')).level).toBe('beginner')
  await page.goto(`${base('postgres')}/settings`)
  const showAll = page.locator('[data-action="show-all-settings"]')
  await expect(showAll).toHaveText('Alle Einstellungen')
  await expect(page.locator('section.operating-page h2')).toHaveText(['Anlagenteile'])
  await expect(page.locator('.operating-field[data-setting]')).toHaveCount(0)
  await expect(page.locator('#energy')).toHaveCount(0)
  await showAll.click()
  await expect(page.locator('section.operating-group').first()).toBeVisible()
  await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
  await expect(page.locator('#energy').getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await expect(showAll).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  await expect((await accountMenu(page)).locator('input[name="level-menu"][value="beginner"]')).toBeChecked()
  await closeAccountMenu(page)
  // the address of the group of the energy costs, loaded anew, shows it at once, in view and with its heading focused
  await page.goto('about:blank')
  await page.goto(`${base('postgres')}/settings#energy`)
  const energy = page.getByRole('heading', { level: 2, name: 'Energiekosten' })
  await expect(energy).toBeVisible()
  await expect(energy).toBeFocused()
  await expect(energy).toBeInViewport()
  await expect(page.locator('.operating-field[data-setting]').first()).toBeAttached()
  await expect(page.locator('[data-action="show-all-settings"]')).toHaveCount(0)
  const link = (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })
  await expect(link).toHaveAttribute('href', '/settings?all')
  await link.click()
  await expect(page).toHaveURL(/\/settings\?all$/)
  await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await expect(page.locator('[data-action="show-all-settings"]')).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  // Settings has one entry point in the header, including on the System page.
  const allShown = async (): Promise<void> => {
    await expect(page).toHaveURL(/\/settings\?all$/)
    await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
    await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
    await expect(page.locator('[data-action="show-all-settings"]')).toHaveCount(0)
    await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  }
  await page.goto(`${base('postgres')}/`)
  await overviewReady(page)
  await page.locator('header.top button.status').click()
  const statusPanel = page.locator('.popover:not([hidden]) .status-panel')
  const faults = statusPanel.getByRole('link', { name: 'Fehler', exact: true })
  await expect(faults).toHaveAttribute('href', '/errors')
  await expect(faults.locator('svg.icon')).toBeVisible()
  await expect(statusPanel.getByRole('link', { name: 'Einstellungen', exact: true })).toHaveCount(0)
  await page.goto(`${base('postgres')}/system`)
  await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
  const systemLink = (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })
  await expect(systemLink).toHaveAttribute('href', '/settings?all')
  await expect(systemLink.locator('svg.icon')).toBeVisible()
  await systemLink.click()
  await allShown()
  // The energy settings address opens the group at this level.
  const answer = await page.request.get(`${base('postgres')}/api/energy/settings`)
  expect(answer.ok()).toBe(true)
  const { settings } = await answer.json()
  try {
    await storeEnergySettings(page, { ...settings, periods: [] })
    await openPage(page, 'Energiekosten')
    await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten' })).toBeVisible()
    await page.getByRole('link', { name: 'Energieeinstellungen öffnen' }).click()
    await expect(page).toHaveURL(/\/settings#energy$/)
    const heading = page.getByRole('heading', { level: 2, name: 'Energiekosten' })
    await expect(heading).toBeFocused()
    await expect(heading).toBeInViewport()
    await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  } finally {
    await storeEnergySettings(page, settings)
  }
})

// without a database the dialog is off: «Alle Einstellungen» shows its explanation instead of the groups
test('F20 F29 without a database «Alle Einstellungen» at «Einsteiger» shows why service settings are off and keeps personal choices in the account', async ({ page }) => {
  await loggedIn(page, 'live')
  await pickLevel(page, 'beginner')
  await page.goto(`${base('live')}/settings`)
  const showAll = page.locator('[data-action="show-all-settings"]')
  await expect(page.locator('section.operating-page h2')).toHaveText(['Anlagenteile'])
  await showAll.click()
  await expect(page.locator('p[data-operating="off"][data-reason="no_database"]')).toHaveText(german['operating.off_no_database'])
  await expect(page.locator('section.operating-group')).toHaveCount(0)
  await expect(page.locator('.operating-field[data-setting]')).toHaveCount(0)
  await expect(page.locator('#energy').getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await expect(showAll).toHaveCount(0)
  await expect(page.locator('.operating-page select[name^="language-"], .operating-page input[name^="level-"]')).toHaveCount(0)
  await expect(accountButton(page)).toHaveText('installer · Einsteiger')
  const account = await accountMenu(page)
  await expect(account.locator('input[name="level-menu"][value="beginner"]')).toBeChecked()
  await expect(account.locator('select[name="language-menu"]')).toHaveValue('de')
})

const thresholdTest = test.extend<{ resetThreshold: () => Promise<void> }>({
  resetThreshold: async ({ page }, use) => {
    let restore: (() => Promise<void>) | undefined
    await use(async () => {
      const root = base('postgres')
      const headers = { 'x-csrf-token': await csrf(page, root) }
      restore = async () => {
        const answer = await page.request.post(`${root}/api/operating`, {
          headers, data: { name: 'CHART_TOGETHER_THRESHOLD', value: null }
        })
        expect(answer.status(), 'CHART_TOGETHER_THRESHOLD reset').toBe(200)
      }
      await restore()
    })
    await restore?.()
  }
})

thresholdTest('F20 F30 a changed «Temperaturfühler zusammenfassen bis» applies to the hot water chart on the way back to the overview, without a reload or a new sign-in', async ({ page, resetThreshold }) => {
  thresholdTest.setTimeout(300_000)
  // the tank B40 and the hot water of the heat pump run 0.7 K apart
  await craftHistory(page, (key, times) => {
    const tank = (i: number): number => 45 + 2 * Math.sin(i / 10)
    if (key === '3/1/1001') return times.map((t, i) => ({ t, v: tank(i) }))
    if (key === '1007/1/1021') return times.map((t, i) => ({ t, v: tank(i) + 0.7 }))
    return []
  })
  await loggedIn(page, 'postgres')
  await resetThreshold()
  const chart = card(page, 'chart:hot_water')
  await test.step('Check the two separate lines at the default threshold', async () => {
    await storeView(page, 'postgres', 'standard')
    await page.reload()
    await boardDrawn(page)
    await expect(chart.locator('path.series[data-series="3/1/1001"]')).toHaveCount(1, { timeout: 60_000 })
    await expect(chart.locator('path.series[data-series="1007/1/1021"]')).toHaveCount(1)
    await openChartMenu(chart)
    await expect(chart.locator('p.facts[data-facts="together"]')).toHaveCount(0)
    await page.keyboard.press('Escape')
    // a mark of this page: a reload would remove it
    await page.evaluate(() => { (window as unknown as { kept: boolean }).kept = true })
  })
  await test.step('Change the threshold and wait for it to save', async () => {
    const settings = (await accountMenu(page)).getByRole('link', { name: 'Einstellungen', exact: true })
    await settings.press('Enter', { timeout: 15_000 })
    await expect(page).toHaveURL(/\/settings\?all$/)
    const field = page.locator('.operating-field[data-setting="CHART_TOGETHER_THRESHOLD"]')
    await expect(field.locator('.form-label .name')).toHaveText('Temperaturfühler zusammenfassen bis')
    await expect(field.locator('.form-value > .unit')).toHaveText('Kelvin')
    await field.locator('input').fill('1')
    await waitForSettingsSave(page)
    await expect(field.locator('[data-field="source"]')).toHaveText('im Dialog gespeichert')
  })
  await test.step('Return to the overview and check the combined line', async () => {
    await openPage(page, 'Übersicht')
    await boardDrawn(page)
    await openChartMenu(chart)
    const together = chart.locator('p.facts[data-facts="together"]')
    await expect(together).toContainText('Zusammengefasst:', { timeout: 60_000 })
    await expect(together).toContainText('«Speicher B40»')
    await expect(chart.locator('path.series[data-series="1007/1/1021"]')).toHaveCount(0)
    await expect(chart.locator('path.series[data-series="3/1/1001"]')).toHaveCount(1)
    expect(await page.evaluate(() => (window as unknown as { kept?: boolean }).kept), 'the page was not loaded anew').toBe(true)
  })
})

// F23 F30 the cost card and the charts per day

test('F23 F30 the cost card uses the selected period and counts projections for past gaps', async ({ page }) => {
  let scenario: 'complete' | 'partial' | 'assumed' | 'untariffed' = 'complete'
  await page.route(url => url.pathname.endsWith('/api/energy/report') && url.searchParams.has('since'), async route => {
    const params = new URL(route.request().url()).searchParams
    const start = Number(params.get('since'))
    const end = Number(params.get('until'))
    const factor = Math.round((end - start) / 86_400)
    const rows = [
      reportRow({ start: start - 3600, end: start, seconds: 3600, covered: 3600, chf: 100, kwh: 100 }),
      reportRow({
        label: 'period', start, end, seconds: end - start, covered: 1800,
        chf: factor, kwh: factor * 2,
        projected_chf: factor * 2, projected_kwh: factor * 4, projected_seconds: 600,
        partial: scenario === 'partial', assumed: scenario === 'assumed',
        consumers: { circuit_1_1: consumerCost(factor, factor * 2, factor * 2, factor * 4) }
      }),
      reportRow({ start: end, end: end + 3600, forecast_seconds: 3600, projected_chf: 50, projected_kwh: 50 })
    ]
    await route.fulfill({ status: 200, contentType: 'application/json', body: reportAnswer('day', rows, {
      tariffs: scenario !== 'untariffed', assumed_from: scenario === 'assumed' ? '2026-01-01' : null
    }) })
  })
  await loggedIn(page, 'postgres')
  const cost = card(page, 'cost')
  const value = cost.locator('p.value')
  const state = cost.locator('.card')
  await expect(value).toHaveText('3.00 CHF')
  await expect(state).toHaveAttribute('data-state', 'ok')
  await page.getByRole('button', { name: '7 Tage', exact: true }).click()
  await expect(value).toHaveText('21.00 CHF')
  await expect(cost.locator('.metric-pair > dd')).toHaveText('21.00 CHF')
  scenario = 'partial'
  await page.reload()
  await expect(value).toHaveText('3.00 CHF')
  await expect(state).toHaveAttribute('data-state', 'warning')
  scenario = 'assumed'
  await page.reload()
  await expect(value).toHaveText('3.00 CHF')
  await expect(state).toHaveAttribute('data-state', 'warning')
  scenario = 'untariffed'
  await page.reload()
  await expect(value).toHaveText('6.0 kWh')
  await expect(state).toHaveAttribute('data-state', 'warning')
})

test('F23 F30 the charts per day of the overview draw the stacks of the page «Energiekosten»: the fees no consumer carries and the projection of each consumer and of those fees on top', async ({ page }) => {
  let assigned = false
  await page.route((url) => url.pathname.endsWith('/api/energy/report') && url.searchParams.get('step') === 'day', async (route) => {
    const params = new URL(route.request().url()).searchParams
    const days = reportDays(params)
    const consumption = (dayCount: number, withProjection: boolean) => {
      const first = (assigned ? 3 : 2) * dayCount
      const second = (assigned ? 6 : 4) * dayCount
      const shared = (assigned ? 0 : 3) * dayCount
      const sharedProjection = withProjection && !assigned ? 1 : 0
      const possible = { possible_kwh: shared, possible_chf: 0.25 * shared }
      return {
        shared_kwh: shared,
        shared_chf: 0.25 * shared,
        shared_projected_kwh: sharedProjection,
        shared_projected_chf: 0.25 * sharedProjection,
        consumers: {
          circuit_1_1: { ...consumerCost(0.25 * first, first, withProjection ? 0.65 - 0.25 * sharedProjection : 0, withProjection ? 4 - sharedProjection : 0), ...possible },
          circuit_1_2: { ...consumerCost(0.25 * second, second), ...possible },
          hot_water: consumerCost(0.25 * dayCount, dayCount)
        }
      }
    }
    const rows = days.map((label, i) => {
      const start = Date.parse(`${label}T00:00:00Z`) / 1000
      const last = i === days.length - 1
      return reportRow({
        label,
        start,
        end: start + 86_400,
        seconds: last ? 43_200 : 86_400,
        covered: 3600,
        kwh: 10,
        chf: 2.7,
        ...consumption(1, last),
        fees_chf: 0.2,
        fees_unallocated_chf: 0.2,
        ...(last ? { projected_seconds: 600, forecast_seconds: 43_200, projected_kwh: 4, projected_chf: 0.85, projected_fees_unallocated_chf: 0.2 } : {})
      })
    })
    await route.fulfill({ status: 200, contentType: 'application/json', body: reportAnswer('day', rows, {
      consumers: ['circuit_1_1', 'circuit_1_2', 'hot_water'],
      total: reportRow({
        kwh: 10 * rows.length, chf: 2.7 * rows.length,
        projected_kwh: 4, projected_chf: 0.85,
        ...consumption(rows.length, true)
      })
    }) })
  })
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard', { chosen: true, added: ['chart:energy_day', 'chart:cost_day'] })
  await page.reload()
  await boardDrawn(page)
  await page.getByRole('button', { name: '7 Tage', exact: true }).click()
  const costs = card(page, 'chart:cost_day')
  const energy = card(page, 'chart:energy_day')
  await expect(costs.getByRole('heading')).toHaveText('Kosten')
  await expect(energy.getByRole('heading')).toHaveText('Energie pro Tag')
  await expect(costs.locator('svg rect[data-projected="true"]')).not.toHaveCount(0, { timeout: 60_000 })
  await expect(energy.locator('svg rect[data-projected="true"]')).not.toHaveCount(0)
  const series = async (chart: Locator): Promise<{ headers: string[], last: Map<string, number> }> => {
    await openChartTable(chart)
    const headers = (await chart.locator('.chart-options .table thead th').allTextContents()).map(s => s.trim())
    const values = await chart.locator('.chart-options .table tbody tr').last().locator('td').allTextContents()
    await page.keyboard.press('Escape')
    return { headers, last: new Map(headers.slice(1).map((name, index) => [name, Number(values[index].trim())])) }
  }
  const amounts = (plot: Locator, projected = false): Promise<number[]> => plot.locator('svg g.bar').last()
    .locator(projected ? 'rect[data-value][data-projected]' : 'rect[data-value]:not([data-projected])')
    .evaluateAll(rects => rects.map(rect => Number(rect.getAttribute('data-value'))).sort((a, b) => a - b))
  // Common energy and fees stay in the installation total until the complete allocation is known.
  const total = german['energy.system_consumption']
  for (const [plot, combined] of [[energy, 14], [costs, 3.55]] as const) {
    const { headers, last } = await series(plot)
    expect(headers).toEqual(['Zeit', total, 'Summe'])
    expect(last.get(total)).toBeCloseTo(combined)
  }
  expect(await amounts(energy)).toEqual([10])
  expect(await amounts(energy, true)).toEqual([4])
  expect(await amounts(costs)).toEqual([2.7])
  expect(await amounts(costs, true)).toEqual([0.85])
  // After allocation, the stacks reconcile exactly with the same recorded and projected totals.
  assigned = true
  await page.reload()
  await page.getByRole('button', { name: '7 Tage', exact: true }).click()
  await expect.poll(() => amounts(energy), { timeout: 60_000 }).toEqual([1, 3, 6])
  await expect.poll(() => amounts(costs), { timeout: 60_000 }).toEqual([0.2, 0.25, 0.75, 1.5])
  expect(await amounts(energy, true)).toEqual([4])
  expect(await amounts(costs, true)).toEqual([0.2, 0.65])
  const fees = 'Grundgebühren, nicht verteilt'
  const money = await series(costs)
  expect([money.headers[0], money.headers.at(-1)]).toEqual(['Zeit', 'Summe'])
  const firstCircuit = money.headers.find(name => name.includes('50'))!
  const secondCircuit = money.headers.find(name => name.includes('60'))!
  const hotWater = 'Warmwasser'
  expect(money.headers.slice(1, -1).sort()).toEqual([firstCircuit, secondCircuit, hotWater, fees].sort())
  expect(money.last.get(firstCircuit)).toBeCloseTo(1.4)
  expect(money.last.get(fees)).toBeCloseTo(0.4)
  const kwh = await series(energy)
  expect(kwh.headers.slice(1, -1).sort()).toEqual([firstCircuit, secondCircuit, hotWater].sort())
  expect(kwh.last.get(firstCircuit)).toBeCloseTo(7)
  const accessible = costs.locator('svg g.bar').last()
  await expect(accessible).toHaveAttribute('aria-label', new RegExp(`${firstCircuit} 1[.,]40 CHF`))
  await expect(accessible).not.toHaveAttribute('aria-label', /Hochrechnung/)
})

// F7 F30 the charts

test('F23 a delayed seven-day report cannot replace the selected daily chart', async ({ page }) => {
  // At midday a rolling 24 hours spans two local dates, and seven days span eight.
  await page.clock.setFixedTime(new Date('2026-02-05T11:00:00Z'))
  let started!: () => void, release!: () => void
  const waiting = new Promise<void>(done => { started = done })
  const hold = new Promise<void>(done => { release = done })
  await page.route(url => url.pathname === '/api/energy/report' && url.searchParams.has('since'), async route => {
    const params = new URL(route.request().url()).searchParams
    const days = reportDays(params)
    const step = params.get('step') === 'hour' ? 'hour' : 'day'
    if (step === 'day') { started(); await hold }
    const kwh = days.length
    const rows = days.map(label => {
      const start = Date.parse(label+'T00:00:00Z')/1000
      return reportRow({label,start,end:start+86400,seconds:86400,covered:86400,kwh,chf:kwh,
        consumers:{hot_water:consumerCost(kwh,kwh)}})
    })
    await route.fulfill({status:200,contentType:'application/json',body:reportAnswer(step,rows,{consumers:['hot_water']})})
  })
  await loggedIn(page,'postgres')
  await storeView(page,'postgres','standard',{chosen:true,added:['chart:energy_day']})
  await page.reload()
  const bars = card(page,'chart:energy_day').locator('svg g.bar')
  await expect(bars).toHaveCount(2)
  await page.getByRole('button',{name:'7 Tage',exact:true}).click()
  await waiting
  const responds = (count:number) => page.waitForResponse(r => {
    const url = new URL(r.url()), params = url.searchParams
    return url.pathname === '/api/energy/report' && params.get('step') === (count === 1 ? 'hour' : 'day')
      && Number(params.get('until')) - Number(params.get('since')) === count * 86_400
  })
  try {
    const day = responds(1)
    await page.getByRole('button',{name:'24 Stunden',exact:true}).click()
    await day
    await expect(bars).toHaveCount(2)
  } finally {
    const older = responds(7)
    release()
    await (await older).finished()
  }
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))
  await expect(bars).toHaveCount(2)
})

test('F7 F30 the heating curve names the limits outside its scale until «Alle Grenzen zeigen» draws each with its value, and the choice survives a reload', async ({ page }) => {
  const limits = ['Vorlauf Min. normal 55.0', 'Vorlauf Max. 55.0', 'Vorlauf Min. reduziert 52.5']
  await loggedIn(page, 'live')
  await boardDrawn(page)
  await expect(page.locator('section.overview')).not.toHaveAttribute('data-first-live-round', '', { timeout: 60_000 })
  const curve = card(page, 'chart:curve:1/1')
  const plot = curve.locator('svg.plot')
  const references = plot.locator('line.series.ref')
  const checkLimits = async (): Promise<void> => {
    await expect(references).toHaveCount(limits.length)
    const temperatures = await plot.evaluate(svg => {
      const ticks = Array.from(svg.querySelectorAll('.gridlines line:not(.axis)')).map(line => ({
        y: Number(line.getAttribute('y1')), value: Number(line.nextElementSibling?.textContent)
      }))
      const [first, last] = [ticks[0], ticks[ticks.length - 1]]
      return Array.from(svg.querySelectorAll('line.series.ref')).map(line => {
        const fraction = (Number(line.getAttribute('y1')) - first.y) / (last.y - first.y)
        return Number((first.value + fraction * (last.value - first.value)).toFixed(1))
      }).sort((a, b) => a - b)
    })
    expect(temperatures).toEqual([52.5, 55, 55])
    const legend = curve.locator('.chart-ends li:has(svg.key line.dashed)')
    await expect(legend).toHaveCount(limits.length)
    await expect(plot.locator('.axis-label')).toHaveText(['Vorlauftemperatur (°C)', 'Aussentemperatur (°C)'])
    for (const name of limits) {
      const [title, temperature] = name.split(/ (?=\d+\.\d+$)/)
      const row = legend.filter({ has: page.getByText(title, { exact: true }) })
      await expect(row.locator('svg.key')).toBeVisible()
      await expect(row.locator('svg.key line.dashed')).toHaveCount(1)
      await expect(row.locator('.series-value')).toHaveText(temperature+' °C')
    }
  }
  await expect(plot.locator('circle.dot').first()).toBeVisible({ timeout: 60_000 })
  const outside = curve.locator('p.facts[data-facts="outside"]')
  await expect(outside).toContainText(german['ui.chart.above'])
  for (const name of limits) await expect(outside).toContainText(new RegExp(`${name.replace(/\./g, '\\.')}\\s°C`))
  await expect(references).toHaveCount(0)
  await curve.scrollIntoViewIfNeeded()
  await openChartMenu(curve)
  const showLimits = outside.getByRole('button', { name: 'Alle Grenzen zeigen', exact: true })
  await expect(showLimits).toBeVisible()
  await showLimits.click()
  await expect(curve.locator('p.facts[data-facts="outside"]')).toHaveCount(0)
  await checkLimits()
  expect((await browserView(page))?.layout?.references).toEqual(['chart:curve:1/1'])
  await page.reload()
  await boardDrawn(page)
  await expect(curve.locator('svg circle.dot').first()).toBeAttached({ timeout: 60_000 })
  await checkLimits()
  await expect(curve.locator('p.facts[data-facts="outside"]')).toHaveCount(0)
})

test('F7 F30 a measured gap stays open, a constant quantity becomes a reference, and both constant and sparse states have a track', async ({ page }) => {
  const day = 86_400
  const now = Math.floor(Date.now() / 60_000) * 60
  const end = now - day + 1
  await page.clock.setFixedTime(new Date(now * 1000))
  await craftHistory(page, (key, times) => {
    const middle = Math.floor(times.length / 2)
    switch (key) {
      // 20 °C over the whole day, with one reading without a value in the middle
      case '1007/1/1008': return times.map((t, i) => ({ t, v: i === middle ? null : 20 }))
      // 20.5 °C over the whole day
      case '1007/1/1009': return times.map((t) => ({ t, v: 20.5 }))
      // An active lock over the whole day supplies an unchanged state.
      case 'controller/2053': return times.map((t) => ({ t, v: 1 }))
      // the Smart Grid signal: one reading
      case 'controller/2703': return [{ t: times[middle], v: 2 }]
      // More distinct recorded alarm numbers than the standard quantitative series palette.
      case '1007/1/1168': return times.slice(0, 13).map((t, i) => ({ t, v: i }))
      default: return undefined
    }
  })
  await loggedIn(page, 'postgres')
  await storeView(page, 'postgres', 'standard')
  await page.reload()
  await boardDrawn(page)
  await page.locator('.overview .period-control').getByRole('button', { name: 'Früher' }).click()
  const timeline = card(page, 'chart:timeline')
  const drawing = timeline.locator('figure[data-chart="timeline"]')
  await expect(drawing).toHaveAttribute('data-to', String(end), { timeout: 60_000 })
  await expect(drawing).toHaveAttribute('data-from', String(end - day))
  const chart = lineChart(page, 'Aussen und Wärmepumpe')
  await expect(chart.locator('path.series[data-series="controller/1115"]')).toHaveCount(1, { timeout: 60_000 })
  // the gap breaks «unchanged»: a drawn line
  await expect(chart.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(1)
  await expect(chart.locator('line.series.ref[data-series="1007/1/1008"]')).toHaveCount(0)
  // equal readings over the whole period: a reference line
  await expect(chart.locator('line.series.ref[data-series="1007/1/1009"]')).toHaveCount(1)
  await expect(chart.locator('path.series[data-series="1007/1/1009"]')).toHaveCount(0)
  const locked = timeline.locator('.timeline-row[data-series="controller/2053"]')
  await expect(locked.locator('.timeline-label')).toHaveText('SmartGuard 2.0 · EVU-Sperre Status')
  await expect(locked.locator('.timeline-track .bar')).toHaveText('Aktiviert')
  // The state with one reading remains a drawn row and a row of the table.
  const single = timeline.locator('.timeline-row[data-series="controller/2703"]')
  await expect(single).toHaveCount(1)
  await expect(single.locator('.timeline-label')).toHaveText('SmartGuard 2.0 · Smart Grid Status')
  await expect(single.locator('.timeline-track .bar')).toHaveCount(1)
  const alarmBars = timeline.locator('.timeline-row[data-series="1007/1/1168"] .bar')
  await expect(alarmBars).toHaveCount(13)
  const fills = await alarmBars.evaluateAll(bars => bars.map(bar => getComputedStyle(bar).backgroundColor))
  expect(new Set(fills).size, 'all thirteen alarm states keep distinct colours').toBe(13)
  await expect(timeline.locator('.card-heading [data-chart-menu]')).toBeVisible()
  await (await cardMenu(timeline)).getByRole('button', { name: 'Tabelle', exact: true }).click()
  const table = timeline.locator('.chart-options .table').getByRole('table')
  await expect(table).toBeVisible()
  const heading = table.getByRole('rowheader').locator('[data-edit-label="controller/2703"]')
  await expect(heading).toBeVisible()
  await expect(heading).toHaveText('SmartGuard 2.0 · Smart Grid Status')
})
