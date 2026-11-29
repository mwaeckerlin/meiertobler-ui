import { test, expect } from '@playwright/test'
import { base, datapointsOf, loggedIn, requests, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

const pages = [
  { path: '/controller', unit: 'controller', heading: 'Regler' },
  { path: '/unit/1/1', unit: '1/1', heading: 'Heiz-/Kühlkreis 50' },
  { path: '/unit/1/2', unit: '1/2', heading: 'Heiz-/Kühlkreis 60' },
  { path: '/unit/1/3', unit: '1/3', heading: 'Heiz-/Kühlkreis 70' },
  { path: '/unit/2/1', unit: '2/1', heading: 'Heizpuffer' },
  { path: '/unit/3/1', unit: '3/1', heading: 'Warmwassererwärmer' },
  { path: '/unit/4/1', unit: '4/1', heading: 'Kühlpuffer' },
  { path: '/unit/5/1', unit: '5/1', heading: 'Brauchwarmwasserzirkulation' },
  { path: '/unit/1007/1', unit: '1007/1', heading: 'Wärmepumpe 1 (Panasonic Aquarea)' },
  { path: '/unit/1002/1', unit: '1002/1', heading: 'Wärmepumpe 1 (OERTLI SI-GEO SQ kompakt)' }
]

test('F3 every unit page reads every datapoint of the catalogue', async ({ page }) => {
  await loggedIn(page, 'live')
  for (const p of pages) {
    await page.goto(`${base('live')}${p.path}`)
    await expect(page.getByRole('heading', { level: 1, name: p.heading })).toBeVisible()
    await settled(page)
    await expect(page.locator('tr[data-datapoint]')).toHaveCount(datapointsOf(p.unit))
    await expect(page.locator('tr[data-datapoint] .message.error')).toHaveCount(0)
    const read = (await requests()).filter((r) => r.method === 'GET' && r.path.includes(`/10614918/${p.unit === 'controller' ? '' : `${p.unit}/`}datapoints/`))
    expect(read.length).toBeGreaterThanOrEqual(datapointsOf(p.unit))
  }
})

test('F3 values are shown with unit, range and every device quirk as a state', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveText('Deaktiviert (das Gerät sendet Ja/Nein statt einer Zahl)')
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveAttribute('data-state', 'warning')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
  await expect(page.locator('tr[data-datapoint="1115"] .range')).toHaveText('−50.0 °C … 125.0 °C')
  await page.goto(`${base('live')}/unit/1/2`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1002"] .reading')).toContainText('Kein Messwert')
  await expect(page.locator('tr[data-datapoint="1001"] .reading')).toContainText('°C')
  await page.goto(`${base('live')}/unit/1007/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1049"] .reading')).toContainText('kW')
  await expect(page.locator('tr[data-datapoint="1114"] .reading')).toHaveText('2')
})

test('F4 the system page shows identity, versions and the configuration of every unit', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('10614918')
  await expect(page.locator('[data-field="globalDeviceId"]')).toHaveText('6151')
  await expect(page.locator('[data-field="firmware"]')).toHaveText('1.15.4')
  await expect(page.locator('[data-heat-pump="1007"]')).toContainText('1007 (Panasonic Aquarea)')
  await expect(page.locator('table.units.enabled tr[data-unit="1007/1"]')).toContainText('Panasonic')
  await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="1/3"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="4/1"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="1007/9"]')).toBeVisible()
  const nav = page.getByRole('navigation')
  await expect(nav.getByRole('link', { name: 'Heiz-/Kühlkreis 70' })).toHaveCount(0)
  await page.locator('table.units.disabled tr[data-unit="1/3"] a').click()
  await expect(page.locator('[data-enabled="false"]')).toContainText('nicht in Betrieb')
  await page.goto(`${base('live')}/system`)
  await page.getByRole('link', { name: 'Instanz 2' }).first().click()
  await expect(page.getByRole('heading', { level: 1, name: 'Wärmepumpe 2 (OERTLI SI-GEO SQ kompakt)' })).toBeVisible()
})
