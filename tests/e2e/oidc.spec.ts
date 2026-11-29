import { test, expect, type Page } from '@playwright/test'
import { base, password, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

// Authentik renders its first stage only after its scripts load; the bound covers a cold start.
const signIn = 60_000

const app = (): string => `${base('oidc')}/meiertobler/`
const groupApp = (): string => `${base('oidcgroup')}/`

/** Signs in at Authentik on the page it shows. */
async function authentik (page: Page, user: string): Promise<void> {
  const uid = page.locator('input[name="uidField"]')
  await uid.waitFor({ state: 'visible', timeout: signIn })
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
  await signedIn(page, groupApp(), 'home-user')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('10614918')
  // the session idles for longer than SESSION_IDLE_TIMEOUT=5s of this variant; only time produces this state
  await page.waitForTimeout(7000)
  await page.reload()
  await expect(page.locator('[data-reason="session_expired"]')).toContainText('Ihre Sitzung ist abgelaufen')
  await expect(page.getByRole('link', { name: 'Anmelden' })).toBeVisible()
})

test('F16 logout ends the session here and at the provider', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await page.getByRole('button', { name: 'Abmelden' }).click()
  await expect(page).toHaveURL(/\/application\/o\/meiertobler\/end-session\//, { timeout: signIn })
  const answer = await page.request.get(`${app()}api/session`)
  expect(answer.status()).toBe(401)
  await page.goto(app())
  await expect(page.getByRole('link', { name: 'Anmelden' })).toBeVisible()
})
