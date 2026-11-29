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

test('F10 a dropped connection is reported as an unreachable device', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/unit/5/1`)
  await settled(page)
  await fake('drop', 'POST', { count: 1 })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="4801"]').getByRole('alert')).toContainText('Der SmartGuard ist nicht erreichbar')
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('tr[data-datapoint="4801"] .reading')).toHaveText('Aus')
})
