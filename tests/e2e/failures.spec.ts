import { test, expect } from '@playwright/test'
import { base, editButton, fake, loggedIn, openPage, posts, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('F10 an answer slower than the timeout is reported as such', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/1115' })
  const before = await page.locator('tr[data-datapoint="1115"] .reading').textContent()
  const refresh = page.locator('header .status-area').getByRole('button', { name: 'Alle Werte neu lesen' })
  await expect(refresh).toHaveText('')
  await expect(refresh.locator('svg')).toBeVisible()
  await expect(page.locator('main').getByRole('button', { name: 'Alle Werte neu lesen' })).toHaveCount(0)
  await refresh.click()
  await expect(page.locator('tr[data-datapoint="1115"] .message.error')).toContainText('nicht innerhalb von 3 Sekunden geantwortet')
  await expect(page.locator('tr[data-datapoint="1115"] .reading[data-state="stale"]')).toHaveText(before ?? '')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
  await expect(page.locator('header.top button.status')).not.toContainText('offline')
  await openPage(page, 'Übersicht')
  await expect(refresh).toHaveCount(0)
})

test('F10 the age of the last known value grows on an open page, and the time of its read stays', async ({ page }) => {
  await page.clock.install({ time: new Date() })
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="5201"]')
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/5201', method: 'GET' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(row.locator('.reading[data-state="stale"]')).toHaveText('17.5 °C')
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
  await page.route('**/api/units/1/1/datapoints/5201', async (route) => {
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
  const refresh = page.getByRole('button', { name: 'Alle Werte neu lesen' })
  await expect(row.locator('.reading[data-state="ok"]')).toHaveText('Aus')
  // Keep this one device path broken until the browser has displayed the failed read.
  await fake('drop', 'POST', { count: 100_000, path: '/5/1/datapoints/4801' })
  try {
    await refresh.click()
    await expect(row.locator('.message.error')).toContainText('Der SmartGuard ist nicht erreichbar')
    await expect(row.locator('.reading[data-state="stale"]')).toHaveText('Aus')
    await expect(row.locator('time[datetime]')).toBeVisible()
    await expect(page.locator('header.top button.status')).not.toContainText('offline')
  } finally {
    await fake('drop', 'POST', { count: 0 })
  }
  await refresh.click()
  await expect(row.locator('.reading[data-state="ok"]')).toHaveText('Aus')
  await expect(row.locator('.message.error')).toHaveCount(0)
})

test('F10 F27 the controller goes offline while the server stays reachable; readings keep their timestamps and writes resume after recovery', async ({ page }) => {
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 7.5 })
  // Earlier sessions can have read this sensor. The device first reports it as absent,
  // then reports a read error without having supplied a new value in between.
  await fake('status', 'POST', { unit: 'controller', id: 3003, status: 416 })
  await loggedIn(page, 'live')
  const absent = await page.request.get(`${base('live')}/api/units/controller/datapoints/3003`)
  expect(absent.status()).toBe(502)
  expect(await absent.json()).toMatchObject({ code: 'device_not_available', params: { status: 416 } })
  await fake('status', 'POST', { unit: 'controller', id: 3003, status: 503 })
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="1115"]')
  const neverRead = page.locator('tr[data-datapoint="3003"]')
  const edit = editButton(page.locator('tr[data-datapoint="2052"]'))
  const status = page.locator('header.top button.status')
  const refresh = page.getByRole('button', { name: 'Alle Werte neu lesen' })
  await expect(row.locator('.reading')).toHaveText('7.5 °C')
  await expect(neverRead.locator('.message.error')).toBeVisible()
  await expect(edit).toBeEnabled()

  await fake('drop', 'POST', { count: 100000 })
  try {
    await refresh.click()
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
  await refresh.click()
  await expect(row.locator('.reading')).toHaveText('8.8 °C')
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
  const heating = page.locator('section.shift[data-unit="1/1"][data-datapoint="5203"]')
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
    await expect(page.locator('[data-document] .message.error')).toHaveCount(0)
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
