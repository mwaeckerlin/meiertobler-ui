import { test, expect, type Locator, type Page, type TestInfo } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { base, csrf, fake, loggedIn, openMenu, postgresSql, reset, saveSettings, settingField, settingsActions, username } from './stack'
import { helpParts } from './help'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

test.beforeEach(async () => { await reset() })

/** A template redraws existing inputs as well as adding new ones. Check them before a resize or scroll. */
async function expectTariffInputsVisible (period: Locator): Promise<void> {
  const fields = period.locator('.form-value input, .form-value select')
  await expect.poll(() => fields.evaluateAll(inputs => inputs.filter(input => {
    const box = input.getBoundingClientRect()
    return box.width === 0 || box.height === 0 || getComputedStyle(input).visibility !== 'visible'
  }).map(input => input.id))).toEqual([])
}

/** The page «Energiekosten», opened from the navigation. */
async function energyPage (page: Page): Promise<void> {
  await openMenu(page)
  await page.getByRole('navigation').getByRole('link', { name: 'Energiekosten' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten' })).toBeVisible()
}

const tariffLink = (page: Page) => page.locator('section.energy-page a[href$="/settings#energy"]:visible')
const tariffDetails = (page: Page) => page.locator('details[data-energy="tariff_details"]')

/** The tariff settings are reachable by one link even if prices or the whole tariff are missing. */
async function settingsGroup (page: Page): Promise<void> {
  await expect(tariffLink(page)).toHaveCount(1)
  await tariffLink(page).click()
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
    const heaterDetails = page.locator('.energy-page [data-energy="heater"]')
    const heaterRow = page.locator('table.energy-costs tr[data-consumer="heater_hot_water"]')
    await expect(async () => {
      await page.reload()
      await expect(total.getByRole('rowheader')).toHaveText('Bekannte Summe', { timeout: 5000 })
    }).toPass({ timeout: 90_000 })
    const heater = row(page, 'heater_hot_water')
    await expect(heater.locator('[data-field="kwh"]')).toHaveText('—')
    await expect(heater.locator('[data-field="kwh"] [aria-label]')).toHaveAttribute('aria-label', 'Leistung fehlt')
    await expect(heater.locator('[data-field="chf"]')).toHaveText('—')
    for (const field of ['kwh', 'chf']) {
      const cell = total.locator(`[data-field="${field}"]`)
      await expect(cell).toHaveAttribute('data-partial', 'true')
      expect(Number(await cell.getAttribute('data-value'))).toBeGreaterThan(0)
    }
    const heaterSettings = (root: Locator) => root.getByRole('link', { name: 'Leistung der Heizeinsätze', exact: true })
    await expect(heaterDetails).toHaveCount(0)
    await expect(heaterRow.getByRole('link')).toHaveText(/Warmwasser/)
    await expect(page.locator('table.energy-costs')).not.toContainText('unvollständig')
    await expect(tariffLink(page)).toHaveCount(1)
    await heaterRow.getByRole('link').click()
    const fields = page.locator('#energy-heaters')
    await expect(fields).toBeFocused()
    await expect(fields.locator('[data-field="assignment/heater_hot_water_kw"] input')).toHaveValue('')
    await page.goto(base('postgres'))
    const cost = page.locator('[data-card="cost"]')
    await expect(cost.locator('.value')).toContainText('unvollständig')
    await heaterSettings(cost).click()
    await expect(fields).toBeFocused()
    await fields.locator('[data-field="assignment/heater_hot_water_kw"] input').fill('3')
    await saveSettings(page)
    await energyPage(page)
    await expect(heaterDetails).toHaveCount(0)
    await expect(total.getByRole('rowheader')).toHaveText('Summe')
    await expect(total.locator('[data-field="kwh"]')).not.toHaveAttribute('data-partial')
    expect(await amount(page, 'heater_hot_water', 'kwh')).toBeGreaterThan(0)
  } finally {
    await fake('values', 'POST', { unit: '3/1', id: 4191, value: 0 })
    await store(page, original)
  }
})

test('F23 F24 F33 the tariff settings take a city tariff, keep the fees, refuse an invalid value, and Abbrechen drops the draft', async ({ page }, testInfo) => {
  const start = periodStart(testInfo, 0)
  const shown = `${start.slice(8)}.${start.slice(5, 7)}.${start.slice(0, 4)}`
  const proposed = today()
  await loggedIn(page, 'postgres')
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

  // a time off the quarter hour is refused with its place, nothing is stored, and the draft stays
  const from = period.locator(`[data-field="period/${start}/window/1/from"] input`)
  const save = settingsActions(page).getByRole('button', { name: 'Speichern' })
  await expect(from).toHaveValue('07:00')
  await from.fill('07:10')
  await save.click()
  await expect(editor(page).getByRole('alert')).toContainText('«07:10» ist keine Uhrzeit auf die Viertelstunde')
  await expect(editor(page).getByRole('alert')).toContainText(`Tarifperiode ab ${shown} · Zeitfenster 1 · Von`)
  await expect(settingsActions(page)).toHaveAttribute('data-state', 'unsaved')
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
  await save.click()
  await expect(editor(page).getByRole('alert')).toContainText('«5000» liegt nicht zwischen')
  // Abbrechen drops an edit of the energy costs and nothing is sent
  await price.fill('5000')
  await settingsActions(page).getByRole('button', { name: 'Abbrechen' }).click()
  await expect(editor(page).getByRole('alert')).toHaveCount(0)
  await expect(settingsActions(page)).not.toHaveAttribute('data-state', 'unsaved')
  // the period added before is part of the dropped draft: the form shows the stored settings again
  await expect(page.locator(`fieldset.energy-period[data-period="${start}"]`)).toHaveCount(0)
  expect((await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()).settings.periods.some((p: { valid_from: string }) => p.valid_from === start)).toBe(false)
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
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
  await expect(editor(page).getByRole('alert')).toHaveCount(2)
  await expect(editor(page).getByRole('alert').first()).toContainText('«5000» liegt nicht zwischen')
  await expect(editor(page).getByRole('alert').last()).toContainText('«200» liegt nicht zwischen')
  await expect(input('vat_percent')).toHaveAttribute('aria-invalid', 'true')
  expect((await stored()).periods[0].components[0].price).toBe(30)
  // the user corrects the price and changes the fee; meanwhile another session changes the VAT and the same fee
  await input('component/1/price').fill('20')
  await input('vat_percent').fill('8.1')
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
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
  await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
  await expect(settingsActions(page)).toHaveAttribute('data-state', 'unsaved')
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
  // a second Save is refused the same way and changes nothing
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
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
  // the next Save stores his changes, his new period included, and keeps the other one
  await saveSettings(page)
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
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
  await expect(editor(page).getByRole('alert')).toHaveCount(2)
  await expect(editor(page).getByRole('alert').first()).toContainText('«x» ist keine Zahl.')
  await expect(editor(page).getByRole('alert').last()).toContainText('«abc» ist keine Zahl.')
  await expect(heater).toHaveAttribute('aria-invalid', 'true')
  await expect(heater).toHaveValue('abc')
  await expect(settingsActions(page)).toHaveAttribute('data-state', 'unsaved')
  expect(sent).toBe(0)
  expect((await stored()).assignment.heater_buffer_kw).toBe(3)
  // an empty optional field is none and saves; the price is corrected
  await heater.fill('')
  await price.fill('30')
  await saveSettings(page)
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
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
  await expect(editor(page).getByRole('alert')).toHaveCount(1)
  await expect(editor(page).getByRole('alert')).toContainText('«abc» ist keine Zahl.')
  await expect(price).toHaveAttribute('aria-invalid', 'true')
  await expect(price).toHaveValue('abc')
  // Abbrechen drops the draft
  await settingsActions(page).getByRole('button', { name: 'Abbrechen' }).click()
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
  // this user removes the first line and changes the price of the other; meanwhile another session appends a line
  await period.locator('[data-component="1"]').getByRole('button', { name: 'Preisbestandteil entfernen' }).click()
  await input('component/1/price').fill('12')
  const other = twoLines()
  other.periods[0].components.push({ name: 'Abgabe', price: 2, price_low: 2 })
  await store(page, other)
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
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
  await saveSettings(page)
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
  // this user switches the allocation from energy to fixed shares: 100 % to the first consumer
  await page.locator('[data-field="fee_allocation"] select').selectOption('fixed')
  await expect(page.locator(`[data-field="fee_share/${first}"] input`)).toHaveValue('100')
  // meanwhile another session switches it to fixed shares as well, 60 to 40
  const other = { ...tariff(), fee_allocation: { mode: 'fixed', shares: { [first]: 60, [second]: 40 } } }
  await store(page, other)
  await settingsActions(page).getByRole('button', { name: 'Speichern' }).click()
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
  // his allocation, taken whole: the share of 40 the other session gave the second consumer goes; «Speichern» stores it
  await allocation.getByLabel(/^Ihr Wert/).check()
  await panel.getByRole('button', { name: 'Auswahl übernehmen' }).click()
  await expect(panel).toHaveCount(0)
  await expect(page.locator(`[data-field="fee_share/${first}"] input`)).toHaveValue('100')
  await expect(page.locator(`[data-field="fee_share/${second}"] input`)).toHaveValue('0')
  expect((await read()).settings.fee_allocation).toEqual({ mode: 'fixed', shares: { [first]: 60, [second]: 40 } })
  await saveSettings(page)
  expect((await read()).settings.fee_allocation).toEqual({ mode: 'fixed', shares: { [first]: 100 } })
  await store(page, tariff())
})

test('F23 F24 F33 a city tariff changed by hand is stored as changed and logged in one entry', async ({ page }, testInfo) => {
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
  await saveSettings(page)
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

  // the save is one entry of the local settings, with every changed value of the energy settings in it
  await page.getByRole('link', { name: 'Änderungen der lokalen Einstellungen' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
  const entry = page.locator('table.changes tbody tr[data-unit="settings"]').first()
  await expect(entry).toHaveAttribute('data-scope', 'local')
  await expect(entry.locator('.user .actor')).toHaveText(username())
  await expect(entry.locator(`li[data-part="energy"][data-setting="period/${start}/template/product"]`)).toHaveCount(1)
  await expect(entry.locator(`li[data-part="energy"][data-setting="period/${start}/fee/1/amount"]`)).toHaveCount(1)
  await expect(page.getByLabel('Art')).toHaveValue('local')
})

test('F23 F24 the energy view shows energy and costs per consumer, and a period without recording as such', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  // circuit 50 heats from now on, so the power of the heat pump goes to it
  await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 0 })
  await energyPage(page)
  const circuit = page.locator('table.energy-costs tr[data-consumer="circuit_1_1"]')
  // the recorder samples every 3s in the test stack; only time brings the next sample
  await expect(async () => {
    await page.locator('header .status-area').getByRole('button', { name: 'Alle Werte neu lesen' }).click()
    await showSourceAmounts(page)
    expect(numeric(await sourceRow(page, 'circuit_1_1').locator('[data-field="kwh"]').getAttribute('data-value', { timeout: 5000 }), 'recorded circuit energy')).toBeGreaterThan(0)
  }).toPass({ timeout: 90_000 })
  await expect(circuit.locator('th')).toHaveText('50 FBH Haus')
  expect(numeric(await row(page, 'total').locator('[data-field="chf"]').getAttribute('data-value'), 'total electricity cost')).toBeGreaterThan(0)
  await expect(page.locator('section.energy-page figure[data-chart]')).toHaveCount(2)
  await expect(page.locator('section.energy-page figure[data-empty="true"]')).toHaveCount(0)
  await expect(page.locator('table.energy-costs tbody tr').first()).toHaveAttribute('data-consumer', /circuit_1_[123]|hot_water/)
  await expect(tariffLink(page)).toHaveCount(1)
  await expect(tariffLink(page)).toHaveAccessibleName('Energieeinstellungen öffnen')
  const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
  const help = page.locator('caption[data-energy="scope"] button.help')
  await expect(help).toHaveAccessibleName(/Kosten/)
  await help.press('Enter')
  const explanation = page.locator('.popover:not([hidden]) .help-text')
  await expect(explanation).toHaveText(german['help.energy.period_costs'])
  await expect(explanation.locator('p')).toHaveCount(1)
  await page.keyboard.press('Escape')
  await expect(help).toBeFocused()
  await expect(page.locator('.energy-coverage, .energy-projection, .energy-method, .energy-circuit-history')).toHaveCount(0)

  // a day is shown per hour
  await page.getByRole('button', { name: 'Tag', exact: true }).click()
  await expect(page.locator('section.energy-page figure[data-chart] g.bar').first()).toBeAttached()
  await expect(page.locator('section.energy-page figure[data-chart] text.tick').filter({ hasText: /^\d\d:00$/ }).first()).toBeAttached()

  // a range without any recording says so: all of it projected, or no data at all; its energy chart
  // (the second) draws no recorded energy
  await page.getByRole('button', { name: 'Eigener Zeitraum' }).click()
  await page.getByLabel('Von', { exact: true }).fill('2025-01-01')
  await page.getByLabel('Bis', { exact: true }).fill('2025-01-31')
  const resetDate = page.locator('.period-control .period-date')
  await expect(resetDate).toHaveText('31.01.2025')
  await reportOf(page, 'from=2025-01-01&to=2025-01-31', () => page.locator('header .status-area').getByRole('button', { name: 'Alle Werte neu lesen' }).click())
  await expect(resetDate).toHaveText('31.01.2025')
  const unrecorded = page.locator('[data-energy="empty"], [data-energy="all_projected"]')
  await expect(unrecorded).toHaveCount(1)
  expect([german['energy.no_data'], german['energy.projection']]).toContain(await unrecorded.textContent())
  await expect(unrecorded).toBeVisible()
  await expect(page.locator('section.energy-page .grid > .chart-frame:last-child figure rect[data-value]:not([data-projected])')).toHaveCount(0)
  // a year in the future is projected entirely from the recording and says so; its energy chart draws the projection alone
  await page.getByRole('button', { name: 'Jahr', exact: true }).click()
  // the field takes the year on `change`, when the input ends: Tab leaves the field, and the report of 2099 arrives
  const future = page.waitForResponse((r) => r.url().includes('/api/energy/report?') && r.url().includes('from=2099-') && r.ok())
  const year = page.getByLabel('Jahr', { exact: true })
  await year.fill('2099')
  await year.press('Tab')
  await future
  await expect(page.locator('[data-energy="all_projected"]')).toHaveText(german['energy.projection'])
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
    await page.getByRole('button', { name: 'Tag', exact: true }).click()
    const cost = page.locator('section.energy-page figure[data-chart]').first()
    // the recorder of the test stack samples the heat pump all the time, so today has energy
    await expect(cost.locator('rect[data-value^="-"]').first()).toBeAttached({ timeout: 90_000 })
    const top = numeric(await cost.locator('rect.plot-ground').getAttribute('y'), 'the top of the plot', 'y')
    const bottom = top + numeric(await cost.locator('rect.plot-ground').getAttribute('height'), 'the height of the plot', 'height')
    const zero = numeric(await cost.locator('line[data-zero]').getAttribute('y1'), 'the zero line', 'y1')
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
  await saveSettings(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await page.reload()
  await expect(rows).toHaveCount(without + 1)
  await expect(lastName()).toHaveValue('Rabatt')
  await expect(option).toBeChecked()
  expect((await names()).filter((n) => n === 'Rabatt')).toHaveLength(1)
  await option.click()
  await expect(option).not.toBeChecked()
  await expect(rows).toHaveCount(without)
  await saveSettings(page)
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
  const partial = page.locator('[data-energy="partial"]')
  const details = page.locator('details').filter({ has: page.locator('li[data-missing="Casa & PMI dinamica (base)"]') })
  const editTariff = tariffLink(page)
  await expect(editTariff).toHaveCount(1)
  await expect(editTariff).toHaveAttribute('data-energy', 'edit_tariff')
  await expect(editTariff).toHaveAccessibleName('Strompreise ergänzen')
  await expect(details).not.toHaveAttribute('open')
  await expect(partial.locator('li[data-missing]')).toHaveCount(2)
  await expect(partial.locator('li[data-missing]').first()).toBeHidden()
  await details.locator('summary').click()
  await expect(partial.locator('li[data-missing="Casa & PMI dinamica (base)"]')).toContainText('01.01.2026')
  await expect(partial.locator('li[data-missing="Tariffa trasporto (Utilizzo rete), dynamic"]')).toBeVisible()
  await expect(editTariff).toHaveCount(1)
  // One column heading identifies amounts based on the available prices.
  const totalChf = page.locator('table.energy-costs tr[data-consumer="total"] [data-field="chf"]')
  await expect(totalChf).toHaveAttribute('data-partial', 'true')
  await expect(page.locator('table.energy-costs').getByRole('columnheader', { name: 'Kosten mit bekannten Preisen' })).toBeVisible()
  await expect(page.locator('table.energy-costs')).not.toContainText('unvollständig')

  // the settings name both prices, explain the tariff in its three paragraphs, and add a line for each
  await editTariff.click()
  await expect(page).toHaveURL(/\/settings#energy$/)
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
  await saveSettings(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  const stored = await (await page.request.get(`${base('postgres')}/api/energy/settings`)).json()
  expect(stored.settings.periods[0].components.filter((c: { by_hand?: string }) => c.by_hand !== undefined).map((c: { by_hand: string }) => c.by_hand))
    .toEqual(['Casa & PMI dinamica (base)', 'Tariffa trasporto (Utilizzo rete), dynamic'])
  await energyPage(page)
  await expect(page.locator('table.energy-costs')).toBeVisible()
  await expect(page.locator('[data-energy="partial"]')).toHaveCount(0)
  await expect(page.locator('table.energy-costs [data-partial]')).toHaveCount(0)
})

test('F23 without recording the energy view names the reason', async ({ page }) => {
  await loggedIn(page, 'live')
  await energyPage(page)
  await expect(page.locator('[data-energy="inactive"]')).toBeVisible()
  await expect(page.locator('table.energy-costs')).toHaveCount(0)
})

test('F23 an unresolved VAT choice has one settings link and explains the charge in the calculation', async ({ page }) => {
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
    const link = tariffLink(page)
    const details = tariffDetails(page)
    const vat = details.locator('[data-energy="vat_unchecked"]')
    const labels: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
    await expect(link).toHaveCount(1)
    await expect(link).toHaveAttribute('data-energy', 'edit_tariff')
    await expect(link).toHaveAccessibleName(labels['energy.check_vat'])
    await expect(vat).toHaveText(labels['energy.vat_unchecked'])
    await expect(vat).toBeHidden()
    await details.locator(':scope > summary').press('Enter')
    await expect(vat).toBeVisible()
    await expect(link).toHaveCount(1)
    await link.click()
    await expect(page).toHaveURL(/\/settings#energy$/)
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
const sourceRow = (page: Page, code: string) => page.locator(`table.energy-source-amounts tr[data-consumer="${code}"]`)

async function showSourceAmounts(page: Page): Promise<void> {
  const details = page.locator('details.energy-breakdown')
  if (await details.getAttribute('open') === null) await details.locator('summary').click()
  await expect(details.locator('table.energy-source-amounts')).toBeVisible()
}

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

type AmountCell = { value: string | null, state: string | null, assigned: string | null }

/** The allocated amount used by a sum. Explicitly unassigned cells have no consumption value. */
function allocated (cell: AmountCell, what: string): number {
  if (cell.state === 'unassigned' || cell.state === 'unrated') {
    if (cell.value !== null) throw new Error(`${what}: a cell marked ${cell.state} claims a consumption value`)
    const assigned = numeric(cell.assigned, what, 'data-assigned-value')
    if (assigned !== 0) throw new Error(`${what}: a cell marked ${cell.state} has allocated energy`)
    return assigned
  }
  return numeric(cell.value, what)
}

/** Full series names, totals and swatches below the full-width stacked plot. */
async function endLabels (chart: Locator): Promise<Array<{ text: string, swatches: number, inside: boolean }>> {
  await expect(chart.locator('.chart-ends')).toBeVisible()
  return chart.locator('.chart-ends .series-total').evaluateAll(groups => groups.map(group => {
    const frame = group.closest('figure')!.getBoundingClientRect()
    const box = group.getBoundingClientRect()
    return {
      text: Array.from(group.querySelectorAll(':scope > span')).map(span => (span.textContent ?? '').replace(/\s+/g, ' ').trim()).join(' '),
      swatches: group.querySelectorAll('rect.fill').length,
      inside: box.width > 0 && box.left >= frame.left - 0.5 && box.right <= frame.right + 0.5 && box.top >= frame.top - 0.5 && box.bottom <= frame.bottom + 0.5
    }
  }))
}

/** The unrounded amount of a cell of the cost table; it waits five seconds for the cell at most. */
async function amount (page: Page, code: string, field: string): Promise<number> {
  const raw = await sourceRow(page, code).locator(`[data-field="${field}"]`).getAttribute('data-value', { timeout: 5000 })
  return numeric(raw, `the cell ${field} of the row ${code}`)
}

/** Each definite amount plus common consumption counted once, compared with the grand total. */
async function column (page: Page, field: string): Promise<{ parts: number[], total: number }> {
  const raw = await page.locator(`table.energy-source-amounts tbody tr[data-consumer] [data-field="${field}"]`).evaluateAll(cells => cells.map(c => ({
    value: c.getAttribute('data-value'), definite: c.getAttribute('data-definite'), state: c.getAttribute('data-state'), assigned: c.getAttribute('data-assigned-value')
  })))
  const parts = raw.map((cell, index) => {
    const label = `the cell ${index + 1} of the column ${field}`
    const displayed = allocated(cell, label)
    return cell.definite === null ? displayed : numeric(cell.definite, label)
  })
  parts.push(numeric(await sourceRow(page, 'total').locator(`[data-field="${field}"]`).getAttribute('data-shared'), 'joint amount counted in the total'))
  parts.push(numeric(await sourceRow(page, 'total').locator(`[data-field="${field}"]`).getAttribute('data-uncertain-use'), 'heat pump use not identified'))
  return { parts, total: await amount(page, 'total', field) }
}

test('F24 control: a missing, blank or non-numeric amount fails the helpers of the cost table, zero and negative amounts pass', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  const cell = sourceRow(page, 'total').locator('[data-field="kwh"]')
  await expect(cell).toBeAttached()
  // the helpers run on the real table: the attribute of the cell is changed in the page, then read by amount() and column()
  const set = async (value: string | null): Promise<void> => cell.evaluate((el, v) => { if (v === null) el.removeAttribute('data-value'); else el.setAttribute('data-value', v) }, value)
  await set(null)
  await expect(amount(page, 'total', 'kwh')).rejects.toThrow(/missing or blank/)
  await set('')
  await expect(amount(page, 'total', 'kwh')).rejects.toThrow(/missing or blank/)
  await set('   ')
  await expect(amount(page, 'total', 'kwh')).rejects.toThrow(/missing or blank/)
  await set('abc')
  await expect(amount(page, 'total', 'kwh')).rejects.toThrow(/no finite number/)
  await set('Infinity')
  await expect(amount(page, 'total', 'kwh')).rejects.toThrow(/no finite number/)
  // a zero and a negative amount are valid values
  await set('0')
  expect(await amount(page, 'total', 'kwh')).toBe(0)
  await set('-2.5')
  expect(await amount(page, 'total', 'kwh')).toBe(-2.5)
  // column() reads every cell of the column above the total: a body cell without the attribute fails it
  const body = page.locator('table.energy-source-amounts tbody tr [data-field="kwh"][data-value]').first()
  await expect(body).toBeAttached()
  await body.evaluate((el) => el.removeAttribute('data-value'))
  await expect(column(page, 'kwh')).rejects.toThrow(/missing or blank/)
})

/** Shows a day, a month, a year or the range, and waits for the table of that span. */
async function showSpan (page: Page, name: string): Promise<void> {
  const table = page.locator('table.energy-costs')
  const before = await table.getAttribute('data-range')
  await page.getByRole('button', { name, exact: true }).click()
  await expect(page.getByRole('button', { name, exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => await table.getAttribute('data-range'), { timeout: 30_000 }).not.toBe(before)
}

/**
 * The recorded kWh of every row of the table for the year of today, after a reload. The history of the stack is shared by the
 * cases and the browsers, so a case compares two readings and checks only the energy recorded between them. Every row but the
 * row of the unallocated fees carries its assigned kWh. Explicitly unassigned cells retain zero assigned energy;
 * this is not a measured zero consumption. Any other missing or non-numeric amount fails the reading.
 */
async function yearKwh (page: Page): Promise<Record<string, number>> {
  await page.reload()
  await showSpan(page, 'Jahr')
  const cells = await page.locator('table.energy-source-amounts tr[data-consumer]').evaluateAll(rows => rows
    .filter((r) => r.getAttribute('data-consumer') !== 'fees')
    .map((r) => {
      const cell = r.querySelector('[data-field="kwh"]')
      return [r.getAttribute('data-consumer') ?? '', { value: cell?.getAttribute('data-definite') ?? cell?.getAttribute('data-value') ?? null, state: cell?.getAttribute('data-state') ?? null, assigned: cell?.getAttribute('data-assigned-value') ?? null }] as const
    }))
  return Object.fromEntries(cells.map(([code, cell]) => [code, allocated(cell, `the assigned kWh of ${code}`)]))
}

/** The kWh of a consumer in a reading; a consumer without a row in the table has none. */
const kwhOf = (reading: Record<string, number>, code: string): number => reading[code] ?? 0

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
  /** Waits until the recorded kWh grew for `growing` and stayed for `steady`, measured from a reading taken now. */
  const recorded = async (growing: string[], steady: string[]): Promise<void> => {
    const from = await yearKwh(page)
    await expect(async () => {
      const reading = await yearKwh(page)
      for (const code of growing) expect(kwhOf(reading, code), `${code} gains energy`).toBeGreaterThan(kwhOf(from, code))
      for (const code of steady) expect(kwhOf(reading, code), `${code} gains none`).toBeCloseTo(kwhOf(from, code), 6)
    }).toPass({ timeout: 90_000 })
  }
  /**
   * Each heat pump consumer of the table is named and has its series in both charts: neither chart has a legend, and each names
   * the series once below its full-width plot, with its sum in CHF or kWh and one swatch, inside the card.
   */
  const listed = async (entries: Record<string, string>): Promise<void> => {
    await expect(charts).toHaveCount(2)
    for (const [code, name] of Object.entries(entries)) {
      await expect(row(page, code).locator('th')).toHaveText(name)
      const escaped = name.replace(/[.*+?^${}()|[\]\\/-]/g, '\\$&')
      for (const [chart, unit] of [[charts.nth(0), 'CHF'], [charts.nth(1), 'kWh']] as const) {
        await expect(chart.locator('.legend')).toHaveCount(0)
        // the charts draw the report of the table; their names and totals are read again until they stand, for five seconds at most
        await expect(async () => {
          const own = (await endLabels(chart)).filter((l) => l.text.startsWith(`${name} `))
          expect(own, `the name and total of ${name} in the ${unit} chart`).toHaveLength(1)
          expect(own[0].text).toMatch(new RegExp(`^${escaped} [−-]?\\d[\\d'’.,]* ${unit}$`))
          expect(own[0].swatches).toBe(1)
          expect(own[0].inside, `${name} stands inside the card`).toBe(true)
        }).toPass({ timeout: 5000 })
      }
    }
  }

  // circuit 50 heats alone: what is recorded from then on is its own
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 0 })
  await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
  await expect(async () => expect(kwhOf(await yearKwh(page), 'circuit_1_1')).toBeGreaterThan(0)).toPass({ timeout: 90_000 })
  await recorded(['circuit_1_1'], ['circuit_1_2', 'heating'])
  await listed({ circuit_1_1: names.circuit_1_1 })
  await expect(row(page, 'circuit_1_2').locator('th')).toHaveText(names.circuit_1_2)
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
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 1 })
  await recorded(['circuit_1_1', 'circuit_1_2', 'total'], ['heating'])
  await expect(charts).toHaveCount(2)
  for (const chart of await charts.all()) await expect(chart.locator('thead')).not.toContainText(/nicht aufgeteilt/i)
  const { parts, total } = await column(page, 'kwh')
  expect(parts.reduce((a, b) => a + b, 0)).toBeCloseTo(total, 4)

  // A failed return sensor still gives both active circuits an estimated amount.
  await fake('values', 'POST', { unit: '1/2', id: 1002, value: -273.15 })
  await recorded(['circuit_1_1', 'circuit_1_2', 'total'], ['heating'])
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
  const response = page.waitForResponse(r => new URL(r.url()).searchParams.has('whole_intervals') && r.ok())
  await link.click()
  await expect(page).toHaveURL(destination.href)
  await expect(page.locator('.unit[data-unit="1/1"] details.energy-circuit-history')).toHaveAttribute('open')
  const historyReply = await response
  const interval = new URL(historyReply.url()).searchParams
  const series = '1/1/5003'
  expect(interval.get('series')).toBe(series)
  expect(interval.get('from')).toBe(destination.searchParams.get('from'))
  const report = (await (await page.request.get(`${base('postgres')}/api/energy/report?from=${zurichDay(0).slice(0,4)}-01-01&to=${zurichDay(0).slice(0,4)}-12-31&step=month`)).json()).report
  expect(Number(interval.get('from'))).toBe(report.total.start)
  expect(Number(interval.get('to'))).toBeLessThanOrEqual(Math.floor(Date.now() / 1000))
  const history = await historyReply.json()
  const shown = page.locator(`table[data-history-series="${series}"]`)
  await expect(shown).toBeVisible()
  type Point = { t: number, v: number | null, min?: number, max?: number }
  const points: Point[] = history.series[series]
  const expected: Array<{time: number, state: string}> = []
  for (const p of points) {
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
  await expect(rows).toHaveCount(expected.length)
  const rendered = await rows.evaluateAll(nodes => nodes.map(tr => ({
    time: Number(tr.getAttribute('data-at')), state: tr.getAttribute('data-state-code') ?? tr.lastElementChild?.textContent
  })))
  expect(rendered).toEqual(expected)
  if (history.incomplete.includes(series)) await expect(page.locator('.energy-circuit-history').getByText(german['energy.circuit_history_gap']).first()).toBeVisible()
})

test('F24 heat pump electricity with uncertain use remains in the total and never becomes a consumer', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // The recorder retains pump electricity under "other" when a tank temperature rise
  // coincides with the tank heater and the pump supplies no charging signal.
  let knownHotWater = 0
  await page.route('**/api/energy/report?**', async route => {
    const response = await route.fetch()
    const envelope = await response.json()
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
      Object.assign(r, value, { kwh: value.kwh + metered(5).kwh, chf: value.chf + metered(5).chf, partial: false,
        consumers: { circuit_1_1: entry(metered(4 - knownHotWater)), circuit_1_2: entry(metered(0)),
          hot_water: entry(metered(knownHotWater)), heater_hot_water: entry(metered(1)), other: entry(value) },
        fees_unallocated_chf: 0, projected_fees_unallocated_chf: 0,
        shared_kwh: 0, shared_chf: 0, shared_projected_kwh: 0, shared_projected_chf: 0,
        projected_seconds: accounted ? 300 : 0 })
    }
    await route.fulfill({ response, json: envelope })
  })
  await energyPage(page)
  await expect(row(page, 'other')).toHaveCount(0)
  await expect(row(page, 'circuit_1_2').locator('[data-field="kwh"]')).toHaveAttribute('data-state', 'unassigned')
  await expect(row(page, 'circuit_1_2').locator('[data-field="chf"]')).toHaveAttribute('data-state', 'unassigned')
  await expect(row(page, 'circuit_1_1').locator('[data-field="kwh"]')).toHaveAttribute('data-partial', 'true')
  for (const field of ['kwh', 'chf', 'kwh_share', 'chf_share']) {
    await expect(row(page, 'hot_water').locator(`[data-field="${field}"]`)).toHaveAttribute('data-state', 'unassigned')
  }
  await expect(sourceRow(page, 'hot_water').locator('[data-field="chf"]')).toHaveAttribute('data-state', 'unassigned')
  const heater = row(page, 'heater_hot_water')
  await expect(heater.locator('[data-field="kwh"]')).toHaveAttribute('data-value', '1')
  await expect(heater.locator('[data-field="chf"]')).toHaveAttribute('data-value', '0.2')
  await expect(heater.locator('[data-partial]')).toHaveCount(0)
  const note = page.locator('[data-energy="pump_use"]')
  await expect(note).toContainText(/1\.13 kWh.*0\.34 CHF/)
  await expect(note).toContainText(/0\.52 kWh.*[-−]0\.11 CHF/)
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
  await page.goto(base('postgres'))
  const overview = page.locator('.slot[data-card="cost"]')
  await expect(overview).toBeVisible()
  await expect(overview.locator('[data-comparison="yesterday"] dt')).toHaveText('Gestern')
  await expect(overview).not.toContainText('Nicht zugeordnet')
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
    CROSS JOIN (VALUES ('circuit_1_1',0.25),('circuit_1_2',0.75)) AS v(code,amount)`)
  try {
    expect((await page.request.post(settings, { headers, data: { ...original, periods: [tariff] } })).ok()).toBe(true)
    await energyPage(page)
    await page.getByRole('button', { name: 'Tag', exact: true }).click()
    const day = page.locator('input[name="day"]')
    await day.fill(dates[0])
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
    await showSourceAmounts(page)
    for (const code of ['circuit_1_1', 'circuit_1_2']) {
      const source = sourceRow(page, code)
      const energy = source.locator('[data-field="kwh"]')
      const credit = source.locator('[data-field="chf"]')
      await expect(energy).toHaveAttribute('data-value', '48')
      await expect(credit).toHaveAttribute('data-value', '-12')
      await expect(source.locator('[data-state="bounded"]')).toHaveCount(0)
    }
    const link = row(page, 'circuit_1_1').getByRole('link')
    await expect(link).toHaveAttribute('href', /unit\/1\/1\?from=\d+&to=\d+#circuit-history$/)
    await day.fill(dates[1])
    await expect(table).toHaveAttribute('data-range', dates[1] + ' ' + dates[1])
    for (const [code, kwh, chf, share] of [['circuit_1_1', 24, -6, 25], ['circuit_1_2', 72, -18, 75]] as const) {
      const circuit = row(page, code)
      for (const [field, value] of [['kwh', kwh], ['chf', chf], ['kwh_share', share], ['chf_share', share]] as const) {
        await expect(circuit.locator(`[data-field="${field}"]`)).toHaveAttribute('data-value', String(value))
      }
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
      await postgresSql(`DELETE FROM energy_quarter WHERE ${window} AND consumer IN ('heating@3','circuit_1_1','circuit_1_2')`)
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
  type Amounts = { kwh: number, chf: number, projected_kwh: number, projected_chf: number }
  type ShownRow = Amounts & { fees_chf: number, fees_unallocated_chf: number, projected_fees_unallocated_chf: number,
    consumers: Record<string, Amounts & {fee_chf: number, energy_chf: number}> }
  type ShownReport = { consumers: string[], total: ShownRow, rows: ShownRow[] }
  const reloadReport = async (): Promise<ShownReport> => {
    const received = page.waitForResponse((response) => response.url().includes('/api/energy/report?') && response.ok())
    await page.reload()
    return (await (await received).json()).report
  }
  const inventories = async (report: ShownReport): Promise<void> => {
    const fees = report.total.fees_unallocated_chf !== 0 || report.total.projected_fees_unallocated_chf !== 0
    const expectedRows = [...report.consumers.filter(name => name !== 'other'), ...(fees ? ['fees'] : [])]
    await expect.poll(async () => await page.locator('table.energy-costs tbody tr').evaluateAll((rows) => rows.map((row) => row.getAttribute('data-consumer')))).toEqual(expectedRows)
    const rows = await page.locator('table.energy-source-amounts tbody tr[data-consumer]').evaluateAll((rows) => rows.map((row) => {
      const name = row.querySelector('th')!.cloneNode(true) as HTMLElement
      name.querySelectorAll('small').forEach((note) => note.remove())
      const assigned = (field: string) => row.querySelector(`[data-field="${field}"]`)?.getAttribute('data-value') ?? row.querySelector(`[data-field="${field}"]`)?.getAttribute('data-assigned-value') ?? null
      return { code: row.getAttribute('data-consumer'), name: name.textContent!.trim(), unknown: row.getAttribute('data-allocation') === 'unknown', chf: assigned('chf'), projectedChf: assigned('chf_projected'), projectedKwh: assigned('kwh_projected') }
    }))
    const consumerRows = rows.filter((row) => row.code !== 'fees')
    const costName = (row: typeof rows[number]): string => row.unknown ? `Grundgebühren für ${row.name}` : row.name
    const money = consumerRows.filter((row) => !row.unknown || numeric(row.chf, row.name) !== 0 || numeric(row.projectedChf, row.name) !== 0).map(costName)
    if (report.total.fees_unallocated_chf !== 0) money.push(rows.find((row) => row.code === 'fees')!.name)
    money.push(...consumerRows.filter((row) => numeric(row.projectedChf, row.name) !== 0).map((row) => `${costName(row)}: Hochrechnung`))
    if (report.total.projected_fees_unallocated_chf !== 0) money.push(`${rows.find((row) => row.code === 'fees')!.name}: Hochrechnung`)
    const energy = consumerRows.filter((row) => !row.unknown).map((row) => row.name)
    energy.push(...consumerRows.filter((row) => numeric(row.projectedKwh, row.name) !== 0).map((row) => `${row.name}: Hochrechnung`))
    const charts = page.locator('section.energy-page figure[data-chart]')
    for (const [chart, expected, field] of [[charts.nth(0), money, 'chf'], [charts.nth(1), energy, 'kwh']] as const) {
      const projectedField = `projected_${field}` as const
      const totalsOnly = report.rows.some(r => ([field, projectedField] as const).some(source => {
        const fee = source === 'chf' ? r.fees_unallocated_chf : source === 'projected_chf' ? r.projected_fees_unallocated_chf : 0
        const assigned = consumerRows.reduce((sum, c) => sum + (r.consumers[c.code!]?.[source] ?? 0), fee)
        return Math.abs(assigned - r[source]) > 1e-8
      }))
      const totalLabel = 'Gesamte Anlage'
      const totalCell = (name: string) => sourceRow(page, 'total').locator(`[data-field="${name}"]`)
      const inventory = totalsOnly
        ? [...(report.rows.some(r => r[field] !== 0) ? [totalLabel] : []), ...(report.rows.some(r => r[projectedField] !== 0) ? [`${totalLabel}: Hochrechnung`] : [])]
        : expected
      await expect.poll(async () => await chart.locator('thead th').evaluateAll(cells => cells.slice(1, -1).map(cell => cell.textContent!.trim()))).toEqual(inventory)
      const segments = await chart.locator('svg rect[data-value]').evaluateAll((parts) => parts.map((part) => part.getAttribute('data-value')))
      const chartTotal = segments.map((value) => numeric(value, 'a chart segment')).reduce((sum, value) => sum + value, 0)
      const uncertain = report.total.consumers.other
      expect(numeric(await totalCell(field).getAttribute('data-uncertain-use'), 'recorded pump electricity with uncertain use')).toBeCloseTo(uncertain?.[field] ?? 0, 8)
      expect(chartTotal).toBeCloseTo(await amount(page, 'total', field) + await amount(page, 'total', `${field}_projected`), 4)
    }
  }
  try {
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
    await fake('values', 'POST', { unit: '1007/1', id: 1114, value: 73 })
    await fake('values', 'POST', { unit: '3/1', id: 1001, value: 45 })
    await fake('values', 'POST', { unit: '1007/1', id: 1021, value: 45 })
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
          expect(numeric(await cell.getAttribute('data-value'), code)).toBeCloseTo(consumer[field] + consumer[`projected_${field}`], 8)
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
      'assignment/hot_water_rise', 'assignment/heater_buffer_kw', 'assignment/heater_hot_water_kw'
    ])
    await expect(page.locator('[data-field="assignment/hot_water_rise"] input')).toBeVisible()
    await expect(page.locator('[data-field="assignment/heater_buffer_kw"] input')).toBeVisible()
    await expect(page.locator('[data-field="assignment/heater_hot_water_kw"] input')).toBeVisible()
    await page.locator('[data-field="assignment/hot_water_rise"] input').fill('4')
    await page.locator('[data-field="assignment/heater_buffer_kw"] input').fill('4')
    await page.locator('[data-field="assignment/heater_hot_water_kw"] input').fill('2')
    await saveSettings(page)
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

/** The report the page asks for next, by a part of its address, and the action that makes it ask. */
async function reportOf (page: Page, address: string, action: () => Promise<void>): Promise<{ url: URL, report: { from: string, to: string, step: string, rows: Array<{ label: string, start: number, end: number }>, total: { start: number, end: number } } }> {
  const answer = page.waitForResponse((r) => r.url().includes('/api/energy/report?') && r.url().includes(address) && r.request().method() === 'GET')
  await action()
  const response = await answer
  expect(response.status()).toBe(200)
  return { url: new URL(response.url()), report: (await response.json()).report }
}

/** A date YYYY-MM-DD by the clock of Zurich, `offset` days from today. */
const zurichDay = (offset: number): string => new Intl.DateTimeFormat('sv-SE', { timeZone: 'Europe/Zurich' }).format(new Date(Date.now() + offset * 86_400_000))

test('F26 keyboard navigation keeps distinct 24-hour windows on the 25-hour Swiss day', async ({ page }) => {
  const live = new Date('2026-10-25T23:30:00+01:00')
  await page.clock.setFixedTime(live)
  await loggedIn(page, 'postgres')
  await energyPage(page)
  const controls = page.locator('.energy-page .period-control')
  const day = controls.getByRole('button', { name: 'Tag', exact: true })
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
  await move(endDate, 0, 'Space')
  await expect(endDate).toBeFocused()
})

test('F26 the day shows exactly the 24 hours up to now across midnight; «Früher» and «Später» move by 24 hours, and any other date shows its calendar day', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  const later = page.getByRole('button', { name: 'Später', exact: true })
  const earlier = page.getByRole('button', { name: 'Früher', exact: true })
  const date = page.getByLabel('Datum', { exact: true })
  const endDate = page.locator('.energy-page .page-head .period-control .period-date')

  // «Tag» with today: exactly the 24 hours that end now, per clock hour, the first and the last one partial
  const before = Math.floor(Date.now() / 1000)
  const now = await reportOf(page, 'until=', async () => await page.getByRole('button', { name: 'Tag', exact: true }).click())
  const until = Number(now.url.searchParams.get('until'))
  expect(until).toBeGreaterThanOrEqual(before - 60)
  expect(until).toBeLessThanOrEqual(Math.floor(Date.now() / 1000) + 60)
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
  const startDay = new Intl.DateTimeFormat('sv-SE', { timeZone: 'Europe/Zurich' }).format(new Date(rows[0].start * 1000))
  expect(labels[0].slice(0, 10)).toBe(startDay)
  expect(labels[labels.length - 1].slice(0, 10)).toBe(zurichDay(0))
  expect(labels.every((l) => /^\d{4}-\d\d-\d\d \d\d:00$/.test(l))).toBe(true)
  // the axis names the real clock hours
  const ticks = page.locator('section.energy-page figure[data-chart]').first().locator('text.tick').filter({ hasText: /^\d\d:00$/ })
  await expect(ticks.first()).toBeAttached()
  await expect(date).toHaveValue(zurichDay(0))

  // «Früher» moves the 24 hours back by 24 hours, «Später» forward again
  const back = await reportOf(page, 'until=', async () => await earlier.click())
  expect(Number(back.url.searchParams.get('until'))).toBe(until - 86_400)
  expect(back.report.total.end - back.report.total.start).toBe(86_400)
  await expect(date).toHaveValue(zurichDay(-1))
  await expect(endDate).toHaveText(zurichDay(-1).split('-').reverse().join('.'))
  await expect(earlier).toHaveText('‹')
  await expect(later).toHaveText('›')
  const again = await reportOf(page, 'until=', async () => await later.click())
  expect(Number(again.url.searchParams.get('until'))).toBe(until)

  // «Später» from today shows tomorrow's calendar day, projected; «Früher» returns to the 24 hours up to now
  const tomorrow = zurichDay(1)
  const next = await reportOf(page, `from=${tomorrow}&to=${tomorrow}&step=hour`, async () => await later.click())
  expect(next.report.rows[0].label).toBe(`${tomorrow} 00:00`)
  await expect(date).toHaveValue(tomorrow)
  const today = await reportOf(page, 'until=', async () => await earlier.click())
  expect(Number(today.url.searchParams.get('until'))).toBeGreaterThanOrEqual(until)
  await expect(date).toHaveValue(zurichDay(0))

  // a date chosen in the field shows its calendar day from 00:00 to 24:00: yesterday, and tomorrow, which stays tomorrow
  const yesterday = zurichDay(-1)
  const past = await reportOf(page, `from=${yesterday}&to=${yesterday}&step=hour`, async () => await date.fill(yesterday))
  expect(past.report.rows[0].label).toBe(`${yesterday} 00:00`)
  expect(past.report.rows[past.report.rows.length - 1].label).toBe(`${yesterday} 23:00`)
  const chosen = await reportOf(page, `from=${tomorrow}&to=${tomorrow}&step=hour`, async () => await date.fill(tomorrow))
  expect(chosen.report.rows[0].label).toBe(`${tomorrow} 00:00`)
  await expect(date).toHaveValue(tomorrow)
  expect(chosen.report.total.forecast_seconds).toBeGreaterThan(0)
  // choosing today again shows the 24 hours up to now
  const latest = await reportOf(page, 'until=', async () => await endDate.click())
  await expect(endDate).toHaveText(zurichDay(0).split('-').reverse().join('.'))
  expect(Number(latest.url.searchParams.get('until'))).toBeGreaterThanOrEqual(until)
  const historyPage = await page.context().newPage()
  for (const [day, hours] of [['2024-03-31', 23], ['2024-10-27', 25]] as const) {
    const calendar = await reportOf(page, `from=${day}&to=${day}`, async () => await date.fill(day))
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
  const assumed = tariffDetails(page).locator('[data-energy="tariff_assumed"]')
  await expect(async () => {
    await page.reload()
    await expect(assumed).toBeAttached({ timeout: 5000 })
  }).toPass({ timeout: 90_000 })
  await expect(assumed).toBeHidden()
  await tariffDetails(page).locator('summary').click()
  await expect(assumed).toBeVisible()
  const [y, m, d] = zurichDay(1).split('-')
  await expect(assumed).toContainText(`${d}.${m}.${y}`)
  await expect(tariffLink(page)).toHaveCount(1)
  await expect(row(page, 'total').locator('[data-field="chf"]')).not.toHaveAttribute('data-partial')
  expect(await amount(page, 'total', 'chf') + await amount(page, 'total', 'chf_projected')).toBeGreaterThan(0)
  await expect(page.locator('[data-energy="untariffed_projected"]')).toHaveCount(0)

  // no tariff period at all: the energy stays, its projected costs have no price and say so
  const none = tariffWithHeaterRatings()
  none.periods = []
  await store(page, none)
  const setupTariff = tariffLink(page)
  await expect(async () => {
    await page.reload()
    await expect(setupTariff).toHaveAccessibleName('Tarif einrichten', { timeout: 5000 })
  }).toPass({ timeout: 90_000 })
  await expect(setupTariff).toHaveCount(1)
  await expect(setupTariff).toHaveAttribute('data-energy', 'no_tariff')
  await expect(page.locator('[data-energy="untariffed"],[data-energy="untariffed_projected"],[data-energy="gaps"],[data-energy="tariff_assumed"]')).toHaveCount(0)
  await expect(tariffDetails(page)).toHaveCount(0)
  const projected = sourceRow(page, 'total').locator('[data-field="chf_projected"]')
  await expect(projected).toHaveAttribute('data-partial', 'true')
  await expect(projected).toHaveText('—')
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

/** Where the name, the help button and the control of a line of a form stand. */
const lineParts = (row: Locator): Promise<{ name: DOMRect, help: DOMRect, control: DOMRect }> => row.evaluate((r) => ({
  name: r.querySelector('.form-label .name')!.getBoundingClientRect().toJSON(),
  help: r.querySelector('.form-label button.help')!.getBoundingClientRect().toJSON(),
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
    const vat = await lineParts(period.locator('[data-field$="/vat_included"]'))
    expect(vat.help.top < vat.name.bottom && vat.help.bottom > vat.name.top, `the help stands beside the name at ${width} px`).toBe(true)
    // side by side the checkbox stands on the line of the name; stacked, under it
    if (width === 1280) expect(vat.control.top < vat.name.bottom && vat.control.bottom > vat.name.top, 'the checkbox stands on the line of the name').toBe(true)
    else expect(vat.control.top, 'the checkbox stands under the name').toBeGreaterThanOrEqual(vat.name.bottom - 1)
  }
  await page.setViewportSize({ width: 1280, height: 720 })
  await choose()
  await expect(dateField).toHaveValue('2026-01-01')
  // a date set to another day and back to today is the user's choice and stays; nothing was saved, so a reload starts again
  await page.reload()
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeVisible()
  await added()
  await dateField.fill('2026-06-15')
  await dateField.fill(today)
  await choose()
  await expect(dateField).toHaveValue(today)
  // a stored period entered by hand on today's date keeps it when its first template is chosen
  const manual = tariff()
  manual.periods[0].valid_from = today
  await store(page, manual)
  await page.reload()
  await expect(period).toHaveCount(1)
  await expect(dateField).toHaveValue(today)
  await choose()
  await expect(dateField).toHaveValue(today)
})

test('F24 projected energy is marked in the table and in both charts, and the totals add up for a day, a month, a year and a range', async ({ page }) => {
  test.setTimeout(240_000)
  await loggedIn(page, 'postgres')
  await store(page, tariff())
  await energyPage(page)
  await expect(sourceRow(page, 'total')).toBeAttached()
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
    await showSpan(page, 'Eigener Zeitraum')
    expect(await amount(page, 'hot_water', 'kwh')).toBeGreaterThanOrEqual(0.1 - 1e-9)
    expect(await amount(page, 'hot_water', 'kwh_projected')).toBeGreaterThan(0)
    expect(await amount(page, 'hot_water', 'chf_projected')).toBeGreaterThan(0)
    await showSourceAmounts(page)
    await expect(page.locator('table.energy-source-amounts').getByRole('columnheader', { name: 'kWh hochgerechnet' })).toBeVisible()
    await expect(page.locator('table.energy-source-amounts').getByRole('columnheader', { name: 'CHF hochgerechnet' })).toBeVisible()
    const charts = page.locator('section.energy-page figure[data-chart]')
    await expect(charts).toHaveCount(2)
    // each consumer with a projected amount in the table, and the unallocated fees in the cost chart, has its own projected series in
    // its colour, named «‹Verbraucher›: Hochrechnung» below the plot with its sum and the dashed swatch; no other series is
    // projected, and the projected sums give the projected total of the table
    const german: Record<string, string> = JSON.parse(readFileSync('crates/i18n/de.json', 'utf8'))
    const projectedName = (name: string): string => german['energy.consumer_projection'].replace('{name}', name)
    const tableRows = await page.locator('table.energy-source-amounts tbody tr[data-consumer]').evaluateAll((rows) => rows.map((r) => ({
      name: (r.querySelector('th')?.textContent ?? '').trim(),
      kwh_projected: r.querySelector('[data-field="kwh_projected"]')?.getAttribute('data-value') ?? null,
      chf_projected: r.querySelector('[data-field="chf_projected"]')?.getAttribute('data-value') ?? null
    })))
    for (const [index, [field, unit, decimals]] of ([['chf_projected', 'CHF', 2], ['kwh_projected', 'kWh', 1]] as const).entries()) {
      const chart = charts.nth(index)
      await expect(chart.locator('.legend')).toHaveCount(0)
      const expected = new Map(tableRows.filter((r) => r[field] !== null && Number(r[field]) !== 0).map((r) => [projectedName(r.name), numeric(r[field], `${r.name} ${field}`)]))
      expect(expected.size, `${unit}: a consumer is projected`).toBeGreaterThan(0)
      const labels = (await endLabels(chart)).filter((l) => l.text.includes(projectedName('')))
      const named = new Map(labels.map((l) => {
        const match = new RegExp(`^(.*) ([−-]?\\d[\\d'’.,]*) ${unit}$`).exec(l.text)
        expect(match, `${unit}: ${l.text}`).not.toBeNull()
        return [match![1], Number(match![2].replace(/['’]/g, '').replace('−', '-'))]
      }))
      expect([...named.keys()].sort(), `${unit}: one name and total per projected consumer`).toEqual([...expected.keys()].sort())
      for (const [name, value] of expected) expect(Math.abs(named.get(name)! - value), `${unit} ${name}`).toBeLessThanOrEqual(0.5 * 10 ** -decimals + 1e-9)
      const projectedTotal = await amount(page, 'total', field)
      const footer = sourceRow(page, 'total').locator(`[data-field="${field}"]`)
      const shared = numeric(await footer.getAttribute('data-shared'), 'shared projection')
      const uncertain = numeric(await footer.getAttribute('data-uncertain-use'), 'projection with uncertain use')
      expect(Math.abs([...expected.values()].reduce((a, b) => a + b, 0) + shared + uncertain - projectedTotal), `${unit}: consumer projections plus the disclosed amounts give the projected total`).toBeLessThan(1e-6)
      for (const label of await chart.locator('.chart-ends .series-total').filter({ hasText: projectedName('') }).all()) await expect(label.locator('rect.fill.projected')).toHaveCount(1)
      await expect(chart.locator('rect.projected[data-projected="true"]').first()).toBeAttached()
    }
    await expect(page.locator('[data-energy="forecast"], [data-energy="methods"], .energy-coverage')).toHaveCount(0)

    // every column adds up to its total, recorded and projected, for every span
    for (const span of ['Tag', 'Monat', 'Jahr', 'Eigener Zeitraum']) {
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
  await saveSettings(page)
  await expect(page.getByRole('status').filter({ hasText: 'Gespeichert.' })).toBeVisible()
  await page.reload()
  await expect(field).toHaveValue('4.5')
  const response = await page.request.get(`${base('postgres')}/api/energy/settings`)
  expect(response.status()).toBe(200)
  const stored = (await response.json()).settings.assignment
  expect(stored.heater_buffer_kw).toBe(4.5)
  expect(stored.pool_circuit).toBe('1/2')
})

test('F24 F33 the former address of the tariff settings leads to their group on the settings page, which saves every group with one Save', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await page.goto(`${base('postgres')}/energy/settings`)
  await expect(page).toHaveURL(/\/settings#energy$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  const heading = page.getByRole('heading', { level: 2, name: 'Energiekosten' })
  await expect(heading).toBeFocused()
  await expect(heading).toBeInViewport()
  // the last group of the page; the page has one Save and one Cancel, and no group or field a Save of its own
  await expect(page.locator('section.operating-page h2').last()).toHaveText('Energiekosten')
  await expect(editor(page)).toBeVisible()
  await expect(editor(page).getByRole('button', { name: 'Speichern' })).toHaveCount(0)
  await expect(settingField(page, 'RECORDER_INTERVAL')).toBeVisible()
  await expect(page.locator('section.operating-page').getByRole('button', { name: 'Speichern' })).toHaveCount(1)
  await expect(settingsActions(page).getByRole('button')).toHaveText(['Speichern', 'Abbrechen'])
  await expect(settingsActions(page).getByRole('button', { name: 'Speichern' })).toBeDisabled()
})
