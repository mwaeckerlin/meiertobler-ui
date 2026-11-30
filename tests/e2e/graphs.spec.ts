import { test, expect, type Page } from '@playwright/test'
import { loggedIn, reset, type Variant } from './stack'

test.beforeEach(async () => { await reset() })

const chart = (page: Page, title: string) => page.locator('figure.chart').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

/**
 * A line with at least two points has an `L` command in its path. A line of equal values is
 * flat and has no height, which Playwright counts as invisible, so the test asks for the path.
 */
async function hasLine (page: Page, title: string): Promise<void> {
  await expect(chart(page, title).locator('svg path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
}

async function commonCharts (page: Page): Promise<void> {
  await hasLine(page, 'Aussen und Wärmepumpe')
  await hasLine(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  await hasLine(page, 'Warmwasser')
  await hasLine(page, 'Elektrische Leistung und Heizleistung')
  await expect(chart(page, 'Elektrische Leistung und Heizleistung')).toContainText('ganze Kilowatt')
  await hasLine(page, 'Leistungszahl')
  await expect(chart(page, 'Laufstunden pro Tag').locator('path.fill')).toHaveCount(1)
  await expect(chart(page, 'Schaltungen pro Tag').locator('path.fill')).toHaveCount(1)
  await expect(chart(page, 'Heiz-/Kühlkreis 50: Vorlauf gegen Aussentemperatur').locator('circle.dot').first()).toBeVisible()
  await expect(chart(page, 'Heiz-/Kühlkreis 50: Vorlauf gegen Aussentemperatur')).toContainText('Vorlauftemperatur Max. Heizen')
  const timeline = chart(page, 'Betriebszustände über die Zeit')
  await expect(timeline.locator('rect.fill').first()).toBeVisible()
  await expect(timeline).toContainText('Betriebsart von SmartGuard')
  // the disabled circuit 70 and the disabled cooling buffer have no series
  await expect(page.getByRole('heading', { name: 'Heiz-/Kühlkreis 70: Vorlauf, Rücklauf, Sollwerte und Grenzen' })).toHaveCount(0)
  await expect(chart(page, 'Speicher').locator('.legend')).toHaveCount(0)
  // the crosshair names every line at the hovered time
  // the chart itself, beside the small keys of its legend
  const svg = chart(page, 'Aussen und Wärmepumpe').locator('svg[role="img"]')
  const box = await svg.boundingBox()
  if (!box) throw new Error('the chart has no box')
  // hover() scrolls the chart into view; the position is relative to the chart
  await svg.hover({ position: { x: box.width * 0.9, y: box.height / 2 } })
  const tooltip = svg.locator('.tooltip-text').filter({ hasText: 'Aussentemperatur' })
  await expect(tooltip).toBeVisible()
  // the overview draws its charts anew in place with every new reading, which changes the path of
  // the line; the crosshair stays while the pointer stays
  const line = svg.locator('path.series').first()
  const before = await line.getAttribute('d')
  await expect(line).not.toHaveAttribute('d', before ?? '', { timeout: 30_000 })
  await expect(tooltip).toBeVisible({ timeout: 1000 })
  await chart(page, 'Aussen und Wärmepumpe').getByText('Tabelle').click()
  await expect(chart(page, 'Aussen und Wärmepumpe').locator('details table tbody tr').first()).toBeVisible()
}

for (const variant of ['postgres', 'mariadb', 'mysql'] as Variant[]) {
  test(`F7 F8 graphs from the recorder history in ${variant}`, async ({ page }) => {
    await loggedIn(page, variant)
    await expect(page.locator('.source[data-recorder="active"]')).toHaveText('Verlauf aus der Datenbank, jeder Messwert.')
    await commonCharts(page)
    await expect(page.locator('section.alarm')).toHaveAttribute('data-state', 'success')
    await page.getByRole('button', { name: '7 Tage' }).click()
    await expect(page.getByRole('button', { name: '7 Tage' })).toHaveAttribute('aria-pressed', 'true')
    await expect(page.locator('.source')).toHaveText('Verlauf aus der Datenbank, Mittelwerte über 15 Minuten.')
  })
}

test('F7 F9 graphs without recorder show the values since the page opened', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('.source[data-recorder="inactive"]')).toContainText('Ohne Aufzeichnung')
  await expect(page.getByRole('button', { name: '7 Tage' })).toHaveCount(0)
  await commonCharts(page)
  const outdoor = page.locator('.tile').filter({ hasText: 'Aussentemperatur IST' })
  await expect(outdoor.locator('.figure')).toContainText('°C')
  await expect(page.locator('.tile').filter({ hasText: 'Leistungszahl' }).locator('.figure')).toHaveText(/^\d+\.\d$/)
  // the note of an unusual answer stands below the value, the figure stays the value
  const lock = page.locator('.tile').filter({ hasText: 'EVU-Sperre Status' })
  await expect(lock.locator('.figure')).toHaveText('Deaktiviert')
  await expect(lock.locator('.note')).toHaveText('das Gerät sendet Ja/Nein statt einer Zahl')
  await expect(page.locator('section.alarm')).toContainText('Keine Störung gemeldet.')
})
