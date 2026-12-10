import { test, expect } from '@playwright/test'
import { base, chooseLevel, datapointsOf, fake, loggedIn, requests, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('System stacks its sections at normal width and pairs related sections on ultrawide screens', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(base('live') + '/system')
  const positions = () => page.locator('.system').evaluate(system =>
    ['.export', '.system-facts', '.system-units', '.system-models', '.system-catalogue'].map(selector => {
      const { x, y, bottom, right } = system.querySelector(selector)!.getBoundingClientRect()
      return { x, y, bottom, right }
    }))
  await expect(page.locator('.system-catalogue')).toBeAttached()
  await page.setViewportSize({ width: 1280, height: 900 })
  const stacked = await positions()
  for (let i = 1; i < stacked.length; i++) {
    expect(stacked[i].x).toBe(stacked[0].x)
    expect(stacked[i].y).toBeGreaterThanOrEqual(stacked[i - 1].bottom)
  }
  await page.setViewportSize({ width: 2560, height: 1080 })
  const [exports, facts, units, models, catalogue] = await positions()
  expect(facts.x).toBeGreaterThan(exports.right)
  expect(facts.y).toBe(exports.y)
  expect(models.x).toBeGreaterThan(units.right)
  expect(models.y).toBe(units.y)
  expect(catalogue.x).toBe(models.x)
  expect(catalogue.y).toBeGreaterThanOrEqual(models.bottom)
})

test('login help explains local SmartGuard access', async ({ page }) => {
  await page.goto(base('live'))
  await page.getByRole('button', { name: /Hilfe zu «SmartGuard-WLAN»/ }).click()
  await expect(page.getByRole('link', { name: 'http://192.168.8.1' })).toHaveAttribute('href', 'http://192.168.8.1')
  await expect(page.getByRole('link', { name: 'Videoanleitung von Meier Tobler' }))
    .toHaveAttribute('href', 'https://vimeo.com/1196581175/b0731c6dd2?fe=ec&fl=ip')
})

test('rereading System configuration refreshes the inactive datapoints from the recorder', async ({ page }) => {
  await loggedIn(page, 'live')
  let missing = false
  await page.route('**/api/units/inactive', route => route.fulfill({
    json: missing ? { '1/1/5072': Math.ceil(Date.now() / 1000) } : {}
  }))
  await page.goto(base('live') + '/system')
  const reload = page.getByRole('button', { name: 'Konfiguration neu lesen' })
  const point = page.locator('table.inactive-datapoints tr[data-unit="1/1"][data-datapoint="5072"]')
  await expect(reload).toBeEnabled()
  await expect(point).toHaveCount(0)
  missing = true
  await reload.click()
  await expect(point.getByRole('link')).toHaveAttribute('href', /unit\/1\/1#dp-5072$/)
})

const pages = [
  { path: '/controller', unit: 'controller', heading: 'SmartGuard 2.0' },
  { path: '/unit/1/1', unit: '1/1', heading: '50 FBH Haus' },
  { path: '/unit/1/2', unit: '1/2', heading: '60 Radiatoren' },
  { path: '/unit/1/3', unit: '1/3', heading: '70' },
  { path: '/unit/2/1', unit: '2/1', heading: 'Heizpuffer' },
  { path: '/unit/3/1', unit: '3/1', heading: 'Warmwasser' },
  { path: '/unit/4/1', unit: '4/1', heading: 'Kühlpuffer' },
  { path: '/unit/5/1', unit: '5/1', heading: 'Zirkulation' },
  { path: '/unit/1007/1', unit: '1007/1', heading: 'Panasonic' },
  { path: '/unit/1002/1', unit: '1002/1', heading: 'OERTLI SI-GEO SQ kompakt' }
]

test('F3 every unit page reads the applicable datapoints of the catalogue', async ({ page }) => {
  for (const value of [
    { unit: 'controller', id: 2053, value: true },
    { unit: 'controller', id: 2703, value: 1 },
    { unit: '1/2', id: 1002, value: 32 },
    { unit: '1/2', id: 5804, value: true },
    { unit: '1/3', id: 5804, value: true }
  ]) await fake('values', 'POST', value)
  await loggedIn(page, 'live')
  await chooseLevel(page, 'expert')
  for (const p of pages) {
    await page.goto(`${base('live')}${p.path}`)
    await expect(page.getByRole('heading', { level: 1, name: p.heading, exact: true })).toBeVisible()
    await settled(page)
    const poolOnly = p.unit === '1/1' ? [5801, 5802, 5803, 5804] : []
    for (const id of poolOnly) await expect(page.locator(`tr[data-datapoint="${id}"]`)).toHaveCount(0)
    const applicable = datapointsOf(p.unit) - poolOnly.length
    // The controller answers 1106 with 416. The request is recorded, but the table has no row for it.
    await expect(page.locator('tr[data-datapoint]')).toHaveCount(applicable - (p.unit === 'controller' ? 1 : 0))
    await expect(page.locator('tr[data-datapoint] .message.error')).toHaveCount(0)
    const path = `/42424242/${p.unit === 'controller' ? '' : `${p.unit}/`}datapoints/`
    const read = new Set((await requests()).filter(r => r.method === 'GET' && r.path.includes(path)).map(r => Number(r.path.split('/').at(-1))))
    expect([...read].filter(id => !poolOnly.includes(id)).length).toBe(applicable)
  }
})

test('F3 values are shown with unit, range and every device quirk as a state', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="2053"]')).toHaveCount(0)
  await page.goto(`${base('live')}/controller#dp-2053`)
  // The diagnostic address shows the value as its option even though the device sends a boolean.
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveText('Deaktiviert')
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveAttribute('data-state', 'ok')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
  await expect(page.locator('tr[data-datapoint="1101"] .range')).toBeEmpty()
  // the minus sign is the one of the language, as the browser writes it
  const minus = await page.evaluate(() => (-1).toLocaleString('de-CH')[0])
  await expect(page.locator('tr[data-datapoint="1115"] .range')).toHaveText(`${minus}50.0 °C … 125.0 °C`)
  await page.goto(`${base('live')}/unit/1/2`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1002"]')).toHaveCount(0)
  await expect(page.locator('tr[data-datapoint="1001"] .reading')).toContainText('°C')
  await page.goto(`${base('live')}/unit/1/2#dp-1002`)
  await expect(page.locator('tr[data-datapoint="1002"] .reading')).toContainText('Kein Messwert')
  await page.goto(`${base('live')}/unit/1007/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1049"] .reading')).toContainText('kW')
  for (const [id, label, register] of [
    [1049, 'Stromverbrauch', 'Elektrische Leistung Wärmepumpe'],
    [1050, 'Heizleistung', 'Heizleistung Wärmepumpe'],
  ] as const) {
    const row = page.locator('tr[data-datapoint="' + id + '"]')
    const name = row.getByRole('rowheader').locator('.name')
    await expect(name).toBeVisible()
    await expect(name).toHaveText(label)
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
  await expect(nav.locator('a[href="/unit/1/3"]')).toHaveCount(0)
  await page.locator('table.units.disabled tr[data-unit="1/3"] a').click()
  await expect(page).toHaveURL(/\/unit\/1\/3$/)
  const disabled = page.locator('.device-heading .device-status')
  await expect(disabled).toHaveAttribute('data-state', 'warning')
  await expect(disabled).toHaveText('Nicht in Betrieb')
  await page.goto(`${base('live')}/system`)
  await page.locator('details.model[data-model="1002"] summary').click()
  await page.locator('details.model[data-model="1002"]').getByRole('link', { name: 'Instanz 2' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'OERTLI SI-GEO SQ kompakt', exact: true })).toBeVisible()
  await expect(page.locator('section.unit .device-heading .unit-designation')).toHaveText('Wärmepumpe 2')
})
