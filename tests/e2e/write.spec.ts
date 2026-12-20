import { test, expect, type Page } from '@playwright/test'
import { amountField, base, chooseLevel, deviceValue, fake, loggedIn, observedDatapoint, openEditor, posts, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

/**
 * Opens a unit page; `level` chooses the display level first. 3106 of the heating buffer and 2702 of the
 * controller are specialist settings that only «Profi» changes (`crates/catalogue/levels.json`).
 */
async function open (page: Page, path: string, level?: 'expert'): Promise<void> {
  await loggedIn(page, 'live')
  if (level) await chooseLevel(page, level)
  await page.goto(`${base('live')}${path}`)
  await settled(page)
}

test('F5 a number is validated, confirmed, written and read back', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  await openEditor(row)
  await amountField(row).fill('31')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alert')).toHaveText('Der Wert liegt über dem Maximum 30.0.')
  expect(await posts()).toHaveLength(0)

  await amountField(row).fill('21.5')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alertdialog')).toContainText('auf 21.5 °C setzen?')
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toHaveText('Gespeichert. Der SmartGuard meldet jetzt: 21.5 °C')
  await expect(row.locator('.message.warning')).toContainText('Änderungen werden nicht aufgezeichnet.')
  const sent = await posts()
  expect(sent).toHaveLength(1)
  expect(sent[0].path).toBe('/api/v1/1001/42424242/1/1/datapoints/5201')
  expect(JSON.parse(sent[0].body ?? '')).toEqual({ value: 21.5 })
  expect(await deviceValue('1/1', 5201)).toBe(21.5)
  await page.reload()
  await settled(page)
  await expect(row.locator('.reading')).toHaveText('21.5 °C')
})

test('F5 an option is chosen from the list of the document', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5004"]')
  await openEditor(row)
  await expect(row.locator('select option')).toHaveText(['Automatikbetrieb', 'Normalbetrieb', 'Reduziert', 'Frostschutz', 'Heizen', 'Kühlen'])
  await row.locator('select').selectOption({ label: 'Reduziert' })
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toContainText('Reduziert')
  expect(await deviceValue('1/1', 5004)).toBe(2)
})

test('F5 F29 a switch writes a boolean', async ({ page }) => {
  await open(page, '/unit/2/1', 'expert')
  const row = page.locator('tr[data-datapoint="3106"]')
  await openEditor(row)
  await expect(row.getByRole('switch')).not.toBeChecked()
  await row.getByRole('switch').check()
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alertdialog')).toContainText('von Nein auf Ja setzen?')
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toContainText('Ja')
  expect(await deviceValue('2/1', 3106)).toBe(true)
  expect(JSON.parse((await posts())[0].body ?? '')).toEqual({ value: true })
})

test('F5 F29 Save waits while the field holds the value of the device, for a number, an option and a switch', async ({ page }) => {
  await open(page, '/unit/1/1', 'expert')
  const number = page.locator('tr[data-datapoint="5201"]')
  await expect(number.locator('.reading')).toHaveText('17.5 °C')
  await openEditor(number)
  const save = number.getByRole('button', { name: 'Speichern' })
  await expect(save, 'the value as read').toBeDisabled()
  await amountField(number).fill('17,50')
  await expect(save, 'the same number written otherwise').toBeDisabled()
  await amountField(number).fill('18')
  await expect(save).toBeEnabled()
  await amountField(number).fill('17.5')
  await expect(save).toBeDisabled()
  const option = page.locator('tr[data-datapoint="5004"]')
  await openEditor(option)
  await expect(option.locator('select option:checked')).toHaveText('Automatikbetrieb')
  await expect(option.getByRole('button', { name: 'Speichern' })).toBeDisabled()
  await option.locator('select').selectOption({ label: 'Reduziert' })
  await expect(option.getByRole('button', { name: 'Speichern' })).toBeEnabled()
  await option.locator('select').selectOption({ label: 'Automatikbetrieb' })
  await expect(option.getByRole('button', { name: 'Speichern' })).toBeDisabled()
  await page.goto(`${base('live')}/unit/2/1`)
  await settled(page)
  const toggle = page.locator('tr[data-datapoint="3106"]')
  await expect.poll(() => observedDatapoint(page, 'live', '2/1', 3106), { timeout: 60_000 }).toMatchObject({
    status: 200, body: { reading: { state: 'value', value: false } }
  })
  await openEditor(toggle)
  await expect(toggle.getByRole('button', { name: 'Speichern' })).toBeDisabled()
  await expect(toggle.getByRole('switch')).not.toBeChecked()
  await toggle.getByRole('switch').check()
  await expect(toggle.getByRole('button', { name: 'Speichern' })).toBeEnabled()
  await toggle.getByRole('switch').uncheck()
  await expect(toggle.getByRole('button', { name: 'Speichern' })).toBeDisabled()
  expect(await posts(), 'nothing is written').toHaveLength(0)
})

test('F5 an option the device answers as false or true is selected, Save waits, and another option is written', async ({ page }) => {
  await loggedIn(page, 'live')
  for (const [answer, label] of [[false, 'Automatikbetrieb'], [true, 'Normalbetrieb']] as const) {
    await reset()
    // the device answers the integer datapoint 5004 with a boolean
    await fake('panel', 'POST', { unit: '1/1', id: 5004, value: answer })
    await expect.poll(() => observedDatapoint(page, 'live', '1/1', 5004)).toMatchObject({ status: 200, body: { raw: answer } })
    await page.goto(`${base('live')}/unit/1/1`)
    await settled(page)
    const row = page.locator('tr[data-datapoint="5004"]')
    await openEditor(row)
    const select = row.locator('select')
    const save = row.getByRole('button', { name: 'Speichern' })
    await expect(select.locator('option:checked'), `${answer} selects its option`).toHaveText(label)
    await expect(save, `${answer} is the value of the device`).toBeDisabled()
    expect(await posts(), 'nothing is written').toHaveLength(0)
    await select.selectOption({ label: 'Reduziert' })
    await expect(save).toBeEnabled()
    await save.click()
    await expect(row.getByRole('alertdialog')).toContainText(`von ${label} auf Reduziert setzen?`)
    await row.getByRole('button', { name: 'Bestätigen' }).click()
    await expect(row.locator('.message.success')).toHaveText('Gespeichert. Der SmartGuard meldet jetzt: Reduziert')
    const sent = await posts()
    expect(sent).toHaveLength(1)
    expect(JSON.parse(sent[0].body ?? '')).toEqual({ value: 2 })
    expect(await deviceValue('1/1', 5004)).toBe(2)
    await page.keyboard.press('Escape')
    await expect(select.locator('option:checked'), 'the option read back').toHaveText('Reduziert')
    await expect(save, 'the value read back').toBeDisabled()
  }
})

test('F5 F29 cancel sends nothing', async ({ page }) => {
  await open(page, '/controller', 'expert')
  const row = page.locator('tr[data-datapoint="2702"]')
  await openEditor(row)
  // option 3 of the datapoint is «Eco»; its label has changed over time, its value has not
  await row.locator('select').selectOption('3')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Abbrechen' }).click()
  await expect(row.getByRole('alertdialog')).toHaveCount(0)
  expect(await posts()).toHaveLength(0)
})

/** Saves the typed value and confirms; the popover with the answer is dismissed. */
async function save (page: Page, id: number, typed: string): Promise<void> {
  const row = page.locator(`tr[data-datapoint="${id}"]`)
  await openEditor(row)
  await amountField(row).fill(typed)
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.popover:not([hidden]) .message')).toBeVisible()
}

/** Every later device read of the datapoint on the first circuit times out. */
const failReads = (id: number): Promise<unknown> => fake('faults', 'POST', { kind: 'slow', path: `/1/1/datapoints/${id}`, method: 'GET' })

test('F5 F10 a confirmed write is the value that a failed refresh keeps showing', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  await expect(row.locator('.reading')).toHaveText('17.5 °C')
  await save(page, 5201, '21.5')
  await expect(row.locator('.message.success')).toHaveText('Gespeichert. Der SmartGuard meldet jetzt: 21.5 °C')
  await page.keyboard.press('Escape')
  await failReads(5201)
  const retained = row.locator('.reading[data-state="stale"]')
  await expect(retained).toHaveText('21.5 °C', { timeout: 60_000 })
  await row.locator('button[data-reading-diagnostic="error"]').click()
  await expect(page.getByRole('group', { name: 'Technische Angaben' })).toContainText('nicht innerhalb von 3 Sekunden geantwortet')
  const timestamp = row.locator('time[datetime]')
  const observedAt = await timestamp.getAttribute('datetime')
  expect(observedAt).toBeTruthy()
  await page.reload()
  await expect(retained).toHaveText('21.5 °C')
  await expect(timestamp).toHaveAttribute('datetime', observedAt!)
})

test('F5 F10 a read-back that differs is the device answer that a failed refresh keeps showing', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  // the device holds 21 whatever is written
  await fake('values', 'POST', { unit: '1/1', id: 5201, value: 21 })
  await save(page, 5201, '21.5')
  await expect(row.locator('.write-outcome')).toContainText('21.0 °C')
  await expect(row.locator('.write-audit')).toContainText('Änderungen werden nicht aufgezeichnet.')
  await page.keyboard.press('Escape')
  await failReads(5201)
  await expect(row.locator('.reading[data-state="stale"]')).toHaveText('21.0 °C', { timeout: 60_000 })
})

test('F5 F10 a value the device refused, or could not read back, is never shown as a measured value', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5202"]')
  await expect(row.locator('.reading')).toHaveText('17.5 °C')
  await fake('faults', 'POST', { kind: 'refuse', path: '/5202', method: 'POST' })
  await save(page, 5202, '22')
  await expect(row.getByRole('alert')).toContainText('abgelehnt')
  await page.keyboard.press('Escape')
  await fake('faults', 'DELETE')
  // the write goes through, the read-back runs into the timeout
  await failReads(5202)
  await save(page, 5202, '23')
  await expect(row.locator('.write-outcome')).toContainText('Erneutes Lesen fehlgeschlagen')
  await expect(row.locator('.write-audit')).toContainText('Änderungen werden nicht aufgezeichnet.')
  await page.keyboard.press('Escape')
  await expect(row.locator('.reading[data-state="stale"]')).toHaveText('17.5 °C', { timeout: 60_000 })
})

test('F5 F10 a write interrupted by a server outage keeps its error until closed', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5202"]')
  let unavailable = false
  let attempts = 0
  await page.route('**/api/**', async route => {
    const request = route.request()
    if (request.method() === 'POST' && request.url().endsWith('/api/units/1/1/datapoints/5202')) {
      attempts++
      unavailable = true
    }
    if (unavailable) await route.abort('connectionrefused')
    else await route.continue()
  })
  await save(page, 5202, '22')
  await expect(page.locator('header.top button.status')).toContainText('Server offline')
  const alert = row.locator('.editor').getByRole('alert')
  await expect(alert).toContainText('Diese Oberfläche antwortet zurzeit nicht')
  await expect(row.getByRole('button', { name: 'Speichern' })).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(alert).toHaveCount(0)
  expect(attempts).toBe(1)
  expect(await posts()).toHaveLength(0)
})

test('F5 a value the device refuses is reported and the old value stays', async ({ page }) => {
  await open(page, '/unit/1/1')
  await fake('faults', 'POST', { kind: 'refuse', path: '/5202', method: 'POST' })
  const row = page.locator('tr[data-datapoint="5202"]')
  const before = await row.locator('.reading').textContent()
  await openEditor(row)
  await amountField(row).fill('22')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.getByRole('alert')).toContainText('Der SmartGuard hat den Wert abgelehnt (Status 400)')
  await expect(row.locator('.reading')).toHaveText(before ?? '')
  expect(await deviceValue('1/1', 5202)).toBe(17.5)
})

test.describe('write feedback on a touch screen', () => {
  test.use({ hasTouch: true, viewport: { width: 500, height: 900 } })

  test('F5 tapping outside a write error dismisses it without another write', async ({ page }) => {
    await open(page, '/unit/1/1')
    await fake('faults', 'POST', { kind: 'refuse', path: '/5202', method: 'POST' })
    const row = page.locator('tr[data-datapoint="5202"]')
    await save(page, 5202, '22')
    await expect(row.getByRole('alert')).toContainText('Der SmartGuard hat den Wert abgelehnt')
    await page.getByRole('heading', { level: 1 }).tap()
    await expect(row.getByRole('alert')).toHaveCount(0)
    expect(await posts()).toHaveLength(1)
    expect(await deviceValue('1/1', 5202)).toBe(17.5)
  })
})
