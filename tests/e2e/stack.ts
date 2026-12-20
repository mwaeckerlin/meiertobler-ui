import { readFileSync } from 'node:fs'
import { expect, type BrowserContext, type Locator, type Page, type Request, type Response } from '@playwright/test'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState } from '../stack.mjs'

/** Captions whose help button does not sit directly above and beside their final character. */
export function detachedHelp (captions: Locator): Promise<string[]> {
  return captions.evaluateAll(elements => elements.flatMap(caption => {
    const bounds = caption.getBoundingClientRect()
    if (bounds.width === 0) return []
    const name = caption.querySelector('.name') ?? caption
    const help = caption.querySelector('button.help')?.getBoundingClientRect()
    const text = document.createTreeWalker(name, NodeFilter.SHOW_TEXT, {
      acceptNode: node => node.textContent?.trim() && !node.parentElement?.closest('button:not([data-edit-label]), .abbr-definitions, .popover')
        ? NodeFilter.FILTER_ACCEPT
        : NodeFilter.FILTER_REJECT
    })
    let last: Node | null = null
    for (let node = text.nextNode(); node; node = text.nextNode()) last = node
    const end = last?.textContent?.trimEnd().length ?? 0
    const label = (name.textContent ?? '').trim()
    if (!last || !help || end === 0) return [label]
    const range = document.createRange()
    range.setStart(last, end - 1)
    range.setEnd(last, end)
    const letter = range.getBoundingClientRect()
    const gap = help.left - letter.right
    const aligned = gap >= -1 && gap < 6 && help.bottom >= letter.top - 1
      && help.bottom <= letter.bottom + 1 && help.right <= bounds.right + 1
    return aligned ? [] : [label]
  }))
}

export async function postgresSql (statement: string): Promise<string> {
  const result = await compose(stackState(), ['exec', '-T', 'postgres', 'psql', '-qAt', '-v', 'ON_ERROR_STOP=1', '-U', 'recorder', '-d', 'history'], { input: statement, quiet: true })
  if (result.code !== 0) throw new Error(result.output)
  return result.output.trim()
}

async function chartScope (chart: Locator): Promise<Locator> {
  const tile = chart.locator('xpath=ancestor-or-self::*[@data-card][1]')
  return await tile.count() ? tile : chart
}

export async function openChartMenu (chart: Locator): Promise<void> {
  const scope = await chartScope(chart)
  const trigger = scope.locator('button[data-chart-menu]')
  const table = scope.locator('.chart-options .table')
  if (await table.isVisible()) {
    await scope.page().keyboard.press('Escape')
    await expect(trigger).toHaveAttribute('aria-expanded', 'false')
    await expect(table).toBeHidden()
  }
  await expect(trigger).toBeVisible()
  if (await trigger.getAttribute('aria-expanded') !== 'true') await trigger.press('Space')
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(scope.locator('.chart-config')).toBeVisible()
}

/** Open the actions belonging to a particular dashboard card. */
export async function cardMenu (tile: Locator): Promise<Locator> {
  const button = tile.locator('.card-heading [data-chart-menu]')
  if (await button.getAttribute('aria-expanded') !== 'true') await button.click()
  const panel = tile.locator('.popover:not([hidden])')
  await expect(panel).toBeVisible()
  return panel
}

export async function openChartTable (chart: Locator): Promise<void> {
  const scope = await chartScope(chart)
  const panel = scope.locator('.chart-options .table')
  if (!(await panel.isVisible())) {
    await openChartMenu(scope)
    await scope.locator('button[data-chart-table]').click()
  }
  await expect(panel.getByRole('table')).not.toHaveCount(0)
}

type Stack = { ports: Record<string, number>, username: string, password: string, pin: string, metricsToken: string }

// the run that started the compose stack names its state file and itself (tests/stack.mjs)
function stack (): Stack {
  const file = process.env.TEST_STACK_STATE
  const run = process.env.TEST_RUN
  if (!file || !run) throw new Error('TEST_STACK_STATE and TEST_RUN are not set: the browser tests run through npm test')
  const state = JSON.parse(readFileSync(file, 'utf8'))
  if (state.run !== run) throw new Error(`${file} belongs to run ${state.run}, not to run ${run}`)
  return state
}

export type Variant = 'postgres' | 'mariadb' | 'mysql' | 'recording' | 'live' | 'expiry' | 'badtrust' | 'down' | 'oidc' | 'oidcgroup' | 'metricsapp'

export const base = (variant: Variant): string => `http://127.0.0.1:${stack().ports[variant]}`

export async function browserViewKey(page: Page): Promise<string> {
  const path = await page.evaluate(() => new URL(document.baseURI).pathname)
  const { browser_scope } = await (await page.request.get(new URL(path + 'api/view', page.url()).href)).json()
  expect(browser_scope).toMatch(/^[0-9a-f]{64}$/)
  return `meiertobler-ui.view:${path}:${browser_scope}`
}

export async function browserView(page: Page): Promise<{level?: string, layout?: Record<string, any>} | null> {
  return page.evaluate(key => JSON.parse(localStorage.getItem(key) ?? 'null'), await browserViewKey(page))
}
export const username = (): string => stack().username
export const password = (): string => stack().password
/** The bearer token of /metrics on app-metrics. */
export const metricsToken = (): string => stack().metricsToken
/** The host port of `metrics` (8619 of app-metrics), `metricsoff` (8619 of app-live) or `prometheus`. */
export const port = (name: 'metrics' | 'metricsoff' | 'prometheus'): number => stack().ports[name]

const control = (path: string): string => `http://127.0.0.1:${stack().ports.fake}/_fake/${path}`

export async function fake (path: string, method = 'GET', body?: unknown): Promise<any> {
  const response = await fetch(control(path), {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body)
  })
  if (!response.ok) throw new Error(`fake ${method} ${path}: ${response.status}`)
  const text = await response.text()
  return text ? JSON.parse(text) : null
}

export type Received = { method: string, path: string, body?: string, status: number }

export const reset = async (): Promise<void> => { await fake('reset', 'POST') }
export const requests = async (): Promise<Received[]> => fake('requests')
export const posts = async (): Promise<Received[]> => (await requests()).filter((r) => r.method === 'POST')
export const deviceValue = async (unit: string, id: number): Promise<unknown> => (await fake(`values/${unit.replace('/', '-')}/${id}`)).value

/** Read the server's observation without counting the request as user activity. */
export async function observedDatapoint (page: Page, variant: Variant, unit: string, id: number) {
  const response = await page.request.get(`${base(variant)}/api/units/${unit}/datapoints/${id}?renew=false`)
  return { status: response.status(), body: await response.json() }
}

export async function login (page: Page, variant: Variant, secret = password()): Promise<void> {
  const url = base(variant)
  const name = page.getByLabel('Benutzername')
  const startupAlert = page.locator('#startup[data-state="failed"]').getByRole('alert')
  const paths = new Set(['/', '/boot.js', '/pkg/frontend.js', '/pkg/frontend_bg.wasm', '/api/auth', '/api/session'])
  const activity: string[] = []
  const started = performance.now()
  const record = (request: Request, event: string) => {
    const target = new URL(request.url())
    if (request.method() !== 'GET' || target.origin !== url || !paths.has(target.pathname)) return
    activity.push(`${Math.round(performance.now() - started)}ms ${target.pathname} ${event}`)
    if (activity.length > 30) activity.shift()
  }
  const requested = (request: Request) => record(request, 'requested')
  const responded = (response: Response) => record(response.request(), String(response.status()))
  const finished = (request: Request) => record(request, 'finished')
  const failed = (request: Request) => record(request, request.failure()?.errorText.match(/^net::[A-Z_]+$/)?.[0] ?? 'network failure')
  page.on('request', requested)
  page.on('response', responded)
  page.on('requestfinished', finished)
  page.on('requestfailed', failed)
  try {
    const document = await page.goto(url).catch((error: unknown) => {
      if (!(error instanceof Error) || !error.message.includes('net::ERR_NETWORK_CHANGED')) throw error
      return page.goto(url)
    })
    expect(document?.status(), `SmartGuard document for ${variant}`).toBe(200)
    await expect(name.or(startupAlert), `SmartGuard login form or startup result for ${variant}`).toBeVisible()
  } catch (cause) {
    throw new Error(`SmartGuard startup for ${variant}: ${JSON.stringify(activity)}`, { cause })
  } finally {
    page.off('request', requested)
    page.off('response', responded)
    page.off('requestfinished', finished)
    page.off('requestfailed', failed)
  }
  if (await startupAlert.isVisible()) {
    throw new Error(`SmartGuard startup for ${variant}: ${await startupAlert.innerText()}`)
  }
  await name.fill(username())
  await page.getByLabel('Passwort').fill(secret)
  await page.getByRole('button', { name: 'Anmelden' }).click()
}

export async function loggedIn (page: Page, variant: Variant): Promise<void> {
  await login(page, variant)
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
  // the unit pages stand in the closed group «Anlagenteile», and below 48em in a closed menu: they are there, though not visible;
  // display:none takes the navigation itself out of the accessibility tree too
  await expect(page.locator('header.top nav a[href$="/unit/1/1"]')).toBeAttached()
}

/** Keep the HTTP fallback active in cases that hold or fail individual reading requests. */
export async function useHttpReadings (target: Page | BrowserContext): Promise<void> {
  await target.routeWebSocket('**/api/live', socket => socket.close())
}

/** Opens the same session with empty browser storage. */
export async function uncachedSession (page: Page): Promise<BrowserContext> {
  return page.context().browser()!.newContext({
    locale: 'de-CH', viewport: page.viewportSize(),
    storageState: { cookies: await page.context().cookies(), origins: [] }
  })
}

/** The tab or menu entry of a page; a narrow window opens its menu first. */
export async function openMenu (page: Page): Promise<void> {
  const button = page.locator('header.top .menu-button')
  if (await button.isVisible() && (await button.getAttribute('aria-expanded')) !== 'true') await button.click()
}

/** The navigation of the header. */
export const navigation = (page: Page): Locator => page.locator('header.top nav#primary-navigation')

/**
 * Follows a page in the header. Account destinations open the account menu. If a narrow window
 * hides the main navigation or groups unit pages, open the control that conceals the link.
 */
export async function openPage (page: Page, name: string): Promise<void> {
  const profile = page.locator('header.top .account-panel')
  if (await profile.getByRole('link', { name, exact: true, includeHidden: true }).count()) {
    await (await accountMenu(page)).getByRole('link', { name, exact: true }).click()
    return
  }
  const closedMenu = page.locator('header.top .menu-button[aria-expanded="false"]')
  const closedGroup = page.locator('header.top[data-layout="wide"]:not([data-inline-groups]) nav li.group[data-open="false"]')
    .filter({ has: page.getByRole('link', { name, exact: true, includeHidden: true }) })
    .locator('button.group-toggle')
  // The header can change while Playwright waits to click. Open only the visible control
  // that currently conceals this link, even when the window has just changed size.
  await page.addLocatorHandler(closedMenu, button => button.click())
  await page.addLocatorHandler(closedGroup, button => button.click())
  try {
    await navigation(page).getByRole('link', { name, exact: true }).click()
  } finally {
    await page.removeLocatorHandler(closedGroup)
    await page.removeLocatorHandler(closedMenu)
  }
}

/**
 * The overview after its first round: the status of the header has read every fault and found
 * none, the board stands, and no card of current values is still loading.
 */
export async function overviewReady (page: Page): Promise<void> {
  await expect(page.locator('header.top .status[data-state="ok"]')).toBeVisible({ timeout: 60_000 })
  await expect(page.locator('section.board .slot').first()).toBeVisible({ timeout: 60_000 })
  await expect(page.locator('.slot .card[data-state="loading"]')).toHaveCount(0, { timeout: 60_000 })
}

/** The card of the overview with this key (`outdoor`, `grid`, `circuit:1/1`, `value:1/1/1002` …). */
export const card = (page: Page, key: string): Locator => page.locator(`section.board .slot[data-card="${key}"]`)

/** The primary name, value and note from each reading row. */
export async function cardRows (cardLocator: Locator): Promise<Array<{ name: string, value: string, small: string }>> {
  return cardLocator.locator('.reading-rows').evaluate((dl) => Array.from(dl.querySelectorAll(':scope > .metric-pair > dt')).map((dt) => {
    const dd = dt.nextElementSibling as HTMLElement
    // whitespace as the matchers of Playwright read it: a protected space between number and unit is a space
    const plain = (text: string | null | undefined): string => (text ?? '').replace(/\s+/g, ' ').trim()
    const own = Array.from(dd.childNodes).filter(n => n.nodeType === Node.TEXT_NODE ||
      (n instanceof HTMLElement && !n.matches('small, .temperature-range, .reading-diagnostic'))).map(n => n.textContent ?? '').join('')
    return { name: plain(dt.textContent), value: plain(own), small: plain(dd.querySelector('small, .reading-diagnostic p')?.textContent) }
  }))
}

export type Language = 'de' | 'fr' | 'it' | 'en'
export type Level = 'beginner' | 'standard' | 'expert'

/** Opens the account menu of the header and returns its panel. */
export async function accountMenu (page: Page): Promise<Locator> {
  const button = page.locator('header.top .account-button')
  if ((await button.getAttribute('aria-expanded')) !== 'true') await button.click()
  await expect(button).toHaveAttribute('aria-expanded', 'true')
  const panel = page.locator('.popover:not([hidden]) .account-panel')
  await expect(panel).toBeVisible()
  return panel
}

/** Closes the account menu with Escape. */
export async function closeAccountMenu (page: Page): Promise<void> {
  await page.keyboard.press('Escape')
  await expect(page.locator('header.top .account-button')).toHaveAttribute('aria-expanded', 'false')
}

/** Chooses the language in the select of the account menu, as a user does, and closes the menu. */
export async function chooseLanguage (page: Page, code: Language): Promise<void> {
  const panel = await accountMenu(page)
  const select = panel.locator('select[name="language-menu"]')
  await select.selectOption(code)
  await expect(select).toHaveValue(code)
  await expect(page.locator('html')).toHaveAttribute('lang', code)
  await closeAccountMenu(page)
}

/** The address of the service the page belongs to: the link of the brand leads to its first page. */
async function serviceRoot (page: Page): Promise<string> {
  const href = await page.locator('header.top a.brand').getAttribute('href')
  return new URL(href ?? '/', page.url()).toString().replace(/\/$/, '')
}

/**
 * Waits for a change of level to reach the profile or browser storage. A fresh profile
 * already displays Standard before the user has saved a preference.
 */
export async function chooseLevel (page: Page, level: Level): Promise<void> {
  const panel = await accountMenu(page)
  const radio = panel.locator(`input[name="level-menu"][value="${level}"]`)
  const wasSelected = await radio.isChecked()
  await radio.check()
  await expect(radio).toBeChecked()
  await closeAccountMenu(page)
  const root = await serviceRoot(page)
  await expect.poll(async () => {
    const view = await (await page.request.get(`${root}/api/view`)).json()
    const saved = view.stored ? view.level : (await browserView(page))?.level
    return wasSelected && saved == null ? 'standard' : saved
  }).toBe(level)
}

/** Signs out through the account menu. */
export async function logout (page: Page, name = 'Abmelden'): Promise<void> {
  const panel = await accountMenu(page)
  await panel.getByRole('button', { name, exact: true }).click()
}

/**
 * Puts the stored view of the signed-in user back to a new user's: the level «Standard» and no
 * change of the overview. A variant without a database keeps the view in the browser of the test,
 * which starts empty, so there is nothing to put back.
 */
export async function resetView (page: Page, variant: Variant): Promise<void> {
  const view = await (await page.request.get(`${base(variant)}/api/view`)).json()
  if (!view.stored) return
  const answer = await page.request.post(`${base(variant)}/api/view`, {
    headers: { 'x-csrf-token': await csrf(page, base(variant)) },
    data: { level: 'standard', layout: {} }
  })
  expect(answer.status(), 'the view is put back').toBe(200)
}

/** Stores the energy settings through the service, as the form would. */
export async function storeEnergySettings (page: Page, settings: unknown): Promise<void> {
  const root = base('postgres')
  const answer = await page.request.post(`${root}/api/energy/settings`, {
    headers: { 'x-csrf-token': await csrf(page, root) },
    data: settings
  })
  expect(answer.status()).toBe(200)
}

/** Saves the standard dashboard with the report-dependent Energy card hidden. */
export async function saveDashboardWithoutCost (page: Page): Promise<void> {
  const root = base('postgres')
  const answer = await page.request.post(`${root}/api/view`, {
    headers: { 'x-csrf-token': await csrf(page, root) },
    data: { level: 'standard', layout: { chosen: true, hidden: ['cost'] } }
  })
  expect(answer.status()).toBe(200)
}

/** The field in which a number is typed, in a datapoint row whose editor is open. */
export const amountField = (row: Locator): Locator => row.locator('.editor input:not([type="checkbox"])')

/** The action «Bearbeiten» of a datapoint row, the pencil beside its value. */
export const editButton = (row: Locator): Locator => row.locator('button[data-action="edit"]')

/**
 * Opens the editor of a datapoint row with «Bearbeiten», as a user does, and waits until its field
 * has the focus; an editor that stands open already stays as it is.
 */
export async function openEditor (row: Locator): Promise<void> {
  const edit = editButton(row)
  await expect(edit).toBeVisible()
  if ((await edit.getAttribute('aria-expanded')) !== 'true') {
    await edit.click()
    await expect(row.locator('.editor :is(input, select)').first()).toBeFocused()
  }
  await expect(edit).toHaveAttribute('aria-expanded', 'true')
  await expect(row.locator('.editor')).toBeVisible()
}

/** Waits until every datapoint row of the page has its answer. */
export async function settled (page: Page): Promise<void> {
  await expect(page.locator('tr[data-datapoint]').first()).toBeVisible()
  await expect(page.locator('tr[data-datapoint] [data-state="loading"]')).toHaveCount(0)
}

/**
 * Writes a value through the editor of a datapoint and waits for the confirmed read-back. Where the
 * latest confirmed reading already matches the target, Save offers no write.
 */
export async function writeValue (page: Page, unitPath: string, datapoint: number, value: string, shown: string, prefix: string): Promise<void> {
  await page.goto(`${prefix}${unitPath}`)
  await settled(page)
  const row = page.locator(`tr[data-datapoint="${datapoint}"]`)
  const reading = row.locator('.reading[data-state="ok"]')
  await expect(reading).toBeVisible({ timeout: 60_000 })
  await openEditor(row)
  await amountField(row).fill(value)
  const save = row.getByRole('button', { name: 'Speichern' })
  if ((await reading.innerText()).replace(/\s+/g, ' ').trim() === shown) {
    await expect(save).toBeDisabled()
    return
  }
  await expect(save).toBeEnabled()
  await save.click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toHaveText(`Gespeichert. Der SmartGuard meldet jetzt: ${shown}`)
  // the message stands over the line below the field until it is dismissed
  await page.keyboard.press('Escape')
  await expect(row.locator('.message.success')).toHaveCount(0)
}

/** A field of the operating settings on the settings page, by its variable. */
export const settingField = (page: Page, name: string): Locator => page.locator(`.operating-field[data-setting="${name}"]`)

/** Waits for the settings page to store its edited values. */
export async function waitForSettingsSave (page: Page): Promise<void> {
  await expect(page.locator('form.settings-form .form-state')).toHaveAttribute('data-state', 'saved')
}

/** The CSRF token of the session the page holds at the service below `service`. */
export async function csrf (page: Page, service: string): Promise<string> {
  return (await (await page.request.get(`${service}/api/session`)).json()).csrf
}

type Entry = { kind: string, subsystem: number | null, instances: string, id: number, access: string, path: string, page: number, type: string }

export function entriesOf (unit: string): Entry[] {
  const catalogue: Entry[] = JSON.parse(readFileSync('crates/catalogue/datapoints.json', 'utf8')).filter((e: Entry) => e.kind === 'datapoint')
  if (unit === 'controller') return catalogue.filter((d) => d.subsystem === null)
  const [subsystem, instance] = unit.split('/').map(Number)
  return catalogue.filter((d) => {
    if (d.subsystem !== subsystem) return false
    const [low, high] = d.instances.includes('..') ? d.instances.split('..').map(Number) : [Number(d.instances), Number(d.instances)]
    return instance >= low && instance <= high
  })
}

export function datapointsOf (unit: string): number {
  return entriesOf(unit).length
}

/** The catalogue entry of a datapoint of a unit. */
export function entryOf (unit: string, id: number): Entry {
  const entry = entriesOf(unit).find((d) => d.id === id)
  if (!entry) throw new Error(`the catalogue has no datapoint ${id} on ${unit}`)
  return entry
}

/** The kind of a unit, as `crates/catalogue/levels.json` names it. */
function kindOf (unit: string): string {
  if (unit === 'controller') return 'controller'
  const subsystem = Number(unit.split('/')[0])
  return ({ 1: 'circuit', 2: 'heating_buffer', 3: 'hot_water', 4: 'cooling_buffer', 5: 'circulation' } as Record<number, string>)[subsystem] ?? 'heat_pump'
}

/**
 * The level from which each writable datapoint of a unit may be changed, by the classes of
 * `crates/catalogue/levels.json`: the class «user» from «Einsteiger» on, «expert» at «Profi» only,
 * every other writable datapoint from «Standard» on.
 */
export function writeLevels (unit: string): Map<number, Level> {
  const classes: Record<'user' | 'expert', Record<string, number[]>> = JSON.parse(readFileSync('crates/catalogue/levels.json', 'utf8'))
  const kind = kindOf(unit)
  const levels = new Map<number, Level>()
  for (const d of entriesOf(unit).filter((e) => e.access.includes('W'))) {
    levels.set(d.id, (classes.user[kind] ?? []).includes(d.id) ? 'beginner' : (classes.expert[kind] ?? []).includes(d.id) ? 'expert' : 'standard')
  }
  return levels
}
