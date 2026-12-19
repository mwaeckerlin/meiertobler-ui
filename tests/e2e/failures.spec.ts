import { test, expect } from '@playwright/test'
import { base, chooseLevel, editButton, fake, loggedIn, observedDatapoint, openPage, posts, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('F10 an answer slower than the timeout is reported as such', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  const before = await page.locator('tr[data-datapoint="1115"] .reading').textContent()
  await expect(page.getByRole('button', { name: 'Alle Werte neu lesen' })).toHaveCount(0)
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/1115' })
  const diagnostic = page.locator('tr[data-datapoint="1115"] button[data-reading-diagnostic="error"]')
  await expect(diagnostic).toBeVisible({ timeout: 60_000 })
  await diagnostic.hover()
  await expect(page.getByRole('group', { name: 'Technische Angaben' })).toContainText('nicht innerhalb von 3 Sekunden geantwortet')
  await page.keyboard.press('Escape')
  await expect(page.locator('tr[data-datapoint="1115"] .reading[data-state="stale"]')).toHaveText(before ?? '')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
  await expect(page.locator('header.top button.status')).not.toContainText('offline')
  await openPage(page, 'Übersicht')
  await expect(page.getByRole('button', { name: 'Alle Werte neu lesen' })).toHaveCount(0)
})

test('F10 an absent sensor stays in the system inventory and a temporary missing value keeps its device row', async ({ page }) => {
  const root = base('postgres')
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: -273.15 })
  await loggedIn(page, 'postgres')
  await chooseLevel(page, 'expert')
  await page.goto(`${root}/unit/1/1`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="1002"]')
  await expect(row).toHaveCount(0)
  await page.goto(`${root}/system`)
  const absent = page.locator('.inactive-datapoints tr[data-unit="1/1"][data-datapoint="1002"]')
  await expect(absent).toContainText('Rücklauftemperatur IST')
  await expect(absent.getByRole('link')).toHaveCount(0)
  await expect(absent.getByText('1002', { exact: true })).toBeVisible()
  await expect(absent.locator('[data-edit-label="1/1/1002"]')).toHaveText('Rücklauftemperatur IST')

  await fake('values', 'POST', { unit: '1/1', id: 1002, value: 41.5 })
  await page.goto(`${root}/unit/1/1`)
  await expect(row.locator('.reading')).toHaveText('41.5 °C')
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: null })
  const diagnostic = row.locator('button[data-reading-diagnostic="warning"]')
  await expect(row.locator('.reading[data-state="stale"]')).toHaveText('41.5 °C', { timeout: 60_000 })
  await expect(diagnostic).toBeVisible()
  await diagnostic.focus()
  const popup = page.getByRole('group', { name: 'Technische Angaben' })
  await expect(popup).toContainText('Der SmartGuard hat keinen Wert geliefert.')
  await expect(row).not.toContainText('der Fühler fehlt')
  await page.keyboard.press('Escape')
  await expect(popup).toHaveCount(0)
  expect(await (await page.request.get(`${root}/api/units/inactive`)).json()).not.toHaveProperty(['1/1/1002'])
  await fake('values', 'POST', { unit: '1/1', id: 1002, value: 42 })
  await expect(row.locator('.reading')).toHaveText('42.0 °C', { timeout: 60_000 })
  await expect(diagnostic).toHaveCount(0)
})

test('F10 the age of the last known value grows on an open page, and the time of its read stays', async ({ page }) => {
  await page.clock.install({ time: new Date() })
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="5201"]')
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/5201', method: 'GET' })
  await expect(row.locator('.reading[data-state="stale"]')).toHaveText('17.5 °C', { timeout: 60_000 })
  const time = row.locator('time[datetime]')
  const readAt = (await time.textContent()) ?? ''
  const timestamp = await time.getAttribute('datetime')
  expect(Date.parse(timestamp!)).toBeGreaterThan(0)
  expect(readAt).toMatch(/\d{2}:\d{2}/)
  const age = await row.locator('.age').innerText()
  expect(age).not.toMatch(/Minute/)
  await page.clock.fastForward('05:00')
  await expect(row.locator('.age')).toContainText('Minuten')
  await expect(row.locator('.age')).not.toHaveText(age)
  await expect(time).toHaveText(readAt)
  await expect(time).toHaveAttribute('datetime', timestamp!)
})

test('F10 a read the browser loses in the network is sent once more', async ({ page }) => {
  await loggedIn(page, 'live')
  // the first read of 5201 fails in the browser as on a change of its network; the second goes through
  let lost = 0
  await page.route(url => url.pathname === '/api/units/1/1/datapoints/5201', async (route) => {
    if (route.request().method() === 'GET' && lost === 0) {
      lost++
      await route.abort('internetdisconnected')
    } else {
      await route.continue()
    }
  })
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  expect(lost).toBe(1)
  await expect(page.locator('tr[data-datapoint="5201"] .reading')).toHaveText('17.5 °C')
  await expect(page.locator('tr[data-datapoint="5201"] [role="alert"]')).toHaveCount(0)
})

test('F10 a dropped connection is reported as an unreachable device', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/unit/5/1`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="4801"]')
  await expect(row.locator('.reading[data-state="ok"]')).toHaveText('Aus')
  // Keep this one device path broken until the browser has displayed the failed read.
  await fake('drop', 'POST', { count: 100_000, path: '/5/1/datapoints/4801' })
  try {
    const diagnostic = row.locator('button[data-reading-diagnostic="error"]')
    await expect(diagnostic).toBeVisible({ timeout: 60_000 })
    await diagnostic.click()
    await expect(page.getByRole('group', { name: 'Technische Angaben' })).toContainText('Der SmartGuard ist nicht erreichbar')
    await expect(row.locator('.reading[data-state="stale"]')).toHaveText('Aus')
    await expect(row.locator('time[datetime]')).toBeVisible()
    await expect(page.locator('header.top button.status')).not.toContainText('offline')
  } finally {
    await fake('drop', 'POST', { count: 0 })
  }
  await expect(row.locator('.reading[data-state="ok"]')).toHaveText('Aus', { timeout: 60_000 })
  await expect(row.locator('button[data-reading-diagnostic]')).toHaveCount(0)
})

test('F10 F27 the controller goes offline while the server stays reachable; readings keep their timestamps and writes resume after recovery', async ({ page }) => {
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 7.5 })
  // Earlier sessions can have read this sensor. The device first reports it as absent,
  // then reports a read error without having supplied a new value in between.
  await fake('status', 'POST', { unit: 'controller', id: 3003, status: 416 })
  await loggedIn(page, 'live')
  const readSensor = () => observedDatapoint(page, 'live', 'controller', 3003)
  await expect.poll(readSensor, { timeout: 30_000 }).toMatchObject({
    status: 502, body: { code: 'device_not_available', params: { status: 416 } }
  })
  await fake('status', 'POST', { unit: 'controller', id: 3003, status: 503 })
  await expect.poll(readSensor, { timeout: 30_000 }).toMatchObject({
    status: 502, body: { code: 'device_status', params: { status: 503 } }
  })
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="1115"]')
  const neverRead = page.locator('tr[data-datapoint="3003"]')
  const edit = editButton(page.locator('tr[data-datapoint="2052"]'))
  const status = page.locator('header.top button.status')
  await expect(row.locator('.reading')).toHaveText('7.5 °C')
  await expect(neverRead.locator('button[data-reading-diagnostic="error"]')).toBeVisible()
  await expect(edit).toBeEnabled()

  await fake('drop', 'POST', { count: 100000 })
  try {
    await expect(status).toContainText('Heizung offline', { timeout: 30_000 })
    await expect(status).toHaveAttribute('data-state', 'warning')
    expect((await page.request.get(`${base('live')}/api/session`)).ok()).toBe(true)
    await expect(row.locator('.reading[data-state="stale"]')).toHaveText('7.5 °C')
    await expect(neverRead.locator('.unavailable')).toBeVisible()
    await expect(neverRead.locator('.reading')).toHaveCount(0)
    const time = row.locator('time[datetime]')
    await expect(time).toBeVisible()
    const lastRead = await time.getAttribute('datetime')
    expect(Date.parse(lastRead!)).toBeGreaterThan(0)
    await expect(page.locator('tr[data-datapoint] .message.error')).toHaveCount(0)
    await expect(edit).toBeDisabled()
    const session = (await (await page.request.get(`${base('live')}/api/session`)).json()).cache_scope
    expect(session).toMatch(/^[a-f0-9]{64}$/)
    const confirmed = page.waitForResponse(response => new URL(response.url()).pathname === '/api/session')
    await page.reload()
    expect((await (await confirmed).json()).cache_scope).toBe(session)
    await expect(status).toContainText('Heizung offline', { timeout: 30_000 })
    await expect(row.locator('.reading[data-state="stale"]')).toHaveText('7.5 °C')
    await expect(time).toHaveAttribute('datetime', lastRead!)
    await expect(edit).toBeDisabled()
    expect(await posts()).toHaveLength(0)
  } finally {
    await fake('drop', 'POST', { count: 0 })
    await fake('status', 'POST', { unit: 'controller', id: 3003 })
  }

  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 8.75 })
  await expect(row.locator('.reading')).toHaveText('8.8 °C', { timeout: 60_000 })
  await expect(row.locator('.reading[data-state="stale"]')).toHaveCount(0)
  await expect(neverRead.locator('.reading')).toBeVisible()
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await expect(edit).toBeEnabled()
})

test('F10 F27 a server outage preserves the system identity and locks a pending temperature change until reconnection', async ({ page, context }) => {
  await loggedIn(page, 'live')
  await openPage(page, 'System')
  const serial = page.locator('[data-document] dd[data-field="serialNumber"]')
  await expect(serial).toHaveText('42424242')
  const status = page.locator('header.top button.status')
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await openPage(page, 'Temperaturanpassung')
  const heating = page.locator('section.adjustment[data-unit="1/1"][data-datapoint="5203"]')
  await heating.getByRole('button', { name: '+0.5 K', exact: true }).click()
  const apply = heating.getByRole('button', { name: 'Übernehmen' })
  await expect(apply).toBeEnabled()
  await context.setOffline(true)
  try {
    await expect(status).toContainText('Server offline', { timeout: 30_000 })
    await expect(status).toHaveAttribute('data-state', 'error')
    await expect(apply).toBeDisabled()
    await openPage(page, 'System')
    await expect(serial).toHaveText('42424242')
    await expect(page.locator('[data-document]:not(.recorder) .message.error')).toHaveCount(0)
    expect(await posts()).toHaveLength(0)
  } finally {
    await context.setOffline(false)
  }
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 30_000 })
  await expect(serial).toHaveText('42424242')
  await openPage(page, 'Temperaturanpassung')
  await heating.getByRole('button', { name: '+0.5 K', exact: true }).click()
  await expect(apply).toBeEnabled()
  expect(await posts()).toHaveLength(0)
})
