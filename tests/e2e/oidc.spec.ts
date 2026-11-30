import { test, expect, type Page } from '@playwright/test'
import { base, csrf, password, reset, settled, writeValue } from './stack'

test.beforeEach(async () => { await reset() })

// Authentik renders its first stage only after its scripts load; the bound covers a cold start.
const signIn = 60_000

const app = (): string => `${base('oidc')}/meiertobler/`
const groupApp = (): string => `${base('oidcgroup')}/`

/** Signs in at Authentik on the page it shows. */
async function authentik (page: Page, user: string): Promise<void> {
  const uid = page.locator('input[name="uidField"]')
  try {
    await uid.waitFor({ state: 'visible', timeout: signIn / 2 })
  } catch {
    // the browser drops requests in flight when the network of the host changes; Authentik's page
    // then shows only its progress bar, so it is loaded once more
    await page.reload()
  }
  try {
    await uid.waitFor({ state: 'visible', timeout: signIn })
  } catch (error) {
    // the address and the text of the page say where the sign-in stopped
    const text = (await page.locator('body').innerText().catch(() => '')).slice(0, 500)
    throw new Error(`the sign-in form of Authentik did not appear at ${page.url()}: ${text}\n${String(error)}`)
  }
  await uid.fill(user)
  await uid.press('Enter')
  const secret = page.locator('ak-stage-password').locator('input[type="password"]')
  await secret.waitFor({ state: 'visible', timeout: signIn })
  await secret.fill(password())
  await secret.press('Enter')
}

async function signedIn (page: Page, start: string, user: string): Promise<void> {
  await page.goto(start)
  await expect(page.getByLabel('Benutzername')).toHaveCount(0)
  await page.getByRole('link', { name: 'Anmelden' }).click()
  await authentik(page, user)
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible({ timeout: signIn })
  // the discovery of the parts has its answer and the navigation is complete before a step acts on the page
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' })).toBeVisible()
}

test('F16 F18 sign-in through Authentik opens the overview below the base path', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await expect(page.locator('header .user')).toHaveText('home-user')
  expect(new URL(page.url()).pathname).toBe('/meiertobler/')
  const sid = (await page.context().cookies()).find((c) => c.name === 'sid')
  expect(sid?.path).toBe('/meiertobler/')
  expect(sid?.secure).toBe(false)
  await expect(page.getByRole('navigation').getByRole('link', { name: 'System' })).toHaveAttribute('href', '/meiertobler/system')
  await page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' }).click()
  await expect(page).toHaveURL(/\/meiertobler\/unit\/1\/1$/)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="5201"] .reading')).toContainText('°C')
  await page.goto(`${app()}unit/1/2`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1002"] .reading')).toContainText('Kein Messwert')
})

test('F16 a user outside the group Home is refused by Authentik', async ({ page }) => {
  await page.goto(app())
  await page.getByRole('link', { name: 'Anmelden' }).click()
  await authentik(page, 'guest-user')
  await expect(page.getByText(/denied|verweigert/i).first()).toBeVisible({ timeout: signIn })
  expect((await page.context().cookies()).find((c) => c.name === 'sid')).toBeUndefined()
})

test('F16 the service refuses a user without the required group', async ({ page }) => {
  await page.goto(groupApp())
  await page.getByRole('link', { name: 'Anmelden' }).click()
  await authentik(page, 'guest-user')
  await expect(page.locator('[data-reason="oidc_group"]')).toContainText('gehört nicht zur Gruppe', { timeout: signIn })
  await expect(page.getByRole('link', { name: 'Anmelden' })).toBeVisible()
})

test('F16 a tampered state is refused', async ({ page }) => {
  const start = await page.request.get(`${app()}auth/login`, { maxRedirects: 0 })
  expect(start.status()).toBe(303)
  const authorize = new URL(start.headers().location)
  authorize.searchParams.set('state', `${authorize.searchParams.get('state')}x`)
  await page.goto(authorize.toString())
  await authentik(page, 'home-user')
  await expect(page.locator('[data-reason="oidc_state"]')).toContainText('nicht in diesem Browser begonnen', { timeout: signIn })
  expect((await page.context().cookies()).find((c) => c.name === 'sid')).toBeUndefined()
})

test('F16 an expired session shows the login with the reason', async ({ page }) => {
  // the idle timeout is at least a minute, so the test runs longer than the default bound
  test.setTimeout(300_000)
  await signedIn(page, groupApp(), 'home-user')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('10614918')
  // the session idles for longer than SESSION_IDLE_TIMEOUT=1m of this variant plus the 30s of the
  // sweep, so the server has taken it out of memory; only time produces this state
  await page.waitForTimeout(95_000)
  await page.reload()
  await expect(page.locator('[data-reason="session_expired"]')).toContainText('Ihre Sitzung ist abgelaufen')
  await expect(page.getByRole('link', { name: 'Anmelden' })).toBeVisible()
})

test('F16 F19 F20 the change log names the OIDC user, and only OIDC_ADMIN_GROUP may change the settings', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await writeValue(page, 'unit/1/1', 5201, '21', '21.0 °C', app())
  await writeValue(page, 'unit/1/1', 5201, '22.5', '22.5 °C', app())
  await page.goto(`${app()}changes?unit=1/1&datapoint=5201`)
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry.locator('.change')).toHaveText('21.0 °C → 22.5 °C')
  await expect(entry.locator('.user')).toHaveText('home-user')
  // home-user is not in the group Admins that OIDC_ADMIN_GROUP names in this variant
  await page.goto(`${app()}settings`)
  await expect(page.locator('[data-reason="forbidden"]')).toContainText('OIDC_ADMIN_GROUP')
  await expect(page.locator('form[data-setting="RECORDER_INTERVAL"] input')).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Speichern' })).toHaveCount(0)
  const answer = await page.request.post(`${app()}api/operating`, {
    headers: { 'x-csrf-token': await csrf(page, app().replace(/\/$/, '')) },
    data: { name: 'RECORDER_INTERVAL', value: '5s' }
  })
  expect(answer.status()).toBe(403)
  expect((await answer.json()).code).toBe('settings_forbidden')
})

test('F16 F20 a member of OIDC_ADMIN_GROUP changes the settings', async ({ page }) => {
  // admin-user is in the groups Home and Admins; Admins is OIDC_ADMIN_GROUP of this variant
  await signedIn(page, app(), 'admin-user')
  await page.goto(`${app()}settings`)
  await expect(page.locator('[data-reason="forbidden"]')).toHaveCount(0)
  const interval = page.locator('form[data-setting="RECORDER_INTERVAL"]')
  await interval.locator('input').fill('7s')
  await interval.getByRole('button', { name: 'Speichern' }).click()
  await expect(interval.locator('[data-field="source"]')).toHaveText('aus dem Dialog')
  await page.goto(`${app()}changes?unit=service`)
  await expect(page.locator('table.changes tbody tr').first().locator('.user')).toHaveText('admin-user')
  await page.goto(`${app()}settings`)
  await page.locator('form[data-setting="RECORDER_INTERVAL"]').getByRole('button', { name: 'Auf Variable zurücksetzen' }).click()
  await expect(page.locator('form[data-setting="RECORDER_INTERVAL"] [data-field="source"]')).toHaveText('aus der Variable')
})

test('F16 logout ends the session here and at the provider', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await page.getByRole('button', { name: 'Abmelden' }).click()
  // Authentik passes its end-session address on to its invalidation flow, with the ID token of the session
  await expect(page).toHaveURL(/\/application\/o\/meiertobler\/end-session\/|\/if\/flow\/default-provider-invalidation-flow\/\?id_token_hint=/, { timeout: signIn })
  const answer = await page.request.get(`${app()}api/session`)
  expect(answer.status()).toBe(401)
  await page.goto(app())
  await expect(page.getByRole('link', { name: 'Anmelden' })).toBeVisible()
})
