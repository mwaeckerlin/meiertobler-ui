import { ok, strictEqual } from 'node:assert'
import { test, expect, type Locator, type Page } from '@playwright/test'
import { accountMenu, chooseLanguage, chooseLevel, closeAccountMenu, fake, loggedIn, navigation, openPage, reset, type Language, type Level } from './stack'
import { contrastFindings } from './audit'

test.beforeEach(async () => { await reset() })

test('navigation and overview period stay visible while the main area scrolls', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const header = page.locator('header.top')
  const period = page.locator('.overview .period-control')
  const main = page.locator('main.app-main')
  await expect(period).toBeVisible()
  await expect(main.locator('.board .slot').first()).toBeVisible()
  await expect.poll(() => main.evaluate(el => el.scrollHeight - el.clientHeight)).toBeGreaterThanOrEqual(400)
  const start = (await header.boundingBox())!.y
  const box = (await main.boundingBox())!
  await page.mouse.move(box.x + 2, box.y + box.height / 2)
  await page.mouse.wheel(0, 400)
  await expect.poll(() => main.evaluate(el => el.scrollTop)).toBeGreaterThan(0)
  expect(await page.evaluate(() => window.scrollY)).toBe(0)
  expect((await header.boundingBox())!.y).toBe(start)
  expect(Math.abs((await page.locator('.overview > .page-head').boundingBox())!.y - (await main.boundingBox())!.y)).toBeLessThan(1)
  expect((await period.boundingBox())!.y).toBeGreaterThanOrEqual((await header.boundingBox())!.height + start)
  await expect(period).toBeInViewport()
})

test('F27 the account popup uses menu entries and closes by toggle, outside press or Escape', async ({ page }) => {
  await loggedIn(page, 'live')
  const header = page.locator('header.top')
  const toggle = header.locator('.account-button')
  const panel = header.locator('.account-panel')
  for (const dismiss of ['toggle', 'outside', 'escape']) {
    await toggle.click()
    await expect(panel).toBeVisible()
    await expect(panel.getByRole('link')).toHaveText(['Änderungen', 'Fehler', 'System', 'Einstellungen'])
    await expect(panel.locator('.menu-actions > .menu-item .menu-item-label > svg.icon')).toHaveCount(5)
    await expect(panel.getByRole('button', { name: 'Abmelden' })).toHaveClass(/menu-item/)
    await expect(header.locator('.account .popover').getByRole('button', { name: 'Schliessen' })).toHaveCount(0)
    if (dismiss === 'toggle') await toggle.click()
    else if (dismiss === 'outside') await page.locator('main h1').click()
    else await page.keyboard.press('Escape')
    await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  }
})

test('F30 overview title, recording source and period controls stay readable with larger text (postgres)', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const head = page.locator('.overview .page-head')
  await expect(head.locator('.range button').first()).toBeVisible()
  await head.getByRole('button', { name: '7 Tage' }).click()
  await expect(head.locator('.source')).toHaveText('15-Minuten-Mittelwerte')
  await page.evaluate(() => document.fonts.ready)
  const findings: string[] = []
  const viewports = [320, 390, 430, 768, 960, 1024, 1280, 1440].map(width => ({ width, spaced: false }))
  viewports.push({ width: 320, spaced: true }, { width: 390, spaced: true })
  for (const zoom of [100, 200]) {
    await page.evaluate(value => document.documentElement.style.setProperty('font-size', value + '%', 'important'), zoom)
    for (const { width, spaced } of viewports) {
      await page.setViewportSize({ width, height: 900 })
      const result = await head.evaluate((head, spaced) => {
        const buttons = head.querySelectorAll<HTMLButtonElement>('fieldset.range button')
        for (const button of buttons) button.style.letterSpacing = spaced ? '0.12em' : ''
        const title = head.querySelector('h1')!
        const source = head.querySelector('.source')!
        const period = head.querySelector('fieldset.range')!.getBoundingClientRect()
        const add = head.querySelector('[data-board-action="add"]')!.getBoundingClientRect()
        const overlap = (a: DOMRect, b: DOMRect) =>
          Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
          Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1
        // A grid cell can be narrow enough that its text paints over the next cell.
        const textBoxes = (element: Element) => {
          const range = document.createRange()
          range.selectNodeContents(element)
          return Array.from(range.getClientRects()).filter(box => box.width > 0 && box.height > 0)
        }
        const conflicts = []
        for (const el of [title, source]) {
          for (const box of textBoxes(el)) {
            if (overlap(box, period)) conflicts.push(el.tagName + '/period')
            if (overlap(box, add)) conflicts.push(el.tagName + '/add')
          }
        }
        for (const button of buttons) {
          const border = button.getBoundingClientRect()
          for (const box of textBoxes(button)) {
            if (box.left < border.left - 1 || box.right > border.right + 1) {
              conflicts.push(`period label ${button.textContent} (${box.width.toFixed(1)}px in ${border.width.toFixed(1)}px)`)
            }
          }
        }
        if (overlap(period, add)) conflicts.push('period/add')
        return { conflicts, compact: title.getBoundingClientRect().bottom > period.top && add.top < period.bottom }
      }, spaced)
      findings.push(...result.conflicts.map(pair => `${width}px, ${zoom}%${spaced ? ', increased letter spacing' : ''}, ${pair}`))
      if (width === 1440 && zoom === 100) expect(result.compact, 'the wide overview keeps its controls in one band').toBe(true)
    }
  }
  expect(findings).toEqual([])
})

/** The layouts of the header from the widest to the narrowest, as `LAYOUTS` in the header module of mrw-ui names them. */
const LAYOUTS = ['wide', 'compact', 'tight']

/**
 * Every width of the effective viewport catalogue of webdesign-scanner (`src/viewports.ts`: its 14 formats and the half,
 * third and two-thirds of each desktop), and the widths between them where common devices stand, in CSS pixels.
 */
const WIDTHS = [300, 320, 360, 375, 390, 412, 430, 480, 512, 568, 600, 640, 667, 720, 768, 800, 820, 844, 853, 900, 960, 1024, 1146, 1180, 1280, 1366, 1440, 1600, 1706, 1720, 1920, 2293, 2560, 3440, 3840]

/** What the header shows at the window width it has now: its layout, and the box of each visible part. */
type Measure = {
  layout: string
  header: { left: number, right: number, height: number }
  parts: Array<{ name: string, left: number, right: number, top: number, bottom: number }>
  tabs: { tops: number[], overflow: number }
  chips: Array<{ name: string, height: number, overflow: number }>
}

const measure = (page: Page, afterResize = false): Promise<Measure> => page.locator('header.top').evaluate(async (h, afterResize) => {
  if (afterResize) await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
  const box = (e: Element) => e.getBoundingClientRect()
  const shown = (e: Element) => getComputedStyle(e).display !== 'none' && !['absolute', 'fixed'].includes(getComputedStyle(e).position)
  const list = h.querySelector('nav.tabs > ul') as HTMLElement
  return {
    layout: h.getAttribute('data-layout') ?? '',
    header: { left: box(h).left, right: box(h).right, height: box(h).height },
    parts: Array.from(h.children).filter(shown).map((e) => ({ name: e.className || e.tagName.toLowerCase(), left: box(e).left, right: box(e).right, top: box(e).top, bottom: box(e).bottom })),
    tabs: { tops: Array.from(list.children).map((li) => Math.round(box(li).top)), overflow: list.scrollWidth - list.clientWidth },
    chips: Array.from(h.querySelectorAll('.status, .command, .account-button, .menu-button, nav.tabs a, .group-toggle, .brand'))
      .filter((e) => (e as HTMLElement).offsetParent !== null && getComputedStyle(e).display !== 'none')
      .map((e) => ({ name: (e.textContent ?? '').trim(), height: box(e).height, overflow: (e as HTMLElement).scrollWidth - (e as HTMLElement).clientWidth }))
  }
}, afterResize)

/** Sets the width and waits until the header has measured itself for it. */
async function widthOf (page: Page, width: number): Promise<Measure> {
  await page.setViewportSize({ width, height: 900 })
  let snapshot!: Measure
  await expect.poll(async () => {
    snapshot = await measure(page, true)
    return snapshot.header.right
  }, { message: `the header at ${width} px` }).toBeLessThanOrEqual(width + 0.5)
  return snapshot
}

/** Parts that share one line: each starts above the end of every other. */
const oneLine = (parts: Measure['parts']): boolean => Math.max(...parts.map((p) => p.top)) < Math.min(...parts.map((p) => p.bottom))

/**
 * The header in its designed form: «wide» and «compact» in one line; «tight» in two rows, the brand and «Menü» in the
 * first, the status and the account in the second, the second below the first. Every part stays inside the header and
 * no caption is cut; in the wide layout the pages stand in one line too.
 */
function expectDesigned (m: Measure, what: string): void {
  ok(LAYOUTS.includes(m.layout), `${what}: unknown header layout`)
  const part = (name: string) => m.parts.filter((p) => p.name === name)
  if (m.layout === 'tight') {
    const [first, second] = [[...part('brand'), ...part('menu-button')], [...part('status-area'), ...part('account')]]
    strictEqual(first.length, 2, `${what}: brand and «Menü»`)
    strictEqual(second.length, 2, `${what}: status and account`)
    ok(oneLine(first), `${what}: the first row ${JSON.stringify(first)}`)
    ok(oneLine(second), `${what}: the second row ${JSON.stringify(second)}`)
    ok(Math.min(...second.map((p) => p.top)) >= Math.max(...first.map((p) => p.bottom)) - 0.5, `${what}: the second row below the first`)
    ok(m.header.height < 130, `${what}: header height ${m.header.height} for two rows`)
  } else {
    ok(oneLine(m.parts), `${what}: one line ${JSON.stringify(m.parts)}`)
    ok(m.header.height < 80, `${what}: header height ${m.header.height} for one line`)
    // in one line, no caption breaks inside a control
    for (const c of m.chips) ok(c.height < 48, `${what}: «${c.name}» height ${c.height} on one line`)
  }
  for (const p of m.parts) {
    ok(p.left >= m.header.left - 0.5 && p.right <= m.header.right + 0.5, `${what}: ${p.name} spans ${p.left}–${p.right} inside ${m.header.left}–${m.header.right}`)
  }
  for (const c of m.chips) ok(c.overflow <= 1, `${what}: «${c.name}» overflow ${c.overflow}`)
  if (m.layout === 'wide') {
    strictEqual(new Set(m.tabs.tops).size, 1, `${what}: the pages in one line`)
    ok(m.tabs.overflow <= 1, `${what}: navigation overflow ${m.tabs.overflow}`)
  }
}

async function checkHeaderWidths(page: Page, level: Level) {
  test.setTimeout(600_000)
  await loggedIn(page, 'live')
  await chooseLevel(page, level)
  for (const language of ['de', 'fr', 'it', 'en'] as Language[]) {
    await page.setViewportSize({ width: 1280, height: 900 })
    await chooseLanguage(page, language)
    let narrowest = 0
    for (const width of [...WIDTHS].reverse()) {
      const m = await widthOf(page, width)
      const what = `${width} px, ${language}, ${level}, ${m.layout}`
      expectDesigned(m, what)
      const index = LAYOUTS.indexOf(m.layout)
      ok(index >= narrowest, `${what}: layout got wider on a narrower viewport`)
      narrowest = index
    }
  }
}

test('F27 the header keeps its designed form at every width in every language at beginner level', async ({ page }) => {
  await checkHeaderWidths(page, 'beginner')
})

test('F27 the header keeps its designed form at every width in every language at standard level', async ({ page }) => {
  await checkHeaderWidths(page, 'standard')
})

test('F27 the header keeps its designed form at every width in every language at expert level', async ({ page }) => {
  await checkHeaderWidths(page, 'expert')
})

test('F27 on a 390 px phone a healthy installation fits one header row with its named menu and account', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'standard')
  const header = page.locator('header.top')
  await expect(header.locator('.status[data-state="ok"]')).toBeVisible()
  await page.evaluate(() => { document.documentElement.style.fontFamily = '"DejaVu Sans", system-ui, sans-serif' })
  const layout = await widthOf(page, 390)
  expect(layout.layout).toBe('compact')
  expectDesigned(layout, '390 px · German · standard · normal operation')
  // Desktop browsers with a permanent scrollbar reserve part of the same viewport width.
  await page.evaluate(() => { document.documentElement.style.scrollbarGutter = 'stable' })
  const withScrollbar = await widthOf(page, 390)
  expect(withScrollbar.layout).toBe('compact')
  expectDesigned(withScrollbar, '390 px with the scrollbar gutter')
  await expect(header.locator('.status-ok-symbol svg')).toBeVisible()
  await expect(header.locator('.menu-button > .label')).toBeVisible()
  await expect(header.locator('.account-button > .label')).toBeVisible()
  const status = header.getByRole('button', { name: /Zustand der Anlage: Keine Störung/ })
  await status.click()
  await expect(page.locator('.popover:not([hidden]) .status-panel')).toBeVisible()
  await page.keyboard.press('Escape')
  await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
  const zoomed = await widthOf(page, 320)
  for (const chip of zoomed.chips) expect(chip.overflow, chip.name).toBeLessThanOrEqual(1)
  for (const [index, part] of zoomed.parts.entries()) {
    expect(part.left, part.name).toBeGreaterThanOrEqual(zoomed.header.left - 0.5)
    expect(part.right, part.name).toBeLessThanOrEqual(zoomed.header.right + 0.5)
    for (const other of zoomed.parts.slice(index + 1)) {
      expect(part.right <= other.left + 0.5 || other.right <= part.left + 0.5
        || part.bottom <= other.top + 0.5 || other.bottom <= part.top + 0.5,
      `320 px and double text size: ${part.name} and ${other.name} overlap`).toBe(true)
    }
  }
  await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
  await page.emulateMedia({ media: 'print' })
  await expect(header.locator('.brand')).toBeVisible()
  await expect(header.locator('nav, .status-area, .account, .menu-button').filter({ visible: true })).toHaveCount(0)
})

test('F27 F4 a new current page measures the header again, at the narrowest width of the wide layout', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('header.top .status[data-state="ok"]')).toBeVisible()
  // the narrowest width at which the overview takes the wide layout, so a wider current tab no longer fits in it
  let [low, high] = [300, 2560]
  expect((await widthOf(page, high)).layout, `at ${high} px the header is wide`).toBe('wide')
  while (high - low > 1) {
    const middle = Math.floor((low + high) / 2)
    if ((await widthOf(page, middle)).layout === 'wide') high = middle
    else low = middle
  }
  for (const name of ['Temperaturanpassung', 'Energiekosten', 'Übersicht']) {
    await widthOf(page, high)
    // the page changes within the application, without a new load: only the current tab changes in the header
    await openPage(page, name)
    await expect(navigation(page).locator('a[aria-current="page"]')).toHaveText(name)
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    expectDesigned(await measure(page), `${high} px after «${name}» became the current page`)
  }
})

test('F27 F4 every layout keeps the brand, the status, the account and every page, each by its name', async ({ page }) => {
  test.setTimeout(300_000)
  await loggedIn(page, 'live')
  // Exercise the shared header without redrawing the dashboard charts at each width.
  await openPage(page, 'Fehler')
  await expect(page.getByRole('heading', { level: 1, name: 'Fehler' })).toBeVisible()
  const header = page.locator('header.top')
  await expect(header.locator('.status[data-state="ok"]')).toBeVisible()
  const seen = new Set<string>()
  for (const width of WIDTHS) {
    await widthOf(page, width)
    const what = `${width} px`
    await expect(header.getByRole('link', { name: 'SmartGuard', exact: true }), what).toBeVisible()
    await expect(header.locator('button.status'), what).toHaveAttribute('aria-label', /^Zustand der Anlage: /)
    await expect(header.locator('button.status'), what).toBeVisible()
    await expect(header.getByRole('button', { name: 'installer', exact: true }), what).toBeVisible()
    const profile = await accountMenu(page)
    await expect(profile.getByRole('link'), what).toHaveText(['Änderungen', 'Fehler', 'System', 'Einstellungen'])
    await closeAccountMenu(page)
    const menu = header.locator('.menu-button')
    const layout = (await header.getAttribute('data-layout')) ?? ''
    seen.add(layout)
    if (layout === 'wide') {
      await expect(menu, what).toBeHidden()
      await expect(navigation(page).getByRole('link', { name: 'Übersicht', exact: true }), what).toBeVisible()
      continue
    }
    await expect(header.getByRole('button', { name: 'Menü', exact: true }), what).toBeVisible()
    await menu.click()
    await expect(menu, what).toHaveAttribute('aria-expanded', 'true')
    // the open main menu includes the equipment without a second disclosure
    const panel = navigation(page)
    const [headerBox, panelBox] = [await header.boundingBox(), await panel.boundingBox()]
    expect(panelBox?.y ?? 0, `${what}: the menu below the header`).toBeGreaterThanOrEqual((headerBox?.y ?? 0) + (headerBox?.height ?? 0) - 1)
    expect((panelBox?.x ?? 0) + (panelBox?.width ?? 0), `${what}: the menu inside the window`).toBeLessThanOrEqual(width + 0.5)
    for (const name of ['Übersicht', 'Temperaturanpassung', 'Energiekosten', 'SmartGuard 2.0', '50 FBH Haus']) {
      const link = panel.getByRole('link', { name, exact: true })
      await expect(link, `${what}: «${name}» in the menu`).toBeVisible()
      const box = await link.boundingBox()
      expect((box?.y ?? 0) + (box?.height ?? 0), `${what}: «${name}» inside the window`).toBeLessThanOrEqual(900 + 0.5)
    }
    // each page has its symbol in the menu
    await expect(panel.locator('a .menu-item-label > svg.icon'), `${what}: a symbol per page`).toHaveCount(10)
    // Escape closes the menu; a click outside it does as well
    await page.keyboard.press('Escape')
    await expect(menu, what).toHaveAttribute('aria-expanded', 'false')
    await menu.click()
    await expect(menu, what).toHaveAttribute('aria-expanded', 'true')
    // the open panel covers the top of the page: the click goes to the foot of the header, outside the panel and every control
    const edge = await header.boundingBox()
    await page.mouse.click((edge?.x ?? 0) + 2, (edge?.y ?? 0) + (edge?.height ?? 0) - 2)
    await expect(menu, what).toHaveAttribute('aria-expanded', 'false')
  }
  // the widths of the catalogue reach the wide and the compact layout at least
  expect([...seen], 'the layouts the widths reach').toEqual(expect.arrayContaining(['wide', 'compact']))
})

test('F27 the header carries the brand mark and band, the current page in the accent, chips with symbols, and visible hover, focus and pressed states', async ({ page }) => {
  await loggedIn(page, 'live')
  await widthOf(page, 1280)
  const header = page.locator('header.top')
  const brandImage = header.locator('.brand img')
  await expect(brandImage).toBeVisible()
  await expect(brandImage).toHaveJSProperty('naturalWidth', 192)
  const brandUrl = await brandImage.evaluate((img: HTMLImageElement) => img.src)
  await expect(page.locator('link[rel="icon"]')).toHaveJSProperty('href', brandUrl)
  expect(await header.evaluate((h) => getComputedStyle(h, '::after').backgroundImage)).toContain('linear-gradient')
  // the current page: the accent, lifted by its glow
  const current = navigation(page).locator('a[aria-current="page"]')
  await expect(current).toHaveText('Übersicht')
  const accent = await page.evaluate(() => { const probe = document.createElement('span'); probe.style.color = 'var(--accent)'; document.body.append(probe); const c = getComputedStyle(probe).color; probe.remove(); return c })
  await expect(current).toHaveCSS('background-color', accent)
  expect(await current.evaluate((e) => getComputedStyle(e).boxShadow)).not.toBe('none')
  // the account and the status are chips: the symbol of the account, the dot of the state
  await expect(header.locator('.account-button svg.icon')).toBeVisible()
  expect(await header.locator('button.status').evaluate((e) => getComputedStyle(e, '::before').backgroundColor)).not.toBe('rgba(0, 0, 0, 0)')
  // hover on a tab that is not the current page changes its background; pressing a button changes it again
  const tab = navigation(page).getByRole('link', { name: 'Energiekosten', exact: true })
  const rest = await tab.evaluate((e) => getComputedStyle(e).backgroundColor)
  await tab.hover()
  await expect.poll(() => tab.evaluate((e) => getComputedStyle(e).backgroundColor)).not.toBe(rest)
  // a button settles on the background of `--hover` once its transition ended, and takes that of `--pressed` while the pointer is down
  const token = (name: string): Promise<string> => page.evaluate((property) => {
    const probe = document.createElement('span')
    probe.style.backgroundColor = `var(${property})`
    document.body.append(probe)
    const value = getComputedStyle(probe).backgroundColor
    probe.remove()
    return value
  }, name)
  const [hoverColour, pressedColour] = [await token('--hover'), await token('--pressed')]
  expect(pressedColour, 'pressed differs from hover').not.toBe(hoverColour)
  const button = header.locator('.account-button')
  const background = (): Promise<string> => button.evaluate((e) => getComputedStyle(e).backgroundColor)
  await button.hover()
  await expect.poll(background, { message: 'the settled hover background' }).toBe(hoverColour)
  await page.mouse.down()
  await expect.poll(background, { message: 'the pressed background while the pointer is down' }).toBe(pressedColour)
  await page.mouse.up()
  await page.keyboard.press('Escape')
  // the keyboard focus is a ring in the accent
  await page.locator('main h1').first().click()
  await header.locator('a.brand').focus()
  await page.keyboard.press('Tab')
  const focused = page.locator(':focus-visible')
  expect(await focused.evaluate((e) => getComputedStyle(e).outlineStyle)).toBe('solid')
  // both themes keep the contrast of every text of the header
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    // the colours of the header change with a transition: the contrast is read once every transition ended
    await page.waitForFunction(() => document.getAnimations().filter((a) => a instanceof CSSTransition).length === 0)
    expect(await contrastFindings(page, 'header.top'), `the header in the ${scheme} theme`).toEqual([])
  }
})

test('F27 the account button shows the user name in one line and its symbol in two rows, the account menu names the user in full, and «Menü» shows its word', async ({ page }) => {
  test.setTimeout(180_000)
  await loggedIn(page, 'live')
  await openPage(page, 'Fehler')
  await expect(page.getByRole('heading', { level: 1, name: 'Fehler' })).toBeVisible()
  const header = page.locator('header.top')
  await expect(header.locator('.status[data-state="ok"]')).toBeVisible()
  for (const width of WIDTHS) {
    await widthOf(page, width)
    // the account menu names the user at its head in every layout
    await header.locator('.account-button').press('Enter', { timeout: 15_000 })
    await expect(page.locator('.popover:not([hidden]) .account-panel .account-name'), `${width} px: the user in the account menu`).toHaveText('installer')
    await page.keyboard.press('Escape')
    const name = header.locator('.account-button > .label')
    // Read the layout and the caption from the same browser frame.
    const shownName = await name.evaluate(label => ({
      layout: label.closest('header')!.dataset.layout,
      width: label.getBoundingClientRect().width
    }))
    if (shownName.layout === 'tight') {
      // the symbol on the screen, the name as the name of the button
      await expect(header.locator('.account-button svg.icon'), `${width} px: the account symbol`).toBeVisible()
      expect(shownName.width, `${width} px: the name off the screen`).toBeLessThan(2)
      await expect(header.getByRole('button', { name: 'installer', exact: true }), `${width} px: the name of the button`).toBeVisible()
    } else {
      expect(shownName.width, `${width} px: the account name is shown in the one-row layout`).toBeGreaterThan(2)
    }
    const shown: Array<[string, string]> = shownName.layout === 'tight' ? [] : [['.account-button > .label', 'installer']]
    if (await header.locator('.menu-button').isVisible()) shown.push(['.menu-button > .label', 'Menü'])
    for (const [selector, text] of shown) {
      const label = header.locator(selector)
      await expect(label, `${width} px: «${text}»`).toBeVisible()
      await expect(label, `${width} px: «${text}»`).toHaveText(text)
      // the button holds its whole caption: nothing of it reaches past the button
      expect(await label.evaluate((e) => (e.parentElement as HTMLElement).scrollWidth - (e.parentElement as HTMLElement).clientWidth), `${width} px: «${text}» not cut`).toBeLessThanOrEqual(1)
    }
  }
})

async function expectHeaderPanelFits (panel: Locator, view: string): Promise<void> {
  await expect(panel).toBeVisible()
  await expect.poll(() => panel.evaluate(content => {
    const surface = content.closest('.popover') ?? content
    const box = surface.getBoundingClientRect()
    const viewport = document.documentElement.clientWidth
    const errors = []
    if (box.left < -1 || box.right > viewport + 1) errors.push(`panel [${box.left}, ${box.right}] in ${viewport}`)
    if (surface.scrollWidth > surface.clientWidth + 1) errors.push(`content ${surface.scrollWidth} in ${surface.clientWidth}`)
    return errors
  }), { message: view }).toEqual([])
}

for (const state of ['ok', 'error']) {
  test(`F27 double text size keeps the named menu beside the full brand and the status beside the account (${state})`, async ({ page }) => {
    test.setTimeout(240_000)
    await loggedIn(page, 'live')
    const header = page.locator('header.top')
    if (state === 'error') {
      await fake('values', 'POST', { unit: 'controller', id: 1004, value: true })
      await page.reload()
    }
    await expect(header.locator(`.status[data-state="${state}"]`)).toBeVisible()
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    for (const [width, wideFont] of [[390, false], [320, false], [390, true], [375, true], [320, true]] as const) {
      await page.evaluate(async useWideFont => {
        const root = document.documentElement
        root.style.fontFamily = useWideFont ? '"DejaVu Sans", sans-serif' : ''
        root.style.scrollbarGutter = useWideFont ? 'stable' : ''
        await document.fonts.ready
      }, wideFont)
      const m = await test.step(`Measure the ${state} header at ${width}px (${wideFont ? 'wider font' : 'default font'})`, () => widthOf(page, width))
      const first = m.parts.filter(p => ['menu-button', 'brand'].includes(p.name))
      const second = m.parts.filter(p => ['status-area', 'account'].includes(p.name))
      expect(first).toHaveLength(2)
      expect(second).toHaveLength(2)
      const view = `${width}px, ${wideFont ? 'DejaVu Sans with scrollbar gutter' : 'system font'}`
      expect(oneLine(first), `${view}: menu and brand share a row ${JSON.stringify(first)}`).toBe(true)
      expect(oneLine(second), `${view}: installation status and account share a row ${JSON.stringify(second)}`).toBe(true)
      expect(Math.max(...first.map(p => p.bottom))).toBeLessThanOrEqual(Math.min(...second.map(p => p.top)) + 0.5)
      for (const part of [...first, ...second]) {
        expect(part.left).toBeGreaterThanOrEqual(m.header.left - 0.5)
        expect(part.right).toBeLessThanOrEqual(m.header.right + 0.5)
      }
      await expect(header.locator('.menu-button > .label')).toHaveText('Menü')
      await expect(header.locator('.brand .name')).toHaveText('SmartGuard')
      await expect(header.locator('.menu-button > .label')).toBeVisible()
      await expect(header.locator('.brand .name')).toBeVisible()
      for (const chip of m.chips) expect(chip.overflow, chip.name).toBeLessThanOrEqual(1)
      if (width === 320 || (width === 390 && wideFont)) {
        await page.setViewportSize({ width, height: 560 })
        await header.getByRole('button', { name: 'Menü', exact: true }).click()
        const menu = navigation(page)
        await expectHeaderPanelFits(menu, view + ' navigation')
        await expect.poll(() => menu.evaluate(el => el.getBoundingClientRect().bottom - window.innerHeight), {
          message: view + ' navigation fits below the header'
        }).toBeLessThanOrEqual(1)
        for (const name of ['Übersicht', 'Temperaturanpassung']) {
          const link = menu.getByRole('link', { name, exact: true })
          const label = link.locator('.menu-item-label > span')
          await expect(label).toBeVisible()
          const layout = await label.evaluate(el => {
            const range = document.createRange()
            range.selectNodeContents(el)
            const lines = Array.from(range.getClientRects()).filter(line => line.width > 0)
            const bounds = el.closest('a')!.getBoundingClientRect()
            return {
              count: new Set(lines.map(line => Math.round(line.top))).size,
              contained: lines.every(line => line.left >= bounds.left - 1 && line.right <= bounds.right + 1 &&
                line.top >= bounds.top - 1 && line.bottom <= bounds.bottom + 1)
            }
          })
          expect(layout.count, view + ' ' + name).toBeGreaterThanOrEqual(1)
          expect(layout.contained, view + ' ' + name).toBe(true)
          if (name === 'Übersicht') expect(layout.count, view + ' ' + name).toBe(1)
        }
        const last = menu.getByRole('link').last()
        await last.click({ trial: true })
        await expect(last, view + ' final link').toBeInViewport()
        const scrollTop = await menu.evaluate(el => el.scrollTop)
        expect(scrollTop, view + ' scroll to the final link').toBeGreaterThan(0)
        await page.evaluate(() => window.dispatchEvent(new Event('resize')))
        expect(await menu.evaluate(el => el.scrollTop), view + ' scroll after measuring the header').toBe(scrollTop)
        await expect(last, view + ' final link after measuring the header').toBeInViewport()
        await page.keyboard.press('Escape')
        await header.locator('.status').click()
        await expectHeaderPanelFits(header.locator('.status-panel'), view + ' installation status')
        await page.keyboard.press('Escape')
        await header.locator('.account-button').click()
        const account = header.locator('.account-panel')
        await expectHeaderPanelFits(account, view + ' account')
        await expect(account.locator('.account-name')).toContainText('installer')
        const language = account.getByRole('combobox')
        await language.selectOption('fr')
        await expect(page.locator('html')).toHaveAttribute('lang', 'fr')
        await language.selectOption('de')
        await expect(page.locator('html')).toHaveAttribute('lang', 'de')
        await page.keyboard.press('Escape')
      }
    }
  })
}

test('the main navigation shows the overview icon at desktop and phone widths', async ({ page }) => {
  await loggedIn(page, 'live')
  const header = page.locator('header.top')
  for (const width of [1280, 390]) {
    await widthOf(page, width)
    const toggle = header.locator('button.menu-button')
    if (await toggle.isVisible()) await toggle.click()
    const overview = header.getByRole('link', { name: 'Übersicht', exact: true })
    await expect(overview.locator('svg.icon')).toBeVisible()
    await page.keyboard.press('Escape')
  }
  await expect(page.locator('link[rel="stylesheet"]')).toHaveAttribute('href', 'ui-kit.css')
})
