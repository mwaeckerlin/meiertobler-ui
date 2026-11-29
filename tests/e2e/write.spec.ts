import { test, expect, type Page } from '@playwright/test'
import { base, deviceValue, fake, loggedIn, posts, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

async function open (page: Page, path: string): Promise<void> {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}${path}`)
  await settled(page)
}

test('F5 a number is validated, confirmed, written and read back', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  await row.locator('input[type="number"]').fill('31')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alert')).toHaveText('Der Wert liegt über dem Maximum 30.0.')
  expect(await posts()).toHaveLength(0)

  await row.locator('input[type="number"]').fill('21.5')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alertdialog')).toContainText('auf 21.5 °C setzen?')
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toHaveText('Gespeichert. Der SmartGuard meldet jetzt: 21.5 °C')
  const sent = await posts()
  expect(sent).toHaveLength(1)
  expect(sent[0].path).toBe('/api/v1/1001/10614918/1/1/datapoints/5201')
  expect(JSON.parse(sent[0].body ?? '')).toEqual({ value: 21.5 })
  expect(await deviceValue('1/1', 5201)).toBe(21.5)
  await page.reload()
  await settled(page)
  await expect(row.locator('.reading')).toHaveText('21.5 °C')
})

test('F5 an option is chosen from the list of the document', async ({ page }) => {
  await open(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5004"]')
  await expect(row.locator('select option')).toHaveText(['Auto', 'Normal', 'Reduziert', 'Frostschutz', 'Heizen', 'Kühlen'])
  await row.locator('select').selectOption({ label: 'Reduziert' })
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toContainText('Reduziert')
  expect(await deviceValue('1/1', 5004)).toBe(2)
})

test('F5 a switch writes a boolean', async ({ page }) => {
  await open(page, '/unit/2/1')
  const row = page.locator('tr[data-datapoint="3106"]')
  await expect(row.getByRole('switch')).not.toBeChecked()
  await row.getByRole('switch').check()
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alertdialog')).toContainText('von Nein auf Ja setzen?')
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toContainText('Ja')
  expect(await deviceValue('2/1', 3106)).toBe(true)
  expect(JSON.parse((await posts())[0].body ?? '')).toEqual({ value: true })
})

test('F5 cancel sends nothing', async ({ page }) => {
  await open(page, '/controller')
  const row = page.locator('tr[data-datapoint="2702"]')
  await row.locator('select').selectOption({ label: 'Eco' })
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Abbrechen' }).click()
  await expect(row.getByRole('alertdialog')).toHaveCount(0)
  expect(await posts()).toHaveLength(0)
})

test('F5 a value the device refuses is reported and the old value stays', async ({ page }) => {
  await open(page, '/unit/1/1')
  await fake('faults', 'POST', { kind: 'refuse', path: '/5202', method: 'POST' })
  const row = page.locator('tr[data-datapoint="5202"]')
  const before = await row.locator('.reading').textContent()
  await row.locator('input[type="number"]').fill('22')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.getByRole('alert')).toContainText('Der SmartGuard hat den Wert abgelehnt (Status 400)')
  await expect(row.locator('.reading')).toHaveText(before ?? '')
  expect(await deviceValue('1/1', 5202)).toBe(17.5)
})
