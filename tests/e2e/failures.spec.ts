import { test, expect } from '@playwright/test'
import { base, fake, loggedIn, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('F10 an answer slower than the timeout is reported as such', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/1115' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="1115"]').getByRole('alert')).toContainText('nicht innerhalb von 3 Sekunden geantwortet')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toHaveText('1007')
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
  await expect(page.locator('tr[data-datapoint="4801"]').getByRole('alert')).toContainText('Der SmartGuard ist nicht erreichbar')
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="4801"] .reading')).toHaveText('Aus')
})
