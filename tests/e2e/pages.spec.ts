import { test, expect } from '@playwright/test'
import { base, chooseLevel, entriesOf, fake, loggedIn, openPage, reset, settled, useHttpReadings } from './stack'

test.beforeEach(async () => { await reset() })

test('System stacks independent inventory cards on narrow screens and pairs them at wide widths', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(base('live') + '/system')
  const active = page.getByRole('region', { name: 'Anlagenteile in Betrieb', exact: true })
  const absent = page.getByRole('region', { name: 'Nicht vorhandene Anlagenteile', exact: true })
  await expect(active.getByRole('heading', { level: 2 })).toHaveText('Anlagenteile in Betrieb')
  await expect(absent.getByRole('heading', { level: 2 })).toHaveText('Nicht vorhandene Anlagenteile')
  await expect(page.getByRole('main').getByRole('heading', { name: 'Anlagenteile', exact: true })).toHaveCount(0)
  await expect(page.locator('.system-inventory > section')).toHaveCount(2)
  const positions = () => page.locator('.system').evaluate(system =>
    ['.export', '.system-facts', '.system-models', '.system-catalogue', '.system-inventory'].map(selector => {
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
  const [exports, facts, models, catalogue, units] = await positions()
  expect(models.x).toBeGreaterThan(exports.right)
  expect(models.y).toBe(exports.y)
  expect(facts.y).toBeGreaterThanOrEqual(exports.bottom)
  expect(catalogue.y).toBeGreaterThanOrEqual(models.bottom)
  expect(units.x).toBe(exports.x)
  expect(units.right).toBe(models.right)
  expect(units.y).toBeGreaterThanOrEqual(Math.max(facts.bottom, catalogue.bottom))
  for (const [width, wide] of [[390, false], [1440, true]] as const) {
    await page.setViewportSize({ width, height: 900 })
    const [operating, inactive] = await page.locator('.system-inventory > section').evaluateAll(cards => cards.map(card => {
      const { x, y, width, height } = card.getBoundingClientRect()
      return { x, y, width, height }
    }))
    if (wide) {
      expect(inactive.y).toBe(operating.y)
      expect(inactive.x).toBeGreaterThan(operating.x + operating.width)
    } else {
      expect(inactive.x).toBe(operating.x)
      expect(inactive.y).toBeGreaterThan(operating.y + operating.height)
    }
  }
})

test('login help explains local SmartGuard access', async ({ page }) => {
  await page.goto(base('live'))
  await page.getByRole('button', { name: /Hilfe zu «SmartGuard-WLAN»/ }).click()
  await expect(page.getByRole('link', { name: 'http://192.168.8.1' })).toHaveAttribute('href', 'http://192.168.8.1')
  await expect(page.getByRole('link', { name: 'Videoanleitung von Meier Tobler' }))
    .toHaveAttribute('href', 'https://vimeo.com/1196581175/b0731c6dd2?fe=ec&fl=ip')
})

test('F4 F8 System updates its inactive datapoints after a recorder round', async ({ page }) => {
  const unit = '1/1'
  const id = 5072
  const key = `${unit}/${id}`
  let liveState: { available: boolean, unavailable: boolean } | undefined
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const frame = JSON.parse(payload)
      const available = Object.hasOwn(frame.readings ?? {}, key)
      const unavailable = frame.unavailable?.includes(key) === true
      if (available || unavailable) liveState = { available, unavailable }
    })
  })
  await loggedIn(page, 'postgres')
  await openPage(page, 'System')
  const point = page.locator(`table.inactive-datapoints tr[data-unit="${unit}"][data-datapoint="${id}"]`)
  await expect.poll(() => liveState, { timeout: 60_000 }).toEqual({ available: true, unavailable: false })
  await expect(page.getByRole('button', { name: 'Konfiguration neu lesen' })).toHaveCount(0)
  await expect(point).toHaveCount(0)
  try {
    await fake('status', 'POST', { unit, id, status: 416 })
    await expect.poll(() => liveState, { timeout: 60_000 }).toEqual({ available: false, unavailable: true })
    const inventory = await page.request.get(`${base('postgres')}/api/units/inactive?renew=false`)
    expect(inventory.ok()).toBe(true)
    expect(await inventory.json()).toHaveProperty([key], expect.any(Number))
    await expect(point).toBeVisible({ timeout: 60_000 })
    await expect(point.locator(`[data-edit-label="${key}"]`)).toBeVisible({ timeout: 60_000 })
    await expect(point.getByText(String(id), { exact: true })).toBeVisible()
    await expect(point.getByRole('link')).toHaveCount(0)
  } finally {
    await fake('status', 'POST', { unit, id })
  }
  await expect.poll(() => liveState, { timeout: 60_000 }).toEqual({ available: true, unavailable: false })
  await expect(point).toHaveCount(0, { timeout: 60_000 })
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

test('F3 expert unit pages show the installed datapoints in the catalogue', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'expert')
  for (const p of pages) {
    await page.goto(`${base('live')}${p.path}`)
    await expect(page.getByRole('heading', { level: 1, name: p.heading, exact: true })).toBeVisible()
    const rows = page.locator('tr[data-datapoint]')
    const absent = p.unit === 'controller' ? [1106] : p.unit === '1/2' ? [1002, 5804] : p.unit.startsWith('1/') ? [5804] : []
    const installed = entriesOf(p.unit).map(({ id }) => id).filter(id => !absent.includes(id)).sort((a, b) => a - b)
    const shown = () => rows.evaluateAll(elements => elements.map(row => Number(row.getAttribute('data-datapoint'))).sort((a, b) => a - b))
    await expect.poll(shown, { message: `installed catalogue datapoints for ${p.unit}` }).toEqual(installed)
    await settled(page)
    await expect(rows.locator('[data-reading-diagnostic="error"]')).toHaveCount(0)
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
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1002"]')).toHaveCount(0)
  await page.goto(`${base('live')}/system`)
  await expect(page.locator('.inactive-datapoints tr[data-unit="1/2"][data-datapoint="1002"]')).toContainText('Rücklauftemperatur IST')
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
  await useHttpReadings(page)
  let versionReads = 0
  await page.route(url => url.pathname === '/api/device/versions', route => {
    versionReads += 1
    if (versionReads === 1) return route.fulfill({ status: 503, json: { code: 'device_data_pending' } })
    return route.continue()
  })
  await fake('faults', 'POST', { kind: 'not_available', path: '/1007/9/config', method: 'GET' })
  await fake('faults', 'POST', { kind: 'service_unavailable', path: '/1007/8/config', method: 'GET' })
  await loggedIn(page, 'live')
  await openPage(page, 'System')
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('42424242')
  await expect(page.locator('[data-field="globalDeviceId"]')).toHaveText('4242')
  await expect(page.locator('[data-field="firmware"]')).toHaveText('1.15.4')
  expect(versionReads).toBeGreaterThan(1)
  await expect(page.getByText('Wärmepumpen-Subsystem:', { exact: false })).toHaveCount(0)
  const pump = page.locator('table.units.enabled tr[data-unit="1007/1"]')
  await expect(pump.getByRole('link')).toHaveText('Panasonic')
  await expect(pump.locator('.unit-designation')).toHaveText('Wärmepumpe 1 · Panasonic Aquarea')
  await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
  await expect(page.locator('table.units.disabled tr[data-unit="1/3"] .device-status')).toHaveText('Nicht in Betrieb')
  await expect(page.locator('table.units.disabled tr[data-unit="4/1"]')).toBeVisible()
  const lastInactivePump = page.locator('table.units.disabled tr[data-unit="1007/9"]')
  await expect(lastInactivePump.locator('.device-status')).toHaveText('Nicht vorhanden')
  await expect(page.locator('table.units.disabled tr[data-unit="1007/7"] .device-status')).toHaveText('Nicht in Betrieb')
  await expect(page.locator('table.units.disabled tr[data-unit="1007/8"] .device-status')).toContainText('Status 503')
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
  await expect(disabled).toHaveAttribute('aria-label', 'Nicht in Betrieb')
  const tip = disabled.locator('.device-status-tip')
  await expect(tip).toBeHidden()
  await disabled.hover()
  await expect(tip).toBeVisible()
  await page.locator('.device-heading h1').hover()
  await expect(tip).toBeHidden()
  await page.locator('.device-heading h1 button').focus()
  await page.keyboard.press('Tab')
  await expect(disabled).toBeFocused()
  await expect(tip).toBeVisible()
  await page.goto(`${base('live')}/system`)
  await expect(lastInactivePump).toBeVisible()
  const model = page.locator('details.model[data-model="1002"]')
  await expect(model).toHaveJSProperty('open', false)
  await model.locator('summary').press('Enter')
  await expect(model).toHaveJSProperty('open', true)
  const instance = model.getByRole('link', { name: 'Instanz 2', exact: true })
  await expect(instance).toBeVisible()
  await expect(instance).toHaveAttribute('href', '/unit/1002/2')
  await instance.click()
  await expect(page).toHaveURL(/\/unit\/1002\/2$/)
  await expect(page.getByRole('heading', { level: 1, name: 'OERTLI SI-GEO SQ kompakt', exact: true })).toBeVisible()
  await expect(page.locator('section.unit .device-heading .unit-designation')).toHaveText('Wärmepumpe 2')
})
