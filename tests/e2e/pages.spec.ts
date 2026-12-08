import { test, expect } from '@playwright/test'
import { base, chooseLevel, datapointsOf, loggedIn, requests, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

const pages = [
  { path: '/controller', unit: 'controller', heading: 'SmartGuard 2.0' },
  { path: '/unit/1/1', unit: '1/1', heading: '50 FBH Haus' },
  { path: '/unit/1/2', unit: '1/2', heading: '60 Radiatoren' },
  { path: '/unit/1/3', unit: '1/3', heading: 'Heiz-/Kühlkreis 70' },
  { path: '/unit/2/1', unit: '2/1', heading: 'Heizpuffer' },
  { path: '/unit/3/1', unit: '3/1', heading: 'Warmwasser' },
  { path: '/unit/4/1', unit: '4/1', heading: 'Kühlpuffer' },
  { path: '/unit/5/1', unit: '5/1', heading: 'Zirkulation' },
  { path: '/unit/1007/1', unit: '1007/1', heading: 'Panasonic' },
  { path: '/unit/1002/1', unit: '1002/1', heading: 'OERTLI SI-GEO SQ kompakt' }
]

test('F3 every unit page reads every datapoint of the catalogue', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'expert')
  for (const p of pages) {
    await page.goto(`${base('live')}${p.path}`)
    await expect(page.getByRole('heading', { level: 1, name: p.heading })).toBeVisible()
    await settled(page)
    // the simulator answers 1106 of the controller with 416: that point has no row
    await expect(page.locator('tr[data-datapoint]')).toHaveCount(datapointsOf(p.unit) - (p.unit === 'controller' ? 1 : 0))
    await expect(page.locator('tr[data-datapoint] .message.error')).toHaveCount(0)
    const read = (await requests()).filter((r) => r.method === 'GET' && r.path.includes(`/42424242/${p.unit === 'controller' ? '' : `${p.unit}/`}datapoints/`))
    expect(read.length).toBeGreaterThanOrEqual(datapointsOf(p.unit))
  }
})

test('F3 values are shown with unit, range and every device quirk as a state', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  // 2053 arrives as a boolean: the form the interface expects, shown as its option without a note
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveText('Deaktiviert')
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveAttribute('data-state', 'ok')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
  await expect(page.locator('tr[data-datapoint="1101"] .range')).toBeEmpty()
  // the minus sign is the one of the language, as the browser writes it
  const minus = await page.evaluate(() => (-1).toLocaleString('de-CH')[0])
  await expect(page.locator('tr[data-datapoint="1115"] .range')).toHaveText(`${minus}50.0 °C … 125.0 °C`)
  await page.goto(`${base('live')}/unit/1/2`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1002"] .reading')).toContainText('Kein Messwert')
  await expect(page.locator('tr[data-datapoint="1001"] .reading')).toContainText('°C')
  await page.goto(`${base('live')}/unit/1007/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1049"] .reading')).toContainText('kW')
  for (const [id, label, register] of [
    [1049, 'Stromverbrauch', 'Elektrische Leistung Wärmepumpe'],
    [1050, 'Heizleistung', 'Heizleistung Wärmepumpe'],
  ] as const) {
    const row = page.locator('tr[data-datapoint="' + id + '"]')
    await expect(row.locator('th > .name')).toHaveText(label)
    await row.locator('button.help').click()
    await expect(page.getByText('Registername · ' + register, { exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
  }
  await expect(page.locator('tr[data-datapoint="1114"] .reading')).toHaveText('2')
})

test('F4 the system page shows identity, versions and the configuration of every unit', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('42424242')
  await expect(page.locator('[data-field="globalDeviceId"]')).toHaveText('4242')
  await expect(page.locator('[data-field="firmware"]')).toHaveText('1.15.4')
  await expect(page.locator('[data-heat-pump="1007"]')).toContainText('1007 (Panasonic Aquarea)')
  const pump = page.locator('table.units.enabled tr[data-unit="1007/1"]')
  await expect(pump.getByRole('link')).toHaveText('Panasonic')
  await expect(pump.locator('.unit-designation')).toHaveText('Wärmepumpe 1 · Panasonic Aquarea')
  await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="1/3"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="4/1"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="1007/9"]')).toBeVisible()
  const screen = page.viewportSize()!
  await page.setViewportSize({ width: 484, height: 718 })
  await page.emulateMedia({ media: 'print' })
  const inventories = page.locator('table.units.enabled, table.units.disabled')
  await expect(inventories).toHaveCount(2)
  const printable = await inventories.evaluateAll(tables => tables.every(table => {
    const edge = table.closest('.scroll')!.getBoundingClientRect().right
    return [...table.querySelectorAll('tr > :last-child')].every(cell => cell.getBoundingClientRect().right <= edge + 1)
  }))
  expect(printable, 'the status of each installed or inactive unit fits inside an A5 portrait print area').toBe(true)
  await page.emulateMedia({ media: 'screen' })
  await page.setViewportSize(screen)
  // the group «Anlagenteile» holds the parts in use, closed: 70 is not among them, 60 is
  const nav = page.getByRole('navigation', { includeHidden: true })
  await expect(nav.getByRole('link', { name: '60 Radiatoren', includeHidden: true })).toHaveCount(1)
  await expect(nav.getByRole('link', { name: 'Heiz-/Kühlkreis 70', includeHidden: true })).toHaveCount(0)
  await page.locator('table.units.disabled tr[data-unit="1/3"] a').click()
  await expect(page.locator('[data-enabled="false"]')).toHaveText('Ausser Betrieb')
  await page.goto(`${base('live')}/system`)
  await page.locator('details.model[data-model="1002"] summary').click()
  await page.locator('details.model[data-model="1002"]').getByRole('link', { name: 'Instanz 2' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'OERTLI SI-GEO SQ kompakt', exact: true })).toBeVisible()
  await expect(page.locator('section.unit > .unit-designation')).toHaveText('Wärmepumpe 2')
})
