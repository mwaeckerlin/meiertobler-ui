import { test, expect } from '@playwright/test'
import { base, fake, login, loggedIn, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

test('F2 F17 login with the SmartGuard login opens the overview', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('header .user')).toHaveText('installer')
  const cookies = await page.context().cookies()
  const sid = cookies.find((c) => c.name === 'sid')
  expect(sid?.httpOnly).toBe(true)
  expect(sid?.sameSite).toBe('Strict')
  expect(sid?.secure).toBe(true)
  expect(sid?.path).toBe('/')
  expect(await page.evaluate(() => JSON.stringify(window.localStorage) + document.cookie)).not.toContain('Test-')
})

test('F2 a refused login shows the reason and stays on the login', async ({ page }) => {
  await login(page, 'live', 'wrong-password')
  await expect(page.getByRole('alert')).toContainText('hat den Benutzernamen oder das Passwort abgelehnt')
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await expect(page.getByLabel('Passwort')).toHaveValue('')
})

test('F2 logout ends the session', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.getByRole('button', { name: 'Abmelden' }).click()
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await page.reload()
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  const answer = await page.request.get(`${base('live')}/api/session`)
  expect(answer.status()).toBe(401)
})

test('F2 an idle session expires and the login says so', async ({ page }) => {
  // the idle timeout is at least a minute, so the test runs longer than the default bound
  test.setTimeout(240_000)
  await loggedIn(page, 'expiry')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('10614918')
  await expect(page.locator('table.units.enabled tbody tr').first()).toBeVisible()
  // the session idles for longer than SESSION_IDLE_TIMEOUT=1m of this variant plus the 30s of the
  // sweep, so the server has taken it out of memory; only time produces this state
  await page.waitForTimeout(95_000)
  await page.getByRole('button', { name: 'Konfiguration neu lesen' }).click()
  await expect(page.locator('[data-reason="session_expired"]')).toContainText('Ihre Sitzung ist abgelaufen')
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
})

test('F2 a login the device no longer accepts ends the session with the reason', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  // every row and the discovery of the parts have their answer, so only the reads after the click meet the refused login
  await settled(page)
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' })).toBeVisible()
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toBeVisible()
  await fake('faults', 'POST', { kind: 'unauthorized' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('[data-reason="device_login_refused"]')).toContainText('nimmt die Anmeldung dieser Sitzung nicht mehr an')
})

test('F2 a read that meets the session after the refusal names the refusal', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  // the discovery of the parts has its answer, so no read of the page is left that could meet the refused login first
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' })).toBeVisible()
  await fake('faults', 'POST', { kind: 'unauthorized' })
  // a read of the browser itself ends the session at the server before the click, so every read of the click meets a session that is gone
  const first = await page.evaluate(async () => {
    const response = await fetch('/api/units/controller/datapoints/1101')
    return { status: response.status, code: (await response.json()).code }
  })
  expect(first).toEqual({ status: 401, code: 'device_login_refused' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('[data-reason="device_login_refused"]')).toContainText('nimmt die Anmeldung dieser Sitzung nicht mehr an')
})

test('F10 an unreachable device is named, and login attempts are rate limited', async ({ page }) => {
  await page.setExtraHTTPHeaders({ 'X-Forwarded-For': `192.0.2.${Math.floor(Math.random() * 250) + 1}, test-${Date.now()}` })
  for (let attempt = 1; attempt <= 3; attempt++) {
    await login(page, 'down')
    await expect(page.getByRole('alert')).toContainText('Der SmartGuard ist nicht erreichbar')
  }
  await login(page, 'down')
  await expect(page.getByRole('alert')).toContainText('Zu viele Anmeldeversuche')
})

test('F10 a certificate that does not match the trust is named', async ({ page }) => {
  await login(page, 'badtrust')
  await expect(page.getByRole('alert')).toContainText('Das Zertifikat des SmartGuard passt nicht')
  await expect(page.getByRole('alert')).toContainText('SMARTGUARD_CERT_SHA256')
})

test('F11 the interface switches between German and English', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.locator('header').getByLabel('Sprache').selectOption('en')
  await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await page.reload()
  await expect(page.getByRole('button', { name: 'Log out' })).toBeVisible()
  await page.locator('header').getByLabel('Language').selectOption('de')
  await expect(page.getByRole('button', { name: 'Abmelden' })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
})
