import { test, expect, chromium, firefox, type Browser, type BrowserContext, type Locator, type Page, type Route } from '@playwright/test'
import { appendFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { crateDirectory } from '../library-path.mjs'
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import {
  base, chooseLanguage, chooseLevel, csrf, editButton, fake, login, loggedIn, logout, openEditor, overviewReady as cardsReady, reset, resetView, settingField,
  settled, useHttpReadings, username, waitForSettingsSave, type Language, type Level, type Variant
} from '../e2e/stack'
import { helpBlocks, helpParts } from '../e2e/help'
import { captureCompressorCharts } from '../compressor-screenshot.mjs'
import { withExpandedApp } from '../screenshot-layout.mjs'

// The pages of the review against the fake SmartGuard, in two parts.
//
// The review of before, unchanged in its views, data, languages and README images: Chromium and
// Firefox, light and dark, at 1280 px and 400 px wide and 900 px high.
// Chromium in the light theme writes build/screenshots/<view>-<width>.png, every combination
// build/screenshots/check/<browser>-<theme>-<view>-<width>.png, and the README its element images.
//
// The catalogue: every format of the effective viewport catalogue of webdesign-scanner
// (src/viewports.ts: 14 formats and the half, third and two-thirds of each desktop, 26 in all, with
// their device scale, mobile and touch), both sides of the breakpoints 30em and 48em, and the widths
// around each switch of the layout of the header, measured here per language and level. It writes
// build/screenshots/catalogue/<format>/<browser>-<theme>-<language>-<level>-<state>.png and one
// line per image into build/screenshots/catalogue/record.jsonl: the source and the images the stack
// serves, the address, the format with the width and height of the window the image was taken at,
// its scale, mobile and touch, the browser, language, theme, level, state and path. A frame of a
// page, a menu, a popover or a panel is followed by one with every inner scroll area at its end
// (`-end`); the opening, a fault, its recovery, a failed read of a card and its recovery, and a
// resize across the switch of the header are taken as sequences of frames, each frame triggered by
// the event it shows. Without CAPTURE_SKIP the run writes exactly 12666 images of the screen
// (`expected()` derives the number) and 32 prints: the overview, «Energiekosten», «Änderungen» and
// «System» on A3, A4, A5 and Letter, upright and across, each a PDF with an image of every page it has.
const out = 'build/screenshots'
const catalogueDirectory = `${out}/catalogue`
const recordFile = `${catalogueDirectory}/record.jsonl`
const schemes = ['light', 'dark'] as const
type Scheme = typeof schemes[number]
const variant: Variant = 'postgres'
const LANGUAGES: Language[] = ['de', 'fr', 'it', 'en']
// «Standard» last, so every context leaves the stored level at the level of a new user
const LEVELS: Level[] = ['beginner', 'expert', 'standard']
/** The layouts of the header, as `LAYOUTS` in the header module of mrw-ui names them. */
const LAYOUTS = ['wide', 'compact', 'tight']
/** A user name of 40 characters for the header and the account menu. */
const LONG_NAME = 'installateur.wärmepumpen-service.winterthur'.slice(0, 40)

/** A format: a viewport with its device scale and its mobile and touch emulation. */
type Format = { name: string, width: number, height: number, deviceScaleFactor: number, isMobile: boolean, hasTouch: boolean }
const desktop = (name: string, width: number, height: number): Format => ({ name, width, height, deviceScaleFactor: 1, isMobile: false, hasTouch: false })
const tablet = (name: string, width: number, height: number): Format => ({ name, width, height, deviceScaleFactor: 2, isMobile: false, hasTouch: true })
const phone = (name: string, width: number, height: number): Format => ({ name, width, height, deviceScaleFactor: 2, isMobile: true, hasTouch: true })

/** The review of before: both browsers, its own names of the images. */
const LEGACY: Format[] = [desktop('review-1280', 1280, 900), desktop('review-400', 400, 900)]

/** The effective catalogue of webdesign-scanner (`expandViewports` with part widths, minimum part width 320). */
const CATALOGUE: Format[] = [
  desktop('desktop-4-3', 1024, 768),
  desktop('hd', 1280, 720),
  desktop('desktop-16-10', 1440, 900),
  desktop('desktop-16-9', 1600, 900),
  desktop('full-hd', 1920, 1080),
  desktop('desktop-21-9-fhd', 2560, 1080),
  desktop('desktop-21-9', 3440, 1440),
  desktop('uhd', 3840, 2160),
  tablet('tablet-portrait', 768, 1024),
  tablet('tablet-landscape', 1024, 768),
  phone('phone-small', 360, 640),
  phone('phone-medium', 390, 844),
  phone('phone-large', 430, 932),
  phone('phone-landscape', 844, 390),
  desktop('desktop-4-3-half', 512, 768),
  desktop('hd-half', 640, 720),
  desktop('desktop-16-10-half', 720, 900),
  desktop('desktop-16-9-half', 800, 900),
  desktop('full-hd-half', 960, 1080),
  desktop('desktop-21-9-fhd-third', 853, 1080),
  desktop('desktop-21-9-fhd-half', 1280, 1080),
  desktop('desktop-21-9-fhd-two-thirds', 1706, 1080),
  desktop('desktop-21-9-third', 1146, 1440),
  desktop('desktop-21-9-half', 1720, 1440),
  desktop('desktop-21-9-two-thirds', 2293, 1440),
  desktop('uhd-half', 1920, 2160)
]

/** Both sides of `max-width: 30em` and of `min-width: 48em` at a root size of 16 px. */
const BREAKPOINTS: Format[] = [479, 481, 767, 769].map((width) => desktop(`breakpoint-${width}`, width, 900))

/** Every format of the catalogue and of the breakpoints: the formats of every state below. */
const FORMATS: Format[] = [...CATALOGUE, ...BREAKPOINTS]

/** Firefox shows the header states at a desktop, a tablet and a phone of the catalogue. */
const FIREFOX: Format[] = ['hd', 'tablet-portrait', 'phone-medium'].map((name) => CATALOGUE.find((f) => f.name === name) as Format)

/** Hover, pressed and keyboard focus at a desktop and a phone. */
const INTERACTION: Format[] = ['hd', 'phone-medium'].map((name) => CATALOGUE.find((f) => f.name === name) as Format)

/** The states of the header each format, language and level shows. */
const HEADER_STATES = ['header-rest', 'header-navigation', 'header-status-panel', 'header-account-menu']

// `variant` names the stack variant of a view where it is not the default one; a session cookie is
// shared by every port of 127.0.0.1, so each variant has contexts and logins of its own.
// `readme` writes the element images of the README, once, in Chromium, light, 1280 px, after the full pages of the view.
// `level` is the display level the view is captured at; the level «Standard» is chosen again after the view.
type View = { name: string, path: string, ready: (page: Page) => Promise<void>, prepare?: (page: Page) => Promise<boolean | void>, variant?: Variant, readme?: (page: Page) => Promise<void>, level?: Level }

const readmeDirectory = `${out}/readme`

/** Who sees an image: the browser, theme, format, language and level it is taken at. */
type Shot = { browser: string, theme: Scheme, format: Format, language: Language, level: Level }

/** The app services of the review stack whose images serve the captured pages. */
const SERVED = ['app-postgres', 'app-recording', 'app-live']

/**
 * The source the images show: the commit, the files of the design, and the image ID of each app
 * container of the stack this run started, read from the container itself, never from a tag. Read
 * once at the start of the case, so listing the cases needs no stack.
 */
function readSource (): Record<string, unknown> {
  const sha = (file: string): string => createHash('sha256').update(readFileSync(file)).digest('hex')
  let commit = ''
  try { commit = execFileSync('git', ['rev-parse', '--short', 'HEAD'], { encoding: 'utf8' }).trim() } catch { commit = 'unknown' }
  const stack: { project: string } = JSON.parse(readFileSync(process.env.TEST_STACK_STATE ?? '', 'utf8'))
  const images = Object.fromEntries(SERVED.map((service) => [
    service,
    execFileSync('docker', ['inspect', '--format', '{{.Image}}', `${stack.project}-${service}-1`], { encoding: 'utf8' }).trim()
  ]))
  const assets = crateDirectory('mrw-assets', process.cwd())
  const ui = crateDirectory('mrw-ui', process.cwd())
  return {
    commit,
    'mrw-assets/ui-kit.css': sha(join(assets, 'ui-kit.css')),
    'mrw-assets/forms-and-reports.css': sha(join(assets, 'forms-and-reports.css')),
    'mrw-assets/app-layout.css': sha(join(assets, 'app-layout.css')),
    'mrw-assets/messages.css': sha(join(assets, 'messages.css')),
    'mrw-ui/src/header.rs': sha(join(ui, 'src', 'header.rs')),
    'mrw-ui/src/charts.rs': sha(join(ui, 'src', 'charts.rs')),
    'mrw-ui/src/board.rs': sha(join(ui, 'src', 'board.rs')),
    'crates/frontend/src/pages.rs': sha('crates/frontend/src/pages.rs'),
    'crates/frontend/src/export.rs': sha('crates/frontend/src/export.rs'),
    'crates/frontend/src/overview.rs': sha('crates/frontend/src/overview.rs'),
    'crates/server/src/export.rs': sha('crates/server/src/export.rs'),
    'crates/server/src/export/jobs.rs': sha('crates/server/src/export/jobs.rs'),
    ...Object.fromEntries(LANGUAGES.map((language) => [`crates/i18n/${language}.json`, sha(`crates/i18n/${language}.json`)])),
    images
  }
}
let SOURCE: Record<string, unknown> = {}

let frames = 0

/**
 * Writes the image of the page as it stands, and its line in the record. `settle` waits until every
 * animation ended; a frame of a sequence takes the page as the event left it.
 */
async function frame (page: Page, shot: Shot, state: string, fullPage: boolean, path = `${catalogueDirectory}/${shot.format.name}/${shot.browser}-${shot.theme}-${shot.language}-${shot.level}-${state}.png`, settle = true): Promise<void> {
  if (settle) await animationsDone(page)
  mkdirSync(path.slice(0, path.lastIndexOf('/')), { recursive: true })
  await page.screenshot({ path, fullPage })
  const { format } = shot
  // the size of the window the image was taken at; a resized frame differs from its format
  const size = page.viewportSize() ?? { width: format.width, height: format.height }
  appendFileSync(recordFile, JSON.stringify({
    source: SOURCE,
    address: page.url(),
    format: format.name,
    width: size.width,
    height: size.height,
    deviceScaleFactor: format.deviceScaleFactor,
    isMobile: format.isMobile,
    hasTouch: format.hasTouch,
    browser: shot.browser,
    language: shot.language,
    theme: shot.theme,
    level: shot.level,
    state,
    image: path
  }) + '\n')
  frames++
}

/** A frame of a sequence: the page as the event left it, without waiting for an animation to end. */
const step = (page: Page, shot: Shot, state: string): Promise<void> =>
  frame(page, shot, state, false, `${catalogueDirectory}/${shot.format.name}/${shot.browser}-${shot.theme}-${shot.language}-${shot.level}-${state}.png`, false)

/** Scrolls every inner scroll area of the page that overflows to its end, or back to its start. */
const scrollInner = (page: Page, toEnd: boolean): Promise<void> => page.evaluate((end) => {
  for (const element of Array.from(document.querySelectorAll<HTMLElement>('body *'))) {
    const style = getComputedStyle(element)
    if (!/(auto|scroll)/.test(`${style.overflowX} ${style.overflowY}`)) continue
    if (element.scrollHeight <= element.clientHeight + 1 && element.scrollWidth <= element.clientWidth + 1) continue
    element.scrollTop = end ? element.scrollHeight : 0
    element.scrollLeft = end ? element.scrollWidth : 0
  }
}, toEnd)

/**
 * The frame of a page, a menu, a popover or a panel, and a second one, `<state>-end`, with every
 * inner scroll area that overflows scrolled to its end; the areas are scrolled back after it. Where
 * nothing overflows, the second frame shows the same as the first.
 */
async function withEnd (page: Page, shot: Shot, state: string, fullPage: boolean, path?: string): Promise<void> {
  await frame(page, shot, state, fullPage, path)
  await scrollInner(page, true)
  await frame(page, shot, `${state}-end`, fullPage, path?.replace(/\.png$/, '-end.png'))
  await scrollInner(page, false)
}

/** temperatures.png, heating-curve.png and compressor.png from the Overview, with the range chosen before restored afterwards. */
async function readmeOverview (page: Page): Promise<void> {
  await page.locator('.slot[data-card="chart:circuit:1/1"]').screenshot({ path: `${readmeDirectory}/temperatures.png` })
  await page.locator('.slot[data-card="chart:curve:1/1"]').screenshot({ path: `${readmeDirectory}/heating-curve.png` })
  const chosen = ((await page.locator('fieldset.range button[aria-pressed="true"]').first().textContent()) ?? '').trim()
  expect(chosen, 'a range is chosen on the Overview').not.toBe('')
  await page.getByRole('button', { name: '7 Tage' }).click()
  await expect(page.locator('.source').filter({ hasText: 'Mittelwerte' })).toBeVisible()
  // the seeded history gives daily bars with a filled area
  await expect(page.locator('[data-card^="chart:hours:"] path.fill').nth(1)).toBeAttached()
  await captureCompressorCharts(page, (targets: Locator[]) => clip(page, targets, `${readmeDirectory}/compressor.png`))
  if (chosen !== '7 Tage') await page.locator('fieldset.range').getByRole('button', { name: chosen, exact: true }).click()
  await expect(page.locator('fieldset.range button[aria-pressed="true"]').first()).toHaveText(chosen)
}

/** Writes the area that holds all of the elements into one image. */
async function clip (page: Page, targets: Locator[], path: string): Promise<void> {
  await targets[0].scrollIntoViewIfNeeded()
  await animationsDone(page)
  const boxes = await Promise.all(targets.map((target) => target.boundingBox()))
  const [left, top, right, bottom] = [
    Math.min(...boxes.map((b) => (b as { x: number }).x)),
    Math.min(...boxes.map((b) => (b as { y: number }).y)),
    Math.max(...boxes.map((b) => (b as { x: number, width: number }).x + (b as { width: number }).width)),
    Math.max(...boxes.map((b) => (b as { y: number, height: number }).y + (b as { height: number }).height))
  ]
  const scroll = await page.evaluate(() => ({ x: scrollX, y: scrollY }))
  await page.screenshot({ path, fullPage: true, clip: { x: left + scroll.x, y: top + scroll.y, width: right - left, height: bottom - top } })
}

/** write.png: the row of datapoint 3106 and the confirmation popover at its button, in one clip. */
async function readmeWrite (page: Page): Promise<void> {
  const row = page.locator('tr[data-datapoint="3106"]')
  const popover = page.locator('.popover:not([hidden])')
  await expect(popover).toHaveCount(1)
  await clip(page, [row, popover], `${readmeDirectory}/write.png`)
}

/** The overview with every card answered, the state timeline and the heating curve drawn. */
async function overviewReady (page: Page): Promise<void> {
  await cardsReady(page)
  await expect(page.locator('figure[data-chart="timeline"]').locator('.timeline-rows .bar').first()).toBeAttached()
  await expect(page.locator('[data-card="chart:curve:1/1"] figure.chart circle.dot').first()).toBeVisible()
}

/** The state timeline holds the bars of the last minutes; a screenshot waits for a few of them. */
async function systemReady (page: Page): Promise<void> {
  await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
  await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
  await expect(page.locator('section.recorder [data-recorder="active"]')).toBeVisible()
}

const changesReady = async (page: Page): Promise<void> => {
  await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
  await expect(page.locator('table.changes, [data-changes="empty"], [data-changes="inactive"]').first()).toBeVisible()
  await expect(page.locator('.message[role="status"]')).toHaveCount(0)
}

const unitReady = async (page: Page): Promise<void> => {
  await settled(page)
  await expect(page.locator('tr[data-datapoint="3106"] a[data-action="history"]')).toBeVisible()
}

/** F21: circuit 50 carries a correction for heating (5203) and circuit 60 one for cooling (5204); each control shows its own value. */
async function temperatureReady (page: Page): Promise<void> {
  await expect(page.getByRole('heading', { level: 1, name: 'Raumtemperatur' })).toBeVisible()
  await expect(page.locator('section.adjustment [data-state="loading"]')).toHaveCount(0)
  await expect(page.locator('section.shift-page .loading')).toHaveCount(0)
  await expect(page.locator('section.adjustment[data-unit="1/1"][data-datapoint="5203"] .stepper-value')).toHaveText(/^\+1[.,]5/)
  await expect(page.locator('section.adjustment[data-unit="1/2"][data-datapoint="5204"] .stepper-value')).toHaveText(/^[−-]1([.,]0)?/)
  await expect(page.locator('section.adjustment-panel[data-unit="1/1"] h2')).toHaveText('50 FBH Haus')
  await expect(page.locator('section.adjustment-panel[data-unit="1/2"] h2')).toHaveText('60 Radiatoren')
}

/** The settings page in any language: the operating groups stand, and no message of loading. */
async function settingsLoaded (page: Page): Promise<void> {
  await expect(page.locator('.operating[data-operating]')).toBeAttached()
  await expect(page.locator('section.operating-page .message[role="status"]')).toHaveCount(0)
}

async function settingsReady (page: Page): Promise<void> {
  await expect(page.getByRole('heading', { level: 1, name: 'Einstellungen' })).toBeVisible()
  await settingsLoaded(page)
}

/** The settings page with the recorder login taken over from the first sign-in and its control to delete it. */
async function recorderLoginReady (page: Page): Promise<void> {
  await settingsReady(page)
  await expect(page.locator('[data-recorder-login="recording"]')).toContainText(`Die Aufzeichnung verwendet den Benutzer ${username()}.`)
  await expect(page.getByRole('button', { name: 'Gespeicherte Zugangsdaten löschen' })).toBeVisible()
}

/** The energy page in any language once its results stand: the total, both charts, no message of loading. */
async function energyLoaded (page: Page): Promise<void> {
  const cost = page.locator('table.energy-costs tr[data-consumer="total"] [data-field="chf"]')
  await expect.poll(async () => Number(await cost.getAttribute('data-value'))).toBeGreaterThan(0)
  await expect(page.locator('section.report-page figure[data-chart]')).toHaveCount(2)
  await expect(page.locator('section.report-page figure[data-empty="true"]')).toHaveCount(0)
  await expect(page.locator('section.report-page .message[role="status"]')).toHaveCount(0)
}

/** F23: the recorder has readings for the heat pump and the page shows the energy consumed. */
async function energyReady (page: Page): Promise<void> {
  await expect(page.getByRole('heading', { level: 1, name: 'Energiekosten' })).toBeVisible()
  await expect(page.locator('.report-page .period-control').getByRole('button', { name: '30 Tage', exact: true })).toHaveAttribute('aria-pressed', 'true')
  const energy = page.locator('table.energy-costs tr[data-consumer="total"] [data-field="kwh"]')
  // the recorder of the variant samples every 3 s; only time brings the next sample
  await expect(async () => {
    await page.reload()
    expect(Number(await energy.getAttribute('data-value', { timeout: 5000 }))).toBeGreaterThan(0)
  }).toPass({ timeout: 90_000 })
  await energyLoaded(page)
}

async function energySettingsReady (page: Page): Promise<void> {
  await expect(page.getByRole('heading', { level: 2, name: 'Energiekosten' })).toBeFocused()
  const period = page.locator('fieldset.schedule-panel[data-period="2026-01-01"]')
  await expect(period).toBeVisible()
  await expect(period.locator('[data-field="period/2026-01-01/component/1/name"] input')).toHaveValue('Energie')
}

/** The switch of the heating element, changed and saved: the confirmation stands at the button. */
async function openPopover (page: Page): Promise<void> {
  const row = page.locator('tr[data-datapoint="3106"]')
  await openEditor(row)
  // the switch is set to the opposite of the value the device holds, so the confirmation names two different values
  const toggle = row.getByRole('switch')
  await toggle.setChecked(!(await toggle.isChecked()))
  await row.getByRole('button', { name: 'Speichern' }).click()
  const dialog = row.getByRole('alertdialog')
  await expect(dialog).toContainText('setzen?')
  const [, old, next] = /von (.+?) auf (.+?) setzen\?/.exec((await dialog.textContent()) ?? '') ?? []
  expect([old, next], 'the confirmation names the old and the new value').not.toContain(undefined)
  expect(old, 'the confirmation asks for a change').not.toBe(next)
}

/** The (i) button of the first datapoint, when the page has one: its help popover stands open. */
async function openHelp (page: Page): Promise<boolean> {
  const button = page.locator('tr[data-datapoint] button.help').first()
  if (await button.count() === 0) throw new Error('the help button on /unit/1/1 is missing, no help screenshot')
  await button.click()
  await expect(page.locator('.popover:not([hidden])')).toHaveCount(1)
  return true
}

const views: View[] = [
  { name: 'help-popover', path: '/unit/1/1', ready: async (page) => { await settled(page) }, prepare: openHelp },
  { name: 'unit-1-1', path: '/unit/1/1', ready: async (page) => { await settled(page) } },
  { name: 'unit-2-1', path: '/unit/2/1', ready: unitReady },
  { name: 'overview', path: '/', ready: overviewReady, readme: readmeOverview },
  // 3106 is a specialist setting: the level «Profi» changes it, and the level «Standard» names that level in its row
  { name: 'unit-2-1-popover', path: '/unit/2/1', ready: unitReady, prepare: openPopover, readme: readmeWrite, level: 'expert' },
  { name: 'changes', path: '/changes', ready: changesReady },
  { name: 'changes-filtered', path: '/changes?unit=1/1&datapoint=5202', ready: changesReady },
  { name: 'system', path: '/system', ready: systemReady },
  { name: 'controller', path: '/controller', ready: async (page) => { await settled(page) } },
  { name: 'settings', path: '/settings', ready: settingsReady },
  {
    name: 'errors',
    path: '/errors',
    ready: async (page) => {
      await expect(page.getByRole('heading', { level: 1, name: 'Fehler' })).toBeVisible()
      await expect(page.locator('table.problems tr[data-datapoint="1106"]')).toBeVisible()
    }
  }
]

/** One flat tariff of 30 Rp./kWh from 2026 on with a fee, and the default assignment (as in energy.spec.ts). */
const tariff = {
  periods: [{
    valid_from: '2026-01-01',
    name: 'Test',
    time_of_use: true,
    components: [{ name: 'Energie', price: 30, price_low: 30 }],
    high_windows: [{ days: [1, 2, 3, 4, 5], from: '07:00', to: '20:00' }],
    low_dates: [],
    fees: [{ name: 'Grundpreis', amount: 10, interval: 'month' }],
    vat_included: true,
    vat_percent: 8.1
  }],
  fee_allocation: { mode: 'energy' },
  assignment: { pool_circuit: null, hot_water_rise: 3, heater_buffer_kw: null, heater_hot_water_kw: null }
}

/** Views on the variant with the secret login: they need the tariff and the state set by `prepareData`. */
// CAPTURE_SKIP names views a capture leaves out, for a tree that does not have their page yet (`screenshots:review:partial`);
// the review of the final block sets nothing and so captures every view
const skipped = (process.env.CAPTURE_SKIP ?? '').split(',').map((name) => name.trim()).filter(Boolean)
const dataViews: View[] = [
  { name: 'temperature', path: '/temperature', ready: temperatureReady },
  { name: 'energy', path: '/energy', ready: energyReady, readme: (page) => withExpandedApp(page, () => page.screenshot({ path: `${readmeDirectory}/energy.png`, fullPage: true })) },
  { name: 'energy-settings', path: '/settings#energy', ready: energySettingsReady, readme: (page) => withExpandedApp(page, () => page.locator('#energy').screenshot({ path: `${readmeDirectory}/energy-settings.png` })) }
].filter((view) => !skipped.includes(view.name))

/** The views of the variant without a recorder variable: the first sign-in made the login stored. */
const recordingViews: View[] = [
  { name: 'settings-recorder-login', path: '/settings', ready: recorderLoginReady, variant: 'recording' }
]

/** The pages the other languages are captured on: «Energiekosten» and «Einstellungen», each ready in any language. */
const languageViews: View[] = [
  { name: 'energy', path: '/energy', ready: energyLoaded },
  { name: 'settings', path: '/settings', ready: settingsLoaded }
].filter((view) => !skipped.includes(view.name))

const animationsDone = (page: Page): Promise<unknown> => page.waitForFunction(() => document.getAnimations().length === 0)

/** The options of a browser context for a format; Firefox emulates no mobile device. */
const contextOptions = (format: Format, browserName: string, scheme: Scheme): Parameters<Browser['newContext']>[0] => ({
  viewport: { width: format.width, height: format.height },
  deviceScaleFactor: format.deviceScaleFactor,
  hasTouch: format.hasTouch,
  ...(browserName === 'chromium' ? { isMobile: format.isMobile } : {}),
  locale: 'de-CH',
  colorScheme: scheme
})

const legacy = (format: Format): boolean => LEGACY.includes(format)

async function capture (page: Page, shot: Shot, view: View, as = view.name): Promise<void> {
  await page.goto(`${base(view.variant ?? variant)}${view.path}`)
  if (view.level) {
    await settled(page)
    await chooseLevel(page, view.level)
  }
  await view.ready(page)
  // the closed menu is display:none, which takes the navigation itself out of the accessibility tree too
  await expect(page.locator('header.top nav a[href$="/unit/1/1"]')).toBeAttached()
  await page.evaluate(() => document.fonts.ready)
  if (await view.prepare?.(page) === false) return
  const level = view.level ?? 'standard'
  if (legacy(shot.format)) {
    const { browser, theme, format } = shot
    await withEnd(page, { ...shot, level }, as, true, `${out}/check/${browser}-${theme}-${as}-${format.width}.png`)
    if (browser === 'chromium' && theme === 'light') await page.screenshot({ path: `${out}/${as}-${format.width}.png`, fullPage: true })
    if (view.readme && browser === 'chromium' && theme === 'light' && format.width === 1280) await view.readme(page)
  } else {
    await withEnd(page, { ...shot, level }, `page-${as}`, true)
  }
  if (view.prepare) await page.keyboard.press('Escape')
  if (view.level) await chooseLevel(page, 'standard')
}

/** A context of its own for a format, theme and browser, with one login on `on`, closed after `visit`. */
async function inContext (browser: Browser, browserName: string, format: Format, scheme: Scheme, visit: (page: Page, shot: Shot) => Promise<void>, on: Variant = variant, before?: (context: BrowserContext) => Promise<void>): Promise<void> {
  const context = await browser.newContext(contextOptions(format, browserName, scheme))
  try {
    await before?.(context)
    const page = await context.newPage()
    await loggedIn(page, on)
    await visit(page, { browser: browserName, theme: scheme, format, language: 'de', level: 'standard' })
  } finally {
    await context.close()
  }
}

/** Every page view: in Chromium at the formats of the review and of the catalogue, in Firefox at those of the review, in both themes. */
async function eachContext (visit: (page: Page, shot: Shot) => Promise<void>, on: Variant = variant): Promise<void> {
  for (const [browserName, type] of [['chromium', chromium], ['firefox', firefox]] as const) {
    const browser: Browser = await type.launch()
    try {
      for (const scheme of schemes) {
        for (const format of browserName === 'chromium' ? [...LEGACY, ...FORMATS] : LEGACY) {
          await inContext(browser, browserName, format, scheme, visit, on)
        }
      }
    } finally {
      await browser.close()
    }
  }
}

/** Every format of the catalogue and the breakpoints in both themes, in Chromium. */
async function eachFormat (visit: (page: Page, shot: Shot) => Promise<void>, formats: Format[] = FORMATS, browserName: 'chromium' | 'firefox' = 'chromium', before?: (context: BrowserContext) => Promise<void>, on: Variant = variant): Promise<void> {
  const browser: Browser = await (browserName === 'chromium' ? chromium : firefox).launch()
  try {
    for (const scheme of schemes) {
      for (const format of formats) await inContext(browser, browserName, format, scheme, visit, on, before)
    }
  } finally {
    await browser.close()
  }
}

/** Writes through the interface and changes on the panel of the device, so the change log holds both kinds and two pages. */
async function populate (): Promise<void> {
  const browser = await chromium.launch()
  try {
    const context = await browser.newContext({ locale: 'de-CH' })
    const page = await context.newPage()
    await loggedIn(page, variant)
    const token = await csrf(page, base(variant))
    const write = async (unit: string, id: number, value: unknown): Promise<void> => {
      const answer = await page.request.post(`${base(variant)}/api/units/${unit}/datapoints/${id}`, { headers: { 'x-csrf-token': token }, data: { value } })
      expect(answer.status(), `write ${unit} ${id}`).toBe(200)
    }
    // 52 writes of three settings, each value different from the one before it for the same setting
    for (let i = 0; i < 52; i++) {
      const step = Math.floor(i / 3)
      const [id, value] = [[5201, 20 + (step % 5) * 0.5], [5202, 22 + (step % 4) * 0.5], [5203, -2 + (step % 5) * 0.5]][i % 3]
      await write('1/1', id, value)
    }
    await write('1/1', 5004, 1)
    await write('2/1', 3106, true)
    // three changes on the panel of the device; the settings round of the recorder reads each of them
    const outside = async (): Promise<number> => {
      const answer = await (await page.request.get(`${base(variant)}/api/changes?page=0`)).json()
      return answer.entries.filter((e: { origin: string }) => e.origin === 'outside').length
    }
    let seen = await outside()
    for (const [unit, id, value] of [['1/1', 5202, 23.5], ['1/1', 5203, -0.5], ['1/1', 5201, 19]] as const) {
      await fake('panel', 'POST', { unit, id, value })
      await expect.poll(outside, { timeout: 60_000, intervals: [1000] }).toBeGreaterThan(seen)
      seen = await outside()
    }
    await context.close()
  } finally {
    await browser.close()
  }
}

/**
 * The state the views of `dataViews` need, set after the change log views are captured so their
 * pages stay as before: the tariff, circuit 50 heating, and a correction of the room temperature
 * for heating on circuit 50 (datapoint 5203, +1.5 K) and for cooling on circuit 60 (datapoint 5204, −1 K).
 */
async function prepareData (): Promise<void> {
  const browser = await chromium.launch()
  try {
    const context = await browser.newContext({ locale: 'de-CH' })
    const page = await context.newPage()
    await loggedIn(page, variant)
    // the energy state is only set where an energy view is captured; a tree without the energy page has no such route
    if (dataViews.some((view) => view.name.startsWith('energy'))) {
      const stored = await page.request.post(`${base(variant)}/api/energy/settings`, { headers: { 'x-csrf-token': await csrf(page, base(variant)) }, data: tariff })
      expect(stored.status(), 'the tariff is stored').toBe(200)
      await fake('values', 'POST', { unit: '1/1', id: 5003, value: 1 })
    }
    if (dataViews.some((view) => view.name === 'temperature')) {
      await fake('panel', 'POST', { unit: '1/1', id: 5203, value: 1.5 })
      await fake('panel', 'POST', { unit: '1/2', id: 5204, value: -1 })
    }
    await context.close()
  } finally {
    await browser.close()
  }
}

/**
 * French, Italian and English: the help popover with the longest help text of a circuit and the page
 * «Fehler», in Chromium and the light theme at both widths of the review. The login is German, the language is then chosen as a user does.
 */
async function languageFrames (): Promise<void> {
  const browser = await chromium.launch()
  try {
    for (const code of ['fr', 'it', 'en'] as const) {
      const dictionary: Record<string, string> = JSON.parse(readFileSync(`crates/i18n/${code}.json`, 'utf8'))
      const [longest] = Object.keys(dictionary).filter((k) => /^help\.circuit\.\d+$/.test(k)).sort((a, b) => dictionary[b].length - dictionary[a].length)
      const id = longest.split('.').at(-1)
      for (const format of LEGACY) {
        const { width } = format
        const context = await browser.newContext(contextOptions(format, 'chromium', 'light'))
        try {
          const page = await context.newPage()
          await loggedIn(page, variant)
          await chooseLanguage(page, code)
          const shot: Shot = { browser: 'chromium', theme: 'light', format, language: code, level: 'standard' }
          await page.goto(`${base(variant)}/unit/1/1`)
          await settled(page)
          await page.evaluate(() => document.fonts.ready)
          await page.locator(`tr[data-datapoint="${id}"] button.help`).click()
          await expect(helpBlocks(page.locator('.popover:not([hidden])'))).toHaveText(helpParts(dictionary[longest]))
          const box = await page.locator('.popover:not([hidden])').boundingBox()
          const size = page.viewportSize()
          expect(box && size && box.x >= 0 && box.y >= 0 && box.x + box.width <= size.width && box.y + box.height <= size.height, `the ${code} help text lies inside the window at ${width} px`).toBe(true)
          await withEnd(page, shot, 'help-popover', true, `${out}/${code}-help-popover-${width}.png`)
          await page.keyboard.press('Escape')
          await page.goto(`${base(variant)}/errors`)
          await expect(page.locator('table.problems tr[data-datapoint="1106"]')).toBeVisible()
          await withEnd(page, shot, 'errors', true, `${out}/${code}-errors-${width}.png`)
        } finally {
          await context.close()
        }
      }
    }
  } finally {
    await browser.close()
  }
}

/** Waits two frames, so the header has measured itself for the window it has now. */
const painted = (page: Page): Promise<unknown> => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))

/**
 * The header at rest, with the visible navigation disclosure open when it has one, with the status
 * panel and with the account menu, each as the window shows it.
 */
async function headerFrames (page: Page, shot: Shot): Promise<void> {
  const header = page.locator('header.top')
  await page.locator('main').evaluate(main => main.scrollTo(0, 0))
  await painted(page)
  await frame(page, shot, HEADER_STATES[0], false)
  if ((await header.getAttribute('data-layout')) === 'wide') {
    const toggle = header.locator('.group-toggle')
    if (await toggle.isVisible()) {
      await toggle.click()
      await expect(header.locator('li.group')).toHaveAttribute('data-open', 'true')
    }
  } else {
    await header.locator('.menu-button').click()
    await expect(header.locator('nav.tabs')).toHaveAttribute('data-open', 'true')
  }
  await withEnd(page, shot, HEADER_STATES[1], false)
  await page.keyboard.press('Escape')
  await header.locator('button.status').click()
  await expect(page.locator('.popover:not([hidden]) .status-panel')).toBeVisible()
  await withEnd(page, shot, HEADER_STATES[2], false)
  await page.keyboard.press('Escape')
  await header.locator('.account-button').click()
  await expect(page.locator('.popover:not([hidden]) .account-panel')).toBeVisible()
  await withEnd(page, shot, HEADER_STATES[3], false)
  await page.keyboard.press('Escape')
  await expect(header.locator('.account-button')).toHaveAttribute('aria-expanded', 'false')
}

/** The layout of the header at a width, by its index in `LAYOUTS`. */
async function layoutAt (page: Page, width: number): Promise<number> {
  await page.setViewportSize({ width, height: 900 })
  await painted(page)
  return LAYOUTS.indexOf((await page.locator('header.top').getAttribute('data-layout')) ?? '')
}

/**
 * The widths around each switch of the header: for the switch after «wide» and the one after
 * «compact», the smallest width that still takes that layout or a wider one, and the width 1 px
 * narrower. Four widths for every language and level.
 */
async function switchWidths (page: Page): Promise<number[]> {
  const widths: number[] = []
  for (const k of [0, 1]) {
    let [low, high] = [300, 3840]
    expect(await layoutAt(page, high), `at ${high} px the header is ${LAYOUTS[k]} or wider`).toBeLessThanOrEqual(k)
    if (await layoutAt(page, low) <= k) {
      widths.push(low - 1, low)
      continue
    }
    while (high - low > 1) {
      const middle = Math.floor((low + high) / 2)
      if (await layoutAt(page, middle) <= k) high = middle
      else low = middle
    }
    widths.push(high - 1, high)
  }
  return widths
}

/**
 * The header in every language and at every level at every format, both themes; at «Einsteiger»
 * and «Profi» in German also the whole overview.
 */
async function headerCatalogue (): Promise<void> {
  await eachFormat(async (page, shot) => {
    await cardsReady(page)
    for (const language of LANGUAGES) {
      await chooseLanguage(page, language)
      for (const level of LEVELS) {
        await chooseLevel(page, level)
        await headerFrames(page, { ...shot, language, level })
        if (language === 'de' && level !== 'standard') {
          await page.goto(`${base(variant)}/`)
          await page.locator('section.board .slot').first().waitFor({ timeout: 60_000 })
          await expect(page.locator('.slot .card[data-state="loading"]')).toHaveCount(0, { timeout: 60_000 })
          await withEnd(page, { ...shot, language, level }, 'page-overview', true)
        }
      }
    }
    await chooseLanguage(page, 'de')
  })
}

/** The header at the widths around its switches, per language and level, both themes, in one desktop context each. */
async function headerSwitches (): Promise<void> {
  const browser = await chromium.launch()
  try {
    for (const scheme of schemes) {
      await inContext(browser, 'chromium', desktop('switch', 1280, 900), scheme, async (page, shot) => {
        await cardsReady(page)
        for (const language of LANGUAGES) {
          await chooseLanguage(page, language)
          for (const level of LEVELS) {
            await page.setViewportSize({ width: 1280, height: 900 })
            await chooseLevel(page, level)
            const widths = await switchWidths(page)
            for (const [index, width] of widths.entries()) {
              const format = desktop(`switch-${language}-${level}-${index < 2 ? 'wide' : 'compact'}-${index % 2 === 0 ? 'below' : 'at'}-${width}`, width, 900)
              await page.setViewportSize({ width, height: 900 })
              await painted(page)
              await headerFrames(page, { ...shot, format, language, level })
            }
          }
        }
        await page.setViewportSize({ width: 1280, height: 900 })
        await chooseLanguage(page, 'de')
      })
    }
  } finally {
    await browser.close()
  }
}

/** Hover on a page, pressed on a button and the keyboard focus, at a desktop and a phone, both themes. */
async function interactionFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    const header = page.locator('header.top')
    await cardsReady(page)
    await painted(page)
    if ((await header.getAttribute('data-layout')) === 'wide') await header.locator('nav.tabs').getByRole('link').last().hover()
    else await header.locator('.menu-button').hover()
    await frame(page, shot, 'header-hover', false)
    await header.locator('.account-button').hover()
    await page.mouse.down()
    await frame(page, shot, 'header-pressed', false)
    await page.mouse.up()
    await page.keyboard.press('Escape')
    await page.locator('main h1').first().click()
    await header.locator('a.brand').focus()
    await page.keyboard.press('Tab')
    await frame(page, shot, 'header-focus', false)
  }, INTERACTION)
}

/**
 * A user name of 40 characters: the real sign-in, then a reload, so the page reads its session from
 * `GET /api/session`, whose answer names the long user; the header and the account menu show it.
 */
async function longNameFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    // the sign-in hands its own session to the page; only a page loaded after it asks GET /api/session
    await page.reload()
    await cardsReady(page)
    await expect(page.locator('header.top .account-button')).toHaveText(LONG_NAME)
    await frame(page, shot, 'long-name-header', false)
    await page.locator('header.top .account-button').click()
    await expect(page.locator('.popover:not([hidden]) .account-panel .account-name')).toHaveText(LONG_NAME)
    await withEnd(page, shot, 'long-name-account-menu', false)
    await page.keyboard.press('Escape')
  }, FORMATS, 'chromium', async (context) => {
    await context.route('**/api/session', async (route) => {
      if (route.request().method() !== 'GET') return route.continue()
      const response = await route.fetch()
      const body = await response.json()
      await route.fulfill({ response, json: { ...body, username: LONG_NAME } })
    })
  })
}

/** «Energiekosten» and «Einstellungen» in French, Italian and English, every format, both themes. */
async function languagePages (): Promise<void> {
  await eachFormat(async (page, shot) => {
    for (const language of LANGUAGES.filter((code) => code !== 'de')) {
      await chooseLanguage(page, language)
      for (const view of languageViews) {
        await page.goto(`${base(variant)}${view.path}`)
        await view.ready(page)
        await withEnd(page, { ...shot, language }, `page-${view.name}`, true)
      }
    }
    await chooseLanguage(page, 'de')
  })
}

/** A state of a page: what it does before its image, and whether the image holds the whole page. */
type PageState = { name: string, run: (page: Page, shot: Shot) => Promise<void> }

const unit = (page: Page): Promise<unknown> => page.goto(`${base(variant)}/unit/1/1`).then(async () => { await settled(page) })
const toSettings = async (page: Page, all = false): Promise<void> => {
  await page.goto(`${base(variant)}/settings${all ? '?all' : ''}`)
  await settingsReady(page)
}
const interval = (page: Page): Locator => settingField(page, 'RECORDER_INTERVAL').locator('input')
const settingsState = (page: Page): Locator => page.locator('form.settings-form .form-state')
const settingsEndpoint = '**/api/settings'

async function expectUnsavedSettings (page: Page): Promise<void> {
  const state = settingsState(page)
  await expect(state).toHaveAttribute('data-state', 'unsaved')
  await expect(state).toHaveText('Ungespeicherte Änderungen')
  await expect(state).toBeVisible()
}

async function holdSettingsSave (page: Page, capture: () => Promise<void>): Promise<void> {
  let release!: () => void
  const held = new Promise<void>((resolve) => { release = resolve })
  const hold = async (route: Route): Promise<void> => {
    if (route.request().method() !== 'POST') return route.continue()
    await held
    await route.abort()
  }
  await page.route(settingsEndpoint, hold)
  try {
    await capture()
  } finally {
    release()
    try {
      await page.reload()
    } finally {
      await page.unroute(settingsEndpoint, hold)
    }
  }
}

const exportPanel = (page: Page): Locator => page.locator('section.export')
const exportChoice = (page: Page, area: string): Locator => exportPanel(page).locator(`[data-export-choice="${area}"]`)
const toExport = async (page: Page): Promise<void> => {
  await page.goto(`${base(variant)}/system`)
  await systemReady(page)
  await expect(exportChoice(page, 'current')).toBeVisible()
}

/** The states of the pages beyond the views of the review. */
const PAGE_STATES: PageState[] = [
  {
    name: 'export-current-config',
    run: async (page, shot) => {
      await toExport(page)
      await exportChoice(page, 'current').check()
      await exportChoice(page, 'config').check()
      await withEnd(page, shot, 'export-current-config', true)
    }
  },
  {
    name: 'export-series-csv',
    run: async (page, shot) => {
      await toExport(page)
      await exportChoice(page, 'series').check()
      await exportChoice(page, 'csv').check()
      await withEnd(page, shot, 'export-series-csv', true)
    }
  },
  {
    name: 'export-preparing',
    run: async (page, shot) => {
      await toExport(page)
      await exportChoice(page, 'current').check()
      // Hold the displayed counter still while the scanner captures this state.
      const job = { id: 'review', state: 'running', phase: 'device', completed: 16, total: 41, bytes: 0, file: null, error: null, refused: [], areas: ['current'], csv: false }
      await page.route('**/api/export/jobs', (route) => route.fulfill({
        status: route.request().method() === 'POST' ? 202 : 200, json: job
      }))
      try {
        await exportPanel(page).locator('[data-export="download"]').click()
        await expect(exportPanel(page).locator('[data-export="preparing"]')).toBeVisible()
        await expect(exportChoice(page, 'current')).toBeDisabled()
        await withEnd(page, shot, 'export-preparing', true)
      } finally {
        await page.unroute('**/api/export/jobs')
      }
    }
  },
  {
    name: 'export-refused',
    run: async (page, shot) => {
      await toExport(page)
      await exportChoice(page, 'current').check()
      await page.route('**/api/export/jobs', (route) => route.request().method() === 'POST'
        ? route.fulfill({ status: 503, json: { code: 'export_database', message: 'Database unavailable', params: { detail: 'Connection refused' } } })
        : route.continue())
      try {
        await exportPanel(page).locator('[data-export="download"]').click()
        await expect(exportPanel(page).locator('[data-export="failed"]')).toBeVisible()
        await withEnd(page, shot, 'export-refused', true)
      } finally {
        await page.unroute('**/api/export/jobs')
      }
    }
  },
  {
    name: 'export-browser-error',
    run: async (page, shot) => {
      await toExport(page)
      await exportChoice(page, 'config').check()
      await page.evaluate(() => {
        HTMLAnchorElement.prototype.click = () => { throw new Error('Der Browser hat den Download abgebrochen.') }
      })
      await exportPanel(page).locator('[data-export="download"]').click()
      await expect(exportPanel(page).locator('[data-export="failed"]')).toContainText('Der Browser hat den Download abgebrochen.')
      await withEnd(page, shot, 'export-browser-error', true)
    }
  },
  {
    name: 'login-empty',
    run: async (page, shot) => {
      await logout(page)
      await expect(page.getByLabel('Benutzername')).toBeVisible()
      await withEnd(page, shot, 'login-empty', true)
    }
  },
  {
    name: 'login-refused',
    run: async (page, shot) => {
      await login(page, variant, 'kein-passwort')
      await expect(page.locator('main.login .message')).toBeVisible()
      await withEnd(page, shot, 'login-refused', true)
      await loggedIn(page, variant)
    }
  },
  {
    name: 'overview-customize',
    run: async (page, shot) => {
      await page.goto(`${base(variant)}/`)
      await cardsReady(page)
      const card = page.locator('.slot[data-card="outdoor"]')
      await card.locator('.card-heading [data-chart-menu]').click()
      await expect(card.locator('.chart-config [data-board-action="configure"]')).toBeVisible()
      await expect(card.locator('.card-heading [data-chart-grip]')).toBeVisible()
      await withEnd(page, shot, 'overview-customize', true)
      await page.keyboard.press('Escape')
    }
  },
  {
    name: 'overview-save-failed',
    run: async (page, shot) => {
      await page.goto(`${base(variant)}/`)
      await cardsReady(page)
      await page.route('**/api/view', (route) => route.request().method() === 'POST' ? route.fulfill({ status: 500, json: { code: 'internal', message: 'Testfehler' } }) : route.continue())
      const note = page.locator('.view-note[role="alert"]')
      try {
        const card = page.locator('.slot[data-card="outdoor"]')
        await card.locator('.card-heading [data-chart-menu]').click()
        await card.locator('.chart-config [data-board-action="remove"]').click()
        await expect(note).toContainText('Deine Ansicht ist nicht gespeichert.')
        await withEnd(page, shot, 'overview-save-failed', true)
      } finally {
        await page.unroute('**/api/view')
      }
      await note.getByRole('button', { name: 'Erneut versuchen' }).click()
      await expect(note).toHaveCount(0)
      await resetView(page, variant)
    }
  },
  {
    name: 'unit-editor-open',
    run: async (page, shot) => {
      await unit(page)
      await openEditor(page.locator('tr[data-datapoint="5201"]'))
      await withEnd(page, shot, 'unit-editor-open', true)
    }
  },
  {
    name: 'unit-level-note',
    run: async (page, shot) => {
      await unit(page)
      await editButton(page.locator('tr[data-datapoint="5222"]')).click()
      await expect(page.locator('.popover:not([hidden])')).toContainText('Ab Stufe Profi änderbar.')
      await withEnd(page, shot, 'unit-level-note', true)
      await page.keyboard.press('Escape')
    }
  },
  {
    name: 'energy-year',
    run: async (page, shot) => {
      await page.goto(`${base(variant)}/energy`)
      await energyLoaded(page)
      const year = page.getByRole('button', { name: '1 Jahr', exact: true })
      await year.click()
      await expect(year).toHaveAttribute('aria-pressed', 'true')
      await expect(page.locator('figure[data-chart="energie-pro-monat"]')).toBeVisible()
      await energyLoaded(page)
      await withEnd(page, shot, 'energy-year', true)
    }
  },
  {
    name: 'energy-simulation',
    run: async (page, shot) => {
      await page.goto(`${base(variant)}/energy`)
      await energyLoaded(page)
      await expect(page.getByRole('heading', { name: 'Kostenanpassung', exact: true })).toBeVisible()
      const circuit = page.locator('fieldset.inline-form')
        .filter({ has: page.getByRole('spinbutton', { name: /^Heizgrenze\b/ }) }).first()
      const limit = circuit.getByRole('spinbutton', { name: /^Heizgrenze\b/ })
      const initial = await limit.inputValue()
      const changed = String(Number(initial) - 1)
      const [result] = await Promise.all([
        page.waitForResponse((response) => {
          const url = new URL(response.url())
          return url.pathname === '/api/energy/report' && url.searchParams.has('simulation')
        }),
        limit.fill(changed)
      ])
      expect(result.ok()).toBe(true)
      await energyLoaded(page)
      await expect(limit).toHaveValue(changed)
      await withEnd(page, shot, 'energy-simulation', true)
      await circuit.getByRole('button', { name: 'Reset', exact: true }).click()
      await expect(limit).toHaveValue(initial)
    }
  },
  {
    name: 'settings-all',
    run: async (page, shot) => {
      await toSettings(page, true)
      await withEnd(page, shot, 'settings-all', true)
    }
  },
  {
    name: 'settings-unsaved',
    run: async (page, shot) => {
      await toSettings(page)
      await holdSettingsSave(page, async () => {
        await interval(page).fill('7s')
        await expectUnsavedSettings(page)
        await withEnd(page, shot, 'settings-unsaved', true)
      })
    }
  },
  {
    name: 'settings-refused',
    run: async (page, shot) => {
      await toSettings(page)
      await interval(page).fill('abc')
      await expect(interval(page)).toHaveAttribute('aria-invalid', 'true')
      await withEnd(page, shot, 'settings-refused', true)
    }
  },
  {
    name: 'settings-saving',
    run: async (page, shot) => {
      await toSettings(page)
      await holdSettingsSave(page, async () => {
        await Promise.all([
          page.waitForRequest((request) => request.method() === 'POST' && new URL(request.url()).pathname === '/api/settings'),
          interval(page).fill('7s')
        ])
        await expectUnsavedSettings(page)
        await expect(interval(page)).toBeEnabled()
        await withEnd(page, shot, 'settings-saving', true)
      })
    }
  },
  {
    name: 'settings-saved',
    run: async (page, shot) => {
      await toSettings(page)
      const root = base(variant)
      const operating = `${root}/api/operating`
      const headers = { 'x-csrf-token': await csrf(page, root) }
      const name = 'RECORDER_INTERVAL'
      const readInterval = async () => {
        const result = await page.request.get(operating)
        expect(result.status(), 'the recorder interval can be read').toBe(200)
        const { fields } = await result.json() as { fields: Array<{ name: string, dialog: string | null, value: string, source: string }> }
        const field = fields.find((field) => field.name === name)
        if (!field) throw new Error(`${name} is missing from the operating settings`)
        return { dialog: field.dialog, value: field.value, source: field.source }
      }
      const original = await readInterval()
      const changed = original.value === '7s' ? '8s' : '7s'
      try {
        await interval(page).fill(changed)
        await waitForSettingsSave(page)
        await expect(settingsState(page)).toHaveText('Gespeichert.')
        await expect(settingsState(page)).toBeVisible()
        await withEnd(page, shot, 'settings-saved', true)
      } finally {
        try {
          await page.goto('about:blank')
        } finally {
          const reset = await page.request.post(operating, { headers, data: { name, value: original.dialog } })
          expect(reset.status(), 'the original recorder interval is restored').toBe(200)
          expect(await readInterval()).toEqual(original)
        }
      }
    }
  },
  {
    name: 'changes-datapoint',
    run: async (page, shot) => {
      await page.goto(`${base(variant)}/changes?unit=1/1&datapoint=5201`)
      await changesReady(page)
      const first = page.locator('table.changes tbody tr').first()
      await expect(first.locator('.id')).toHaveText('5201')
      await expect(first.locator('.change')).toContainText('→ 19.0 °C')
      await expect(first.locator('.actor')).toHaveText('<external>')
      await withEnd(page, shot, 'changes-datapoint', true)
    }
  },
  {
    name: 'first-visit',
    run: async (page, shot) => {
      await resetView(page, variant)
      await page.goto(`${base(variant)}/`)
      await cardsReady(page)
      await expect(page.locator('header.top .account-button')).toBeVisible()
      await expect(page.getByRole('button', { name: /Weniger zeigen|Mehr zeigen/ })).toHaveCount(0)
      await withEnd(page, shot, 'first-visit', true)
    }
  },
  {
    // «Fehler» without an entry: the fake refuses 1106 always, so the answer of the service is emptied on its way to the page
    name: 'errors-empty',
    run: async (page, shot) => {
      await page.route('**/api/problems', async (route) => {
        const response = await route.fetch()
        await route.fulfill({ response, json: { ...(await response.json()), problems: [] } })
      })
      await page.goto(`${base(variant)}/errors`)
      await expect(page.locator('[data-errors="empty"]')).toBeVisible()
      await withEnd(page, shot, 'errors-empty', true)
      await page.unroute('**/api/problems')
    }
  },
  {
    // Another session changes the fee after the editor loaded the previous version.
    name: 'energy-conflict',
    run: async (page, shot) => {
      const store = async (data: typeof tariff): Promise<void> => {
        const answer = await page.request.post(`${base(variant)}/api/energy/settings`, { headers: { 'x-csrf-token': await csrf(page, base(variant)) }, data })
        expect(answer.status(), 'the energy settings are stored').toBe(200)
      }
      await store(tariff)
      try {
        await page.goto(`${base(variant)}/settings?all#energy`)
        await energySettingsReady(page)
        await store({ ...tariff, periods: [{ ...tariff.periods[0], fees: [{ ...tariff.periods[0].fees[0], amount: 15 }] }] })
        await page.locator('fieldset.schedule-panel[data-period="2026-01-01"] [data-field="period/2026-01-01/fee/1/amount"] input').fill('12')
        await expect(page.locator('form.settings-form > [role="alert"]')).toContainText('inzwischen anderswo geändert')
        await expect(page.locator('#energy [data-energy="conflicts"] li')).toHaveCount(1)
        await withEnd(page, shot, 'energy-conflict', true)
      } finally {
        await store(tariff)
      }
    }
  }
].filter((state) => !skipped.some((name) => state.name.startsWith(`${name}-`)))

/** The line below the header: a store of the view that fails, and a stored view that cannot be read. */
async function saveNoteFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    await cardsReady(page)
    const note = page.locator('.view-note')
    await page.route('**/api/view', (route) => route.request().method() === 'POST' ? route.fulfill({ status: 500, json: { code: 'internal', message: 'Testfehler' } }) : route.continue())
    await page.locator('header.top .account-button').click()
    await page.locator('.popover:not([hidden]) input[name="level-menu"][value="expert"]').check()
    await page.keyboard.press('Escape')
    await expect(note).toBeVisible()
    await frame(page, shot, 'view-store-failed', false)
    await page.unroute('**/api/view')
    await chooseLevel(page, 'standard')
    await page.route('**/api/view', (route) => route.request().method() === 'GET' ? route.fulfill({ status: 500, json: { code: 'internal', message: 'Testfehler' } }) : route.continue())
    await page.reload()
    await expect(note).toBeVisible({ timeout: 60_000 })
    await frame(page, shot, 'view-load-failed', false)
    await page.unroute('**/api/view')
  })
}

/** The fault reads of the controller, in the address of this service. */
const FAULT_READ = '**/api/units/controller/datapoints/1004'

/**
 * The status of the header in each of its states, with the overview it stands over: running grid
 * commands, active faults, a fault read that does not answer yet, and one that failed.
 */
async function statusFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    const status = page.locator('header.top button.status')
    const overview = async (): Promise<void> => {
      await page.goto(`${base(variant)}/`)
      await page.locator('section.board .slot').first().waitFor({ timeout: 60_000 })
    }
    // running commands: the lock signal and a Smart Grid signal that asks something of the heat pump
    await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
    await fake('values', 'POST', { unit: 'controller', id: 2703, value: 2 })
    await overview()
    await expect(page.locator('header.top .status-area button.command')).toHaveCount(2, { timeout: 30_000 })
    await withEnd(page, shot, 'status-commands', true)
    await fake('values', 'POST', { unit: 'controller', id: 2053, value: false })
    await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
    // two faults: the input of the controller and an alarm of the heat pump
    await fake('values', 'POST', { unit: 'controller', id: 1005, value: true })
    await fake('values', 'POST', { unit: '1007/1', id: 1168, value: 5 })
    await overview()
    await expect(status).toHaveAttribute('data-state', 'error', { timeout: 30_000 })
    await withEnd(page, shot, 'status-error', true)
    await fake('values', 'POST', { unit: 'controller', id: 1005, value: false })
    await fake('values', 'POST', { unit: '1007/1', id: 1168, value: 0 })
    // a fault read that does not answer yet
    await page.route(FAULT_READ, () => {})
    await overview()
    await expect(status).toHaveAttribute('data-state', 'loading', { timeout: 30_000 })
    await withEnd(page, shot, 'status-loading', true)
    await page.unroute(FAULT_READ)
    // a fault read that failed
    await page.route(FAULT_READ, (route) => route.abort('timedout'))
    await overview()
    await expect(status).toHaveAttribute('data-state', 'warning', { timeout: 60_000 })
    await withEnd(page, shot, 'status-warning', true)
    await page.unroute(FAULT_READ)
  }, FORMATS, 'chromium', useHttpReadings)
}

/** The recording off: the variant without a database, whose status panel names it with the state `info`. */
async function recordingOffFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    await cardsReady(page)
    await page.locator('header.top button.status').click()
    const recording = page.locator('.popover:not([hidden]) .status-panel section').nth(2).locator('p.dot')
    await expect(recording).toHaveText(['Für die Aufzeichnung ist keine Datenbank eingerichtet.'])
    await expect(recording).toHaveAttribute('data-state', 'info')
    await withEnd(page, shot, 'recording-off-status-panel', false)
    await page.keyboard.press('Escape')
    await page.goto(`${base('live')}/system`)
    await expect(exportPanel(page).locator('[data-export="needs-database"]')).toBeVisible()
    await expect(exportChoice(page, 'series')).toBeDisabled()
    await expect(exportChoice(page, 'log')).toBeDisabled()
    await exportChoice(page, 'current').check()
    await exportChoice(page, 'config').check()
    await withEnd(page, shot, 'export-without-database', true)
  }, FORMATS, 'chromium', undefined, 'live')
}

/** The formats of the sequences: a desktop and a phone. */
const SEQUENCE: Format[] = ['hd', 'phone-medium'].map((name) => CATALOGUE.find((f) => f.name === name) as Format)
/** The frames of the five sequences: opening 4, fault 4, recovery 3, failed card read and its recovery 4, resize 5. */
const SEQUENCE_FRAMES = 20

/**
 * The opening, a fault, its recovery, a failed card read with its recovery, and a resize across the switch of the header, each as frames
 * taken while it happens, every frame triggered by the event it shows and never by a clock:
 * - opening: the stored view read is held while the branded startup screen is visible;
 *   released, the header as soon as it stands, the board as soon as its first card stands, then settled;
 * - fault: before it, the status as soon as it turns `error`, the banner as soon as it stands, then settled;
 * - recovery: the status as soon as it is `ok` again, the banner as soon as it left, then settled;
 * - failed card read: before it; the outdoor card as soon as its state leaves `ok` after the fake
 *   answers 1115 slower than the timeout; the card as soon as it is `ok` again after the fault is
 *   cleared, then settled;
 * - resize: «Menü» open 1 px below the narrowest wide width, the window widened by 1 px at once and
 *   settled, narrowed again at once and settled.
 */
async function sequenceFrames (): Promise<void> {
  await eachFormat(async (page, shot) => {
    const status = page.locator('header.top button.status')
    const banner = page.locator('section.overview section.message.alarm.error')
    // opening
    let release: () => void = () => {}
    const held = new Promise<void>((resolve) => { release = resolve })
    await page.route('**/api/view', async (route) => {
      if (route.request().method() === 'GET') await held
      await route.continue()
    })
    await page.goto(`${base(variant)}/`, { waitUntil: 'commit' })
    await expect(page.locator('#startup').getByRole('status')).toBeVisible()
    await step(page, shot, 'sequence-open-1-starting')
    release()
    await page.locator('header.top').waitFor()
    await step(page, shot, 'sequence-open-2-header')
    await page.locator('section.board .slot').first().waitFor({ timeout: 60_000 })
    await step(page, shot, 'sequence-open-3-board')
    await cardsReady(page)
    await frame(page, shot, 'sequence-open-4-settled', false)
    await page.unroute('**/api/view')
    // fault
    await frame(page, shot, 'sequence-fault-1-before', false)
    await fake('values', 'POST', { unit: 'controller', id: 1005, value: true })
    await expect(status).toHaveAttribute('data-state', 'error', { timeout: 60_000 })
    await step(page, shot, 'sequence-fault-2-status')
    await banner.waitFor({ timeout: 60_000 })
    await step(page, shot, 'sequence-fault-3-banner')
    await frame(page, shot, 'sequence-fault-4-settled', false)
    // recovery
    await fake('values', 'POST', { unit: 'controller', id: 1005, value: false })
    await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 60_000 })
    await step(page, shot, 'sequence-recovery-1-status')
    await expect(banner).toHaveCount(0, { timeout: 60_000 })
    await step(page, shot, 'sequence-recovery-2-banner-gone')
    await frame(page, shot, 'sequence-recovery-3-settled', false)
    // a failed read of a card, then its recovery: the outdoor temperature 1115 on the real read path
    const outdoor = page.locator('section.board .slot[data-card="outdoor"] .card.figure')
    await expect(outdoor).toHaveAttribute('data-state', 'ok', { timeout: 60_000 })
    await frame(page, shot, 'sequence-card-1-before', false)
    await fake('faults', 'POST', { kind: 'slow', path: '/datapoints/1115', method: 'GET' })
    await expect(outdoor).toHaveAttribute('data-state', /^(error|warning)$/, { timeout: 60_000 })
    await step(page, shot, 'sequence-card-2-failed')
    await fake('faults', 'DELETE')
    await expect(outdoor).toHaveAttribute('data-state', 'ok', { timeout: 60_000 })
    await step(page, shot, 'sequence-card-3-recovered')
    await frame(page, shot, 'sequence-card-4-settled', false)
    // resize across the switch from «compact» to «wide»
    const [below, at] = await switchWidths(page)
    const header = page.locator('header.top')
    await page.setViewportSize({ width: below, height: shot.format.height })
    await painted(page)
    await header.locator('.menu-button').click()
    await expect(header.locator('nav.tabs')).toHaveAttribute('data-open', 'true')
    await step(page, shot, 'sequence-resize-1-menu-open')
    await page.setViewportSize({ width: at, height: shot.format.height })
    await expect(header).toHaveAttribute('data-layout', 'wide')
    await step(page, shot, 'sequence-resize-2-wide-at-once')
    await frame(page, shot, 'sequence-resize-3-wide-settled', false)
    await page.setViewportSize({ width: below, height: shot.format.height })
    await expect(header).not.toHaveAttribute('data-layout', 'wide')
    await step(page, shot, 'sequence-resize-4-narrow-at-once')
    await frame(page, shot, 'sequence-resize-5-narrow-settled', false)
    await page.setViewportSize({ width: shot.format.width, height: shot.format.height })
  }, SEQUENCE, 'chromium', useHttpReadings)
}

/** The paper formats of the print, each upright and across. */
const PAPERS = ['A3', 'A4', 'A5', 'Letter'] as const
const PRINT_VIEWS: View[] = [
  { name: 'overview', path: '/', ready: overviewReady },
  { name: 'energy', path: '/energy', ready: energyLoaded },
  { name: 'changes', path: '/changes', ready: changesReady },
  { name: 'system', path: '/system', ready: systemReady }
].filter((view) => !skipped.includes(view.name))
let prints = 0

/**
 * The print of the overview, «Energiekosten», «Änderungen» and «System» on every paper format,
 * upright and across, in Chromium: a PDF each, and an image of every one of its pages, rendered
 * with pdftoppm at 96 dpi. The record names each page image; how many pages a print has is what
 * the browser makes of the page.
 */
async function printFrames (): Promise<void> {
  const directory = `${catalogueDirectory}/print`
  mkdirSync(directory, { recursive: true })
  const browser = await chromium.launch()
  try {
    await inContext(browser, 'chromium', CATALOGUE.find((f) => f.name === 'hd') as Format, 'light', async (page, shot) => {
    for (const view of PRINT_VIEWS) {
      await page.goto(`${base(variant)}${view.path}`)
      await view.ready(page)
      await animationsDone(page)
      for (const paper of PAPERS) {
        for (const landscape of [false, true]) {
          const name = `${view.name}-${paper}-${landscape ? 'landscape' : 'portrait'}`
          const pdf = `${directory}/${name}.pdf`
          // the page images of an earlier run of this print go first, so the record names only the pages this PDF has
          const pageImages = (): string[] => readdirSync(directory).filter((file) => /^-\d+\.png$/.test(file.slice(name.length)) && file.startsWith(name)).sort()
          for (const old of pageImages()) rmSync(`${directory}/${old}`)
          await page.pdf({ path: pdf, format: paper, landscape, printBackground: true })
          prints++
          execFileSync('pdftoppm', ['-png', '-r', '96', pdf, `${directory}/${name}`])
          const pages = pageImages()
          expect(pages.length, `${name} has at least one page`).toBeGreaterThan(0)
          for (const image of pages) {
            appendFileSync(recordFile, JSON.stringify({
              source: SOURCE,
              address: page.url(),
              format: `print-${paper}-${landscape ? 'landscape' : 'portrait'}`,
              browser: shot.browser,
              language: shot.language,
              theme: 'print',
              level: shot.level,
              state: `print-${view.name}`,
              document: pdf,
              image: `${directory}/${image}`
            }) + '\n')
          }
        }
      }
    }
    })
  } finally {
    await browser.close()
  }
}

/** The number of images the run writes, from the lists above. */
function expected (): number {
  const both = schemes.length
  // a frame with its end frame (`withEnd`) counts 2
  const end = 2
  const pageViews = views.length + 1 + dataViews.length + recordingViews.length
  const review = pageViews * (LEGACY.length * both * 2 + FORMATS.length * both) * end
  const reviewLanguages = 3 * 2 * LEGACY.length * end
  // the header at rest, and its navigation, status panel and account menu each with their end
  const headerFrames = 1 + (HEADER_STATES.length - 1) * end
  const header = FORMATS.length * both * LANGUAGES.length * LEVELS.length * headerFrames
  const levelsOverview = FORMATS.length * both * (LEVELS.length - 1) * end
  const switches = both * LANGUAGES.length * LEVELS.length * 4 * headerFrames
  const firefoxHeader = FIREFOX.length * both * headerFrames
  const interaction = INTERACTION.length * both * 3
  const longName = FORMATS.length * both * (1 + end)
  const languagePageFrames = FORMATS.length * both * (LANGUAGES.length - 1) * languageViews.length * end
  const pageStates = FORMATS.length * both * PAGE_STATES.length * end
  const saveNote = FORMATS.length * both * 2
  const status = FORMATS.length * both * 4 * end
  const recordingOff = FORMATS.length * both * end * 2
  const sequences = SEQUENCE.length * both * SEQUENCE_FRAMES
  return review + reviewLanguages + header + levelsOverview + switches + firefoxHeader + interaction + longName + languagePageFrames + pageStates + saveNote + status + recordingOff + sequences
}

test('F19 the review pages of every browser, theme and width, and the catalogue of every format, language, level and state', async () => {
  test.setTimeout(8 * 60 * 60_000)
  await reset()
  mkdirSync(`${out}/check`, { recursive: true })
  mkdirSync(readmeDirectory, { recursive: true })
  mkdirSync(catalogueDirectory, { recursive: true })
  writeFileSync(recordFile, '')
  SOURCE = readSource()
  // before any change: the empty change log
  await eachContext(async (page, shot) => {
    await capture(page, shot, views.find((v) => v.name === 'changes') as View, 'changes-empty')
  })
  await populate()
  await eachContext(async (page, shot) => {
    for (const view of views) await capture(page, shot, view)
  })
  // F21 and F23 with data: temperature, energy results and the tariff form
  await prepareData()
  await eachContext(async (page, shot) => {
    for (const view of dataViews) await capture(page, shot, view)
  })
  // the settings page with the stored recorder login, on the variant that has no recorder variable
  await eachContext(async (page, shot) => {
    for (const view of recordingViews) await capture(page, shot, view)
  }, 'recording')
  await languageFrames()
  await languagePages()
  // the header in every format, language and level, at its switches, in Firefox, and in its interaction states
  await headerCatalogue()
  await headerSwitches()
  await eachFormat(async (page, shot) => {
    await cardsReady(page)
    await headerFrames(page, shot)
  }, FIREFOX, 'firefox')
  await interactionFrames()
  await longNameFrames()
  await eachFormat(async (page, shot) => {
    for (const state of PAGE_STATES) await state.run(page, shot)
  })
  await saveNoteFrames()
  await recordingOffFrames()
  await printFrames()
  // last, because they change the values of the fake
  await sequenceFrames()
  await statusFrames()
  await reset()
  const browser = await chromium.launch()
  try {
    const context = await browser.newContext({ locale: 'de-CH' })
    const page = await context.newPage()
    await loggedIn(page, variant)
    await resetView(page, variant)
    await context.close()
  } finally {
    await browser.close()
  }
  expect(frames, 'the images of the screen the record lists').toBe(expected())
  expect(prints, 'the prints the record lists').toBe(PRINT_VIEWS.length * PAPERS.length * 2)
})
