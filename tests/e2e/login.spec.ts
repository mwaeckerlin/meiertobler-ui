import { readFileSync } from 'node:fs'
import { test, expect, type Page } from '@playwright/test'
import { accountMenu, base, chooseLanguage, fake, login, loggedIn, logout, password, reset, settled, username } from './stack'

test.beforeEach(async () => { await reset() })

/** The unit pages are in the DOM once the discovery of the parts has answered; the group «Anlagenteile» holds them closed. */
const partsKnown = async (page: Page): Promise<void> => {
  await expect(page.locator('header.top nav a[href$="/unit/1/1"]')).toBeAttached()
}

test('F2 F17 F27 login with the SmartGuard login opens the overview', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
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
  await expect(page.getByLabel('Benutzername')).toHaveValue(username())
  await expect(page.getByLabel('Passwort')).toHaveValue('wrong-password')
})

test('F2 a protected address opens the login without a generic sign-in alert', async ({ page }) => {
  await holdTimers(page)
  const address = `${base('live')}/unit/1007/1`
  await page.goto(address)
  const signIn = page.getByRole('button', { name: 'Anmelden' })
  await expect(signIn).toBeVisible()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await page.getByLabel('Benutzername').fill(username())
  await page.getByLabel('Passwort', { exact: true }).fill(password())
  await signIn.click()
  await expect(page.locator('tr[data-datapoint="1049"] .reading')).toBeVisible()
  await expect(page).toHaveURL(address)

  await page.context().clearCookies()
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(signIn).toBeVisible()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await expect(page).toHaveURL(address)
})

test('F2 an unreachable device leaves the typed login in the form', async ({ page }) => {
  await page.setExtraHTTPHeaders({ 'X-Forwarded-For': `192.0.2.${Math.floor(Math.random() * 250) + 1}, test-${Date.now()}` })
  await login(page, 'down', 'typed-secret-1')
  await expect(page.getByRole('alert')).toContainText('Der SmartGuard ist nicht erreichbar')
  await expect(page.getByLabel('Benutzername')).toHaveValue(username())
  await expect(page.getByLabel('Passwort')).toHaveValue('typed-secret-1')
})

test('F2 F27 logout in the account menu ends the session', async ({ page }) => {
  await loggedIn(page, 'live')
  // the sign-out stands in the account menu, not beside it
  await expect(page.locator('header.top button.logout')).toBeAttached()
  await expect(page.locator('header.top button.logout')).toBeHidden()
  await logout(page)
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await page.reload()
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  const answer = await page.request.get(`${base('live')}/api/session`)
  expect(answer.status()).toBe(401)
})

test('F2 an idle session expires and the login says so', async ({ page }) => {
  test.setTimeout(120_000)
  // the status of the header would read again after its interval and meet the expiry before the click
  await holdTimers(page)
  await loggedIn(page, 'expiry')
  await page.getByRole('navigation').getByRole('link', { name: 'System' }).click()
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('42424242')
  await expect(page.locator('table.units.enabled tbody tr').first()).toBeVisible()
  // The sessions live in memory, so the test cannot move a stored time; the variant sets SESSION_IDLE_TIMEOUT=3s. A request
  // within the timeout renews the session, so the protected request is repeated every 4 s, longer than the timeout, until the
  // service answers with the expiry: the first or the second round does. The total bound of 60 s is 15 rounds, for a loaded machine.
  await expect(async () => {
    const answer = await page.request.get(`${base('expiry')}/api/session`)
    expect([answer.status(), (await answer.json()).code]).toEqual([401, 'session_expired'])
  }).toPass({ intervals: [4000], timeout: 60_000 })
  await page.getByRole('button', { name: 'Konfiguration neu lesen' }).click()
  await expect(page.locator('[data-reason="session_expired"]')).toContainText('Ihre Sitzung ist abgelaufen')
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
})

/**
 * The status of the header reads the device again after each interval of its timer; the clock of the page stands still from the
 * start, so after the reads of the opened page only the click of the case reads the device.
 */
const holdTimers = (page: Page): Promise<void> => page.clock.install({ time: new Date() })

test('F2 a login the device no longer accepts ends the session with the reason', async ({ page }) => {
  await holdTimers(page)
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  // every row, the discovery of the parts and the status of the header have their answer, so only the reads after the click meet the refused login
  await settled(page)
  await partsKnown(page)
  await expect(page.locator('header.top .status')).toHaveAttribute('data-state', 'ok')
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toBeVisible()
  await fake('faults', 'POST', { kind: 'unauthorized' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('[data-reason="device_login_refused"]')).toContainText('akzeptiert die Zugangsdaten dieser Sitzung nicht mehr')
})

test('F2 a read that meets the session after the refusal names the refusal', async ({ page }) => {
  await holdTimers(page)
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  // the discovery of the parts and the status of the header have their answer, so no read of the page is left that could meet the refused login first
  await partsKnown(page)
  await expect(page.locator('header.top .status')).toHaveAttribute('data-state', 'ok')
  await fake('faults', 'POST', { kind: 'unauthorized' })
  // a read of the browser itself ends the session at the server before the click, so every read of the click meets a session that is gone
  const first = await page.evaluate(async () => {
    const response = await fetch('/api/units/controller/datapoints/1101')
    return { status: response.status, code: (await response.json()).code }
  })
  expect(first).toEqual({ status: 401, code: 'device_login_refused' })
  await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
  await expect(page.locator('[data-reason="device_login_refused"]')).toContainText('akzeptiert die Zugangsdaten dieser Sitzung nicht mehr')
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

const texts = (code: string): Record<string, string> => JSON.parse(readFileSync(`crates/i18n/${code}.json`, 'utf8'))
const controllerNames: { subsystem: number | null, id: number, name: string }[] = JSON.parse(readFileSync('crates/catalogue/datapoints.json', 'utf8'))
const identity = controllerNames.find((d) => d.subsystem === null && d.id === 1101)!.name

test('F11 the language field stays recognisable and keyboard accessible on a narrow screen', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 700 })
  await page.goto(base('live'))
  const assertPicker = async (name: string) => {
    const field = page.locator('.language-field').filter({ has: page.locator(`select[name="${name}"]`) })
    const picker = field.getByRole('combobox')
    await expect(picker).toHaveAccessibleName(/.+/)
    await expect(field.locator('svg[aria-hidden="true"]')).toHaveCount(2)
    await expect(picker.locator('option')).toHaveText(['Deutsch', 'Français', 'Italiano', 'English'])
    await picker.focus()
    await expect(picker).toBeFocused()
    const bounds = await picker.boundingBox()
    // Firefox can return 43.99998 for a rendered height of 44 CSS pixels.
    expect(Math.round(bounds!.height * 64) / 64).toBeGreaterThanOrEqual(44)
    expect(bounds!.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(320)
    return picker
  }
  const loginPicker = await assertPicker('language-login')
  const heading = page.getByRole('heading', { name: 'SmartGuard' })
  await expect(loginPicker).toHaveAccessibleName('Sprache')
  await expect(page.getByText('Sprache', { exact: true })).toBeHidden()
  const titleBox = (await heading.boundingBox())!
  const pickerBox = (await loginPicker.boundingBox())!
  expect(pickerBox.x).toBeGreaterThanOrEqual(titleBox.x + titleBox.width)
  expect(Math.abs(titleBox.y + titleBox.height / 2 - pickerBox.y - pickerBox.height / 2)).toBeLessThan(2)
  await loginPicker.press('End')
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await page.getByLabel(texts('en')['login.username']).fill(username())
  await page.getByLabel(texts('en')['login.password'], { exact: true }).fill(password())
  await page.getByRole('button', { name: texts('en')['login.submit'] }).click()
  const account = await accountMenu(page)
  const accountPicker = await assertPicker('language-menu')
  await expect(accountPicker).toHaveValue('en')
  await expect(accountPicker).toHaveAccessibleName('Language')
  await expect(account.getByText('Language', { exact: true })).toBeHidden()
  await page.goto(`${base('live')}/settings`)
  await expect(page.locator('.operating-page select[name^="language-"]')).toHaveCount(0)
  await accountMenu(page)
  await accountPicker.selectOption('it')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'it')
  await accountMenu(page)
  await expect(accountPicker).toHaveValue('it')
})

test('F11 startup and login follow ordered browser languages until the user chooses one', async ({ page }) => {
  await page.addInitScript(() => {
    const preferences = JSON.parse(sessionStorage.getItem('test.languages') ?? '["nl-BE","fr-CA","it-CH"]')
    Object.defineProperty(navigator, 'languages', { configurable: true, get: () => preferences })
    Object.defineProperty(navigator, 'language', { configurable: true, get: () => sessionStorage.getItem('test.primary') ?? 'en-NZ' })
  })
  async function open(code: string) {
    let release!: () => void
    const held = new Promise<void>(resolve => { release = resolve })
    await page.route('**/pkg/frontend.js', async route => {
      await held
      await route.continue()
    }, { times: 1 })
    const text = texts(code)
    try {
      await page.goto(base('live'), { waitUntil: 'commit' })
      await expect(page.locator('#startup-status')).toHaveText(text['app.starting'])
      await expect(page.locator('html')).toHaveAttribute('lang', code)
    } finally {
      release()
    }
    await expect(page.getByRole('combobox', { name: text['ui.nav.language'] })).toHaveValue(code)
    await expect(page.getByRole('button', { name: text['login.submit'] })).toBeVisible()
  }

  await open('fr')
  await page.evaluate(() => sessionStorage.setItem('test.languages', '["nl","it-CH","fr-CH"]'))
  await open('it')
  await page.evaluate(() => sessionStorage.setItem('test.languages', '[]'))
  await open('en')
  await page.evaluate(() => sessionStorage.setItem('test.primary', 'nl-BE'))
  await open('de')
  await page.getByRole('combobox', { name: 'Sprache' }).selectOption('fr')
  await page.evaluate(() => sessionStorage.setItem('test.languages', '["it-CH"]'))
  await open('fr')
})

for (const [locale, code] of [['fr-CH', 'fr'], ['it-CH', 'it']] as const) {
  test(`F11 the browser language ${locale} picks its language, and the selector translates the login and a data page`, async ({ browser }) => {
    const text = texts(code)
    const context = await browser.newContext({ locale })
    const page = await context.newPage()
    await page.goto(base('live'))
    await expect(page.locator('html')).toHaveAttribute('lang', code)
    await expect(page.getByRole('button', { name: text['login.submit'] })).toBeVisible()
    // the choice of the login: one select labelled in the language of the page, each language
    // named in full in its own language
    const choice = page.getByLabel(text['ui.nav.language'], { exact: true })
    await expect(choice).toHaveAttribute('name', 'language-login')
    await expect(choice.locator('option')).toHaveText(['Deutsch', 'Français', 'Italiano', 'English'])
    await expect(choice).toHaveValue(code)
    await choice.selectOption('de')
    await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
    await page.locator('select[name="language-login"]').selectOption(code)
    await expect(page.getByRole('button', { name: text['login.submit'] })).toBeVisible()
    await page.getByLabel(text['login.username']).fill(username())
    await page.getByLabel(text['login.password'], { exact: true }).fill(password())
    await page.getByRole('button', { name: text['login.submit'] }).click()
    await expect(page.getByRole('heading', { level: 1, name: text['overview.title'] })).toBeVisible()
    await page.goto(`${base('live')}/controller`)
    await settled(page)
    await expect(page.locator('tr[data-datapoint="1101"]')).toContainText(text[`dp:${identity}`])
    // the account menu takes the language of the login, and its select shows it
    const menu = await accountMenu(page)
    await expect(menu.getByRole('button', { name: text['ui.nav.logout'] })).toBeVisible()
    await expect(menu.locator('select[name="language-menu"]')).toHaveValue(code)
    await context.close()
  })
}

test('F11 F27 the interface switches between German and English in the account menu', async ({ page }) => {
  const english = texts('en')
  await loggedIn(page, 'live')
  await chooseLanguage(page, 'en')
  await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await page.reload()
  await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible()
  const menu = await accountMenu(page)
  await expect(menu.getByLabel(english['ui.nav.language'], { exact: true })).toHaveValue('en')
  await expect(menu.getByRole('button', { name: english['ui.nav.logout'] })).toBeVisible()
  await chooseLanguage(page, 'de')
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
  await expect((await accountMenu(page)).getByRole('button', { name: 'Abmelden' })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('lang', 'de')
})
