import { test, expect } from '@playwright/test'
import { base, fake, loggedIn, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('F10 an answer slower than the timeout is reported as such', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/1115' })
  const before = await page.locator('tr[data-datapoint="1115"] .reading').textContent()
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  // the failed read names its cause below the last value it read, in the row, and is no error box
  await expect(page.locator('tr[data-datapoint="1115"] .stale')).toContainText('nicht innerhalb von 3 Sekunden geantwortet')
  await expect(page.locator('tr[data-datapoint="1115"] .reading[data-state="stale"]')).toHaveText(before ?? '')
  await expect(page.locator('tr[data-datapoint="1115"]').getByRole('alert')).toHaveCount(0)
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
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
  const age = (await row.locator('.age').textContent()) ?? ''
  const readAt = (await row.locator('.read-at').textContent()) ?? ''
  expect(readAt).toMatch(/\d{2}:\d{2}/)
  expect(age).not.toMatch(/Minute/)
  // five minutes later the age says minutes; the time of the read is the same
  await page.clock.fastForward('05:00')
  await expect(row.locator('.age')).toContainText('Minuten')
  await expect(row.locator('.age')).not.toHaveText(age)
  await expect(row.locator('.read-at')).toHaveText(readAt)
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
  // the recorders of the other variants share the fake and never read this datapoint
  await fake('drop', 'POST', { count: 1, path: '/5/1/datapoints/4801' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="4801"] .stale')).toContainText('Der SmartGuard ist nicht erreichbar')
  await expect(page.locator('tr[data-datapoint="4801"] .reading[data-state="stale"]')).toHaveText('Aus')
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="4801"] .reading')).toHaveText('Aus')
})
