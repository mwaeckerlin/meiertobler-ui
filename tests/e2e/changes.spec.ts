import { test, expect, type Page } from '@playwright/test'
import { base, csrf, fake, loggedIn, reset, username, writeValue } from './stack'

test.beforeEach(async () => { await reset() })

/** The page of the settings dialog, opened from the system page. */
async function settingsDialog (page: Page): Promise<void> {
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await page.getByRole('link', { name: 'Einstellungen öffnen' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
}

const field = (page: Page, name: string) => page.locator(`form[data-setting="${name}"]`)

test('F19 a write through the interface appears in the changes with its user', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // two writes: the second differs from the stored value whatever the earlier tests left
  await writeValue(page, '/unit/1/1', 5201, '21', '21.0 °C', base('postgres'))
  await writeValue(page, '/unit/1/1', 5201, '22.5', '22.5 °C', base('postgres'))
  const row = page.locator('tr[data-datapoint="5201"]')
  await expect(row.locator('.last-change')).toContainText(`von ${username()}`)
  await row.locator('.last-change').getByRole('link', { name: 'Verlauf' }).click()
  await expect(page).toHaveURL(/\/changes\?unit=1\/1&datapoint=5201$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry).toHaveAttribute('data-origin', 'tool')
  await expect(entry.locator('.change')).toHaveText('21.0 °C → 22.5 °C')
  await expect(entry.locator('.user')).toHaveText(username())
  await expect(page.getByLabel('Teil')).toHaveValue('1/1')
  await expect(page.locator('nav.pages button')).toHaveText(['Neuere', 'Ältere'])
  await expect(page.locator('nav.pages button').last()).toBeDisabled()
})

test('F19 a change on the device appears as outside after the next settings round', async ({ page }, testInfo) => {
  await loggedIn(page, 'postgres')
  // a value of its own per browser, so the run of the other browser left no equal stored value
  const value = testInfo.project.name === 'firefox' ? 10.5 : 9.5
  await fake('panel', 'POST', { unit: '1/1', id: 5202, value })
  await page.goto(`${base('postgres')}/changes?unit=1/1&datapoint=5202`)
  // SETTINGS_INTERVAL is 4s in the test stack; only time brings the next settings round
  await expect(async () => {
    await page.reload()
    const entry = page.locator('table.changes tbody tr').first()
    await expect(entry.locator('.change')).toHaveText(new RegExp(` → ${value.toFixed(1).replace('.', '\\.')} °C$`), { timeout: 2000 })
  }).toPass({ timeout: 60_000 })
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry).toHaveAttribute('data-origin', 'outside')
  await expect(entry.locator('.user')).toHaveText('extern')
  await expect(entry.locator('.time')).toContainText('zwischen')
})

test('F20 the settings dialog changes an interval at once, shows its source and resets to the variable', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await settingsDialog(page)
  const interval = field(page, 'RECORDER_INTERVAL')
  await expect(interval.locator('[data-field="source"]')).toHaveText('aus der Variable')
  await expect(field(page, 'CHANGES_RETENTION').locator('[data-field="source"]')).toHaveText('Vorgabe')
  await expect(field(page, 'CHANGES_RETENTION').locator('input')).toHaveValue('')
  await expect(field(page, 'CHANGES_RETENTION').locator('input')).toHaveAttribute('placeholder', 'unbefristet')
  await interval.locator('input').fill('0s')
  await interval.getByRole('button', { name: 'Speichern' }).click()
  await expect(interval.getByRole('alert')).toContainText('«Intervall der Aufzeichnung» braucht mindestens 1s.')
  await interval.locator('input').fill('5s')
  await interval.getByRole('button', { name: 'Speichern' }).click()
  await expect(interval.locator('[data-field="source"]')).toHaveText('aus dem Dialog')
  await expect(interval.locator('.source')).toContainText('Variable: 3s')
  // a retention keeps at least a day; a setting without variable goes back to its default
  const retention = field(page, 'CHANGES_RETENTION')
  await retention.locator('input').fill('1s')
  await retention.getByRole('button', { name: 'Speichern' }).click()
  await expect(retention.getByRole('alert')).toContainText('«Aufbewahrung der Änderungen» braucht mindestens 1d.')
  await retention.locator('input').fill('2d')
  await retention.getByRole('button', { name: 'Speichern' }).click()
  await expect(field(page, 'CHANGES_RETENTION').locator('[data-field="source"]')).toHaveText('aus dem Dialog')
  await expect(field(page, 'CHANGES_RETENTION').getByRole('button', { name: 'Auf Variable zurücksetzen' })).toHaveCount(0)
  await field(page, 'CHANGES_RETENTION').getByRole('button', { name: 'Auf Vorgabe zurücksetzen' }).click()
  await expect(field(page, 'CHANGES_RETENTION').locator('[data-field="source"]')).toHaveText('Vorgabe')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('section.recorder')).toContainText('5 Sekunden')

  await settingsDialog(page)
  await field(page, 'RECORDER_INTERVAL').getByRole('button', { name: 'Auf Variable zurücksetzen' }).click()
  await expect(field(page, 'RECORDER_INTERVAL').locator('[data-field="source"]')).toHaveText('aus der Variable')
  await expect(field(page, 'RECORDER_INTERVAL').locator('input')).toHaveValue('3s')
  await page.getByRole('link', { name: 'Änderungen der Einstellungen' }).click()
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry).toHaveAttribute('data-setting', 'RECORDER_INTERVAL')
  await expect(entry.locator('.change')).toHaveText('5s → 3s')
  await expect(entry.locator('.user')).toHaveText(username())
})

test('F20 with SETTINGS_DIALOG=false the dialog is hidden and the API refuses changes', async ({ page }) => {
  await loggedIn(page, 'mysql')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('section.settings-link [data-operating="off"]')).toContainText('SETTINGS_DIALOG=false')
  await expect(page.getByRole('link', { name: 'Einstellungen öffnen' })).toHaveCount(0)
  await page.goto(`${base('mysql')}/settings`)
  await expect(page.locator('[data-operating="off"][data-reason="dialog_off"]')).toBeVisible()
  await expect(page.locator('form[data-setting]')).toHaveCount(0)
  const answer = await page.request.post(`${base('mysql')}/api/operating`, {
    headers: { 'x-csrf-token': await csrf(page, base('mysql')) },
    data: { name: 'RECORDER_INTERVAL', value: '5s' }
  })
  expect(answer.status()).toBe(403)
  expect((await answer.json()).code).toBe('settings_dialog_off')
})
