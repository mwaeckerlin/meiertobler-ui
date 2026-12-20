import { test, expect, type Locator, type Page } from '@playwright/test'
import { base, card, cardRows, chooseLevel, deviceValue, fake, loggedIn, observedDatapoint, openEditor, openMenu, openPage, posts, reset, username, type Variant } from './stack'
import { clippedFindings, contrastFindings } from './audit'

test.beforeEach(async () => { await reset() })

/** The page «Temperaturanpassung», opened from the navigation. */
async function shiftPage (page: Page, variant: Variant): Promise<void> {
  await loggedIn(page, variant)
  await openMenu(page)
  await page.getByRole('navigation').getByRole('link', { name: 'Temperaturanpassung', exact: true }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Temperaturanpassung' })).toBeVisible()
  await expect(page.locator('section.adjustment .stepper-value').first()).toBeVisible()
  await expect(page.locator('section.adjustment [data-state="loading"]')).toHaveCount(0)
}

const control = (page: Page, unit: string, id: number): Locator => page.locator(`section.adjustment[data-unit="${unit}"][data-datapoint="${id}"]`)

/** The minus sign the browser writes in de-CH. */
const minusSign = (page: Page): Promise<string> => page.evaluate(() => (-1).toLocaleString('de-CH')[0])

/** The button of one step up or one step down. */
async function stepButton (page: Page, shift: Locator, up: boolean): Promise<Locator> {
  return shift.getByRole('button', { name: up ? '+0.5 K' : `${await minusSign(page)}0.5 K`, exact: true })
}

/** Steps a shift down or up, writes it and waits for the confirmed read-back. */
async function apply (page: Page, unit: string, id: number, steps: number, confirmed: string): Promise<void> {
  const shift = control(page, unit, id)
  const button = await stepButton(page, shift, steps > 0)
  const count = Math.abs(steps)
  for (let step = 1; step <= count; step++) {
    await test.step(`Adjust ${unit}/${id}: step ${step} of ${count}`, async () => button.click())
  }
  await shift.getByRole('button', { name: 'Übernehmen' }).click()
  await expect(shift.locator('.message.success')).toHaveText(`Gespeichert. Der SmartGuard meldet jetzt: ${confirmed}`)
  await page.keyboard.press('Escape')
  await expect(shift.locator('.popover:not([hidden])')).toHaveCount(0)
}

test('F21 the shift of the room temperature of each circuit is stepped, written and read back', async ({ page }) => {
  await shiftPage(page, 'live')
  const minus = await minusSign(page)
  const guidance = page.locator('[data-shift="settle"]')
  const timing = guidance.locator('.help-text p')
  await expect(timing).toBeHidden()
  await guidance.getByRole('button').click()
  await expect(timing).toBeVisible()
  expect(await timing.textContent()).toContain('kann es ungefähr einen Tag dauern')
  await expect(timing).toHaveCSS('white-space', 'normal')
  expect(await timing.evaluate(el => getComputedStyle(el).textAlign)).not.toBe('justify')
  await page.keyboard.press('Escape')
  await expect(guidance.locator('.popover:visible')).toHaveCount(0)
  // the circuits 50 and 60 are in use in the fake, 70 is not
  await expect(page.locator('section.adjustment-panel')).toHaveCount(2)
  await expect(page.locator('section.adjustment-panel[data-unit="1/1"] h2')).toHaveText('50 FBH Haus')
  await expect(page.locator('section.adjustment-panel[data-unit="1/2"] h2')).toHaveText('60 Radiatoren')
  for (const unit of ['1/1', '1/2']) {
    for (const [id, mode] of [[5203, 'Heizen'], [5204, 'Kühlen']] as const) {
      const shift = control(page, unit, id)
      await expect(shift.locator('h3')).toHaveText(mode)
      await expect(shift.locator('.stepper-value')).toHaveText('0.0 K')
      await expect(shift.locator('.reported')).toHaveCount(0)
      await expect(shift.getByRole('button', { name: 'Übernehmen' }), 'nothing to write before a step').toBeDisabled()
    }
  }

  // a step back to the value the device holds leaves nothing to write
  const heating50 = control(page, '1/1', 5203)
  await (await stepButton(page, heating50, true)).click()
  await expect(heating50.locator('.stepper-value')).toHaveText('+0.5 K')
  await expect(heating50.locator('.reported')).toHaveText('Der SmartGuard meldet: 0.0 K')
  await (await stepButton(page, heating50, false)).click()
  await expect(heating50.locator('.reported')).toHaveCount(0)
  await expect(heating50.getByRole('button', { name: 'Übernehmen' })).toBeDisabled()
  expect(await posts()).toHaveLength(0)

  await apply(page, '1/1', 5203, 2, '+1.0 K')
  await apply(page, '1/2', 5203, -3, `${minus}1.5 K`)
  await apply(page, '1/1', 5204, 1, '+0.5 K')
  expect(await deviceValue('1/1', 5203)).toBe(1)
  expect(await deviceValue('1/2', 5203)).toBe(-1.5)
  expect(await deviceValue('1/1', 5204)).toBe(0.5)
  expect(await deviceValue('1/2', 5204)).toBe(0)
  const sent = await posts()
  expect(sent.map((r) => [r.path, JSON.parse(r.body ?? '')])).toEqual([
    ['/api/v1/1001/42424242/1/1/datapoints/5203', { value: 1 }],
    ['/api/v1/1001/42424242/1/2/datapoints/5203', { value: -1.5 }],
    ['/api/v1/1001/42424242/1/1/datapoints/5204', { value: 0.5 }]
  ])
  await expect(heating50.locator('.reported')).toHaveCount(0)

  // the page reads the new values from the device again
  await page.reload()
  await expect(heating50.locator('.stepper-value')).toHaveText('+1.0 K')
  await expect(control(page, '1/2', 5203).locator('.stepper-value')).toHaveText(`${minus}1.5 K`)
  await expect(control(page, '1/1', 5204).locator('.stepper-value')).toHaveText('+0.5 K')
})

test('F21 a shift stops at the documented range of −5 to +5 K', async ({ page }) => {
  await fake('panel', 'POST', { unit: '1/1', id: 5203, value: 4.5 })
  await fake('panel', 'POST', { unit: '1/2', id: 5203, value: -4.7 })
  await shiftPage(page, 'live')
  const minus = await minusSign(page)
  const top = control(page, '1/1', 5203)
  await expect(top.locator('.stepper-value')).toHaveText('+4.5 K')
  await (await stepButton(page, top, true)).click()
  await expect(top.locator('.stepper-value')).toHaveText('+5.0 K')
  await expect(await stepButton(page, top, true)).toBeDisabled()
  // a value set on the panel between two steps moves to the next step
  const bottom = control(page, '1/2', 5203)
  await expect(bottom.locator('.stepper-value')).toHaveText(`${minus}4.7 K`)
  await (await stepButton(page, bottom, false)).click()
  await expect(bottom.locator('.stepper-value')).toHaveText(`${minus}5.0 K`)
  await expect(await stepButton(page, bottom, false)).toBeDisabled()
  await bottom.getByRole('button', { name: 'Übernehmen' }).click()
  await expect(bottom.locator('.message.success')).toHaveText(`Gespeichert. Der SmartGuard meldet jetzt: ${minus}5.0 K`)
  expect(await deviceValue('1/2', 5203)).toBe(-5)
})

test('F21 a shift the device refuses is reported, and the value of the device stays', async ({ page }) => {
  await fake('faults', 'POST', { kind: 'refuse', path: '/1/1/datapoints/5203', method: 'POST' })
  await shiftPage(page, 'live')
  const shift = control(page, '1/1', 5203)
  await expect.poll(() => observedDatapoint(page, 'live', '1/1', 5203)).toMatchObject({
    status: 200, body: { reading: { value: 0 } }
  })
  await expect(shift.locator('.stepper-value')).toHaveText('0.0 K')
  await (await stepButton(page, shift, true)).click()
  await expect(shift.locator('.stepper-value')).toHaveText('+0.5 K')
  await shift.getByRole('button', { name: 'Übernehmen' }).click()
  const alert = shift.getByRole('alert')
  await expect(alert).toContainText('Der SmartGuard hat den Wert abgelehnt (Status 400)')
  expect(await alert.evaluate(el => {
    const color = document.createElement('span')
    color.style.backgroundColor = 'var(--surface)'
    el.append(color)
    const neutral = getComputedStyle(color).backgroundColor
    color.remove()
    return getComputedStyle(el).backgroundColor === neutral && getComputedStyle(el).borderInlineStartStyle === 'solid'
  })).toBe(true)
  await page.clock.install()
  await alert.hover()
  await page.clock.fastForward(60_000)
  await page.locator('.shift-page h1').click()
  await expect(alert).toBeVisible()
  const copied = await alert.evaluate(el => {
    const selection = window.getSelection()!
    selection.selectAllChildren(el.querySelector('p')!)
    return selection.toString()
  })
  expect(copied).toContain('Status 400')
  await page.keyboard.press('Escape')
  await expect(alert).toHaveCount(0)
  await expect(shift.locator('.reported')).toHaveText('Der SmartGuard meldet: 0.0 K')
  await expect(shift.locator('.stepper-value'), 'the step stays for another attempt').toHaveText('+0.5 K')
  expect(await deviceValue('1/1', 5203)).toBe(0)
})

test('F21 a shift the device does not offer on a circuit has no control', async ({ page }) => {
  await fake('status', 'POST', { unit: '1/2', id: 5204, status: 416 })
  await shiftPage(page, 'live')
  await expect.poll(() => observedDatapoint(page, 'live', '1/2', 5204)).toMatchObject({
    status: 502, body: { code: 'device_not_available' }
  })
  await expect(control(page, '1/2', 5203)).toBeVisible()
  await expect(control(page, '1/2', 5204)).toHaveCount(0)
  await expect(control(page, '1/1', 5204)).toBeVisible()
})

test('F21 F19 the change log names the user who shifted the room temperature', async ({ page }, testInfo) => {
  // a value of its own per browser, so the two runs leave different entries
  const [steps, value] = testInfo.project.name === 'firefox' ? [3, '1.5 K'] : [2, '1.0 K']
  await shiftPage(page, 'postgres')
  const shift = control(page, '1/1', 5203)
  await expect(shift.locator('.stepper-value'), 'the recorder has observed the reset value').toHaveText('0.0 K', { timeout: 60_000 })
  await expect(await stepButton(page, shift, true), 'the reset value is available for writing').toBeEnabled()
  await apply(page, '1/1', 5203, steps, `+${value}`)
  // «Verlauf» beside the heading names the last change in its tip, which hover and focus show
  const history = shift.locator('a[data-action="history"]')
  await expect(history.locator('.tip')).toContainText(`von ${username()}`)
  await history.hover()
  await expect(history.locator('.tip')).toBeVisible()
  await history.click()
  await expect(page).toHaveURL(/\/changes\?unit=1\/1&datapoint=5203$/)
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry).toHaveAttribute('data-origin', 'tool')
  await expect(entry.locator('.change')).toHaveText(`0.0 K → ${value}`)
  await expect(entry.locator('.user .actor')).toHaveText(username())
})

test('F21 the page works at 400 px and in both themes', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  await shiftPage(page, 'live')
  const shift = control(page, '1/1', 5203)
  await expect(shift.locator('.stepper-value')).toHaveText('0.0 K', { timeout: 60_000 })
  await apply(page, '1/1', 5203, 1, '+0.5 K')
  for (const button of [await stepButton(page, shift, false), await stepButton(page, shift, true), shift.getByRole('button', { name: 'Übernehmen' })]) {
    const box = await button.boundingBox()
    expect(box).not.toBeNull()
    expect((box?.x ?? 0) + (box?.width ?? 0), `«${await button.textContent()}» stays inside the window`).toBeLessThanOrEqual(400.5)
  }
  expect(await clippedFindings(page, 'section.shift-page')).toEqual([])
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing scrolls sideways').toBeLessThanOrEqual(400)
  // the help of a shift opens in view
  await shift.locator('button.help').click()
  const roomTarget = shift.locator('.popover:not([hidden]) .help-text').getByRole('link', { name: 'Raumtemperatur SOLL Heizen', exact: true })
  await expect(roomTarget).toBeVisible()
  await expect(roomTarget).toHaveAttribute('href', /\/unit\/1\/1#dp-5201$/)
  await page.keyboard.press('Escape')
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForFunction(() => document.getAnimations().length === 0)
    expect(await contrastFindings(page, 'section.shift-page'), `the page in the ${scheme} theme`).toEqual([])
  }
})

/** The card of a circuit on the overview. */
const circuitCard = (page: Page, unit: string): Locator => card(page, `circuit:${unit}`).locator('.card.circuit')

const CIRCUIT_ROWS = ['Vorlauftemperatur', 'Raumtemperatur SOLL Heizen', 'Betriebsstatus']
const EXPERT_ROWS = ['Vorlauftemperatur', 'Raumtemperatur SOLL Heizen', 'Raumtemperatur SOLL Heizen Verschiebung', 'Betriebsstatus', 'Betriebsmodus']

/** The values of the rows of a circuit card, each without its plain line. */
const circuitValues = async (page: Page, unit: string): Promise<string[]> => (await cardRows(card(page, `circuit:${unit}`))).map((r) => r.value)

test('F22 F28 the overview shows the state of every circuit in use and the navigation opens its readings and temperature adjustments', async ({ page }) => {
  test.setTimeout(300_000)
  const liveTimeout = 60_000
  await loggedIn(page, 'live')
  await expect(page.locator('section.board .slot[data-card^="circuit:"]')).toHaveCount(2)
  const circuit = circuitCard(page, '1/1')
  await expect(card(page, 'circuit:1/1').getByRole('heading')).toHaveText('50 FBH Haus')
  await expect(circuit.locator('.reading-rows > .metric-pair > dt')).toHaveText(CIRCUIT_ROWS)
  const flow = expect.stringMatching(/^\d+\.\d °C$/)
  await expect.poll(() => circuitValues(page, '1/1'), { timeout: 30_000 }).toEqual([flow, '17.5 °C', 'Bereitschaft'])
  await expect(circuit).toHaveAttribute('data-state', 'ok')
  await expect(card(page, 'circuit:1/2').getByRole('heading')).toHaveText('60 Radiatoren')
  await expect(card(page, 'circuit:1/3')).toHaveCount(0)
  await chooseLevel(page, 'expert')
  await expect(circuit.locator('.reading-rows > .metric-pair > dt')).toHaveText(EXPERT_ROWS)
  await expect.poll(() => circuitValues(page, '1/1'), { timeout: 30_000 })
    .toEqual([flow, '17.5 °C', '0.0 K', 'Bereitschaft', 'Normal'])

  // the card follows the device at the next round
  await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
  await fake('values', 'POST', { unit: '1/1', id: 5005, value: 2 })
  await fake('panel', 'POST', { unit: '1/1', id: 5203, value: 1.5 })
  await expect.poll(async () => (await circuitValues(page, '1/1')).slice(2), { timeout: liveTimeout }).toEqual(['+1.5 K', 'Heizen', 'Abwesend'])

  await expect(page.locator('.board .card-heading button.help')).toHaveCount(0)
  await fake('values', 'POST', { unit: '1/1', id: 5005, value: 3 })
  expect(await deviceValue('1/1', 5005), 'the simulator returns the new operating mode').toBe(3)
  await expect.poll(async () => (await circuitValues(page, '1/1')).at(-1), { timeout: liveTimeout }).toBe('Frostschutz')

  // a datapoint the device refuses has no row; a failed read names its reason
  const radiators = circuitCard(page, '1/2')
  await fake('status', 'POST', { unit: '1/2', id: 5005, status: 416 })
  await expect(radiators.locator('.reading-rows > .metric-pair > dt')).toHaveText(EXPERT_ROWS.filter((name) => name !== 'Betriebsmodus'), { timeout: liveTimeout })
  const circuitStatus = async () => (await cardRows(card(page, 'circuit:1/2'))).find(row => row.name === 'Betriebsstatus')
  await expect.poll(circuitStatus).toMatchObject({ value: 'Bereitschaft' })
  await fake('faults', 'POST', { kind: 'slow', path: '/1/2/datapoints/5003', method: 'GET' })
  await expect.poll(circuitStatus, { timeout: liveTimeout }).toEqual({
    name: 'Betriebsstatus', value: 'Bereitschaft', small: expect.stringMatching(/Zuletzt gelesen am .+3 Sekunden/)
  })
  await expect(radiators).toHaveAttribute('data-state', 'error')
  await fake('faults', 'DELETE')
  await fake('values', 'POST', { unit: '1/2', id: 5003, value: 1 })
  await expect.poll(circuitStatus, { timeout: liveTimeout }).toEqual({ name: 'Betriebsstatus', value: 'Heizen', small: '' })
  await expect(radiators).toHaveAttribute('data-state', 'ok')

  for (const unit of ['1/1', '1/2']) {
    await expect(card(page, `circuit:${unit}`).locator('a[href]')).toHaveCount(0)
  }

  await openPage(page, 'Temperaturanpassung')
  await expect(page).toHaveURL(/\/temperature$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Temperaturanpassung' })).toBeVisible()
  await expect(page.locator('#shift-1-1')).toBeVisible()
  await openPage(page, '50 FBH Haus')
  await expect(page).toHaveURL(/\/unit\/1\/1$/)
  // the operating mode is changed there: «Bearbeiten» opens its choice
  await openEditor(page.locator('tr[data-datapoint="5004"]'))
  await expect(page.locator('tr[data-datapoint="5004"] select')).toBeVisible()
})

test('F22 F32 the circuit cards stay inside their cards at 400 px', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  await loggedIn(page, 'live')
  await chooseLevel(page, 'expert')
  const circuit = circuitCard(page, '1/1')
  await expect(circuit.locator('.reading-rows > .metric-pair > dt')).toHaveText(EXPERT_ROWS)
  await expect.poll(() => circuitValues(page, '1/1'), { timeout: 30_000 })
    .toEqual([expect.stringMatching(/^\d+\.\d °C$/), '17.5 °C', '0.0 K', 'Bereitschaft', 'Normal'])
  const directions = circuit.locator('.metric-pair[data-series="1/1/1001"] .temperature-range dt')
  await expect(directions).toHaveText(['↑', '↓'])
  await expect(directions.first()).toHaveAttribute('aria-label', 'Max.')
  await expect(directions.last()).toHaveAttribute('aria-label', 'Min.')
  expect(await clippedFindings(page, 'section.board')).toEqual([])
  const box = await circuit.boundingBox()
  expect((box?.x ?? 0) + (box?.width ?? 0), 'the card stays inside the window').toBeLessThanOrEqual(400.5)
})
