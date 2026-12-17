import { test, expect, type Locator, type Page, type TestInfo } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { base, csrf, detachedHelp, fake, loggedIn, openChartMenu, openChartTable, openPage, postgresSql, reset, resetView, settingField, username } from './stack'
import { helpParts } from './help'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

// Keep the actual responses used by this tab, including scenario and intercepted fixture responses.
const reportResponses = new WeakMap<Page, Map<string, ShownReport>>()
test.beforeEach(async ({ page }) => {
  await reset()
  const reports = new Map<string, ShownReport>()
  reportResponses.set(page, reports)
  page.on('framenavigated', frame => { if (frame === page.mainFrame()) reports.clear() })
  page.on('response', async response => {
    if (!response.ok() || new URL(response.url()).pathname !== '/api/energy/report') return
    const { report } = await response.json().catch(() => ({}))
    if (report) reports.set(report.from + ' ' + report.to, report)
  })
})
async function shownReport(page: Page): Promise<ShownReport> {
  const table = page.locator('table.energy-costs')
  await expect(table).toBeVisible()
  const range = await table.getAttribute('data-range')
  const reports = reportResponses.get(page)!
  await expect.poll(() => reports.has(range!)).toBe(true)
  return reports.get(range!)!
}

/** A template redraws existing inputs as well as adding new ones. Check them before a resize or scroll. */
async function expectTariffInputsVisible (period: Locator): Promise<void> {
  const fields = period.locator('.form-value input, .form-value select')
  await expect.poll(() => fields.evaluateAll(inputs => inputs.filter(input => {
    const box = input.getBoundingClientRect()
    return box.width === 0 || box.height === 0 || getComputedStyle(input).visibility !== 'visible'
  }).map(input => input.id))).toEqual([])
}

/** The page «Energiekosten», opened from the navigation. */
const settingsState = (page: Page) => page.locator('form.settings-form .form-state')
const waitForAutosave = async (page: Page): Promise<void> => {
  await expect(settingsState(page)).toHaveAttribute('data-state', 'saved')
}

async function energyPage (page: Page): Promise<void> {
  await openPage(page, 'Energiekosten')
  await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten' })).toBeVisible()
}

const tariffLink = (page: Page) => page.locator('section.energy-page a[href$="/settings#energy"]')
const tariffDetails = (page: Page) => page.locator('details[data-energy="tariff_details"]')

/** Open the energy settings group. */
async function settingsGroup (page: Page): Promise<void> {
  await page.goto(new URL('settings#energy', page.url()).href)
  await expect(page).toHaveURL(/\/settings#energy$/)
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeFocused()
}

/** The fields of the tariffs and the assignment; the settings page saves them with its other settings. */
const editor = (page: Page) => page.locator('#energy .energy-settings')

/** One flat tariff of 30 Rp./kWh from 2026 on, VAT included, and no pool circuit. */
const tariff = (from = '07:00') => ({
  periods: [{
    valid_from: '2026-01-01',
    name: 'Test',
    time_of_use: true,
    components: [{ name: 'Energie', price: 30, price_low: 30 }],
    high_windows: [{ days: [1, 2, 3, 4, 5], from, to: '20:00' }],
    low_dates: [],
    fees: [{ name: 'Grundpreis', amount: 10, interval: 'month' }],
    vat_included: true,
    vat_percent: 8.1
  }],
  fee_allocation: { mode: 'energy' },
  assignment: { pool_circuit: 'none' as string | null, hot_water_rise: 3, heater_buffer_kw: null as number | null, heater_hot_water_kw: null as number | null }
})

/** Both immersion heaters have a recorded rating, so only a missing tariff can make the sum incomplete. */
function tariffWithHeaterRatings (): ReturnType<typeof tariff> {
  const settings = tariff()
  settings.assignment.heater_buffer_kw = 3
  settings.assignment.heater_hot_water_kw = 3
  return settings
}

/** Stores the energy settings through the service, as the form would. */
async function store (page: Page, settings: ReturnType<typeof tariff>): Promise<void> {
  const answer = await page.request.post(`${base('postgres')}/api/energy/settings`, {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: settings
  })
  expect(answer.status()).toBe(200)
}

/**
 * The start of the period a case adds in the form. The stack keeps the stored tariff and the change log between the cases and
 * between the browsers, so no two of them save a period from the same date. The cases run in the order Chromium 0, Chromium 1,
 * Firefox 0, Firefox 1, and each date lies before the dates of the earlier ones and before 2026, so the new period is the
 * first of the stored ones, the way the cases read it (`periods[0]`).
 */
const periodStart = (testInfo: TestInfo, index: number): string => `2025-${String(12 - (testInfo.project.name === 'firefox' ? 2 : 0) - index).padStart(2, '0')}-01`

/** The date the form proposes for a new period: today, by the clock of Zurich. */
const today = (): string => new Intl.DateTimeFormat('sv-SE', { timeZone: 'Europe/Zurich' }).format(new Date())

test('F24 a running heater without a power rating marks the known electricity and cost totals and links to its settings', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const original = (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  try {
    await store(page, tariff())
    await fake('values', 'POST', { unit: '3/1', id: 4191, value: 1 })
    await energyPage(page)
    const total = page.locator('table.energy-costs tfoot')
    await expect(async () => {
      await page.reload()
      await expect(total.locator('[data-field="kwh"]')).toHaveAttribute('data-partial', 'true', { timeout: 5000 })
    }).toPass({ timeout: 90_000 })
    await expect(row(page, 'heater_hot_water')).toHaveCount(0)
    expect((await shownReport(page)).heater_hours_without_power.heater_hot_water).toBeGreaterThan(0)
    for (const field of ['kwh', 'chf']) {
      const cell = total.locator(`[data-field="${field}"]`)
      await expect(cell).toHaveAttribute('data-partial', 'true')
      expect(Number(await cell.getAttribute('data-value'))).toBeGreaterThan(0)
    }
    await expect(page.locator('table.energy-costs')).not.toContainText('unvollständig')
    await settingsGroup(page)
    const fields = page.locator('#energy-heaters')
    await expect(fields.locator('[data-field="assignment/heater_hot_water_kw"] input')).toHaveValue('')
    await fields.locator('[data-field="assignment/heater_hot_water_kw"] input').fill('3')
    await waitForAutosave(page)
    await energyPage(page)
    await expect(total.getByRole('rowheader')).toHaveText('Summe')
    await expect(total.locator('[data-field="kwh"]')).not.toHaveAttribute('data-partial')
    expect(await amount(page, 'heater_hot_water', 'kwh')).toBeGreaterThan(0)
  } finally {
    await fake('values', 'POST', { unit: '3/1', id: 4191, value: 0 })
    await store(page, original)
  }
})

test('F23 F24 F33 the tariff settings take a city tariff, keep the fees, refuse an invalid value, and automatically store the corrected price', async ({ page }, testInfo) => {
  const start = periodStart(testInfo, 0)
  const shown = `${start.slice(8)}.${start.slice(5, 7)}.${start.slice(0, 4)}`
  const proposed = today()
  await loggedIn(page, 'postgres')
  const original = (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  await energyPage(page)
  await settingsGroup(page)
  // a new period, with a fixed fee entered by hand; the periods of earlier cases and of the other browser stay where they are
  await page.getByRole('button', { name: 'Tarifperiode hinzufügen' }).click()
  await page.locator(`fieldset.energy-period[data-period="${proposed}"] [data-field$="/valid_from"] input`).fill(start)
  const period = page.locator(`fieldset.energy-period[data-period="${start}"]`)
  await period.getByRole('button', { name: 'Grundgebühr hinzufügen' }).click()
  await period.locator(`[data-field="period/${start}/fee/1/name"] input`).fill('Grundpreis')
  await period.locator(`[data-field="period/${start}/fee/1/amount"] input`).fill('2.7')
  await period.getByRole('button', { name: 'Grundgebühr hinzufügen' }).click()
  await period.locator(`[data-field="period/${start}/fee/2/name"] input`).fill('Messung')
  await period.locator(`[data-field="period/${start}/fee/2/amount"] input`).fill('1.5')
  // the same product in two CKW grid profiles reads apart by its profile, and both stay choices
  await period.locator(`[data-field="period/${start}/template/city"] select`).selectOption('Luzern')
  const choices = period.locator(`[data-field="period/${start}/template/tariff"] select option`)
  await expect(choices.filter({ hasText: /^CKW ClassicStrom, Einfachtarif · Standardversorgung: CKW Netz E$/ })).toHaveCount(1)
  await expect(choices.filter({ hasText: /^CKW ClassicStrom, Einfachtarif · Unterbrechbare Versorgung: CKW Netz ES$/ })).toHaveCount(1)
  // the city, then its tariff: Doppeltarif first, Einfachtarif only for a meter without tariff times
  await period.locator(`[data-field="period/${start}/template/city"] select`).selectOption('Winterthur')
  await expect(choices.nth(1)).toHaveText('KlimaGold, Doppeltarif')
  await expect(choices.filter({ hasText: /^KlimaBronze, Einfachtarif · Nur mit einem Stromzähler, der keine Tarifzeiten unterscheiden kann \(Tarifordnung der Stadt Winterthur, Art\. 3 Abs\. 2\)\.$/ })).toHaveCount(1)
  await period.locator(`[data-field="period/${start}/template/tariff"] select`).selectOption({ label: 'KlimaBronze, Doppeltarif' })
  await expect(period.locator('legend').first()).toHaveText(`Tarifperiode ab ${shown}`)
  await expect(period.locator('[data-component]')).toHaveCount(7)
  await expect(period.locator('[data-fee]')).toHaveCount(2)
  await expect(period.locator('[data-window]').first()).toBeVisible()
  await expectTariffInputsVisible(period)
  await period.getByRole('button', { name: 'Zeitfenster hinzufügen' }).click()
  const secondWindow = period.locator('[data-window="2"]')
  await expect(secondWindow.locator('[data-field$="/from"] input')).toHaveValue('07:00')
  await expectTariffInputsVisible(period)
  await secondWindow.getByRole('button', { name: 'Zeitfenster entfernen' }).click()
  const price = page.locator(`[data-field="period/${start}/component/1/price"] input`)
  await expect(period.locator(`[data-field="period/${start}/component/1/name"] input`)).toHaveValue('KlimaBronze')
  await expect(price).toHaveValue('14.25')
  await expect(period.locator(`[data-field="period/${start}/component/1/price_low"] input`)).toHaveValue('13.5')
  // the grid and the levies of the city, the hours of the high tariff and the VAT flag
  await expect(period.locator(`[data-field="period/${start}/component/2/name"] input`)).toHaveValue('Netznutzungsentgelt Arbeitspreis')
  await expect(period.locator(`[data-field="period/${start}/component/2/price"] input`)).toHaveValue('11.27')
  await expect(period.locator(`[data-field="period/${start}/component/2/price_low"] input`)).toHaveValue('8.47')
  await expect(period.locator(`[data-field="period/${start}/component/7/name"] input`)).toHaveValue('Abgabe an den Bund (Netzzuschlag)')
  await expect(period.locator(`[data-field="period/${start}/component/7/price"] input`)).toHaveValue('2.3')
  // an original name keeps its field and is explained beside it; a name the user changes stays as typed
  await expect(period.locator('[data-component="2"] [data-energy="component_caption"]')).toHaveText('Netznutzung je Kilowattstunde')
  const levy = period.locator(`[data-field="period/${start}/component/7/name"] input`)
  const levyCaption = period.locator('[data-component="7"] [data-energy="component_caption"]')
  await expect(levyCaption).toHaveText('Gesetzlicher Netzzuschlag des Bundes')
  await levy.fill('Netzzuschlag Bund')
  await expect(levyCaption).toHaveCount(0)
  await expect(levy).toHaveValue('Netzzuschlag Bund')
  await levy.fill('Abgabe an den Bund (Netzzuschlag)')
  await expect(levyCaption).toHaveText('Gesetzlicher Netzzuschlag des Bundes')
  await expect(period.locator(`[data-field="period/${start}/vat_included"] input`)).not.toBeChecked()
  // the fee entered by hand stays, and the source of the tariff is named
  await expect(period.locator(`[data-field="period/${start}/fee/1/amount"] input`)).toHaveValue('2.7')
  await expect(period.getByRole('link', { name: 'Quelle' })).toHaveAttribute('href', /^https:\/\/stadtwerk\.winterthur\.ch\//)
  const settingsUrl = `${base('postgres')}/api/energy/settings`
  const storedPrice = async () => {
    const { settings } = await (await page.request.get(settingsUrl)).json()
    return settings.periods.find((entry: { valid_from: string }) => entry.valid_from === start)?.components[0]?.price
  }
  await expect.poll(storedPrice).toBe(14.25)

  // a time off the quarter hour is refused with its place, nothing is stored, and the draft stays
  const from = period.locator(`[data-field="period/${start}/window/1/from"] input`)
  await expect(from).toHaveValue('07:00')
  await from.fill('07:10')
  await expect(editor(page).getByRole('alert')).toContainText('«07:10» ist keine Uhrzeit auf die Viertelstunde')
  await expect(editor(page).getByRole('alert')).toContainText(`Tarifperiode ab ${shown} · Zeitfenster 1 · Von`)
  await expect(settingsState(page)).toHaveAttribute('data-state', 'unsaved')
  await expect(from).toHaveValue('07:10')
  await expect(from).toHaveAttribute('aria-invalid', 'true')
  await expect(from).toBeFocused()
  // the service refuses the same value on its own and names the same place
  const refused = await page.request.post(`${base('postgres')}/api/energy/settings`, {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: tariff('07:10')
  })
  expect(refused.status()).toBe(400)
  const body = await refused.json()
  expect([body.code, body.params.field]).toEqual(['energy_not_quarter_hour', 'period/2026-01-01/window/1/from'])

  // a price beyond its bounds is refused too
  await from.fill('07:00')
  await price.fill('5000')
  await expect(editor(page).getByRole('alert')).toContainText('«5000» liegt nicht zwischen')
  await expect(price).toHaveAttribute('aria-invalid', 'true')
  expect(await storedPrice()).toBe(14.25)
  const saves: string[] = []
  page.on('request', request => {
    if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/settings') saves.push(request.url())
  })
  await price.fill('14.25')
  await expect(settingsState(page)).toHaveAttribute('data-state', 'clean')
  await expect(editor(page).getByRole('alert')).toHaveCount(0)
  await expect(price).not.toHaveAttribute('aria-invalid')
  await price.fill('14.3')
  await waitForAutosave(page)
  expect(await storedPrice()).toBe(14.3)
  expect(saves).toHaveLength(1)
  await page.reload()
  await expect(price).toHaveValue('14.3')
  await expect(period.locator('[data-fee]')).toHaveCount(2)
  await store(page, original)
})

test('F23 F33 a save of the energy costs refuses every invalid value at once and never undoes a save made meanwhile', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // a known stored state: one period from 2026 on, 30 Rp./kWh, VAT 8.1%, a fee of 10 CHF
  await store(page, tariff())
  await page.goto(`${base('postgres')}/settings#energy`)
  const period = page.locator('fieldset.energy-period[data-period="2026-01-01"]')
  const input = (field: string) => period.locator(`[data-field="period/2026-01-01/${field}"] input`)
  const stored = async (): Promise<{ periods: Array<{ vat_percent: number, components: Array<{ price: number }>, fees: Array<{ amount: number }> }> }> =>
    (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  // two values out of bounds: both are named, each at its place, and nothing is stored
  await input('component/1/price').fill('5000')
  await input('vat_percent').fill('200')
  await expect(editor(page).getByRole('alert')).toHaveCount(2)
  await expect(editor(page).getByRole('alert').first()).toContainText('«5000» liegt nicht zwischen')
  await expect(editor(page).getByRole('alert').last()).toContainText('«200» liegt nicht zwischen')
  await expect(input('vat_percent')).toHaveAttribute('aria-invalid', 'true')
  expect((await stored()).periods[0].components[0].price).toBe(30)
  // the user corrects the price and changes the fee; meanwhile another session changes the VAT and the same fee
  await input('component/1/price').fill('20')
  await input('fee/1/amount').fill('12')
  // and adds the period of the next year
  await page.getByRole('button', { name: 'Tarifperiode hinzufügen' }).click()
  await page.locator(`fieldset.energy-period[data-period="${today()}"] [data-field$="/valid_from"] input`).fill('2027-01-01')
  const next = page.locator('fieldset.energy-period[data-period="2027-01-01"]')
  await next.locator('[data-field="period/2027-01-01/component/1/name"] input').fill('Energie')
  const other = tariff()
  other.periods[0].vat_percent = 7.7
  other.periods[0].fees[0].amount = 15
  await store(page, other)
  await input('vat_percent').fill('8.1')
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
  await expect(settingsState(page)).toHaveAttribute('data-state', 'unsaved')
  // the draft stays exactly as typed; the fee both changed is named with both values
  await expect(input('component/1/price')).toHaveValue('20')
  await expect(input('vat_percent')).toHaveValue('8.1')
  await expect(input('fee/1/amount')).toHaveValue('12')
  await expect(next).toBeVisible()
  const panel = editor(page).locator('[data-energy="conflicts"]')
  await expect(panel.locator('li')).toHaveCount(1)
  await expect(panel.locator('li')).toHaveAttribute('data-field', 'period/2026-01-01/fee/1/amount')
  await expect(panel.locator('li label').first()).toContainText('Ihr Wert: 12')
  await expect(panel.locator('li label').last()).toContainText('Gespeicherter Wert: 15')
  expect((await stored()).periods[0].vat_percent).toBe(7.7)
  // Until the user resolves the conflict, the service retains the competing values.
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
  await expect(input('fee/1/amount')).toHaveValue('12')
  // nothing is taken over before the user chose for the fee
  const apply = panel.getByRole('button', { name: 'Auswahl übernehmen' })
  await expect(apply).toBeDisabled()
  const fee = panel.locator('li[data-field="period/2026-01-01/fee/1/amount"]')
  const vat = panel.locator('li[data-field="period/2026-01-01/vat_percent"]')
  await fee.getByLabel('Gespeicherter Wert: 15').check()
  // a VAT he types now, which the other save changed as well, is not decided for him: the panel names it and his fee choice stays
  await input('vat_percent').fill('8')
  await apply.click()
  await expect(panel.locator('li')).toHaveCount(2)
  await expect(vat.locator('label').first()).toContainText('Ihr Wert: 8')
  await expect(vat.locator('label').last()).toContainText('Gespeicherter Wert: 7.7')
  await expect(fee.getByLabel('Gespeicherter Wert: 15')).toBeChecked()
  await expect(apply).toBeDisabled()
  await expect(input('vat_percent')).toHaveValue('8')
  await vat.getByLabel(/^Ihr Wert/).check()
  await apply.click()
  // his price, VAT and period, and the fee of the other save he chose; the refusal of the save is gone
  await expect(panel).toHaveCount(0)
  await expect(page.locator('form.settings-form > [role="alert"]')).toHaveCount(0)
  await expect(input('component/1/price')).toHaveValue('20')
  await expect(input('vat_percent')).toHaveValue('8')
  await expect(input('fee/1/amount')).toHaveValue('15')
  await expect(next).toBeVisible()
  // The resolved values are stored automatically, including the added period.
  await waitForAutosave(page)
  const after = await stored()
  expect([after.periods[0].components[0].price, after.periods[0].vat_percent, after.periods[0].fees[0].amount]).toEqual([20, 8, 15])
  expect(after.periods.map((p) => (p as unknown as { valid_from: string }).valid_from)).toEqual(['2026-01-01', '2027-01-01'])
  await store(page, tariff())
})

test('F23 F33 a text that is no number is refused before the save and never removes a stored value', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // a known stored state with a buffer heater of 3 kW
  const heated = tariff()
  heated.assignment.heater_buffer_kw = 3
  await store(page, heated)
  await page.goto(`${base('postgres')}/settings#energy`)
  const heater = page.locator('[data-field="assignment/heater_buffer_kw"] input')
  const price = page.locator('[data-field="period/2026-01-01/component/1/price"] input')
  const stored = async (): Promise<{ assignment: { heater_buffer_kw: number | null }, periods: Array<{ components: Array<{ price: number }> }> }> =>
    (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  let sent = 0
  page.on('request', (request) => { if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/settings') sent++ })
  // «abc» over 3 kW and over a price: both named at their places, nothing is sent, the text stays
  await heater.fill('abc')
  await price.fill('x')
  await expect(editor(page).getByRole('alert')).toHaveCount(2)
  await expect(editor(page).getByRole('alert').first()).toContainText('«x» ist keine Zahl.')
  await expect(editor(page).getByRole('alert').last()).toContainText('«abc» ist keine Zahl.')
  await expect(heater).toHaveAttribute('aria-invalid', 'true')
  await expect(heater).toHaveValue('abc')
  await expect(settingsState(page)).toHaveAttribute('data-state', 'unsaved')
  expect(sent).toBe(0)
  expect((await stored()).assignment.heater_buffer_kw).toBe(3)
  // an empty optional field is none and saves; the price is corrected
  await heater.fill('')
  await price.fill('30')
  await waitForAutosave(page)
  expect(sent).toBe(1)
  expect((await stored()).assignment.heater_buffer_kw).toBeNull()
  await store(page, tariff())
})

/** The flat tariff with two lines, «Energie» 30 and «Netz» 10 Rp./kWh. */
const twoLines = (): ReturnType<typeof tariff> => {
  const settings = tariff()
  settings.periods[0].components = [{ name: 'Energie', price: 30, price_low: 30 }, { name: 'Netz', price: 10, price_low: 10 }]
  return settings
}

test('F23 F33 a text that is no number stays in its own field when a line before it is removed or its period re-dated', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, twoLines())
  await page.goto(`${base('postgres')}/settings#energy`)
  const stored = async (): Promise<{ periods: Array<{ valid_from: string, components: Array<{ name: string, price: number }> }> }> =>
    (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  // «abc» in the price of the second line, then the first line removed: the text moves with its line
  await page.locator('[data-field="period/2026-01-01/component/2/price"] input').fill('abc')
  await page.locator('fieldset.energy-period[data-period="2026-01-01"] [data-component="1"]').getByRole('button', { name: 'Preisbestandteil entfernen' }).click()
  await expect(page.locator('[data-field="period/2026-01-01/component/1/name"] input')).toHaveValue('Netz')
  await expect(page.locator('[data-field="period/2026-01-01/component/1/price"] input')).toHaveValue('abc')
  // the period re-dated: the text stays in its field
  await page.locator('[data-field="period/2026-01-01/valid_from"] input').fill('2026-02-01')
  const price = page.locator('[data-field="period/2026-02-01/component/1/price"] input')
  await expect(price).toHaveValue('abc')
  // and is refused there, named and marked; nothing is stored
  await expect(editor(page).getByRole('alert')).toHaveCount(1)
  await expect(editor(page).getByRole('alert')).toContainText('«abc» ist keine Zahl.')
  await expect(price).toHaveAttribute('aria-invalid', 'true')
  await expect(price).toHaveValue('abc')
  await page.reload()
  await expect(page.locator('[data-field="period/2026-01-01/component/2/price"] input')).toHaveValue('10')
  const after = await stored()
  expect([after.periods.map((p) => p.valid_from), after.periods[0].components.map((c) => c.price)]).toEqual([['2026-01-01'], [30, 10]])
  await store(page, tariff())
})

test('F23 F33 a list both changed shows what each side holds, and the chosen side replaces it whole', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, twoLines())
  await page.goto(`${base('postgres')}/settings#energy`)
  const period = page.locator('fieldset.energy-period[data-period="2026-01-01"]')
  const input = (field: string) => period.locator(`[data-field="period/2026-01-01/${field}"] input`)
  const stored = async (): Promise<{ periods: Array<{ components: Array<{ name: string, price: number }> }> }> =>
    (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  await expect(input('component/1/price')).toHaveValue('30')
  const other = twoLines()
  other.periods[0].components.push({ name: 'Abgabe', price: 2, price_low: 2 })
  await store(page, other)
  await input('component/2/price').fill('invalid')
  await period.locator('[data-component="1"]').getByRole('button', { name: 'Preisbestandteil entfernen' }).click()
  await input('component/1/price').fill('12')
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
  // the draft stays: one line, «Netz» at 12
  await expect(period.locator('[data-component]')).toHaveCount(1)
  await expect(input('component/1/price')).toHaveValue('12')
  // the list is one choice, explained, with what each side holds line by line
  const panel = editor(page).locator('[data-energy="conflicts"]')
  const list = panel.locator('li[data-field="period/2026-01-01/component"]')
  await expect(list).toHaveCount(1)
  await expect(list.locator('[data-energy="conflict_whole"]')).toBeVisible()
  await list.locator('[data-energy="conflict_details"] summary').click()
  const line = (field: string, side: 'mine' | 'theirs') => list.locator(`[data-energy="conflict_details"] li[data-field="period/2026-01-01/${field}"] [data-side="${side}"]`)
  await expect(line('component/1/name', 'mine')).toHaveText('Ihr Wert: Netz')
  await expect(line('component/1/name', 'theirs')).toHaveText('Gespeicherter Wert: Energie')
  await expect(line('component/1/price', 'mine')).toHaveText('Ihr Wert: 12')
  await expect(line('component/1/price', 'theirs')).toHaveText('Gespeicherter Wert: 30')
  await expect(line('component/3/name', 'mine')).toHaveText('Ihr Wert: entfernt')
  await expect(line('component/3/name', 'theirs')).toHaveText('Gespeicherter Wert: Abgabe')
  // his whole list replaces the stored one, the appended line included
  await list.getByLabel(/^Ihr Wert/).check()
  await panel.getByRole('button', { name: 'Auswahl übernehmen' }).click()
  await expect(panel).toHaveCount(0)
  await expect(period.locator('[data-component]')).toHaveCount(1)
  await expect(input('component/1/price')).toHaveValue('12')
  await waitForAutosave(page)
  expect((await stored()).periods[0].components.map((c) => [c.name, c.price])).toEqual([['Netz', 12]])
  await store(page, tariff())
})

test('F23 F33 fixed shares both chose differently show both shares per consumer, and the chosen allocation is kept whole', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  const read = async (): Promise<{ consumers: string[], settings: { fee_allocation: { mode: string, shares?: Record<string, number> } } }> =>
    await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()
  // The form initially assigns the whole fixed fee to the first listed consumer.
  const consumers = (await read()).consumers
  const first = consumers[0]
  const second = consumers.find((c) => c !== first) as string
  await page.goto(`${base('postgres')}/settings#energy`)
  await expect(page.locator('[data-field="fee_allocation"] select')).toBeVisible()
  const other = { ...tariff(), fee_allocation: { mode: 'fixed', shares: { [first]: 60, [second]: 40 } } }
  await store(page, other)
  await page.locator('[data-field="fee_allocation"] select').selectOption('fixed')
  await expect(page.locator(`[data-field="fee_share/${first}"] input`)).toHaveValue('100')
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
  // the allocation is one choice, explained, with both shares of each consumer
  const panel = editor(page).locator('[data-energy="conflicts"]')
  const allocation = panel.locator('li[data-field="fee_allocation"]')
  await expect(allocation).toHaveCount(1)
  await expect(allocation.locator('[data-energy="conflict_whole"]')).toBeVisible()
  await allocation.locator('[data-energy="conflict_details"] summary').click()
  const share = (code: string, side: 'mine' | 'theirs') => allocation.locator(`[data-energy="conflict_details"] li[data-field="fee_share/${code}"] [data-side="${side}"]`)
  await expect(share(first, 'mine')).toHaveText('Ihr Wert: 100')
  await expect(share(first, 'theirs')).toHaveText('Gespeicherter Wert: 60')
  await expect(share(second, 'mine')).toHaveText('Ihr Wert: 0')
  await expect(share(second, 'theirs')).toHaveText('Gespeicherter Wert: 40')
  // the draft keeps his allocation until he chose
  await expect(page.locator(`[data-field="fee_share/${first}"] input`)).toHaveValue('100')
  // Applying the choice automatically persists the entire allocation.
  await allocation.getByLabel(/^Ihr Wert/).check()
  await panel.getByRole('button', { name: 'Auswahl übernehmen' }).click()
  await expect(panel).toHaveCount(0)
  await expect(page.locator(`[data-field="fee_share/${first}"] input`)).toHaveValue('100')
  await expect(page.locator(`[data-field="fee_share/${second}"] input`)).toHaveValue('0')
  await waitForAutosave(page)
  expect((await read()).settings.fee_allocation).toEqual({ mode: 'fixed', shares: { [first]: 100 } })
  await store(page, tariff())
})

test('F23 F24 F33 a city tariff changed by hand is stored as changed and recorded in the change log', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const start = periodStart(testInfo, 0)
  const shown = `${start.slice(8)}.${start.slice(5, 7)}.${start.slice(0, 4)}`
  await loggedIn(page, 'postgres')
  await energyPage(page)
  await settingsGroup(page)
  await page.getByRole('button', { name: 'Tarifperiode hinzufügen' }).click()
  await page.locator(`fieldset.energy-period[data-period="${today()}"] [data-field$="/valid_from"] input`).fill(start)
  const period = page.locator(`fieldset.energy-period[data-period="${start}"]`)
  await period.getByRole('button', { name: 'Grundgebühr hinzufügen' }).click()
  await period.locator(`[data-field="period/${start}/fee/1/name"] input`).fill('Grundpreis')
  await period.locator(`[data-field="period/${start}/fee/1/amount"] input`).fill('2.7')
  await period.locator(`[data-field="period/${start}/template/city"] select`).selectOption('Winterthur')
  await period.locator(`[data-field="period/${start}/template/tariff"] select`).selectOption({ label: 'KlimaBronze, Doppeltarif' })
  await expect(period.locator('legend').first()).toHaveText(`Tarifperiode ab ${shown}`)
  const price = page.locator(`[data-field="period/${start}/component/1/price"] input`)
  // a value changed after taking the tariff is stored as changed
  await expectTariffInputsVisible(period)
  await price.fill('14.3')
  await waitForAutosave(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await expect(editor(page).getByRole('alert')).toHaveCount(0)

  // the stored tariff, the way it was entered and its city tariff are what the form shows after a reload
  await page.reload()
  await expect(page.locator(`fieldset.energy-period[data-period="${start}"]`)).toBeVisible()
  await expect(period.locator(`[data-field="period/${start}/template/city"] select`)).toHaveValue('Winterthur')
  await expect(period.locator(`[data-field="period/${start}/template/tariff"] select option:checked`)).toHaveText('KlimaBronze, Doppeltarif')
  await expect(price).toHaveValue('14.3')
  await expect(period.locator(`[data-field="period/${start}/component/1/price_low"] input`)).toHaveValue('13.5')
  await expect(page.locator(`[data-field="period/${start}/fee/1/amount"] input`)).toHaveValue('2.7')
  const stored = await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()
  expect(stored.settings.periods[0].template).toMatchObject({ city: 'Winterthur', product: 'KlimaBronze', tariff: 'HT/NT' })

  // The local audit API identifies the edited period and the user.
  await expect(editor(page).getByRole('link', { name: 'Änderungen der lokalen Einstellungen' })).toHaveCount(0)
  const audit = await page.request.get(`${base('postgres')}/api/changes?scope=local&unit=settings`)
  expect(audit.ok()).toBe(true)
  const { entries } = await audit.json() as {
    entries: { username: string, items: { part: string, setting: string }[] }[]
  }
  for (const setting of ['template/product', 'fee/1/amount', 'component/1/price']) {
    const entry = entries.find(entry => entry.items.some(item => item.part === 'energy' && item.setting === `period/${start}/${setting}`))
    expect(entry?.username).toBe(username())
  }
})

test('F23 F24 the energy view shows energy and costs per consumer, and a period without recording as such', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 900 })
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  // circuit 50 heats from now on, so the power of the heat pump goes to it
  await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 0 })
  await energyPage(page)
  const circuit = page.locator('table.energy-costs tr[data-consumer="circuit_1_1"]')
  await expect(async () => {
    expect(await amount(page, 'circuit_1_1', 'kwh')).toBeGreaterThan(0)
  }).toPass({ timeout: 90_000 })
  await expect(circuit.locator('th')).toHaveText('50 FBH Haus')
  expect(numeric(await row(page, 'total').locator('[data-field="chf"]').getAttribute('data-value'), 'total electricity cost')).toBeGreaterThan(0)
  await expect(page.locator('section.energy-page figure[data-chart]')).toHaveCount(2)
  await expect(page.locator('section.energy-page figure[data-empty="true"]')).toHaveCount(0)
  await expect(page.locator('table.energy-costs tbody tr').first()).toHaveAttribute('data-consumer', /circuit_1_[123]|hot_water/)
  await expect(page.getByRole('link', { name: 'Energieeinstellungen öffnen' })).toHaveCount(0)
  await expect(page.locator('.energy-page .page-head')).not.toContainText('Stromkosten von Wärmepumpe und elektrischen Heizeinsätzen')
  await expect(page.locator('.energy-page .page-head button.help')).toHaveCount(0)
  await expect(page.locator('.energy-coverage, .energy-projection, .energy-method, .energy-circuit-history')).toHaveCount(0)

  // a day is shown per hour
  await page.getByRole('button', { name: '24 Stunden', exact: true }).click()
  await expect(page.locator('section.energy-page figure[data-chart] g.bar').first()).toBeAttached()
  await expect(page.locator('section.energy-page figure[data-chart] text.tick').filter({ hasText: /^\d\d:00$/ }).first()).toBeAttached()

  await page.getByRole('button', { name: '30 Tage', exact: true }).click()
  const endDate = page.locator('.period-control .period-date')
  await endDate.click()
  await reportOf(page, 'from=2025-01-30&to=2025-02-28', () =>
    page.locator('.period-picker input[type="date"]').fill('2025-02-28'))
  await expect(endDate).toHaveText('28.02.2025')
  await page.keyboard.press('Escape')

  // A range without recordings draws no measured bars.
  await page.getByRole('button', { name: 'Eigener Zeitraum' }).click()
  await page.getByLabel('Von', { exact: true }).fill('2025-01-01')
  await reportOf(page, 'from=2025-01-01&to=2025-01-31', () => page.getByLabel('Bis', { exact: true }).fill('2025-01-31'))
  const resetDate = page.locator('.period-control .period-date')
  await expect(resetDate).toHaveText('31.01.2025')
  await expect(page.locator('section.energy-page .grid > .chart-frame:last-child figure rect[data-value]:not([data-projected])')).toHaveCount(0)
  // A future year draws dashed forecast bars.
  await page.getByRole('button', { name: '1 Jahr', exact: true }).click()
  const future = page.waitForResponse((r) => r.url().includes('/api/energy/report?') && r.url().includes('from=2099-') && r.ok())
  await resetDate.click()
  await page.locator('.period-picker input[type="date"]').fill('2099-01-01')
  await future
  expect(await amount(page, 'total', 'kwh_projected')).toBeGreaterThan(0)
  expect(await amount(page, 'total', 'kwh')).toBe(0)
  await expect(page.locator('section.energy-page .grid > .chart-frame:last-child figure rect[data-projected]').first()).toBeAttached()
  await expect(page.locator('section.energy-page .grid > .chart-frame:last-child figure rect[data-value]:not([data-projected])')).toHaveCount(0)
})

test('F23 a credit stands below zero in the cost chart, and every part stays inside the drawing', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  // a negative energy price, with or without a fixed fee in a line of its own
  const credit = (fee: number) => {
    const settings = tariff()
    settings.periods[0].components = [{ name: 'Gutschrift', price: -50, price_low: -50 }]
    settings.periods[0].fees = fee ? [{ name: 'Grundpreis', amount: fee, interval: 'month' }] : []
    settings.fee_allocation = { mode: 'none' }
    return settings
  }
  for (const [fee, mixed] of [[300, true], [0, false]] as const) {
    expect((await page.request.post(`${base('postgres')}/api/energy/settings`, { headers, data: credit(fee) })).status()).toBe(200)
    await page.goto(`${base('postgres')}/energy`)
    await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten' })).toBeVisible()
    await page.getByRole('button', { name: '24 Stunden', exact: true }).click()
    const cost = page.locator('section.energy-page figure[data-chart]').first()
    // the recorder of the test stack samples the heat pump all the time, so today has energy
    await expect(cost.locator('rect[data-value^="-"]').first()).toBeAttached({ timeout: 90_000 })
    const top = numeric(await cost.locator('rect.plot-ground').getAttribute('y'), 'the top of the plot', 'y')
    const bottom = top + numeric(await cost.locator('rect.plot-ground').getAttribute('height'), 'the height of the plot', 'height')
    const zero = numeric(await cost.locator('line[data-zero]').getAttribute('y1'), 'the zero line', 'y1')
    const lineAboveBars = await cost.locator('svg.plot').evaluate(svg => {
      const line = svg.querySelector('line[data-zero]')!
      return [...svg.querySelectorAll('rect[data-value]')].every(bar =>
        (bar.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0)
    })
    expect(lineAboveBars).toBe(true)
    const rawParts = await cost.locator('rect[data-value]').evaluateAll((rects) => rects.map((r) => ({
      value: r.getAttribute('data-value'),
      y: r.getAttribute('y'),
      height: r.getAttribute('height')
    })))
    const parts = rawParts.map((p, i) => ({ value: numeric(p.value, `the bar ${i + 1}`), y: numeric(p.y, `the bar ${i + 1}`, 'y'), height: numeric(p.height, `the bar ${i + 1}`, 'height') }))
    for (const part of parts) {
      expect(part.y).toBeGreaterThanOrEqual(top - 0.1)
      expect(part.y + part.height).toBeLessThanOrEqual(bottom + 0.1)
      // a credit hangs below the zero line, a cost stands on it
      if (part.value < 0) expect(part.y).toBeGreaterThanOrEqual(zero - 0.1)
      else expect(part.y + part.height).toBeLessThanOrEqual(zero + 0.1)
    }
    if (mixed) expect(parts.some((p) => p.value > 0)).toBe(true)
    else expect(parts.every((p) => p.value < 0)).toBe(true)
    // the axis reaches below zero
    await expect(cost.locator('text.tick').filter({ hasText: /^[−-]\d/ }).first()).toBeAttached()
  }
})

test('F23 an option line keeps its option after a rename: off removes it, on adds it once', async ({ page }, testInfo) => {
  const start = periodStart(testInfo, 1)
  const proposed = today()
  await loggedIn(page, 'postgres')
  await energyPage(page)
  await settingsGroup(page)
  await page.getByRole('button', { name: 'Tarifperiode hinzufügen' }).click()
  await page.locator(`fieldset.energy-period[data-period="${proposed}"] [data-field$="/valid_from"] input`).fill(start)
  const period = page.locator(`fieldset.energy-period[data-period="${start}"]`)
  await period.locator(`[data-field="period/${start}/template/city"] select`).selectOption('Zürich')
  await period.locator(`[data-field="period/${start}/template/tariff"] select`).selectOption({ index: 1 })
  const rows = period.locator('[data-component]')
  const option = period.locator('fieldset.energy-options input[type="checkbox"]').first()
  await expect(rows.first()).toBeVisible()
  const without = await rows.count()
  const lastName = () => rows.last().locator('[data-field$="/name"] input')
  const names = async () => await period.locator('[data-component] [data-field$="/name"] input').evaluateAll((inputs) => inputs.map((i) => (i as HTMLInputElement).value))
  // on, renamed, off: the renamed line goes; on again: one line under the option's name
  await option.click()
  await expect(option).toBeChecked()
  await expect(rows).toHaveCount(without + 1)
  await lastName().fill('Rabatt Leistungsbegrenzung')
  await option.click()
  await expect(option).not.toBeChecked()
  await expect(rows).toHaveCount(without)
  expect(await names()).not.toContain('Rabatt Leistungsbegrenzung')
  await option.click()
  await expect(option).toBeChecked()
  await expect(rows).toHaveCount(without + 1)
  await expect(lastName()).toHaveValue('Option Netzdienliche Leistungsbegrenzung')
  // the name the user gives stays through a save and a reload, and the option still knows its line
  await lastName().fill('Rabatt')
  await waitForAutosave(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await page.reload()
  await expect(rows).toHaveCount(without + 1)
  await expect(lastName()).toHaveValue('Rabatt')
  await expect(option).toBeChecked()
  expect((await names()).filter((n) => n === 'Rabatt')).toHaveLength(1)
  await option.click()
  await expect(option).not.toBeChecked()
  await expect(rows).toHaveCount(without)
  await waitForAutosave(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await page.reload()
  await expect(rows).toHaveCount(without)
  await expect(option).not.toBeChecked()
  const stored = await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()
  expect(stored.settings.periods[0].components.some((c: { name: string, option?: string }) => c.option !== undefined || c.name === 'Rabatt')).toBe(false)
})

test('F23 costs without a price the AIL dynamic tariff leaves for the user are marked partial until it is entered', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  // the stored selection of the AIL dynamic tariff with its fixed levies only
  const ail = tariffWithHeaterRatings()
  const period = ail.periods[0] as Record<string, unknown>
  Object.assign(period, {
    time_of_use: false,
    high_windows: [],
    components: [{ name: 'Contributo federale per le energie rinnovabili', price: 2.3, price_low: 2.3 }],
    template: { data: '2026-12-01', city: 'Lugano', utility: 'AIL SA (Aziende Industriali di Lugano)', tariff: 'dynamic (four daily bands)', product: 'Casa & PMI dinamica (base)', options: [], source: '' }
  })
  expect((await page.request.post(`${base('postgres')}/api/energy/settings`, { headers, data: ail })).status()).toBe(200)
  await energyPage(page)
  await expect(tariffLink(page)).toHaveCount(0)
  await expect(tariffDetails(page)).toHaveCount(0)
  expect((await shownReport(page)).partial).toEqual(expect.arrayContaining([
    expect.objectContaining({ name: 'Casa & PMI dinamica (base)', valid_from: '2026-01-01' }),
    expect.objectContaining({ name: 'Tariffa trasporto (Utilizzo rete), dynamic' })
  ]))
  const totalChf = page.locator('table.energy-costs tr[data-consumer="total"] [data-field="chf"]')
  await expect(totalChf).toHaveAttribute('data-partial', 'true')
  await expect(page.locator('table.energy-costs').getByRole('columnheader', { name: 'Kosten', exact: true })).toBeVisible()
  await expect(page.locator('table.energy-costs')).not.toContainText('unvollständig')

  // the settings name both prices, explain the tariff in its three paragraphs, and add a line for each
  await settingsGroup(page)
  const settings = page.locator('fieldset.energy-period[data-period="2026-01-01"]')
  const note = settings.locator('[data-energy="dynamic"]')
  await expect(note.locator(':scope > p')).toHaveCount(3)
  await expect(note.locator(':scope > p').first()).toContainText('Bei diesem AIL-Tarif')
  const add = settings.locator('li[data-by-hand] button')
  await expect(add).toHaveCount(2)
  const before = await settings.locator('[data-component]').count()
  await add.first().click()
  await settings.locator('li[data-by-hand] button').first().click()
  await expect(settings.locator('li[data-by-hand] [data-energy="by_hand_present"]')).toHaveCount(2)
  await expect(settings.locator('[data-component]')).toHaveCount(before + 2)
  // a price of zero is a price: the lines stay at 0 and the costs count as complete
  await waitForAutosave(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  const stored = await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()
  const manualPrices = stored.settings.periods[0].components.filter((c: { by_hand?: string }) => c.by_hand !== undefined)
  expect(manualPrices).toMatchObject([
    { by_hand: 'Casa & PMI dinamica (base)', price: 0, price_low: 0 },
    { by_hand: 'Tariffa trasporto (Utilizzo rete), dynamic', price: 0, price_low: 0 }
  ])
  await energyPage(page)
  await expect(page.locator('table.energy-costs')).toBeVisible()
  await expect(page.locator('[data-energy="partial"]')).toHaveCount(0)
  await expect(page.locator('table.energy-costs').getByRole('columnheader', { name: 'Kosten', exact: true })).toBeVisible()
  expect(numeric(await totalChf.getAttribute('data-value'), 'cost at the complete tariff')).toBeGreaterThan(0)
  await expect(page.locator('table.energy-costs tfoot [data-partial]')).toHaveCount(0)
})

test('F23 energy costs link to the tariff settings when no tariff is configured', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const original = (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  const hint = page.locator('[data-energy="tariff_setup"]')
  try {
    await store(page, { ...original, periods: [] })
    await energyPage(page)
    await expect(page.locator('table.energy-costs')).toBeVisible()
    await expect(hint).toContainText('Es sind keine Stromtarife konfiguriert.')
    await hint.getByRole('link', { name: 'Energieeinstellungen öffnen' }).click()
    await expect(page).toHaveURL(/\/settings#energy$/)
    const heading = page.getByRole('heading', { level: 2, name: 'Energiekosten' })
    await expect(heading).toBeFocused()
    await expect(heading).toBeInViewport()
    await expect(page.locator('header.top')).toBeInViewport({ ratio: 1 })
    expect(await page.evaluate(() => window.scrollY)).toBe(0)

    const zero = tariff()
    zero.periods[0].components.forEach(component => { component.price = 0; component.price_low = 0 })
    zero.periods[0].fees.forEach(fee => { fee.amount = 0 })
    await store(page, zero)
    await energyPage(page)
    await expect(page.locator('table.energy-costs')).toBeVisible()
    await expect(hint).toHaveCount(0)
  } finally {
    await store(page, original)
  }
})

test('F23 without recording the energy view names the reason', async ({ page }) => {
  await loggedIn(page, 'live')
  await energyPage(page)
  await expect(page.locator('[data-energy="inactive"]')).toBeVisible()
  await expect(page.locator('table.energy-costs')).toHaveCount(0)
})

test('F23 an unresolved VAT choice explains the charge in the tariff details', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const original = (await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings
  try {
    const settings = tariffWithHeaterRatings()
    settings.periods[0].vat_included = false
    // An omitted VAT field denotes the ordinary taxable rate. A supplier can leave it undecided.
    Object.assign(settings.periods[0].components[0], { vat: null })
    await store(page, settings)
    const saved = await (await page.request.get(base('postgres') + '/api/energy/settings')).json()
    expect(saved.settings.periods[0].components[0].vat).toBeNull()
    await energyPage(page)
    expect((await shownReport(page)).vat_unchecked).toBe(true)
    await expect(tariffDetails(page)).toHaveCount(0)
    await expect(tariffLink(page)).toHaveCount(0)
    const labels: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
    await settingsGroup(page)
    const period = page.locator('#energy fieldset.energy-period[data-period="2026-01-01"]')
    await expect(period.locator('[data-field$="/vat_included"] input')).not.toBeChecked()
    for (const suffix of ['/days', '/price', '/interval']) {
      const field = period.locator(`[data-field$="${suffix}"]`)
      await expect(field).toBeVisible()
      await expect(field.locator('button.help')).toHaveCount(0)
    }
    const taxHelp = period.locator('[data-field$="/vat_included"] button.help')
    await taxHelp.click()
    await expect(page.locator('.popover:not([hidden]) .help-text')).toContainText(helpParts(labels['help.energy.field_vat_included'])[0])
    await page.keyboard.press('Escape')
    await expect(taxHelp).toBeFocused()
  } finally {
    await store(page, original)
  }
})

/** A row of the cost table by its consumer code. */
const row = (page: Page, code: string) => page.locator(`table.energy-costs tr[data-consumer="${code}"]`)

/**
 * The number in the attribute `data-value` of a cell: the attribute is present, not blank and a finite number. Zero and negative
 * values are valid; a missing attribute is no zero, so an absent value never satisfies a sum.
 */
function numeric (raw: string | null, what: string, attribute = 'data-value'): number {
  if (raw === null || raw.trim() === '') throw new Error(`${what}: the attribute ${attribute} is missing or blank`)
  const value = Number(raw)
  if (!Number.isFinite(value)) throw new Error(`${what}: the attribute ${attribute} is no finite number: ${raw}`)
  return value
}


/** Exact chart amounts by stable source, across the displayed intervals. */
async function chartAmounts (chart: Locator, projected: boolean): Promise<Map<string, number>> {
  const selector = projected ? 'rect[data-value][data-projected]' : 'rect[data-value]:not([data-projected])'
  const amounts = await chart.locator(selector).evaluateAll(bars => {
    const sums = new Map<string, number>()
    for (const bar of bars) {
      const key = bar.getAttribute('data-series')
      if (!key) throw new Error('Missing energy series key')
      sums.set(key, (sums.get(key) ?? 0) + Number(bar.getAttribute('data-value')))
    }
    return [...sums.entries()]
  })
  return new Map(amounts)
}

function sourceField(field: string): keyof Amounts {
  const key = field.replace(/^(kwh|chf)_projected$/, 'projected_$1')
  if (!['kwh', 'chf', 'projected_kwh', 'projected_chf'].includes(key)) throw Error('Unknown amount ' + field)
  return key as keyof Amounts
}
const reportNumber = (value: unknown): number => {
  if (typeof value !== 'number' || !Number.isFinite(value)) throw Error('Missing or invalid report amount')
  return value
}
async function amount(page: Page, code: string, field: string): Promise<number> {
  const { total } = await shownReport(page)
  return reportNumber((code === 'total' ? total : total.consumers[code])?.[sourceField(field)])
}
async function column(page: Page, field: string): Promise<{ parts: number[], total: number }> {
  const { total, consumers } = await shownReport(page)
  const key = sourceField(field)
  const parts = consumers.filter(c => !['other', 'heating', 'cooling'].includes(c) && total.consumers[c])
    .map(c => reportNumber(total.consumers[c][key]))
  if (total.consumers.other) parts.push(reportNumber(total.consumers.other[key]))
  parts.push(reportNumber(total[`shared_${key}`]))
  if (key === 'chf') parts.push(total.fees_unallocated_chf)
  if (key === 'projected_chf') parts.push(total.projected_fees_unallocated_chf)
  return { parts, total: reportNumber(total[key]) }
}

test('F24 control: a missing, blank or non-numeric amount fails the helpers of the cost table, zero and negative amounts pass', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  const cell = row(page, 'total').locator('[data-field="kwh"]')
  await expect(cell).toBeAttached()
  const read = async () => numeric(await cell.getAttribute('data-value'), 'summary amount')
  const set = async (value: string | null): Promise<void> => cell.evaluate((el, v) => { if (v === null) el.removeAttribute('data-value'); else el.setAttribute('data-value', v) }, value)
  for (const value of [null, '', '   ', 'abc', 'Infinity']) {
    await set(value)
    await expect(read()).rejects.toThrow(/missing or blank|no finite number/)
  }
  for (const value of ['0', '-2.5']) {
    await set(value)
    expect(await read()).toBe(Number(value))
  }
  for (const invalid of [undefined, null, '', NaN, Infinity]) expect(() => reportNumber(invalid)).toThrow()
  for (const valid of [0, -2.5]) expect(reportNumber(valid)).toBe(valid)
})

/** Shows a day, a month, a year or the range, and waits for the table of that span. */
async function showSpan (page: Page, name: string): Promise<void> {
  const table = page.locator('table.energy-costs')
  const before = await table.getAttribute('data-range')
  await page.getByRole('button', { name, exact: true }).click()
  await expect(page.getByRole('button', { name, exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => await table.getAttribute('data-range'), { timeout: 30_000 }).not.toBe(before)
}

type Amounts = { kwh: number, chf: number, projected_kwh: number, projected_chf: number }
type ShownRow = Amounts & { fees_chf: number, fees_unallocated_chf: number, projected_fees_unallocated_chf: number,
  shared_kwh: number, shared_chf: number, shared_projected_kwh: number, shared_projected_chf: number,
  consumers: Record<string, Amounts & {fee_chf: number, energy_chf: number, modelled_kwh?: number, modelled_chf?: number,
    possible_kwh?: number, projected_possible_kwh?: number}> }
type ShownReport = { from: string, to: string, consumers: string[], total: ShownRow, rows: ShownRow[],
  partial: { name: string, valid_from: string }[], vat_unchecked: boolean, assumed_from?: string,
  heater_hours_without_power: Record<string, number>, tariffs: boolean }

/** A breakdown must account for the entire installation in each displayed interval. */
function needsInstallationTotal (report: ShownReport, field: 'kwh' | 'chf'): boolean {
  const consumers = report.consumers.filter(code => code !== 'other')
  return report.rows.some(row => ([field, `projected_${field}`] as const).some(source => {
    const fee = source === 'chf' ? row.fees_unallocated_chf : source === 'projected_chf' ? row.projected_fees_unallocated_chf : 0
    const assigned = consumers.reduce((sum, code) => sum + (row.consumers[code]?.[source] ?? 0), fee)
    return Math.abs(assigned - row[source]) > 1e-8
  }))
}

/** Reloads the energy page and opens its annual report. */
async function openAnnualReport (page: Page): Promise<void> {
  await page.reload()
  await showSpan(page, '1 Jahr')
  await shownReport(page)
}

test('F24 electricity and costs follow the named circuits in exclusive and simultaneous operation', async ({ page }) => {
  test.setTimeout(600_000)
  await fake('config', 'POST', { unit: '1/1', config: { label: '50: Pool Anforderung extern', enabled: true } })
  await fake('config', 'POST', { unit: '1/2', config: { label: 'Heizen/Kühlen ', enabled: true } })
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
  const charts = page.locator('section.energy-page figure[data-chart]')
  const names = { circuit_1_1: '50: Pool Anforderung extern', circuit_1_2: '60: Heizen/Kühlen' }
  const pool = page.getByRole('group', { name: names.circuit_1_1, exact: true })
  await expect(pool.getByRole('spinbutton', { name: /Schwimmbad Temperatur Sollwert/ })).toBeEditable()
  await expect(pool.getByRole('button', { name: 'Senden', exact: true })).toHaveCount(0)
  const nowSeconds = () => Math.floor(Date.now() / 1000)
  const recordedStates = async (from: number, expected: number[]): Promise<void> => {
    const keys = ['1/1/5003', '1/2/5003']
    await expect.poll(async () => {
      const answer = await page.request.get(`${base('postgres')}/api/history?series=${keys.join(',')}&from=${from}&to=${nowSeconds()}`)
      const { series } = await answer.json() as { series: Record<string, { v: number }[]> }
      return keys.map(key => series?.[key]?.at(-1)?.v)
    }, { timeout: 90_000 }).toEqual(expected)
  }
  /** Checks the recorded amounts of this phase, after the recorder has seen the new circuit states. */
  const recorded = async (growing: string[], steady: string[]): Promise<void> => {
    const from = nowSeconds()
    await expect(async () => {
      const response = await page.request.get(`${base('postgres')}/api/energy/report?since=${from}&until=${nowSeconds()}&step=hour`)
      expect(response.ok()).toBe(true)
      const { report } = await response.json() as { report: ShownReport }
      expect(report.total.kwh).toBeGreaterThan(0)
      for (const code of growing) expect(report.total.consumers[code]?.kwh ?? 0, `${code} uses energy in the phase`).toBeGreaterThan(0)
      for (const code of steady) expect(report.total.consumers[code]?.kwh ?? 0, `${code} uses no energy in the phase`).toBeCloseTo(0, 6)
    }).toPass({ timeout: 90_000 })
  }
  /** The chart shows the recorded circuit amount, or the installation total if a breakdown would omit electricity. */
  const listed = async (code: string, name: string): Promise<void> => {
    const [reply] = await Promise.all([
      page.waitForResponse(r => r.ok() && r.url().includes('/api/energy/report?') && new URL(r.url()).searchParams.get('step') === 'month'),
      openAnnualReport(page)
    ])
    const { report } = await reply.json() as { report: ShownReport & {
      projection: { pool_inputs: Record<string, { control: string }>, circuit_inputs?: Record<string, unknown> }
    } }
    expect(report.projection.pool_inputs.circuit_1_1.control).toBe('external')
    expect(report.projection.circuit_inputs?.circuit_1_1).toBeUndefined()
    await expect(page.locator('table.energy-costs')).toHaveAttribute('data-range', `${report.from} ${report.to}`)
    await expect(charts).toHaveCount(2)
    await expect(row(page, code).locator('th')).toHaveText(name)
    for (const [chart, field, unit, precision] of [[charts.nth(0), 'chf', 'CHF', 2], [charts.nth(1), 'kwh', 'kWh', 1]] as const) {
      const whole = needsInstallationTotal(report, field)
      const label = whole ? german['energy.system_consumption'] : name
      const total = whole ? report.total[field] : report.total.consumers[code][field]
      await expect(chart.locator('.legend')).toHaveCount(0)
      await expect(async () => {
        const own = (await chartAmounts(chart, false)).get(`report/${field}/${whole ? 'total' : code}`)
        expect(own, `${label} in the ${unit} chart`).toBeDefined()
        expect(own!).toBeCloseTo(total, precision)
      }).toPass({ timeout: 5000 })
    }
  }

  // circuit 50 heats alone: what is recorded from then on is its own
  const exclusiveSince = nowSeconds()
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 0 })
  await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
  await recordedStates(exclusiveSince, [1, 0])
  await recorded(['circuit_1_1'], ['circuit_1_2', 'heating'])
  await listed('circuit_1_1', names.circuit_1_1)
  for (const name of Object.values(names)) {
    await expect(page.getByRole('navigation', { includeHidden: true }).getByRole('link', { name, includeHidden: true })).toBeAttached()
  }
  // An inactive circuit remains listed only when an earlier case recorded it.
  const now = Math.floor(Date.now() / 1000)
  const historical = await (await page.request.get(`${base('postgres')}/api/history?series=1/3/5003&from=${now - 86400}&to=${now + 60}`)).json()
  await expect(row(page, 'circuit_1_3')).toHaveCount(historical.series['1/3/5003']?.length > 0 ? 1 : 0)

  // Both branches now draw heat. The recorder assigns an amount to each circuit.
  await fake('values', 'POST', { unit: '1/1', id: 1001, value: 39 })
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: 34 })
  await fake('values', 'POST', { unit: '1/2', id: 1001, value: 33 })
  await fake('values', 'POST', { unit: '1/2', id: 1002, value: 30 })
  const simultaneousSince = nowSeconds()
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 1 })
  await recordedStates(simultaneousSince, [1, 1])
  await recorded(['circuit_1_1', 'circuit_1_2'], ['heating'])
  await expect(row(page, 'circuit_1_2').locator('th')).toHaveText(names.circuit_1_2)
  await expect(charts).toHaveCount(2)
  for (const chart of await charts.all()) await expect(chart.locator('thead')).not.toContainText(/nicht aufgeteilt/i)
  const { parts, total } = await column(page, 'kwh')
  expect(parts.reduce((a, b) => a + b, 0)).toBeCloseTo(total, 4)

  // A failed return sensor still gives both active circuits an estimated amount.
  await fake('values', 'POST', { unit: '1/2', id: 1002, value: -273.15 })
  await recorded(['circuit_1_1', 'circuit_1_2'], ['heating'])
  for (const shared of ['heating', 'cooling']) await expect(row(page, shared)).toHaveCount(0)
  for (const [code, name] of Object.entries(names)) {
    const circuit = row(page, code)
    await expect(circuit.getByRole('link')).toHaveText(name)
    for (const field of ['kwh', 'chf'] as const) {
      const result = circuit.locator(`[data-field="${field}"]`)
      await expect(result).toContainText(field === 'kwh' ? 'kWh' : 'CHF')
      const assigned = await amount(page, code, field)
      expect(assigned).toBeGreaterThan(0)
      const projected = await amount(page, code, `${field}_projected`)
      expect(numeric(await result.getAttribute('data-value'), name)).toBeCloseTo(assigned + projected, 6)
    }
  }
  const after = await column(page, 'kwh')
  expect(after.parts.reduce((a, b) => a + b, 0)).toBeCloseTo(after.total, 4)
  await expect(page.locator('.energy-circuit-history')).toHaveCount(0)
  const link = row(page, 'circuit_1_1').getByRole('link')
  const destination = new URL((await link.getAttribute('href'))!, page.url())
  const series = '1/1/5003'
  const matchesHistory = (url: URL) => url.pathname === '/api/history'
    && url.searchParams.get('series') === series && url.searchParams.has('whole_intervals')
  const pages: Array<Promise<{ resolution: string, incomplete: string[], series: Record<string, Array<{ t: number, v: number | null, min?: number, max?: number }>> }>> = []
  page.on('response', reply => {
    if (reply.ok() && matchesHistory(new URL(reply.url()))) pages.push(reply.json())
  })
  const response = page.waitForResponse(r => matchesHistory(new URL(r.url())) && r.ok())
  await link.click()
  await expect(page).toHaveURL(destination.href)
  await expect(page.locator('.unit[data-unit="1/1"] details.energy-circuit-history')).toHaveAttribute('open')
  const historyReply = await response
  const interval = new URL(historyReply.url()).searchParams
  expect(interval.get('series')).toBe(series)
  expect(interval.get('from')).toBe(destination.searchParams.get('from'))
  const report = (await (await page.request.get(`${base('postgres')}/api/energy/report?from=${zurichDay(0).slice(0,4)}-01-01&to=${zurichDay(0).slice(0,4)}-12-31&step=month`)).json()).report
  expect(Number(interval.get('from'))).toBe(report.total.start)
  expect(Number(interval.get('to'))).toBeLessThanOrEqual(Math.floor(Date.now() / 1000))
  const shown = page.locator(`table[data-history-series="${series}"]`)
  await expect(shown).toBeVisible()
  const histories = await Promise.all(pages)
  const expected: Array<{time: number, state: string}> = []
  for (const history of histories) for (const p of history.series[series]) {
    expect(p.t).toBeGreaterThanOrEqual(Number(interval.get('from')))
    expect(p.t).toBeLessThan(Number(interval.get('to')))
    let state: string
    if (p.v === null) state = german['energy.circuit_history_gap']
    else if (p.min != null && p.max != null && p.min < p.max) state = german['energy.circuit_history_mixed']
    else {
      const value = p.min != null && p.min === p.max ? p.min
        : history.resolution === 'raw' && p.min == null && p.max == null ? p.v : null
      state = value !== null && [0, 1, 2].includes(value) ? String(value) : german['energy.circuit_history_unknown']
    }
    if (expected.at(-1)?.state !== state) expected.push({time: p.t, state})
  }
  const rows = shown.locator('tbody tr')
  await expect(shown.getByRole('columnheader')).toHaveText([german['energy.from'], german['energy.to'], german['table.state']])
  await expect(rows).toHaveCount(expected.length)
  const rendered = await rows.evaluateAll(nodes => nodes.map(tr => ({
    time: Number(tr.getAttribute('data-at')), until: Number(tr.getAttribute('data-until')),
    state: tr.getAttribute('data-state-code') ?? tr.lastElementChild?.textContent
  })))
  expect(rendered).toEqual(expected.map((state, index) => ({ ...state, until: expected[index + 1]?.time ?? Number(interval.get('to')) })))
  if (histories.some(history => history.incomplete.includes(series))) await expect(page.locator('.energy-circuit-history').getByText(german['energy.circuit_history_gap']).first()).toBeVisible()
})

test('F24 the circuit history continues past the server point limit without losing transitions', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const endpoint = root + '/api/settings'
  const save = async (value: string | null) => page.request.post(endpoint, {
    headers: { 'x-csrf-token': await csrf(page, root) },
    data: { operating: { HISTORY_MAX_POINTS: value } }
  })
  await page.goto(root + '/settings?all')
  const limit = page.locator('[data-setting="HISTORY_MAX_POINTS"]')
  const field = limit.locator('input')
  await expect(field).toBeEnabled()
  const previous = await limit.getAttribute('data-source') === 'dialog' ? await field.inputValue() : null
  const from = Math.floor(Date.now() / 1000) - 3 * 3600
  const points = Array.from({ length: 24 }, (_, index) => ({ t: from + index, v: index % 3 }))
  const to = from + points.length
  const key = '1/1/5003'
  const rows = points.map(({ t, v }) => `('${key}',${t},${v})`).join(',')
  let inserted = false
  try {
    expect((await save('10')).ok()).toBe(true)
    // Recorder input for this test's past interval. The HTTP response and browser use the actual database.
    await postgresSql(`INSERT INTO history_raw (series, t, v) VALUES ${rows}`)
    inserted = true
    const first = page.waitForResponse(response => {
      const url = new URL(response.url())
      return url.pathname === '/api/history' && url.searchParams.get('series') === key
        && url.searchParams.get('from') === String(from)
    })
    await page.goto(`${root}/unit/1/1?from=${from}&to=${to}#circuit-history`)
    const response = await first
    expect(response.ok()).toBe(true)
    const partial = await response.json()
    expect(partial.series[key].map(({ t, v }: { t: number, v: number }) => ({ t, v }))).toEqual(points.slice(0, 10))
    expect(partial.next).toBe(points[10].t)
    const table = page.locator(`table[data-history-series="${key}"]`)
    const shown = () => table.locator('tbody tr').evaluateAll(nodes => nodes.map(row => ({
      t: Number(row.getAttribute('data-at')),
      v: Number(row.getAttribute('data-state-code')),
      end: Number(row.getAttribute('data-until'))
    })))
    const expected = points.map(({ t, v }) => ({ t, v, end: t + 1 }))
    await expect(table.locator('tbody tr')).toHaveCount(points.length)
    expect(await shown()).toEqual(expected)
    const firstRow = table.locator('tbody tr').first().locator('td')
    const exactTime = new Intl.DateTimeFormat('en-GB', {
      timeZone: 'Europe/Zurich', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23'
    })
    await expect(firstRow.nth(0)).toContainText(exactTime.format(new Date(from * 1000)))
    await expect(firstRow.nth(1)).toContainText(exactTime.format(new Date((from + 1) * 1000)))

    await page.goto(`${root}/unit/1/1?from=${from - 3 * 86400}&to=${to}#circuit-history`)
    await expect(table).toBeVisible()
    expect((await shown()).filter(({ t }) => t >= from)).toEqual(expected)

    const date = page.locator('.energy-circuit-history .history-dates input').nth(1)
    const today = zurichDay(0)
    await expect(date).toHaveAttribute('max', today)
    await Promise.all([
      page.waitForURL(url => Number(url.searchParams.get('to')) < from),
      date.fill(zurichDay(-2))
    ])
    const earliestEnd = Math.floor(Date.now() / 1000) + 1
    const request = page.waitForRequest(query => {
      const url = new URL(query.url())
      return url.pathname === '/api/history' && url.searchParams.has('state_cursor') && Number(url.searchParams.get('to')) >= earliestEnd
    })
    await date.fill(today)
    const end = Number(new URL((await request).url()).searchParams.get('to'))
    expect(end).toBeLessThanOrEqual(Math.floor(Date.now() / 1000) + 1)
    await expect(table).toBeVisible()
  } finally {
    if (inserted) await postgresSql(`DELETE FROM history_raw WHERE series = '${key}' AND t >= ${from} AND t < ${to}`)
    expect((await save(previous)).ok()).toBe(true)
  }
})

test('F24 heat pump electricity with uncertain use remains in the total and never becomes a consumer', async ({ page }) => {
  let publishRound: ((at: number) => void) | undefined
  await page.routeWebSocket('**/api/live', browser => {
    publishRound = at => browser.send(JSON.stringify({ at, readings: {} }))
  })
  await loggedIn(page, 'postgres')
  // The recorder retains pump electricity under "other" when a tank temperature rise
  // coincides with the tank heater and the pump supplies no charging signal.
  let knownHotWater = 0
  let confirmedCharging = false
  let recalculating = false
  await page.route('**/api/energy/report?**', async route => {
    const response = await route.fetch()
    const envelope = await response.json()
    envelope.recalculating = recalculating
    const report = envelope.report
    report.consumers = ['circuit_1_1', 'circuit_1_2', 'hot_water', 'heater_hot_water', 'other']
    report.tariffs = true
    report.heater_hours_without_power = {}
    for (const [index, r] of [report.total, ...report.rows].entries()) {
      const accounted = index === 0 || index === report.rows.length
      const value = { kwh: accounted ? 1.13 : 0, chf: accounted ? 0.34 : 0,
        projected_kwh: accounted ? 0.52 : 0, projected_chf: accounted ? -0.11 : 0 }
      const metered = (kwh: number) => ({ kwh: accounted ? kwh : 0, chf: accounted ? kwh / 5 : 0, projected_kwh: 0, projected_chf: 0 })
      const entry = (amount: typeof value) => ({ ...amount, energy_chf: amount.chf, fee_chf: 0, untariffed_kwh: 0, high_kwh: amount.kwh, low_kwh: 0 })
      const hotWater = metered(knownHotWater)
      if (confirmedCharging) {
        hotWater.kwh += value.kwh
        hotWater.chf += value.chf
        hotWater.projected_kwh = value.projected_kwh
        hotWater.projected_chf = value.projected_chf
      }
      Object.assign(r, value, { kwh: value.kwh + metered(5).kwh, chf: value.chf + metered(5).chf, partial: false,
        consumers: { circuit_1_1: entry(metered(4 - knownHotWater)), circuit_1_2: entry(metered(0)),
          hot_water: entry(hotWater), heater_hot_water: { ...entry(metered(1)), hours: accounted ? 1 : 0 }, other: entry(confirmedCharging ? metered(0) : value) },
        fees_unallocated_chf: 0, projected_fees_unallocated_chf: 0,
        shared_kwh: 0, shared_chf: 0, shared_projected_kwh: 0, shared_projected_chf: 0,
        projected_seconds: accounted ? 300 : 0 })
    }
    await route.fulfill({ response, json: envelope })
  })
  await energyPage(page)
  await expect(row(page, 'other')).toHaveCount(0)
  await expect(row(page, 'circuit_1_2')).toHaveCount(0)
  await expect(row(page, 'circuit_1_1').locator('[data-field="kwh"]')).toHaveAttribute('data-partial', 'true')
  await expect(row(page, 'hot_water')).toHaveCount(0)
  expect((await shownReport(page)).total.consumers.hot_water.chf).toBe(0)
  const heater = row(page, 'heater_hot_water')
  await expect(heater.locator('[data-field="kwh"]')).toHaveAttribute('data-value', '1')
  await expect(heater.locator('[data-field="chf"]')).toHaveAttribute('data-value', '0.2')
  await expect(heater.locator('[data-partial]')).toHaveCount(0)
  for (const field of ['kwh_share', 'chf_share']) {
    await expect(row(page, 'circuit_1_1').locator(`[data-field="${field}"]`)).toHaveText('80%')
    await expect(heater.locator(`[data-field="${field}"]`)).toHaveText('20%')
    await expect(row(page, 'total').locator(`[data-field="${field}"]`)).toHaveText('100%')
  }
  expect((await shownReport(page)).total.consumers.other).toMatchObject({ kwh: 1.13, chf: 0.34, projected_kwh: 0.52, projected_chf: -0.11 })
  await expect(page.locator('[data-energy="pump_use"]')).toHaveCount(0)
  for (const [field, value] of Object.entries({ kwh: 6.13, chf: 1.34, kwh_projected: 0.52, chf_projected: -0.11 })) {
    const checked = await column(page, field)
    expect(checked.parts.reduce((s, v) => s + v, 0)).toBeCloseTo(value, 8)
    expect(checked.total).toBeCloseTo(value, 8)
  }
  const charts = page.locator('.energy-page figure[data-chart]')
  await expect(charts).toHaveCount(2)
  for (const [index, sum] of [1.23, 6.65].entries()) {
    const chart = charts.nth(index)
    await expect(chart.locator('thead')).not.toContainText('Nicht zugeordnet')
    await expect(chart.locator('thead')).toContainText('Gesamte Anlage')
    const bars = await chart.locator('rect[data-value]').evaluateAll(nodes => nodes.map(n => Number(n.getAttribute('data-value'))))
    expect(bars.reduce((s, v) => s + v, 0)).toBeCloseTo(sum, 8)
  }
  knownHotWater = 2
  await page.reload()
  const dhw = row(page, 'hot_water')
  await expect(dhw.locator('[data-field="kwh"]')).toHaveAttribute('data-value', '2')
  await expect(dhw.locator('[data-field="chf"]')).toHaveAttribute('data-value', '0.4')
  for (const field of ['kwh', 'chf', 'kwh_share', 'chf_share']) {
    await expect(dhw.locator(`[data-field="${field}"]`)).toHaveAttribute('data-partial', 'true')
  }
  confirmedCharging = true
  publishRound = undefined
  await page.reload()
  for (const [index, projection] of [-0.11, 0.52].entries()) {
    const chart = charts.nth(index)
    await expect(chart.locator('thead th').filter({ hasText: /^Warmwasser$/ })).toHaveCount(1)
    await expect(chart.locator('thead')).not.toContainText('Hochrechnung')
    await expect(chart.locator('thead')).not.toContainText('Gesamte Anlage')
    const bars = await chart.locator('rect.projected[data-value]').evaluateAll(nodes => nodes.map(node => Number(node.getAttribute('data-value'))))
    expect(bars.reduce((sum, amount) => sum + amount, 0)).toBeCloseTo(projection, 8)
    const decimals = index === 0 ? 2 : 1
    const unit = index === 0 ? 'CHF' : 'kWh'
    const recorded = index === 0 ? 0.4 + 0.34 : 2 + 1.13
    const displayed = new Intl.NumberFormat('de-CH', { minimumFractionDigits: decimals, maximumFractionDigits: decimals })
      .format(recorded + projection)
    const projected = chart.locator('g.bar:has(rect.projected)').last()
    const offset = Number(await projected.getAttribute('data-column'))
    const slider = chart.getByRole('slider')
    await slider.press('End')
    const readout = chart.locator('[data-chart-readout] dl > div').filter({ has: page.locator('dt', { hasText: /^Warmwasser$/ }) })
    await expect(readout.locator('dd')).toHaveText(`${displayed} ${unit}`)
    expect(await slider.getAttribute('aria-valuetext')).toContain(`Warmwasser ${displayed} ${unit}`)
    await expect(slider).not.toHaveAttribute('aria-valuetext', /Hochrechnung/)
    await openChartTable(chart)
    await expect(chart.locator('tbody tr').nth(offset).locator('td[data-label="Warmwasser"]')).toHaveText(displayed)
    const downloadButton = chart.locator('[data-chart-download]')
    const activateDownload = async () => {
      if (index !== 0) return downloadButton.click()
      await expect.poll(() => !!publishRound).toBe(true)
      await downloadButton.hover()
      await downloadButton.focus()
      const control = await downloadButton.elementHandle()
      await page.mouse.down()
      try {
        const roundReport = page.waitForResponse(async response =>
          response.ok() && new URL(response.url()).pathname === '/api/energy/report' &&
          (await response.json()).recalculating === true
        )
        recalculating = true
        publishRound!(Math.floor(Date.now() / 1000) - 1)
        await roundReport
        await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
        await expect(page.locator('[data-energy="recalculating"]')).toHaveCount(0)
        expect(await control?.evaluate(element => element.isConnected)).toBe(true)
      } finally {
        await page.mouse.up()
        await control?.dispose()
      }
      await expect(page.locator('[data-energy="recalculating"]')).toBeVisible()
      await expect(downloadButton).toBeFocused()
    }
    const [download] = await Promise.all([page.waitForEvent('download'), activateDownload()])
    expect(await download.failure()).toBeNull()
    const csv = readFileSync(await download.path(), 'utf8')
    const csvRows = csv.trim().split('\r\n').map(line => line.split(','))
    const columns = csvRows[0].flatMap((heading, index) => heading === '"Warmwasser"' ? [index] : [])
    expect(columns).toHaveLength(1)
    expect(csvRows[offset + 1][columns[0]]).toBe(`"${displayed}"`)
    expect(csv).not.toMatch(/Hochrechnung/)
    await page.keyboard.press('Escape')
  }
  // An old recorder can supply a plant total without identifying every consumer.
  // Both the report and the card retain that total and the confirmed hot-water use.
  confirmedCharging = false
  await page.goto(base('postgres'))
  const overview = page.locator('.slot[data-card="cost"]')
  await expect(overview).toBeVisible()
  await expect(overview.locator('.card-heading h3')).toHaveText('Energiekosten')
  await expect(overview.locator('[data-series="report/chf/total"]')).toContainText(/1[.,]23\s+CHF/)
  await expect(overview.locator('[data-series="report/chf/hot_water"]')).toContainText(/0[.,]40\s+CHF/)
  await expect(overview.locator('[data-series$="/other"]')).toHaveCount(0)
  await expect(overview).not.toContainText('Nicht zugeordnet')
  await openChartMenu(overview)
  await overview.locator('[data-board-action="configure"]').click()
  const dialog = page.getByRole('dialog', { name: 'Bearbeiten' })
  const search = dialog.getByRole('searchbox')
  await search.fill('Gesamte Anlage')
  for (const unit of ['chf', 'kwh']) {
    await expect(dialog.locator(`[data-option] input[value="report/${unit}/total"]`)).toBeVisible()
  }
  await search.fill('Nicht zugeordnet')
  await expect(dialog.locator('[data-option] input[value$="/other"]')).toHaveCount(0)
  await page.keyboard.press('Escape')
})

test('F24 energy costs show one summary and omit weather, calibration and tariff details', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await energyPage(page)
  await expect(page.locator('table.energy-costs')).toBeVisible()
  await expect(page.locator('.energy-breakdown, table.energy-source-amounts, [data-energy="weather_inputs"], [data-energy="calibration_inputs"], [data-energy="tariff_details"]')).toHaveCount(0)
})

test('F24 invalid simulation fields block sending the last valid room setpoint', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const viewHeaders = { 'x-csrf-token': await csrf(page, root) }
  const before = await (await page.request.get(`${root}/api/view`)).json()
  const saved = await page.request.post(`${root}/api/view`, {
    headers: viewHeaders,
    data: { level: 'expert', layout: { circuits: { '1/1': { role: 'pool', pool_control: 'internal' } } } }
  })
  expect(saved.ok()).toBe(true)
  try {
    await page.reload()
    let releaseReport!: () => void
    const holdReport = new Promise<void>(release => { releaseReport = release })
    let releaseWriteReport!: () => void
    const holdWriteReport = new Promise<void>(release => { releaseWriteReport = release })
    const writes: string[] = []
    page.on('request', request => {
      if (request.method() === 'POST' && request.url().includes('/datapoints/')) writes.push(request.url())
    })
    await page.route('**/api/energy/report?**', async route => {
      const response = await route.fetch()
      const data = await response.json()
      data.report.projection.circuit_inputs.circuit_1_2 = {
        heat_target: 21, cool_target: 23, heat_limit: 15, cool_limit: 24
      }
      const simulation = JSON.parse(new URL(route.request().url()).searchParams.get('simulation') ?? '{}')
      const later = simulation.circuit_1_1?.pool_target === 26
      const duringWrite = simulation.circuit_1_1?.pool_target === 25
      const edited = simulation.circuit_1_2?.heat_target === 20 || simulation.circuit_1_1?.pool_target === 27
      if (edited) await holdReport
      if (duringWrite) await holdWriteReport
      data.report.projection.circuit_inputs.circuit_1_2.heat_limit = later ? 14 : 15
      data.report.projection.pool_inputs = { circuit_1_1: { control: 'internal', target: 28 } }
      data.report.total.kwh = duringWrite ? 41 : later ? 40 : edited ? 39 : 38
      data.report.total.projected_kwh = 0
      await route.fulfill({ response, json: data })
    })
    await energyPage(page)
    const circuit = page.locator('fieldset.energy-simulation[data-consumer="circuit_1_2"]')
    const target = circuit.getByRole('spinbutton', { name: /Raumtemperatur SOLL Heizen/i })
    const limit = circuit.getByRole('spinbutton', { name: /Heizgrenze/ })
    const total = page.locator('table.energy-costs tfoot [data-field="kwh"]')
    const send = circuit.getByRole('button', { name: 'Senden' })
    const pool = page.locator('fieldset.energy-simulation[data-consumer="circuit_1_1"]')
    const poolTarget = pool.getByRole('spinbutton')
    const poolSend = pool.getByRole('button', { name: 'Senden' })
    await expect(poolTarget).toHaveValue('28')
    try {
      await poolTarget.fill('27')
      await expect(poolSend).toBeEnabled()
      await poolTarget.fill('')
      await expect(poolSend).toBeDisabled()
      await target.fill('20')
      await expect(send).toBeEnabled()
      await target.fill('')
      await expect(target).toHaveAttribute('aria-invalid', 'true')
    } finally {
      releaseReport()
    }
    await expect(total).toHaveAttribute('data-value', '39')
    await expect(poolTarget).toHaveValue('')
    await expect(poolTarget).toHaveAttribute('aria-invalid', 'true')
    await expect(poolSend).toBeDisabled()
    await expect(target).toBeFocused()
    await expect(target).toHaveValue('')
    await expect(target).toHaveAttribute('aria-invalid', 'true')
    await expect(send).toBeDisabled()
    await poolTarget.fill('26')
    await expect(total).toHaveAttribute('data-value', '40')
    await expect(target).toHaveValue('')
    await expect(target).toHaveAttribute('aria-invalid', 'true')
    await expect(send).toBeDisabled()
    await target.fill('20')
    await expect(send).toBeEnabled()
    for (const invalid of ['31', '20.05']) {
      await target.fill(invalid)
      await expect(target, `invalid setpoint ${invalid}`).toHaveAttribute('aria-invalid', 'true')
      await expect(send).toBeDisabled()
      await target.fill('20')
      await expect(send).toBeEnabled()
    }
    await limit.fill('24')
    await expect(limit).toHaveAttribute('aria-invalid', 'true')
    await expect(send).toBeDisabled()
    await circuit.getByRole('button', { name: 'Reset' }).click()
    await expect(target).toHaveValue('21')
    await expect(limit).toHaveValue('14')
    await expect(send).toBeDisabled()
    expect(writes).toEqual([])

    let releaseWrite!: () => void
    const holdWrite = new Promise<void>(release => { releaseWrite = release })
    const poolWrite = '/api/units/1/1/datapoints/5801'
    await page.route(`**${poolWrite}`, async route => {
      if (route.request().method() !== 'POST') return route.continue()
      await holdWrite
      await route.fulfill({ json: {
        written: 25, reading: { state: 'value', value: 25, notes: [] }, readback_error: null, confirmed: true
      } })
    })
    const sent = page.waitForRequest(request => request.method() === 'POST' && request.url().endsWith(poolWrite))
    try {
      await poolTarget.fill('25')
      await poolSend.click()
      expect((await sent).postDataJSON()).toEqual({ value: 25 })
      releaseWriteReport()
      await expect(total).toHaveAttribute('data-value', '41')
      await expect(poolTarget).toBeDisabled()
      await expect(poolSend).toBeDisabled()
    } finally {
      releaseWriteReport()
      releaseWrite()
    }
    await expect(pool.locator('.write-outcome.success')).toBeVisible()
    await expect(poolSend).toBeDisabled()
    expect(writes.map(url => new URL(url).pathname)).toEqual([poolWrite])
  } finally {
    const restored = await page.request.post(`${root}/api/view`, {
      headers: viewHeaders,
      data: { level: before.level ?? 'standard', layout: before.layout ?? {} }
    })
    expect(restored.ok()).toBe(true)
  }
})

test('F24 hot water uses the reported setpoint and the entered cold water temperature', async ({ page }) => {
  await fake('panel', 'POST', { unit: '1007/1', id: 51131, value: 52 })
  await loggedIn(page, 'postgres')
  const writes: { path: string, body: unknown }[] = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().includes('/datapoints/')) writes.push({ path: new URL(r.url()).pathname, body: r.postDataJSON() }) })
  let sources = ['1007/1']
  let minimum = 40
  await page.route('**/api/energy/report?**', async route => {
    const response = await route.fetch()
    const data = await response.json()
    data.report.projection.hot_water_inputs = { target: 52, minimum, maximum: 65, sources, air_source: true }
    await route.fulfill({ response, json: data })
  })
  await energyPage(page)
  const group = page.getByRole('group', { name: 'Warmwasser', exact: true })
  const target = group.getByRole('spinbutton', { name: /Sollwert/ })
  const cold = group.getByRole('spinbutton', { name: /Kaltwasser/ })
  await expect(target).toHaveValue('52')
  await expect(cold).toHaveValue('')
  const send = group.getByRole('button', { name: 'Senden' })
  await expect(send).toBeVisible()
  await expect(send).toBeDisabled()
  await target.fill('49')
  await expect(send).toBeEnabled()
  const sent = page.waitForRequest(r => {
    const simulation = JSON.parse(new URL(r.url()).searchParams.get('simulation') ?? '{}')
    return simulation.hot_water?.hot_water_target === 49 && simulation.hot_water.cold_water === 10
  })
  await cold.fill('10')
  await sent
  await group.getByRole('button', { name: 'Reset' }).click()
  await expect(target).toHaveValue('52')
  await expect(cold).toHaveValue('')
  expect(writes).toEqual([])
  let releaseWrite!: () => void
  const holdWrite = new Promise<void>(release => { releaseWrite = release })
  const point = '/api/units/1007/1/datapoints/51131'
  const writing = page.waitForRequest(request => request.method() === 'POST' && request.url().endsWith(point))
  await page.route(`**${point}`, async route => {
    if (route.request().method() === 'POST') await holdWrite
    await route.continue()
  })
  try {
    await target.fill('49')
    await send.click()
    expect((await writing).postDataJSON()).toEqual({ value: 49 })
    minimum = 41
    await page.getByRole('button', { name: '7 Tage', exact: true }).click()
    await expect(target).toHaveAttribute('min', '41')
    await expect(target).toHaveValue('49')
    await expect(cold).toHaveValue('')
    await expect(target).toBeDisabled()
    await expect(send).toBeDisabled()
  } finally { releaseWrite() }
  await expect(group.locator('.write-outcome.success')).toBeVisible()
  await expect(send).toBeDisabled()
  expect(writes).toEqual([{ path: '/api/units/1007/1/datapoints/51131', body: { value: 49 } }])
  await target.fill('52')
  await send.click()
  await expect(group.locator('.write-outcome.success')).toContainText('52')
  await expect(send).toBeDisabled()
  expect(writes).toEqual([49, 52].map(value => ({ path: '/api/units/1007/1/datapoints/51131', body: { value } })))

  sources = ['1007/1', '1007/2']
  await page.reload()
  await expect(target).toHaveValue('52')
  await expect(send).toHaveCount(0)
  sources = ['1007/1']
  const matchesTarget = (url: URL) => url.pathname === '/api/units/1007/1/datapoints/51131'
  await page.route(matchesTarget, route => route.fulfill({ status: 404, json: { code: 'device_not_available' } }))
  const unavailable = page.waitForResponse(r => matchesTarget(new URL(r.url())) && r.status() === 404)
  await page.reload()
  await unavailable
  await expect(target).toHaveValue('52')
  await expect(send).toHaveCount(0)
  expect(writes).toHaveLength(2)
})

test('F24 the hot water simulator uses the saved name of its known datapoint', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const profile = root + '/api/view'
  const before = await (await page.request.get(profile)).json()
  const headers = { 'x-csrf-token': await csrf(page, root) }
  const alias = 'Solltemperatur Brauchwasser'
  try {
    expect((await page.request.post(profile, { headers, data: {
      level: before.level ?? 'standard',
      layout: { ...before.layout, labels: { ...before.layout?.labels, '1007/1/51131': alias } }
    } })).ok()).toBe(true)
    await page.route('**/api/energy/report?**', async route => {
      const response = await route.fetch()
      const data = await response.json()
      data.report.projection.hot_water_inputs = { target: 52, minimum: 40, maximum: 65, sources: ['1007/1'], air_source: true }
      await route.fulfill({ response, json: data })
    })
    await page.reload()
    await energyPage(page)
    const group = page.getByRole('group', { name: 'Warmwasser', exact: true })
    await expect(group.getByRole('spinbutton', { name: `${alias} (°C)`, exact: true })).toHaveValue('52')
  } finally {
    expect((await page.request.post(profile, { headers, data: { level: before.level ?? 'standard', layout: before.layout ?? {} } })).ok()).toBe(true)
  }
})

test('F24 an external pool and a house keep separate cost adjustments until each is reset', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.route('**/api/energy/report?**', async route => {
    const response = await route.fetch()
    const data = await response.json()
    data.report.projection.pool_inputs = { circuit_1_1: {
      target: 28, flow_target: 38, sensor: 0, hysteresis: 2, control: 'external', kw_per_degree: null
    } }
    await route.fulfill({ response, json: data })
  })
  const writes: string[] = []
  page.on('request', request => {
    if (request.method() === 'POST' && request.url().includes('/datapoints/')) writes.push(request.url())
  })
  try {
    await energyPage(page)
    const circuits = page.locator('fieldset.energy-simulation')
    const first = circuits.nth(0)
    const second = circuits.nth(1)
    await expect(second).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Kostenanpassung', exact: true })).toHaveCount(1)
    await expect(page.getByText('Verbrauch und Kosten im Detail', { exact: true })).toHaveCount(0)
    await expect(first.getByRole('button', { name: 'Senden' })).toHaveCount(0)
    await expect(first.getByRole('spinbutton')).toHaveCount(1)
    await expect(first.getByText(/Schwimmbad-Temperatursensor vorhanden/)).toHaveCount(0)
    await expect(first.getByText(/Vorlauftemperatur für die Schwimmbadheizung/)).toHaveCount(0)
    await expect(first.getByText(/Schwimmbad Temperatur Hysterese/)).toHaveCount(0)
    const firstInput = first.getByRole('spinbutton', { name: /Schwimmbad Temperatur Sollwert/i })
    const secondInput = second.getByRole('spinbutton', { name: /Heizgrenze/ })
    const original = [Number(await firstInput.inputValue()), Number(await secondInput.inputValue())]
    const changed = original.map(value => value > 5 ? value - 1 : value + 1)
    const edit = async (action: () => Promise<void>, count: number) => {
      const response = page.waitForResponse(r => {
        const url = new URL(r.url())
        return url.pathname.endsWith('/api/energy/report') && Object.keys(JSON.parse(url.searchParams.get('simulation') ?? '{}')).length === count
      })
      await action()
      const result = await response
      expect(result.ok()).toBe(true)
      const report = (await result.json()).report
      const cell = row(page, 'total').locator('[data-field="kwh"]')
      if (report.total.covered || report.total.kwh || report.total.projected_seconds || report.total.forecast_seconds || report.total.projected_kwh) {
        await expect.poll(async () => Number(await cell.getAttribute('data-value'))).toBeCloseTo(report.total.kwh + report.total.projected_kwh, 8)
      } else {
        await expect(cell).toHaveAttribute('data-state', 'missing')
      }
      return Object.values(JSON.parse(new URL(result.url()).searchParams.get('simulation') ?? '{}')) as Array<{ pool_target?: number; heat_limit: number }>
    }
    await edit(() => firstInput.fill(String(changed[0])), 1)
    const both = await edit(() => secondInput.fill(String(changed[1])), 2)
    expect(both.map(value => value.pool_target ?? value.heat_limit)).toEqual(changed)
    const remaining = await edit(() => first.getByRole('button', { name: 'Reset' }).click(), 1)
    expect(remaining.map(value => value.heat_limit)).toEqual([changed[1]])
    await expect(firstInput).toHaveValue(String(original[0]))
    await edit(() => second.getByRole('button', { name: 'Reset' }).click(), 0)
    await expect(secondInput).toHaveValue(String(original[1]))
  } finally {
    await page.unrouteAll({ behavior: 'wait' })
  }
  expect(writes).toEqual([])
})

test('F23 F28 the overview shows each selected period as energy and cost shares', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const settings = root + '/api/energy/settings'
  const profile = root + '/api/view'
  const headers = { 'x-csrf-token': await csrf(page, root) }
  const { settings: original } = await (await page.request.get(settings)).json()
  const previousView = await (await page.request.get(profile)).json()
  const dates = ['2018-04-02', '2018-04-03', '2018-04-04']
  const first = Date.parse(dates[0] + 'T00:00:00+02:00') / 1000
  const second = first + 86_400
  const zero = second + 86_400
  const end = zero + 86_400
  const range = `bucket >= ${first} AND bucket < ${end}`
  const consumerCodes = ['circuit_1_1', 'circuit_1_2', 'hot_water', 'heater_hot_water']
  expect(await postgresSql(`SELECT COUNT(*) FROM energy_quarter WHERE ${range}`)).toBe('0')
  await postgresSql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT stamp, code, CASE WHEN stamp < ${second} THEN 0.25 WHEN stamp < ${zero} THEN later ELSE 0 END, 900
    FROM generate_series(${first}, ${end - 900}, 900) AS stamp
    CROSS JOIN (VALUES ('circuit_1_1',0.5),('circuit_1_2',0.25),('hot_water',0.125),('heater_hot_water',0.0625)) AS usage(code,later)`)
  try {
    const tariff = { valid_from: dates[0], name: 'Strom', components: [{ name: 'Strom', price: 25 }],
      vat_included: true, vat_percent: 0, fees: [] }
    expect((await page.request.post(settings, { headers, data: {
      ...original, periods: [tariff], assignment: { ...original.assignment, heater_hot_water_kw: 1 }
    } })).ok()).toBe(true)
    const keys = ['chart:energy_day', 'chart:cost_day']
    expect((await page.request.post(profile, { headers, data: {
      level: 'standard', layout: { chosen: true, added: [keys[0]], circuits: {
        '1/1': { name: 'Pool', role: 'pool' },
        '1/2': { name: 'Haus', role: 'building' }
      } }
    } })).ok()).toBe(true)
    await page.goto(root)
    const card = (key: string) => page.locator(`[data-card="${key}"]`)
    const chooseDay = async (date: string) => {
      const period = page.locator('.overview .period-control')
      await period.locator('.period-date').click()
      const field = period.locator('.period-picker input[type="date"]')
      await field.fill(date)
      await field.press('Escape')
    }
    const checkPie = async (key: string, expected: number[], amounts: number[], total: string) => {
      const pie = card(key).locator('.pie-chart')
      await expect(pie.getByRole('img')).toBeVisible()
      await expect(pie.locator('[data-card-sum="footer"] dd')).toHaveText(total)
      const slices = pie.locator('svg [data-slice]')
      await expect(slices).toHaveCount(consumerCodes.length + 1)
      const first = pie.locator('.pie-legend > li').first()
      await expect(first).toHaveAttribute('data-pie-consumer', 'total')
      await expect(first).toContainText('Gesamte Anlage')
      await expect(first).toHaveAttribute('data-share', '50')
      expect(Number(await first.getAttribute('data-value'))).toBeCloseTo(amounts.reduce((sum, value) => sum + value, 0), 7)
      const percentages: number[] = []
      for (const [i, code] of consumerCodes.entries()) {
        const slice = pie.locator(`svg [data-slice="${code}"]`)
        const legend = pie.locator(`[data-pie-consumer="${code}"]`)
        await expect(slice).toBeAttached()
        await expect(legend).toContainText(['Pool', 'Haus', 'Warmwasser', 'Heizeinsatz Warmwasser'][i])
        const share = Number(await legend.getAttribute('data-share'))
        percentages.push(share)
        expect(Number(await legend.getAttribute('data-value'))).toBeCloseTo(amounts[i], 7)
      }
      expect(percentages.reduce((sum, share) => sum + share, 0)).toBe(50)
      expect(percentages.sort((a, b) => b - a)).toEqual(expected)
    }
    await chooseDay(dates[0])
    const costs = card('cost')
    const water = 'report/chf/hot_water'
    const waterRow = costs.locator(`[data-series="${water}"]`)
    for (const code of consumerCodes) {
      await expect(costs.locator(`[data-series="report/chf/${code}"]`)).toContainText(/6[.,]00\s+CHF/)
    }
    await expect(waterRow).toContainText('Warmwasser')
    await expect(waterRow).toContainText(/6[.,]00\s+CHF/)
    await openChartMenu(costs)
    await costs.locator('[data-board-action="configure"]').click()
    const dialog = page.getByRole('dialog', { name: 'Bearbeiten' })
    const selectedWater = dialog.locator(`[data-chosen-series="${water}"]`)
    await expect(selectedWater).toBeVisible()
    await selectedWater.locator('[data-series-action="remove"]').click()
    await expect(waterRow).toHaveCount(0)
    const search = dialog.getByRole('searchbox')
    await search.fill('Warmwasser')
    await dialog.locator(`[data-option] input[value="${water}"]`).check()
    await expect(selectedWater).toBeVisible()
    await dialog.getByRole('radio', { name: 'Kreisdiagramm' }).check()
    await page.keyboard.press('Escape')
    await checkPie('cost', [13, 13, 12, 12], [6, 6, 6, 6], '48.00 CHF')
    await openChartMenu(costs)
    await costs.locator('[data-board-action="configure"]').click()
    await dialog.getByRole('radio', { name: 'Zeitverlauf' }).check()
    await page.keyboard.press('Escape')
    await openChartTable(costs)
    const history = costs.locator('[data-chart-table-content]')
    await expect(history.locator('thead [data-edit-label="report/chf/total"]')).toHaveText('Gesamte Anlage')
    await expect(history.locator(`thead [data-edit-label="${water}"]`)).toHaveText('Warmwasser')
    await page.keyboard.press('Escape')
    await openChartMenu(costs)
    await costs.locator('[data-board-action="configure"]').click()
    await dialog.getByRole('radio', { name: 'Aktuelle Messwerte' }).check()
    await page.keyboard.press('Escape')
    await expect(waterRow).toContainText(/6[.,]00\s+CHF/)
    await openChartMenu(card(keys[0]))
    await card(keys[0]).locator('[data-board-action="configure"]').click()
    await dialog.getByRole('radio', { name: 'Kreisdiagramm' }).check()
    await expect(dialog.getByRole('searchbox')).toBeVisible()
    await page.keyboard.press('Escape')
    await checkPie(keys[0], [13, 13, 12, 12], [24, 24, 24, 24], '192.0 kWh')
    await page.getByRole('button', { name: 'Kachel hinzufügen' }).click()
    const picker = page.getByRole('dialog', { name: 'Kachel hinzufügen' })
    await picker.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
    await picker.getByRole('combobox', { name: 'Karte auswählen' }).selectOption(keys[1])
    await picker.getByRole('radio', { name: 'Kreisdiagramm' }).check()
    await picker.getByRole('button', { name: 'Hinzufügen', exact: true }).click()
    await checkPie(keys[1], [13, 13, 12, 12], [6, 6, 6, 6], '48.00 CHF')
    await chooseDay(dates[1])
    await checkPie(keys[0], [27, 13, 7, 3], [48, 24, 12, 6], '180.0 kWh')
    await checkPie(keys[1], [27, 13, 7, 3], [12, 6, 3, 1.5], '45.00 CHF')
    const pies = page.locator('section.board .slot').filter({ has: page.locator('.pie-chart') })
    const order = await pies.evaluateAll(cards => cards.map(card => card.getAttribute('data-card')))
    expect(order).toEqual(keys)
    await chooseDay(dates[2])
    await expect(card('cost').locator('.reading-primary > .value')).toHaveText(/^0[.,]00\s+CHF$/)
    for (const [key, unit] of [[keys[0], '0.0 kWh'], [keys[1], '0.00 CHF']]) {
      await expect(card(key).locator('[data-card-sum="footer"] dd')).toHaveText(unit)
      await expect(card(key).locator('.pie-legend > li').first()).toContainText('Gesamte Anlage')
      await expect(card(key).locator('svg [data-slice]')).toHaveCount(0)
    }
    await expect.poll(async () => (await (await page.request.get(profile)).json()).layout?.display)
      .toMatchObject(Object.fromEntries(keys.map(key => [key, 'distribution'])))
    await page.reload()
    await chooseDay(dates[1])
    await checkPie(keys[0], [27, 13, 7, 3], [48, 24, 12, 6], '180.0 kWh')
    await checkPie(keys[1], [27, 13, 7, 3], [12, 6, 3, 1.5], '45.00 CHF')
    await expect.poll(() => pies.evaluateAll(cards => cards.map(card => card.getAttribute('data-card')))).toEqual(order)
  } finally {
    try {
      expect((await page.request.post(settings, { headers, data: original })).ok()).toBe(true)
      if (previousView.level == null || previousView.layout == null) {
        await resetView(page, 'postgres')
      } else {
        expect((await page.request.post(profile, { headers, data: { level: previousView.level, layout: previousView.layout } })).ok()).toBe(true)
      }
    } finally {
      await postgresSql(`DELETE FROM energy_quarter WHERE ${range} AND consumer IN ('circuit_1_1','circuit_1_2','hot_water','heater_hot_water')`)
    }
  }
})

test('F23 F28 the consumption and cost cards show different shares for the same energy at two rates', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1000 })
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const settings = root + '/api/energy/settings'
  const profile = root + '/api/view'
  const headers = { 'x-csrf-token': await csrf(page, root) }
  const { settings: original } = await (await page.request.get(settings)).json()
  const previousView = await (await page.request.get(profile)).json()
  const date = '2018-04-09'
  const start = Date.parse(date + 'T00:00:00+02:00') / 1000
  const end = start + 86_400
  const range = `bucket >= ${start} AND bucket < ${end} AND consumer = 'hot_water'`
  expect(await postgresSql(`SELECT COUNT(*) FROM energy_quarter WHERE ${range}`)).toBe('0')
  await postgresSql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT stamp, 'hot_water', 0.25, 900 FROM generate_series(${start}, ${end - 900}, 900) AS stamp`)
  const card = (key: string) => page.locator(`[data-card="${key}"]`)
  try {
    const period = {
      ...tariff('08:00').periods[0], valid_from: date, vat_included: true, fees: [],
      components: [{ name: 'Energie', price: 30, price_low: 15 }],
    }
    expect((await page.request.post(settings, { headers, data: { ...original, periods: [period] } })).ok()).toBe(true)
    await resetView(page, 'postgres')
    await page.goto(root)
    const datePicker = page.locator('.overview .period-control')
    await datePicker.locator('.period-date').click()
    const field = datePicker.locator('.period-picker input[type="date"]')
    await field.fill(date)
    await field.press('Escape')
    await expect(card('cost').locator('.reading-feature .value')).toHaveText(/5[.,]40\s+CHF/)
    await page.getByRole('button', { name: 'Kachel hinzufügen' }).click()
    const picker = page.getByRole('dialog', { name: 'Kachel hinzufügen' })
    await picker.getByRole('button', { name: 'Messwerte und Vorlagen' }).click()
    await picker.getByRole('combobox', { name: 'Karte auswählen' }).selectOption({ label: 'Energieverbrauch' })
    await picker.getByRole('button', { name: 'Hinzufügen', exact: true }).click()
    const consumption = card('consumption')
    await expect(consumption.locator('.reading-feature .value')).toHaveText(/24[.,]0\s+kWh/)
    await expect(consumption.locator('[data-series="report/kwh/hot_water"]')).toContainText('Warmwasser')
    for (const { key, unit, total, amounts, percentages } of [
      { key: 'consumption', unit: 'kwh', total: /24[.,]0\s+kWh/, amounts: [12, 12], percentages: [50, 50] },
      { key: 'cost', unit: 'chf', total: /5[.,]40\s+CHF/, amounts: [3.6, 1.8], percentages: [67, 33] },
    ]) {
      const tile = card(key)
      const edit = page.getByRole('dialog', { name: 'Bearbeiten' })
      const openEditor = async () => {
        await openChartMenu(tile)
        await tile.locator('[data-board-action="configure"]').click()
      }
      await openEditor()
      const consumers = edit.locator(`[data-chosen-series]:not([data-chosen-series="report/${unit}/total"])`)
      const consumerCount = await consumers.count()
      for (let index = 0; index < consumerCount; index++) {
        await consumers.first().locator('[data-series-action="remove"]').click()
      }
      for (const [code, label] of [['tariff_high', 'Hochtarif'], ['tariff_low', 'Niedertarif']]) {
        await edit.getByRole('searchbox').fill(label)
        await edit.locator(`[data-option] input[value="report/${unit}/${code}"]`).check()
      }
      await edit.getByRole('radio', { name: 'Kreisdiagramm' }).check()
      await edit.getByRole('group', { name: 'Grosser Wert' }).getByRole('checkbox', { name: '1. Wert', exact: true }).check()
      await page.keyboard.press('Escape')
      const pie = tile.locator('.pie-chart')
      await expect(pie.getByRole('img')).toBeVisible()
      const feature = pie.locator('dl[data-pie-feature]')
      await expect(feature.locator('dd')).toHaveText(total)
      await expect(pie.locator('[data-card-sum="footer"] dd')).toHaveText(unit === 'chf' ? '10.80 CHF' : '48.0 kWh')
      await expect.poll(async () => {
        const [reading, drawing, legend] = await Promise.all([
          feature.boundingBox(), pie.getByRole('img').boundingBox(), pie.locator('.pie-legend').boundingBox(),
        ])
        return reading && drawing && legend && reading.y + reading.height <= legend.y && reading.x >= drawing.x + drawing.width
      }).toBe(true)
      await expect(pie.locator('svg [data-slice]')).toHaveCount(2)
      await openChartTable(pie)
      await expect(tile.locator('[data-chart-table-content] tbody tr').first()).toContainText('Gesamte Anlage')
      await page.keyboard.press('Escape')
      for (const [index, code] of ['tariff_high', 'tariff_low'].entries()) {
        const row = pie.locator(`[data-pie-consumer="${code}"]`)
        expect(Number(await row.getAttribute('data-value'))).toBeCloseTo(amounts[index], 6)
        await expect(row).toHaveAttribute('data-share', String(percentages[index]))
      }
      if (key === 'cost') {
        await openEditor()
        const large = edit.getByRole('group', { name: 'Grosser Wert' })
        await large.getByRole('checkbox', { name: 'Summe', exact: true }).check()
        await page.keyboard.press('Escape')
        await expect(pie.locator('.pie-feature dd')).toHaveText('10.80 CHF')
        await expect(pie.locator('[data-card-sum="footer"]')).toHaveCount(0)
        await expect(pie.locator('.pie-legend > li').first()).toContainText('Gesamte Anlage')
        await expect(pie.locator('[data-pie-consumer="total"]')).toHaveAttribute('data-share', '50')
        await expect(pie.locator('svg [data-slice]')).toHaveCount(3)
        await openChartTable(pie)
        const table = tile.locator('[data-chart-table-content]')
        await expect(table.locator('tbody tr').first()).toContainText('Gesamte Anlage')
        await expect(table.locator('tfoot')).toContainText('10.80 CHF')
        await page.keyboard.press('Escape')

        await openEditor()
        await edit.getByRole('searchbox').fill('Warmwasser')
        const water = `report/${unit}/hot_water`
        await edit.locator(`[data-option] input[value="${water}"]`).check()
        await page.keyboard.press('Escape')
        await expect(pie.locator('svg [data-slice]')).toHaveCount(4)
        await expect(pie.locator('.pie-feature dd')).toHaveText('16.20 CHF')
        await openEditor()
        await edit.locator(`[data-chosen-series="${water}"] [data-series-action="remove"]`).click()
        await large.getByRole('checkbox', { name: '1. Wert', exact: true }).check()
        await page.keyboard.press('Escape')
        await expect(pie.getByRole('img')).toBeVisible()
      }
    }
    await expect.poll(async () => (await (await page.request.get(profile)).json()).layout?.feature_value)
      .toMatchObject({ cost: true, consumption: true })
  } finally {
    try {
      expect((await page.request.post(settings, { headers, data: original })).ok()).toBe(true)
      if (previousView.level == null || previousView.layout == null) await resetView(page, 'postgres')
      else expect((await page.request.post(profile, { headers, data: { level: previousView.level, layout: previousView.layout } })).ok()).toBe(true)
    } finally {
      await postgresSql(`DELETE FROM energy_quarter WHERE ${range}`)
    }
  }
})

test('F24 archived heat is shared between its eligible circuits and individually recorded amounts retain their shares', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const dates = ['2018-03-12', '2018-03-13']
  const first = Date.parse(dates[0] + 'T00:00:00+01:00') / 1000
  const second = first + 86_400
  const end = second + 86_400
  const window = `bucket >= ${first} AND bucket < ${end}`
  const settings = `${base('postgres')}/api/energy/settings`
  const { settings: original } = await (await page.request.get(settings)).json()
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  const tariff = { valid_from: dates[0], name: 'Gutschrift', components: [{ name: 'Strom', price: -25 }],
    vat_included: true, vat_percent: 0, fees: [] }
  expect(await postgresSql(`SELECT COUNT(*) FROM energy_quarter WHERE ${window}`)).toBe('0')
  // The older archive retained both eligible circuits for 48 kWh on day one.
  // Day two already has the individual circuit amounts.
  await postgresSql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT t, v.code, v.amount, 900 FROM generate_series(${first}, ${second - 900}, 900) AS t
    CROSS JOIN (VALUES ('circuit_1_1',0.25),('circuit_1_2',0.25),('heating@3',0.5)) AS v(code,amount)
    UNION ALL SELECT t, v.code, v.amount, 900 FROM generate_series(${second}, ${end - 900}, 900) AS t
    CROSS JOIN (VALUES ('circuit_1_1',0.25),('circuit_1_2',0.25),('hot_water',0.25)) AS v(code,amount)`)
  try {
    expect((await page.request.post(settings, { headers, data: { ...original, periods: [tariff] } })).ok()).toBe(true)
    await energyPage(page)
    await page.getByRole('button', { name: '24 Stunden', exact: true }).click()
    const chooseDay = async (date: string) => {
      await page.locator('.energy-page .period-date').click()
      const input = page.locator('.period-picker input[type="date"]')
      await input.fill(date)
      await input.press('Escape')
    }
    await chooseDay(dates[0])
    const table = page.locator('table.energy-costs')
    await expect(table).toHaveAttribute('data-range', dates[0] + ' ' + dates[0])
    await expect(table.locator('[data-energy="shared_heat"]')).toHaveCount(0)
    await expect(table).not.toContainText('Heizkreise zusammen')
    await expect(row(page, 'total').locator('[data-field="kwh"]')).toHaveAttribute('data-value', '96')
    await expect(row(page, 'total').locator('[data-field="chf"]')).toHaveAttribute('data-value', '-24')
    for (const code of ['circuit_1_1', 'circuit_1_2']) {
      for (const [field, value] of [['kwh', 48], ['chf', -12], ['kwh_share', 50], ['chf_share', 50]] as const) {
        await expect(row(page, code).locator(`[data-field="${field}"]`)).toHaveAttribute('data-value', String(value))
      }
    }
    for (const code of ['circuit_1_1', 'circuit_1_2']) {
      expect(await amount(page, code, 'kwh')).toBeCloseTo(48)
      expect(await amount(page, code, 'chf')).toBeCloseTo(-12)
    }
    const link = row(page, 'circuit_1_1').getByRole('link')
    await expect(link).toHaveAttribute('href', /unit\/1\/1\?from=\d+&to=\d+#circuit-history$/)
    await chooseDay(dates[1])
    await expect(table).toHaveAttribute('data-range', dates[1] + ' ' + dates[1])
    const consumers = ['circuit_1_1', 'circuit_1_2', 'hot_water']
    await expect(row(page, 'heater_buffer')).toHaveCount(0)
    for (const code of consumers) {
      const circuit = row(page, code)
      for (const [field, value] of [['kwh', 24], ['chf', -6]] as const) {
        await expect(circuit.locator(`[data-field="${field}"]`)).toHaveAttribute('data-value', String(value))
      }
    }
    for (const field of ['kwh_share', 'chf_share']) {
      const percentages = await Promise.all(consumers.map(async code =>
        Number.parseInt(await row(page, code).locator(`[data-field="${field}"]`).innerText(), 10)))
      expect(percentages.sort()).toEqual([33, 33, 34])
    }
    for (const [width, size] of [[390, 100], [320, 200], [1720, 100], [1720, 200]]) {
      await page.setViewportSize({ width, height: 900 })
      await page.evaluate(percent => { document.documentElement.style.fontSize = percent + '%' }, size)
      for (const code of ['circuit_1_1', 'circuit_1_2']) {
        const circuit = row(page, code)
        for (const field of ['kwh', 'chf']) {
          const cell = circuit.locator(`[data-field="${field}"]`)
          await expect(cell).toBeVisible()
          expect(await cell.evaluate(el => {
            const box = el.getBoundingClientRect()
            return box.left >= 0 && box.right <= document.documentElement.clientWidth && el.scrollWidth <= el.clientWidth + 1
          }), `${code} ${field} at ${width}px and ${size}%`).toBe(true)
        }
      }
    }
  } finally {
    try {
      expect((await page.request.post(settings, { headers, data: original })).ok()).toBe(true)
    } finally {
      await postgresSql(`DELETE FROM energy_quarter WHERE ${window} AND consumer IN ('heating@3','circuit_1_1','circuit_1_2','hot_water')`)
    }
  }
})

test('F24 circuit allocations, fixed fees and totals follow the recorded consumers', async ({ page }) => {
  test.setTimeout(240_000)
  const root = base('mysql')
  let original: Record<string, unknown> | null = null
  const save = async (settings: ReturnType<typeof tariff>): Promise<void> => {
    expect((await page.request.post(`${root}/api/energy/settings`, { headers: { 'x-csrf-token': await csrf(page, root) }, data: settings })).status()).toBe(200)
  }
  const recordedState = async (value: number): Promise<void> => {
    await expect.poll(async () => {
      const now = Math.floor(Date.now() / 1000)
      const answer = await page.request.get(`${root}/api/history?series=1/3/5003&from=${now - 3600}&to=${now + 60}`)
      expect(answer.status()).toBe(200)
      const history = await answer.json()
      return history.series['1/3/5003']?.at(-1)?.v
    }, { timeout: 90_000 }).toBe(value)
  }
  const reloadReport = async (): Promise<ShownReport> => {
    const received = page.waitForResponse((response) => response.url().includes('/api/energy/report?') && response.ok())
    await page.reload()
    return (await (await received).json()).report
  }
  const inventories = async (report: ShownReport): Promise<void> => {
    const fees = report.total.fees_unallocated_chf !== 0 || report.total.projected_fees_unallocated_chf !== 0
    const summary = page.locator('table.energy-costs tbody tr')
    await expect(summary.first()).toBeVisible()
    for (const row of await summary.all()) {
      expect([...report.consumers, ...(fees ? ['fees'] : [])]).toContain(await row.getAttribute('data-consumer'))
      expect(await row.locator('td:is([data-field="kwh"], [data-field="chf"])[data-value]').count()).toBeGreaterThan(0)
    }
    const labels: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
    const consumerRows = await Promise.all(report.consumers.filter(c => c !== 'other').map(async code => {
      const v = report.total.consumers[code]
      const cell = row(page, code).locator('th')
      const name = await cell.count() ? (await cell.innerText()).trim() : labels['energy.consumer_' + code]
      const unknown = (report.heater_hours_without_power[code] ?? 0) > 0 ||
        ((v?.kwh ?? 0) === 0 && (v?.projected_kwh ?? 0) === 0 && ((v?.possible_kwh ?? 0) > 0 || (v?.projected_possible_kwh ?? 0) > 0 ||
          (code === 'hot_water' || code.startsWith('circuit_')) && ((report.total.consumers.other?.kwh ?? 0) > 0 || (report.total.consumers.other?.projected_kwh ?? 0) > 0)))
      return { name, unknown, chf: v?.chf ?? 0, projectedChf: v?.projected_chf ?? 0, projectedKwh: v?.projected_kwh ?? 0 }
    }))
    const costName = (r: typeof consumerRows[number]) => r.unknown ? `Grundgebühren für ${r.name}` : r.name
    const money = consumerRows.filter(r => !r.unknown || r.chf !== 0 || r.projectedChf !== 0).map(costName)
    if (report.total.fees_unallocated_chf !== 0 || report.total.projected_fees_unallocated_chf !== 0) money.push(labels['energy.fees_unallocated'])
    const energy = consumerRows.filter(r => !r.unknown).map(r => r.name)
    energy.push(...consumerRows.filter(r => r.unknown && r.projectedKwh !== 0).map(r => r.name))
    const charts = page.locator('section.energy-page figure[data-chart]')
    for (const [chart, expected, field] of [[charts.nth(0), money, 'chf'], [charts.nth(1), energy, 'kwh']] as const) {
      const projectedField = `projected_${field}` as const
      const totalsOnly = needsInstallationTotal(report, field)
      const totalLabel = 'Gesamte Anlage'
      const inventory = totalsOnly
        ? (report.rows.some(r => r[field] !== 0 || r[projectedField] !== 0) ? [totalLabel] : [])
        : expected
      await expect.poll(async () => await chart.locator('thead th').evaluateAll(cells => cells.slice(1, -1).map(cell => cell.textContent!.trim()))).toEqual(inventory)
      const segments = await chart.locator('svg rect[data-value]').evaluateAll((parts) => parts.map((part) => part.getAttribute('data-value')))
      const chartTotal = segments.map((value) => numeric(value, 'a chart segment')).reduce((sum, value) => sum + value, 0)
      expect(chartTotal).toBeCloseTo(await amount(page, 'total', field) + await amount(page, 'total', `${field}_projected`), 4)
    }
  }
  try {
    // Hold the water temperature below the fake's normal range before discovery. An upward
    // step inside the recorder's lookback would register a hot-water cycle in this heating test.
    await fake('values', 'POST', { unit: '3/1', id: 1001, value: 40 })
    await fake('values', 'POST', { unit: '1007/1', id: 1021, value: 40 })
    await fake('config', 'POST', { unit: '1/3', config: { enabled: true } })
    for (const unit of ['1/1', '1/2', '1/3']) {
      await fake('values', 'POST', { unit, id: 1001, value: 38 })
      await fake('values', 'POST', { unit, id: 1002, value: 33 })
      await fake('values', 'POST', { unit, id: 5003, value: 1 })
    }
    // Discovery is cached for an hour. Restart only this owned test service to read the new part.
    const restarted = await compose(stackState(), ['restart', 'app-mysql'], { quiet: true })
    expect(restarted.code, restarted.output).toBe(0)
    await waitFor('app-mysql', async () => (await fetch(`${root}/healthz`)).ok, 120)
    await loggedIn(page, 'mysql')
    original = (await (await page.request.get(`${root}/api/energy/settings`)).json()).settings
    await fake('values', 'POST', { unit: '1007/1', id: 1049, value: 6 })
    await save(tariff())
    await energyPage(page)
    await recordedState(1)
    const circuits = ['circuit_1_1', 'circuit_1_2', 'circuit_1_3']
    const checkAmounts = async (report: ShownReport): Promise<void> => {
      for (const code of circuits) {
        const consumer = report.total.consumers[code]
        expect(consumer.kwh, code).toBeGreaterThan(0)
        for (const field of ['kwh', 'chf'] as const) {
          const cell = row(page, code).locator(`[data-field="${field}"]`)
          await expect(cell).toContainText(field === 'kwh' ? 'kWh' : 'CHF')
          expect(numeric(await cell.getAttribute('data-value'), code)).toBeCloseTo(consumer[field] + consumer[`projected_${field}`] + (consumer[`modelled_${field}`] ?? 0), 8)
          expect(await amount(page, code, field)).toBeCloseTo(consumer[field], 8)
        }
      }
    }
    let shown = await reloadReport()
    await expect(async () => {
      shown = await reloadReport()
      await checkAmounts(shown)
    }).toPass({ timeout: 90_000 })
    await inventories(shown)
    const values = await column(page, 'kwh')
    expect(values.total).toBeGreaterThan(0)
    expect(values.parts.reduce((sum, value) => sum + value, 0)).toBeCloseTo(values.total, 4)
    // Only circuit 3 carries the fixed fee. Its recorded cost includes both energy and the fee.
    const withFees = { ...tariff(), fee_allocation: { mode: 'fixed', shares: { circuit_1_3: 100 } } }
    await save(withFees)
    shown = await reloadReport()
    await checkAmounts(shown)
    const billed = shown.total.consumers.circuit_1_3
    expect(billed.fee_chf).toBeGreaterThan(0)
    expect(billed.fee_chf).toBeCloseTo(shown.total.fees_chf, 8)
    expect(await amount(page, 'circuit_1_3', 'chf')).toBeCloseTo(billed.energy_chf + billed.fee_chf, 8)
    const costs = await column(page, 'chf')
    expect(costs.parts.reduce((sum, value) => sum + value, 0)).toBeCloseTo(costs.total, 4)
    await inventories(shown)
    await page.goto(`${root}/settings#energy`)
    await expect.poll(async () => await page.locator('#energy [data-section="assignment"] [data-field^="assignment/"]').evaluateAll((fields) => fields.map((field) => field.getAttribute('data-field')))).toEqual([
      'assignment/climate_station', 'assignment/heat_limit', 'assignment/cool_limit',
      'assignment/hot_water_rise', 'assignment/heater_buffer_kw', 'assignment/heater_hot_water_kw'
    ])
    await expect(page.locator('[data-field="assignment/hot_water_rise"] input')).toBeVisible()
    await expect(page.locator('[data-field="assignment/heater_buffer_kw"] input')).toBeVisible()
    await expect(page.locator('[data-field="assignment/heater_hot_water_kw"] input')).toBeVisible()
    await page.locator('[data-field="assignment/hot_water_rise"] input').fill('4')
    await page.locator('[data-field="assignment/heater_buffer_kw"] input').fill('4')
    await page.locator('[data-field="assignment/heater_hot_water_kw"] input').fill('2')
    await waitForAutosave(page)
    const saved = (await (await page.request.get(`${root}/api/energy/settings`)).json()).settings.assignment
    expect(saved).toMatchObject({ hot_water_rise: 4, heater_buffer_kw: 4, heater_hot_water_kw: 2 })
  } finally {
    try {
      if (original !== null) {
        try {
          await fake('values', 'POST', { unit: '1/3', id: 5003, value: 0 })
          await recordedState(0)
        } finally {
          expect((await page.request.post(`${root}/api/energy/settings`, { headers: { 'x-csrf-token': await csrf(page, root) }, data: original })).status()).toBe(200)
          await expect.poll(async () => (await (await page.request.get(`${root}/api/energy/settings`)).json()).recalculating, { timeout: 90_000 }).toBe(false)
        }
      }
    } finally {
      await reset()
      const restored = await compose(stackState(), ['restart', 'app-mysql'], { quiet: true })
      expect(restored.code, restored.output).toBe(0)
      await waitFor('app-mysql', async () => (await fetch(`${root}/healthz`)).ok, 120)
    }
  }
})

/** The report requested by an action, with the expected query parameters. */
async function reportOf (page: Page, address: string, action: () => Promise<void>): Promise<{ url: URL, report: { from: string, to: string, step: string, rows: Array<{ label: string, start: number, end: number }>, total: { start: number, end: number, projected_chf: number } } }> {
  const query = [...new URLSearchParams(address)]
  const requested = page.waitForRequest((request) => {
    const url = new URL(request.url())
    return request.method() === 'GET' && url.pathname.endsWith('/api/energy/report')
      && query.every(([name, value]) => url.searchParams.get(name) === value)
  })
  await action()
  const request = await requested
  const response = await request.response()
  if (!response) throw new Error(`No response for ${request.url()}`)
  expect(response.status()).toBe(200)
  return { url: new URL(response.url()), report: (await response.json()).report }
}

/** A date YYYY-MM-DD by the clock of Zurich, `offset` days from today. */
const zurichDay = (offset: number, at = Date.now()): string => {
  const localDate = new Intl.DateTimeFormat('sv-SE', { timeZone: 'Europe/Zurich' }).format(new Date(at))
  return new Date(Date.parse(localDate) + offset * 86_400_000).toISOString().slice(0, 10)
}

test('F24 both 24-hour charts fill recorded gaps from matching Swiss hours and let readers inspect measured zero', async ({ page }) => {
  const day = zurichDay(-3)
  const comparison = new Date(Date.parse(day + 'T12:00:00Z') - 7 * 86_400_000).toISOString().slice(0, 10)
  const swissOffset = new Intl.DateTimeFormat('en-GB', { timeZone: 'Europe/Zurich', timeZoneName: 'longOffset' })
  const hour = (date: string, clock: string) => {
    const offset = swissOffset.formatToParts(new Date(date + 'T12:00:00Z')).find(part => part.type === 'timeZoneName')!.value.slice(3)
    return Date.parse(date + 'T' + clock + ':00' + offset) / 1000
  }
  const until = hour(day, '10:00')
  const start = until - 86_400
  const gap = hour(day, '05:00')
  const reference = hour(comparison, '05:00')
  const donorAmounts = [4, 8, 0, 12, 16]
  const fixture = `(bucket >= ${start} AND bucket < ${until}) OR (bucket >= ${reference} AND bucket < ${reference + 5 * 3600})`

  await loggedIn(page, 'postgres')
  const settings = base('postgres') + '/api/energy/settings'
  const response = await page.request.get(settings)
  expect(response.ok()).toBe(true)
  const { settings: original } = await response.json()
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  await expect.poll(() => postgresSql(`SELECT COUNT(*) FROM history_meta
    WHERE (name = 'energy_until' AND amount >= ${until}) OR name = 'energy_calculation'`), { timeout: 60_000 }).toBe('2')
  expect(await postgresSql(`SELECT COUNT(*) FROM energy_quarter WHERE ${fixture}`)).toBe('0')
  await postgresSql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT bucket, 'hot_water', CASE WHEN bucket < ${gap - 3600} THEN 0.5 ELSE 0 END, 900
    FROM generate_series(${start}, ${gap - 900}, 900) AS target(bucket)
    UNION ALL SELECT ${reference} + (hours.i * 4 + quarters.i) * 900, 'hot_water', hours.amount / 4.0, 900
    FROM (VALUES ${donorAmounts.map((amount, index) => `(${index},${amount})`).join(',')}) AS hours(i, amount)
    CROSS JOIN generate_series(0, 3) AS quarters(i)`)
  try {
    const tariff = { valid_from: comparison, name: 'Test', components: [{ name: 'Energie', price: 30 }],
      vat_included: true, vat_percent: 0, fees: [] }
    const assignment = { ...original.assignment, heat_limit: original.assignment.heat_limit === 14 ? 13 : 14,
      cool_limit: Math.max(original.assignment.cool_limit, 16) }
    expect((await page.request.post(settings, { headers, data: { ...original, assignment, periods: [tariff], fee_allocation: { mode: 'none' } } })).ok()).toBe(true)
    await page.clock.setFixedTime(new Date(until * 1000))
    await energyPage(page)
    const answer = page.waitForResponse(response => {
      const url = new URL(response.url())
      return url.pathname === '/api/energy/report' && url.searchParams.get('until') === String(until)
    })
    await page.getByRole('button', { name: '24 Stunden', exact: true }).click()
    const selected = await answer
    expect(selected.ok()).toBe(true)
    type Hour = ShownRow & { label: string, start: number, end: number, covered: number, projected_seconds: number }
    const { report } = await selected.json() as { report: { step: string, from: string, to: string, rows: Hour[] } }
    expect(report.step).toBe('hour')
    expect(report.rows).toHaveLength(24)
    expect(report.rows[0].start).toBe(start)
    expect(report.rows[23].end).toBe(until)
    const zero = 18
    expect(report.rows[zero]).toMatchObject({ label: day + ' 04:00', covered: 3600, kwh: 0, projected_seconds: 0 })
    for (const [index, kwh] of donorAmounts.entries()) {
      const hour = report.rows[zero + index + 1]
      expect(hour).toMatchObject({ label: day + ` 0${5 + index}:00`, covered: 0, kwh: 0 })
      const projected = hour.consumers.hot_water
      expect(projected.projected_kwh).toBeCloseTo(kwh, 8)
      expect(projected.projected_chf).toBeCloseTo(kwh * 0.30, 8)
    }

    await expect(page.locator('table.energy-costs')).toHaveAttribute('data-range', report.from + ' ' + report.to)
    const charts = page.locator('section.energy-page figure[data-chart]')
    await expect(charts).toHaveCount(2)
    for (const [index, field, zeroText] of [[0, 'chf', /\b0[.,]00\s*CHF$/], [1, 'kwh', /\b0[.,]0\s*kWh$/]] as const) {
      const chart = charts.nth(index)
      const columns = chart.locator('g.bar[data-column]')
      await expect(columns).toHaveCount(24)
      const bars = await columns.evaluateAll(columns => columns.map(column => {
        const rects = Array.from(column.querySelectorAll('rect[data-value]'))
        const sum = (projected: boolean) => rects.filter(rect => rect.hasAttribute('data-projected') === projected)
          .reduce((amount, rect) => amount + Number(rect.getAttribute('data-value')), 0)
        return { recorded: sum(false), projected: sum(true) }
      }))
      for (const [column, hour] of report.rows.entries()) {
        expect(bars[column].recorded, hour.label + ' ' + field).toBeCloseTo(hour[field], 8)
        expect(bars[column].projected, hour.label + ' ' + field).toBeCloseTo(hour[`projected_${field}`], 8)
      }
      await expect(columns.nth(zero).locator('rect[data-value]')).toHaveCount(0)
      const slider = chart.getByRole('slider')
      await slider.focus()
      const plot = chart.locator('svg.plot')
      const [svg, ground] = await Promise.all([plot.boundingBox(), plot.locator('rect.plot-ground').boundingBox()])
      expect(svg && ground).toBeTruthy()
      await plot.hover({ position: { x: ground!.x - svg!.x + ground!.width * (zero + 0.5) / 24,
        y: ground!.y - svg!.y + ground!.height / 2 } })
      const readout = chart.locator('.chart-readout')
      await expect(readout).toBeVisible()
      await expect(readout).toContainText('04:00')
      await expect(readout.locator('dd').last()).toHaveText(zeroText)
      await expect(slider).toHaveAttribute('aria-valuetext', zeroText)
      await slider.press('ArrowLeft')
      await expect(slider).toHaveAttribute('aria-valuetext', /^03:00/)
      await slider.press('ArrowRight')
      await expect(slider).toHaveAttribute('aria-valuetext', /^04:00/)
      await expect(slider).toHaveAttribute('aria-valuetext', zeroText)
    }
  } finally {
    await postgresSql(`DELETE FROM energy_quarter WHERE (${fixture}) AND consumer = 'hot_water'`)
    expect((await page.request.post(settings, { headers, data: original })).ok()).toBe(true)
  }
})

test('F26 keyboard navigation keeps distinct 24-hour windows on the 25-hour Swiss day', async ({ page }) => {
  const live = new Date('2026-10-25T23:30:00+01:00')
  await page.clock.setFixedTime(live)
  await loggedIn(page, 'postgres')
  await energyPage(page)
  const controls = page.locator('.energy-page .period-control')
  const day = controls.getByRole('button', { name: '24 Stunden', exact: true })
  const earlier = controls.getByRole('button', { name: 'Früher' })
  const later = controls.getByRole('button', { name: 'Später' })
  const endDate = controls.locator('.period-date')
  const move = async (button: Locator, hoursBack: number, key = 'Enter') => {
    const end = live.getTime() / 1000 - hoursBack * 3600
    const request = await reportOf(page, `until=${end}`, () => button.press(key))
    expect(request.report.total.end - request.report.total.start).toBe(86_400)
  }
  await move(day, 0)
  await move(earlier, 24)
  await expect(endDate).toHaveText('25.10.2026')
  await day.press('Space')
  await move(earlier, 48)
  await expect(endDate).toHaveText('24.10.2026')
  await move(later, 24)
  await endDate.press('Space')
  await expect(controls.locator('.period-picker input[type="date"]')).toBeFocused()
  const today = controls.getByRole('button', { name: 'Zu heute springen' })
  await move(today, 0, 'Space')
  await expect(endDate).toBeFocused()
})

test('F26 the day shows exactly the 24 hours up to now across midnight; «Früher» and «Später» move by 24 hours, and any other date shows its calendar day', async ({ page }) => {
  const until = Math.floor(Date.now() / 1000)
  const localDate = zurichDay(0, until * 1000)
  const yesterday = zurichDay(-1, until * 1000)
  const tomorrow = zurichDay(1, until * 1000)
  await page.clock.setFixedTime(new Date(until * 1000))
  await loggedIn(page, 'postgres')
  // A fixed fee keeps the circuit in the report while its recordings are unavailable.
  const withFees = { ...tariff(), fee_allocation: { mode: 'fixed', shares: { circuit_1_1: 100 } } }
  await store(page, withFees)
  await energyPage(page)
  const later = page.getByRole('button', { name: 'Später', exact: true })
  const earlier = page.getByRole('button', { name: 'Früher', exact: true })
  const date = page.locator('.period-picker input[type="date"]')
  const endDate = page.locator('.energy-page .page-head .period-control .period-date')

  // «Tag» with today: exactly the 24 hours that end now, per clock hour, the first and the last one partial
  const now = await reportOf(page, `until=${until}`, () => page.getByRole('button', { name: '24 Stunden', exact: true }).click())
  expect(Number(now.url.searchParams.get('until'))).toBe(until)
  expect(now.report.step).toBe('hour')
  expect(now.report.total.end).toBe(until)
  expect(now.report.total.end - now.report.total.start).toBe(86_400)
  const rows = now.report.rows
  const labels = rows.map((r) => r.label)
  expect(labels, labels.join(', ')).toHaveLength(until % 3600 === 0 ? 24 : 25)
  expect(rows[0].start).toBe(until - 86_400)
  expect(rows[rows.length - 1].end).toBe(until)
  // the hours follow each other across midnight; every row but the first and the last is a whole clock hour
  for (let i = 1; i < rows.length; i++) expect(rows[i].start, labels.join(', ')).toBe(rows[i - 1].end)
  for (const r of rows.slice(1, -1)) expect(r.end - r.start).toBe(3600)
  expect(labels[0].slice(0, 10)).toBe(zurichDay(0, rows[0].start * 1000))
  expect(labels[labels.length - 1].slice(0, 10)).toBe(zurichDay(0, rows[rows.length - 1].start * 1000))
  expect(labels.every((l) => /^\d{4}-\d\d-\d\d \d\d:00$/.test(l))).toBe(true)
  // the axis names the real clock hours
  const ticks = page.locator('section.energy-page figure[data-chart]').first().locator('text.tick').filter({ hasText: /^\d\d:00$/ })
  await expect(ticks.first()).toBeAttached()
  await expect(endDate).toHaveText(localDate.split('-').reverse().join('.'))

  // «Früher» moves the 24 hours back by 24 hours, «Später» forward again
  const earlierEnd = until - 86_400
  const back = await reportOf(page, `until=${earlierEnd}`, () => earlier.click())
  expect(Number(back.url.searchParams.get('until'))).toBe(earlierEnd)
  expect(back.report.total.end).toBe(earlierEnd)
  expect(back.report.total.end - back.report.total.start).toBe(86_400)
  await expect(endDate).toHaveText(zurichDay(0, earlierEnd * 1000).split('-').reverse().join('.'))
  await expect(earlier).toHaveText('‹')
  await expect(later).toHaveText('›')
  const again = await reportOf(page, `until=${until}`, () => later.click())
  expect(Number(again.url.searchParams.get('until'))).toBe(until)
  expect(again.report.total.end).toBe(until)

  // «Später» from today shows tomorrow's calendar day, projected; «Früher» returns to the 24 hours up to now
  const next = await reportOf(page, `from=${tomorrow}&to=${tomorrow}&step=hour`, async () => await later.click())
  expect(next.report.rows[0].label).toBe(`${tomorrow} 00:00`)
  await expect(endDate).toHaveText(tomorrow.split('-').reverse().join('.'))
  const today = await reportOf(page, `until=${until}`, () => earlier.click())
  expect(today.report.total.end).toBe(until)

  // a date chosen in the field shows its calendar day from 00:00 to 24:00: yesterday, and tomorrow, which stays tomorrow
  await endDate.click()
  const past = await reportOf(page, `from=${yesterday}&to=${yesterday}&step=hour`, async () => await date.fill(yesterday))
  expect(past.report.rows[0].label).toBe(`${yesterday} 00:00`)
  expect(past.report.rows[past.report.rows.length - 1].label).toBe(`${yesterday} 23:00`)
  const chosen = await reportOf(page, `from=${tomorrow}&to=${tomorrow}&step=hour`, async () => await date.fill(tomorrow))
  expect(chosen.report.rows[0].label).toBe(`${tomorrow} 00:00`)
  expect(chosen.report.rows.at(-1)?.label).toBe(`${tomorrow} 23:00`)
  expect(chosen.report.total.start).toBe(next.report.total.start)
  expect(chosen.report.total.end).toBe(next.report.total.end)
  await expect(date).toHaveValue(tomorrow)
  expect(chosen.report.total.projected_chf).toBeGreaterThan(0)
  // choosing today again shows the 24 hours up to now
  const latest = await reportOf(page, `until=${until}`, () => page.getByRole('button', { name: 'Zu heute springen' }).click())
  await expect(endDate).toHaveText(localDate.split('-').reverse().join('.'))
  expect(latest.report.total.end).toBe(until)
  const historyPage = await page.context().newPage()
  await endDate.click()
  for (const [day, hours] of [['2024-03-31', 23], ['2024-10-27', 25]] as const) {
    const calendar = await reportOf(page, `from=${day}&to=${day}`, async () => await date.fill(day))
    await expect(page.locator('table.energy-costs')).toHaveAttribute('data-range', `${day} ${day}`)
    const link = row(page, 'circuit_1_1').getByRole('link')
    const destination = new URL((await link.getAttribute('href'))!, page.url())
    const response = historyPage.waitForResponse(r => new URL(r.url()).searchParams.has('whole_intervals') && r.ok())
    await historyPage.goto(destination.href)
    const requested = new URL((await response).url()).searchParams
    expect(requested.get('series')).toBe('1/1/5003')
    expect(Number(requested.get('from'))).toBe(calendar.report.total.start)
    expect(Number(requested.get('to'))).toBe(calendar.report.total.end)
    expect(calendar.report.total.end - calendar.report.total.start).toBe(hours * 3600)
    await expect(historyPage.locator('[data-history-series="1/1/5003"]')).toHaveText('Kein Zustand aufgezeichnet')
  }
  await historyPage.close()
  // a refused end names the range
  const refused = await page.request.get(`${base('postgres')}/api/energy/report?until=5`)
  expect(refused.status()).toBe(400)
  expect((await refused.json()).code).toBe('energy_bad_range')
})

test('F23 F24 time before the first tariff period costs its prices and says so; without any tariff period the projected costs are incomplete', async ({ page }) => {
  // two waits for the recorder, each up to 90s
  test.setTimeout(240_000)
  await loggedIn(page, 'postgres')
  // the only tariff period starts tomorrow: today's energy is priced with its prices, and the page names that
  const tomorrow = tariffWithHeaterRatings()
  tomorrow.periods[0].valid_from = zurichDay(1)
  await store(page, tomorrow)
  await energyPage(page)
  await expect(async () => {
    await page.reload()
    expect((await shownReport(page)).assumed_from).toBe(zurichDay(1))
  }).toPass({ timeout: 90_000 })
  await expect(tariffDetails(page)).toHaveCount(0)
  await expect(tariffLink(page)).toHaveCount(0)
  await expect(row(page, 'total').locator('[data-field="chf"]')).not.toHaveAttribute('data-partial')
  expect(await amount(page, 'total', 'chf') + await amount(page, 'total', 'chf_projected')).toBeGreaterThan(0)
  await expect(page.locator('[data-energy="untariffed_projected"]')).toHaveCount(0)

  // no tariff period at all: the energy stays, its projected costs have no price and say so
  const none = tariffWithHeaterRatings()
  none.periods = []
  await store(page, none)
  await expect(async () => {
    await page.reload()
    await expect(page.locator('table.energy-costs')).toBeVisible({ timeout: 5000 })
  }).toPass({ timeout: 90_000 })
  await expect(tariffLink(page)).toBeVisible()
  await expect(page.locator('[data-energy="untariffed"],[data-energy="untariffed_projected"],[data-energy="gaps"],[data-energy="tariff_assumed"]')).toHaveCount(0)
  await expect(tariffDetails(page)).toHaveCount(0)
  expect((await shownReport(page)).tariffs).toBe(false)
  await expect(row(page, 'total').locator('[data-field="chf"]')).toHaveText('—')
  expect(await amount(page, 'total', 'kwh_projected')).toBeGreaterThan(0)
})

/**
 * The width a select has and the width a select of its style needs to show its selected label whole: a copy outside the flow with
 * that one choice and no bound on its width.
 */
const selectWidths = (select: Locator): Promise<{ label: string, shown: number, needed: number }> => select.evaluate((element) => {
  const s = element as HTMLSelectElement
  const label = s.selectedOptions[0]?.text ?? ''
  const copy = s.cloneNode(false) as HTMLSelectElement
  copy.removeAttribute('id')
  copy.removeAttribute('name')
  copy.append(new Option(label))
  copy.style.cssText = 'position: absolute; visibility: hidden; width: auto; min-width: 0; max-width: none'
  s.parentElement!.append(copy)
  const needed = copy.getBoundingClientRect().width
  copy.remove()
  return { label, shown: s.getBoundingClientRect().width, needed }
})

/** Where the name and the control of a line of a form stand. */
const lineParts = (row: Locator): Promise<{ name: DOMRect, control: DOMRect }> => row.evaluate((r) => ({
  name: r.querySelector('.form-label .name')!.getBoundingClientRect().toJSON(),
  control: r.querySelector('.form-value > :is(input, select)')!.getBoundingClientRect().toJSON()
}))

test('F23 a tariff period just added keeps the proposed date until a 2026 template moves it to 2026-01-01; a chosen date and a stored period keep theirs', async ({ page }) => {
  // the browser's clock stands on a day of 2026, the year of the templates, so the editor proposes that day
  const today = '2026-12-02'
  await page.clock.setFixedTime(new Date(`${today}T10:00:00+01:00`))
  await loggedIn(page, 'postgres')
  const none = tariff()
  none.periods = []
  await store(page, none)
  await energyPage(page)
  await settingsGroup(page)
  // the tariff periods only: the fees and the assignment are fieldsets of the same class without `data-period`
  const period = page.locator('#energy fieldset.energy-period[data-period]')
  const dateField = period.locator('[data-field$="/valid_from"] input')
  const choose = async (): Promise<void> => {
    await period.locator('[data-field$="/template/city"] select').selectOption('Winterthur')
    await period.locator('[data-field$="/template/tariff"] select').selectOption({ index: 1 })
    await expect(period.locator('[data-component]').first()).toBeVisible()
  }
  const added = async (): Promise<void> => {
    await page.getByRole('button', { name: 'Tarifperiode hinzufügen' }).click()
    await expect(period).toHaveCount(1)
    await expect(dateField).toHaveValue(today)
  }
  const expectStoredTariff = async (date: string): Promise<void> => {
    await expect.poll(async () => {
      const response = await page.request.get(`${base('postgres')}/api/energy/settings`)
      expect(response.ok()).toBe(true)
      return (await response.json()).settings.periods
    }).toMatchObject([{ valid_from: date, template: { city: 'Winterthur', product: 'KlimaGold' } }])
    await waitForAutosave(page)
    await expect(editor(page).locator('[data-energy="conflicts"]')).toHaveCount(0)
  }
  // the untouched proposed date moves to the first day of the 2026 tariffs
  await added()
  // the choice of the town shows its whole label; the help of «Preise inklusive Mehrwertsteuer» stands beside its name, and the
  // checkbox on the line of the name
  const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
  // 560 px leaves a line narrower than 35rem: the field stands under its name, as at 390 px
  for (const width of [1280, 560, 390]) {
    await page.setViewportSize({ width, height: 720 })
    const city = await selectWidths(period.locator('[data-field$="/template/city"] select'))
    expect(city.label).toBe(german['energy.template_manual'])
    expect(city.shown, `«${city.label}» is shown whole at ${width} px`).toBeGreaterThanOrEqual(city.needed - 0.5)
    const vatRow = period.locator('[data-field$="/vat_included"]')
    const vat = await lineParts(vatRow)
    expect(await detachedHelp(vatRow), `help placement at ${width} px`).toEqual([])
    // side by side the checkbox stands on the line of the name; stacked, under it
    if (width === 1280) expect(vat.control.top < vat.name.bottom && vat.control.bottom > vat.name.top, 'the checkbox stands on the line of the name').toBe(true)
    else expect(vat.control.top, 'the checkbox stands under the name').toBeGreaterThanOrEqual(vat.name.bottom - 1)
  }
  await page.setViewportSize({ width: 1280, height: 720 })
  await choose()
  await expect(dateField).toHaveValue('2026-01-01')
  await expectStoredTariff('2026-01-01')
  // Start with an empty tariff list for the independently chosen date.
  await store(page, none)
  await page.reload()
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await added()
  await dateField.fill('2026-06-15')
  await dateField.fill(today)
  await choose()
  await expect(dateField).toHaveValue(today)
  await expectStoredTariff(today)
  // A period stored through the editor keeps today's date when a template is chosen without reloading.
  await store(page, none)
  await page.reload()
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await added()
  await period.locator('[data-field$="/component/1/price"] input').fill('30')
  await period.locator('[data-field$="/component/1/name"] input').fill('Energie')
  await waitForAutosave(page)
  const manualAnswer = await page.request.get(`${base('postgres')}/api/energy/settings`)
  expect(manualAnswer.ok()).toBe(true)
  expect((await manualAnswer.json()).settings.periods).toMatchObject([
    { valid_from: today, template: null, components: [{ name: 'Energie', price: 30 }] }
  ])
  await choose()
  await expect(dateField).toHaveValue(today)
  await expectStoredTariff(today)
  // A stored period loaded from the service keeps its date as well.
  const manual = tariff()
  manual.periods[0].valid_from = today
  await store(page, manual)
  await page.reload()
  await expect(period).toHaveCount(1)
  await expect(dateField).toHaveValue(today)
  await choose()
  await expect(dateField).toHaveValue(today)
  await expectStoredTariff(today)
})

test('F24 projected energy is marked in the table and in both charts, and the totals add up for a day, a month, a year and a range', async ({ page }) => {
  test.setTimeout(240_000)
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  await expect(row(page, 'total')).toBeAttached()
  // Record 12 kW for 30 seconds in hot-water mode (1154 = 4) on a separate
  // pump. The open quarter feeds both the report and its historical fit.
  const now = Math.floor(Date.now() / 1000)
  const first = Math.max(now - 45, now - now % 900)
  // At midnight or the start of a quarter, let the entire observation finish
  // inside this bucket, even on a recorder with no preceding history.
  await expect.poll(() => Math.floor(Date.now() / 1000), { timeout: 40_000 }).toBeGreaterThan(first + 30)
  await postgresSql(`INSERT INTO history_raw (series, t, v)
    SELECT series, ${first} + elapsed, CASE WHEN elapsed = 30 THEN 0 ELSE running END
    FROM (VALUES ('1004/2/1049', 12), ('1004/2/1154', 4)) AS pump(series, running)
    CROSS JOIN generate_series(0, 30, 3) AS elapsed`)
  try {
    await page.reload() // the date pickers use the Zurich day on which the page opens
    await expect(row(page, 'total')).toBeAttached()
    const rangeResponse = page.waitForResponse(response => {
      const url = new URL(response.url())
      return url.pathname === '/api/energy/report' && url.searchParams.has('from') && !url.searchParams.has('step') && response.ok()
    })
    await showSpan(page, 'Eigener Zeitraum')
    const report: ShownReport = (await (await rangeResponse).json()).report
    await expect(page.locator('table.energy-costs')).toHaveAttribute('data-range', `${report.from} ${report.to}`)
    expect(await amount(page, 'hot_water', 'kwh')).toBeGreaterThanOrEqual(0.1 - 1e-9)
    expect(await amount(page, 'hot_water', 'kwh_projected')).toBeGreaterThan(0)
    expect(await amount(page, 'hot_water', 'chf_projected')).toBeGreaterThan(0)
    await expect(page.locator('table.energy-source-amounts')).toHaveCount(0)
    const charts = page.locator('section.energy-page figure[data-chart]')
    await expect(charts).toHaveCount(2)
    // A second pump may run during this observation. Check the chart against the report for the same range.
    const tableRows = report.consumers.filter(code => code !== 'other' && report.total.consumers[code]).map(code => ({
      code, kwh_projected: report.total.consumers[code].projected_kwh, chf_projected: report.total.consumers[code].projected_chf
    }))
    if (report.total.projected_fees_unallocated_chf !== 0) tableRows.push({ code: 'fees', kwh_projected: 0, chf_projected: report.total.projected_fees_unallocated_chf })
    for (const [index, [field, unit, decimals]] of ([['chf_projected', 'CHF', 2], ['kwh_projected', 'kWh', 1]] as const).entries()) {
      const chart = charts.nth(index)
      await expect(chart.locator('.legend')).toHaveCount(0)
      const metric = unit === 'CHF' ? 'chf' : 'kwh'
      const consumerAmounts = new Map(tableRows.filter(r => r[field] !== 0).map(r => [`report/${metric}/${r.code}`, reportNumber(r[field])] as const))
      const projectedTotal = await amount(page, 'total', field)
      const expected = needsInstallationTotal(report, unit === 'CHF' ? 'chf' : 'kwh')
        ? new Map([[`report/${metric}/total`, projectedTotal]])
        : consumerAmounts
      const named = await chartAmounts(chart, true)
      expect([...named.keys()].sort(), `${unit}: projected series match the report`).toEqual([...expected.keys()].sort())
      for (const [name, value] of expected) expect(Math.abs(named.get(name)! - value), `${unit} ${name}`).toBeLessThanOrEqual(0.5 * 10 ** -decimals + 1e-9)
      const shared = field === 'kwh_projected' ? report.total.shared_projected_kwh : report.total.shared_projected_chf
      const uncertain = report.total.consumers.other?.[sourceField(field)] ?? 0
      expect(Math.abs([...consumerAmounts.values()].reduce((a, b) => a + b, 0) + shared + uncertain - projectedTotal), `${unit}: consumer projections plus the disclosed amounts give the projected total`).toBeLessThan(1e-6)
      await expect(chart.locator('rect[data-projected]:not(.projected)')).toHaveCount(0)
      await expect(chart.locator('rect.projected[data-projected="true"]').first()).toBeAttached()
    }
    await expect(page.locator('[data-energy="forecast"], [data-energy="methods"], .energy-coverage')).toHaveCount(0)

    // every column adds up to its total, recorded and projected, for every span
    for (const span of ['24 Stunden', '30 Tage', '1 Jahr', 'Eigener Zeitraum']) {
      await showSpan(page, span)
      for (const field of ['kwh', 'kwh_projected', 'chf', 'chf_projected']) {
        const { parts, total } = await column(page, field)
        expect(parts.length, `${span} ${field}`).toBeGreaterThan(0)
        expect(parts.every(Number.isFinite), `${span} ${field}: ${parts.join(', ')}`).toBe(true)
        expect(parts.reduce((a, b) => a + b, 0), `${span} ${field}: ${parts.join(' + ')} = ${total}`).toBeCloseTo(total, 4)
      }
      expect(await amount(page, 'total', 'kwh_projected'), span).toBeGreaterThanOrEqual(0)
    }
  } finally {
    await postgresSql(`DELETE FROM history_raw WHERE series IN ('1004/2/1049', '1004/2/1154')
      AND t IN (SELECT ${first} + elapsed FROM generate_series(0, 30, 3) AS elapsed)`)
  }
})

test('F24 F33 immersion-heater powers save with the energy settings and preserve historical configuration', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const settings = tariff()
  settings.periods[0].name = 'Historical configuration'
  settings.assignment.pool_circuit = '1/2'
  await store(page, settings)
  await energyPage(page)
  await settingsGroup(page)
  const field = page.locator('#energy [data-field="assignment/heater_buffer_kw"] input')
  await expect(field).toBeVisible()
  await field.fill('4.5')
  await waitForAutosave(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await page.reload()
  await expect(field).toHaveValue('4.5')
  const response = await page.request.get(`${base('postgres')}/api/energy/settings`)
  expect(response.status()).toBe(200)
  const stored = (await response.json()).settings.assignment
  expect(stored.heater_buffer_kw).toBe(4.5)
  expect(stored.pool_circuit).toBe('1/2')
})

test('F24 F33 the former address of the tariff settings leads to their group on the settings page, which automatically saves edits', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/energy/settings`)
  await expect(page).toHaveURL(/\/settings#energy$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  const heading = page.getByRole('heading', { level: 2, name: 'Energiekosten' })
  await expect(heading).toBeFocused()
  await expect(heading).toBeInViewport()
  await expect(page.locator('section.operating-page h2').last()).toHaveText('Energiekosten')
  await expect(editor(page)).toBeVisible()
  await expect(editor(page).getByRole('button', { name: 'Speichern' })).toHaveCount(0)
  await expect(settingField(page, 'RECORDER_INTERVAL')).toBeVisible()
  await expect(page.locator('form.settings-form').getByRole('button', { name: /^(Speichern|Abbrechen)$/ })).toHaveCount(0)
  await expect(settingsState(page)).toHaveAttribute('data-state', 'clean')
})
