import { test, expect, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { accountMenu, base, closeAccountMenu, csrf, fake, logout, openPage, password, reset, settingField, settled, useHttpReadings, writeValue } from './stack'
import { tableRows } from './archive'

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

const signInRequested = (page: Page, start: string) => page.waitForRequest(`${start}auth/login`, { timeout: signIn })

async function openSignIn (page: Page, start: string, destination = start): Promise<void> {
  const handoff = signInRequested(page, start)
  await page.goto(destination, { waitUntil: 'domcontentloaded' })
  await handoff
  await expect(page.locator('main.login')).toHaveCount(0)
}

async function signedIn (page: Page, start: string, user: string, destination = start): Promise<void> {
  await openSignIn(page, start, destination)
  await authentik(page, user)
  await expect(page).toHaveURL(destination, { timeout: signIn })
  if (destination === start) await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible({ timeout: signIn })
  // the discovery of the parts has its answer and the navigation is complete before a step acts on the page; the unit pages stand
  // in the closed group «Anlagenteile»
  await expect(page.locator('header.top nav a[href$="/unit/1/1"]')).toBeAttached()
}

test('F36 two accounts in the same browser keep separate device names without a database', async ({ page, browser }) => {
  const start = groupApp()
  const second = await browser.newContext()
  try {
    await signedIn(await second.newPage(), start, 'admin-user')
    const secondCookie = (await second.cookies(start)).filter(cookie => cookie.name === 'sid')
    expect(secondCookie).toHaveLength(1)
    // This simulator expires idle sessions after five seconds; keep the second login active during the first.
    const keep = setInterval(() => { void second.request.get(start + 'api/session').catch(() => {}) }, 1000)
    try {
      await signedIn(page, start, 'home-user')
      const first = (await (await page.request.get(start + 'api/view')).json()).browser_scope
      await page.goto(start + 'settings?all')
      const name = page.locator('[data-unit-name="1/1"]')
      await expect(name).toHaveValue('')
      await name.fill('Mein Heizkreis')
      await name.press('Tab')
      await expect.poll(() => page.evaluate(scope => JSON.parse(localStorage.getItem('meiertobler-ui.view:/:' + scope) ?? '{}').layout?.circuits?.['1/1']?.name, first)).toBe('Mein Heizkreis')
      await page.goto('about:blank')
      await page.context().addCookies(secondCookie)
      await page.goto(start + 'settings?all')
      await expect(page.locator('header.top .account-button')).toContainText('admin-user')
      const other = (await (await page.request.get(start + 'api/view')).json()).browser_scope
      expect(other).toMatch(/^[0-9a-f]{64}$/)
      expect(other).not.toBe(first)
      await expect(name).toHaveValue('')
      await expect(name).toHaveAttribute('placeholder', '50 FBH Haus')
      await expect(page.locator('header.top nav a[href$="/unit/1/1"]')).toHaveText('50 FBH Haus')
    } finally {
      clearInterval(keep)
    }
  } finally {
    await second.close()
  }
})

test('F16 F18 sign-in through Authentik opens the overview below the base path', async ({ page }) => {
  const destination = `${app()}unit/1/1?from=1720000000&to=1720003600#dp-5201`
  await signedIn(page, app(), 'home-user', destination)
  await expect(page.locator('tr[data-datapoint="5201"] .reading')).toContainText('°C')
  await expect(page.locator('header.top .account-button')).toHaveText('home-user')
  await openPage(page, 'Übersicht')
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
  expect(new URL(page.url()).pathname).toBe('/meiertobler/')
  const sid = (await page.context().cookies()).find((c) => c.name === 'sid')
  expect(sid?.path).toBe('/meiertobler/')
  expect(sid?.secure).toBe(false)
  await expect((await accountMenu(page)).getByRole('link', { name: 'System', exact: true })).toHaveAttribute('href', '/meiertobler/system')
  await closeAccountMenu(page)
  await expect(page.getByRole('navigation', { includeHidden: true }).getByRole('link', { name: '50 FBH Haus', includeHidden: true })).toHaveAttribute('href', '/meiertobler/unit/1/1')
  await openPage(page, '50 FBH Haus')
  await expect(page).toHaveURL(/\/meiertobler\/unit\/1\/1$/)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="5201"] .reading')).toContainText('°C')
  await page.goto(`${app()}unit/1/2`)
  await settled(page)
  const missingSensor = page.locator('tr[data-datapoint="1002"]')
  await expect(missingSensor).toHaveCount(0)
  await page.goto(`${app()}unit/1/2#dp-1002`)
  await expect(page).toHaveURL(/\/meiertobler\/unit\/1\/2#dp-1002$/)
  await settled(page)
  await expect(missingSensor).toHaveCount(0)
})

test('F16 a user outside the group Home is refused by Authentik', async ({ page }) => {
  await openSignIn(page, app())
  await authentik(page, 'guest-user')
  await expect(page.getByText(/denied|verweigert/i).first()).toBeVisible({ timeout: signIn })
  expect((await page.context().cookies()).find((c) => c.name === 'sid')).toBeUndefined()
})

test('F16 the service refuses a user without the required group', async ({ page }) => {
  await openSignIn(page, groupApp())
  await authentik(page, 'guest-user')
  await expect(page.locator('[data-reason="oidc_group"]')).toContainText('gehört nicht zur Gruppe', { timeout: signIn })
  const requests: string[] = []
  page.on('request', request => { if (request.url() === `${groupApp()}auth/login`) requests.push(request.url()) })
  await page.reload()
  await expect(page.locator('[data-reason="oidc_group"]')).toContainText('gehört nicht zur Gruppe')
  await expect(page.getByRole('button', { name: 'Erneut versuchen' })).toBeVisible()
  await expect(page.locator('main.login')).toHaveCount(0)
  expect(requests).toEqual([])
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
  await page.goto(`${app()}?oidc_complete=1`)
  await expect(page.locator('[data-reason="oidc_session"]')).toHaveText('Die Sitzung konnte nicht geöffnet werden.')
  await expect(page.getByRole('button', { name: 'Erneut versuchen' })).toBeVisible()
  await expect(page.locator('main.login')).toHaveCount(0)
})

test('F16 an expired session starts SSO and reopens the requested page', async ({ page }) => {
  test.setTimeout(300_000)
  await signedIn(page, groupApp(), 'home-user')
  await openPage(page, 'System')
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('42424242')
  // the status of the header reads the device every few seconds, and each read renews the session (F16): the page leaves the
  // service while the session idles out
  await page.goto('about:blank')
  // The sessions live in memory, so the test cannot move a stored time; the variant sets SESSION_IDLE_TIMEOUT=5s. A request
  // within the timeout renews the session, so the protected request is repeated every 6 s, longer than the timeout, until the
  // service answers with the expiry: the first or the second round does. The total bound of 90 s is 15 rounds, for a loaded machine.
  await expect(async () => {
    const answer = await page.request.get(`${groupApp()}api/session`)
    expect([answer.status(), (await answer.json()).code]).toEqual([401, 'session_expired'])
  }).toPass({ intervals: [6000], timeout: 90_000 })
  const destination = `${groupApp()}system`
  await openSignIn(page, groupApp(), destination)
  await expect(page).toHaveURL(destination, { timeout: signIn })
  await expect(page.locator('[data-field="serialNumber"]')).toHaveText('42424242')
})

test('F16 F19 F20 F33 the change log names the OIDC user with the subject of the provider, and only OIDC_ADMIN_GROUP may change the settings', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await writeValue(page, 'unit/1/1', 5201, '21', '21.0 °C', app())
  await writeValue(page, 'unit/1/1', 5201, '22.5', '22.5 °C', app())
  await page.goto(`${app()}changes?unit=1/1&datapoint=5201`)
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry.locator('.change')).toHaveText('21.0 °C → 22.5 °C')
  await expect(entry).toHaveAttribute('data-scope', 'device')
  await expect(entry.locator('.user .actor')).toHaveText('home-user')
  // the subject Authentik gives, not the SmartGuard login of the service the write used
  const subject = (await (await page.request.get(`${app()}api/changes?unit=1/1&datapoint=5201`)).json()).entries[0].subject as string
  expect(subject).toMatch(/\S/)
  await expect(entry.locator('.user .sign-in')).toHaveText(`Single Sign-on, Kennung ${subject}`)
  // home-user is not in the group Admins that OIDC_ADMIN_GROUP names in this variant: the operating
  // settings are read-only, and the page saves only the own view
  await page.goto(`${app()}settings`)
  await expect(page.locator('[data-reason="forbidden"]')).toContainText('OIDC_ADMIN_GROUP')
  await expect(page.locator('.operating-field[data-setting="RECORDER_INTERVAL"] input')).toBeDisabled()
  // each help of a field holds a popover with its close button, hidden until the help opens
  await expect(page.locator('.operating-field button:not(.help, [data-panel-close])')).toHaveCount(0)
  await expect(page.locator('.operating-field [data-panel-close]:visible')).toHaveCount(0)
  await expect(page.locator('form.settings-form').getByRole('button', { name: /^(Speichern|Abbrechen)$/ })).toHaveCount(0)
  const headers = { 'x-csrf-token': await csrf(page, app().replace(/\/$/, '')) }
  for (const [path, data] of [
    ['operating', { name: 'RECORDER_INTERVAL', value: '5s' }],
    ['settings', { operating: { RECORDER_INTERVAL: '5s' } }]
  ] as const) {
    const answer = await page.request.post(`${app()}api/${path}`, { headers, data })
    expect(answer.status(), path).toBe(403)
    expect((await answer.json()).code, path).toBe('settings_forbidden')
  }
})

test('F16 F20 F33 a member of OIDC_ADMIN_GROUP changes the settings, logged as a local setting with the subject', async ({ page }) => {
  // admin-user is in the groups Home and Admins; Admins is OIDC_ADMIN_GROUP of this variant
  await signedIn(page, app(), 'admin-user')
  await page.goto(`${app()}settings`)
  await expect(page.locator('[data-reason="forbidden"]')).toHaveCount(0)
  const interval = settingField(page, 'RECORDER_INTERVAL')
  await interval.locator('input').fill('7s')
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
  await expect(interval.locator('[data-field="source"]')).toHaveText('im Dialog gespeichert')
  const audit = await page.request.get(`${app()}api/changes?scope=local&unit=settings`)
  expect(audit.ok()).toBe(true)
  expect((await audit.json()).entries[0]).toMatchObject({
    scope: 'local',
    actor: 'admin-user',
    sign_in: 'oidc',
    subject: expect.stringMatching(/\S/),
    items: [{ part: 'service', setting: 'RECORDER_INTERVAL', new: '7s' }]
  })
  await settingField(page, 'RECORDER_INTERVAL').getByRole('button', { name: 'Umgebungsvariable verwenden' }).click()
  await expect(page.locator('form.settings-form > [role="status"]')).toHaveAttribute('data-state', 'saved')
  await expect(settingField(page, 'RECORDER_INTERVAL').locator('[data-field="source"]')).toHaveText('aus der Umgebungsvariable')
})

test('F34 F18 F20 a user of the group Home exports below the base path, and the overview of another user reaches him only as the mark that it changed', async ({ page, browser }) => {
  test.setTimeout(300_000)
  const saveView = async (p: Page, hidden: string): Promise<void> => {
    const answer = await p.request.post(`${app()}api/view`, {
      headers: { 'x-csrf-token': await csrf(p, app().replace(/\/$/, '')) },
      data: { level: 'expert', layout: { version: 1, visits: 1, hidden: [hidden] } }
    })
    expect(answer.status()).toBe(200)
  }
  await signedIn(page, app(), 'home-user')
  await saveView(page, 'outdoor')
  // admin-user is the other user, in a context of his own
  const other = await browser.newContext({ locale: 'de-CH' })
  try {
    const adminPage = await other.newPage()
    await signedIn(adminPage, app(), 'admin-user')
    await saveView(adminPage, 'grid')

    // home-user is no member of OIDC_ADMIN_GROUP and may export: the page offers it below the base path and the click downloads
    await openPage(page, 'System')
    const panel = page.locator('section.export')
    await panel.locator('[data-export-choice="log"]').check()
    await panel.locator('[data-export-choice="config"]').check()
    const link = panel.getByRole('button', { name: 'Herunterladen' })
    await expect(link).not.toHaveAttribute('href')
    const posted = page.waitForRequest((request) => request.method() === 'POST' && request.url() === `${app()}api/export/jobs`)
    const [download] = await Promise.all([page.waitForEvent('download'), link.click()])
    expect((await posted).postData() ?? '', 'the click leads to the POST below the base path').toContain('areas=log%2Cconfig')
    expect(await download.failure()).toBeNull()
    expect(download.suggestedFilename()).toMatch(/^meiertobler-export-.*\.json$/)
    const mine = JSON.parse(readFileSync(await download.path(), 'utf8'))
    const theirs = await (await adminPage.request.get(`${app()}api/export?areas=log,config`)).json()
    for (const file of [mine, theirs]) expect(Object.keys(file).sort()).toEqual(['config', 'format', 'header', 'integrity', 'log', 'schema_version'])

    const arrangement = (file: any, user: string): string =>
      tableRows(file, 'log', 'change_log').filter((r) => r.username === user && JSON.stringify(r.items).includes('"layout"')).map((r) => JSON.stringify(r.items)).join(' ')
    // each user reads his own arrangement and, of the other, that it changed
    expect(arrangement(mine, 'home-user')).toContain('outdoor')
    expect(arrangement(mine, 'admin-user')).not.toContain('"hidden"')
    expect(arrangement(mine, 'admin-user')).toContain('"secret":true')
    expect(arrangement(theirs, 'admin-user')).toContain('grid')
    expect(arrangement(theirs, 'home-user')).not.toContain('"hidden"')
    // the table of the views holds the view of the user who exports and no other
    const views = [tableRows(mine, 'config', 'user_view'), tableRows(theirs, 'config', 'user_view')]
    expect(views.map((v) => v.length)).toEqual([1, 1])
    expect(JSON.stringify(views[0][0].layout)).toContain('outdoor')
    expect(JSON.stringify(views[0][0].layout)).not.toContain('grid')
    expect(JSON.stringify(views[1][0].layout)).toContain('grid')
    expect(JSON.stringify(views[1][0].layout)).not.toContain('outdoor')
  } finally {
    await other.close()
  }
})

test('F10 F16 a cached controller reading belongs to its confirmed session, including after a change of user in the same tab', async ({ page, browser }) => {
  const outdoor = page.locator('tr[data-datapoint="1115"]')
  const other = await browser.newContext()
  try {
    await useHttpReadings(page)
    await signedIn(page, app(), 'home-user')
    await fake('values', 'POST', { unit: 'controller', id: 1115, value: 12.7 })
    await page.goto(`${app()}controller`)
    await expect(outdoor.locator('.reading')).toHaveText('12.7 °C')
    const first = await (await page.request.get(`${app()}api/session`)).json()
    await fake('status', 'POST', { unit: 'controller', id: 1115, status: 503 })
    await page.getByRole('button', { name: 'Alle Werte neu lesen' }).click()
    await expect(outdoor.locator('.reading[data-state="stale"]')).toHaveText('12.7 °C')
    await signedIn(await other.newPage(), app(), 'admin-user')
    const second = await (await other.request.get(`${app()}api/session`)).json()
    expect(first.username).toBe('home-user')
    expect(second.username).toBe('admin-user')
    expect(first.cache_scope).toMatch(/^[a-f0-9]{64}$/)
    expect(second.cache_scope).toMatch(/^[a-f0-9]{64}$/)
    expect(second.cache_scope).not.toBe(first.cache_scope)

    await page.goto('about:blank')
    const secondSession = (await other.cookies(app())).filter(cookie => cookie.name === 'sid')
    expect(secondSession).toHaveLength(1)
    await page.context().addCookies(secondSession)
    await page.goto(`${app()}controller`)
    await expect(page.locator('header.top .account-button')).toContainText('admin-user')
    await expect(outdoor.locator('button[data-reading-diagnostic="error"]')).toBeVisible()
    await expect(outdoor.locator('.reading')).toHaveCount(0)

    // A reload without a session must return to sign-in even with cached readings and an old
    // sign-out marker left by an earlier release.
    await page.evaluate(address => {
      sessionStorage.setItem('meiertobler-ui.oidc.signed-out:/meiertobler/', '1')
      sessionStorage.setItem('meiertobler-ui.oidc.destination:/meiertobler/', address)
    }, `${app()}controller`)
    await page.context().clearCookies()
    const handoff = signInRequested(page, app())
    await page.reload({ waitUntil: 'domcontentloaded' })
    await handoff
    await expect(page.locator('input[name="uidField"]')).toBeVisible({ timeout: signIn })
    await expect(page.locator('main.login')).toHaveCount(0)
    await expect(page.locator('tr[data-datapoint]')).toHaveCount(0)
  } finally {
    await fake('status', 'POST', { unit: 'controller', id: 1115 })
    await other.close()
  }
})

test('F16 logout starts SSO and an active provider session returns to the dashboard', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await openPage(page, 'System')
  const endpoint = `${app()}api/logout`
  await page.route(endpoint, route => route.fulfill({ status: 500, json: { code: 'internal' } }))
  await logout(page)
  await expect(page.locator('.account-panel').getByRole('alert')).toContainText('Interner Serverfehler.')
  await expect(page.locator('header.top .account-button')).toHaveText(/^home-user(?: · Profi)?$/)
  await expect(page).toHaveURL(`${app()}system`)
  const current = await page.request.get(`${app()}api/session`)
  expect(current.status()).toBe(200)
  expect((await current.json()).username).toBe('home-user')
  await page.unroute(endpoint)
  const handoff = signInRequested(page, app())
  await logout(page)
  await handoff
  await expect(page).toHaveURL(app(), { timeout: signIn })
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
  await expect(page.locator('main.login')).toHaveCount(0)
  const next = await page.request.get(`${app()}api/session`)
  expect(next.status()).toBe(200)
  expect((await next.json()).csrf).not.toBe((await current.json()).csrf)
})

test('F16 logout without a provider session opens Authentik directly', async ({ page }) => {
  await signedIn(page, app(), 'home-user')
  await page.context().clearCookies({ name: /^(?!sid$).+$/ })
  const handoff = signInRequested(page, app())
  await logout(page)
  await handoff
  await expect(page.locator('input[name="uidField"]')).toBeVisible({ timeout: signIn })
  await expect(page.locator('main.login')).toHaveCount(0)
  expect((await page.request.get(`${app()}api/session`)).status()).toBe(401)
})
