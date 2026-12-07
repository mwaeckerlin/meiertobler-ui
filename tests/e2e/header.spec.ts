import { test, expect, type Page } from '@playwright/test'
import { chooseLanguage, chooseLevel, loggedIn, navigation, openPage, reset, type Language, type Level } from './stack'
import { contrastFindings } from './audit'

test.beforeEach(async () => { await reset() })

/** The layouts of the header from the widest to the narrowest, as `LAYOUTS` of crates/ui-kit/src/header.rs names them. */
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

const measure = (page: Page): Promise<Measure> => page.locator('header.top').evaluate((h) => {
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
})

/** Sets the width and waits until the header has measured itself for it. */
async function widthOf (page: Page, width: number): Promise<Measure> {
  await page.setViewportSize({ width, height: 900 })
  // the header measures itself on the resize event; two frames later it is painted in its layout
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
  await expect.poll(async () => (await measure(page)).header.right, { message: `the header at ${width} px` }).toBeLessThanOrEqual(width + 0.5)
  return measure(page)
}

/** Parts that share one line: each starts above the end of every other. */
const oneLine = (parts: Measure['parts']): boolean => Math.max(...parts.map((p) => p.top)) < Math.min(...parts.map((p) => p.bottom))

/**
 * The header in its designed form: «wide» and «compact» in one line; «tight» in two rows, the brand and «Menü» in the
 * first, the status and the account in the second, the second below the first. Every part stays inside the header and
 * no caption is cut; in the wide layout the pages stand in one line too.
 */
function expectDesigned (m: Measure, what: string): void {
  expect(LAYOUTS, what).toContain(m.layout)
  const part = (name: string) => m.parts.filter((p) => p.name === name)
  if (m.layout === 'tight') {
    const [first, second] = [[...part('brand'), ...part('menu-button')], [...part('status-area'), ...part('account')]]
    expect(first, `${what}: brand and «Menü»`).toHaveLength(2)
    expect(second, `${what}: status and account`).toHaveLength(2)
    expect(oneLine(first), `${what}: the first row ${JSON.stringify(first)}`).toBe(true)
    expect(oneLine(second), `${what}: the second row ${JSON.stringify(second)}`).toBe(true)
    expect(Math.min(...second.map((p) => p.top)), `${what}: the second row below the first`).toBeGreaterThanOrEqual(Math.max(...first.map((p) => p.bottom)) - 0.5)
    expect(m.header.height, `${what}: the header is two rows high`).toBeLessThan(130)
  } else {
    expect(oneLine(m.parts), `${what}: one line ${JSON.stringify(m.parts)}`).toBe(true)
    expect(m.header.height, `${what}: the header is one line high`).toBeLessThan(80)
    // in one line, no caption breaks inside a control
    for (const c of m.chips) expect(c.height, `${what}: «${c.name}» on one line`).toBeLessThan(48)
  }
  for (const p of m.parts) {
    expect(p.left, `${what}: ${p.name} inside the header`).toBeGreaterThanOrEqual(m.header.left - 0.5)
    expect(p.right, `${what}: ${p.name} inside the header`).toBeLessThanOrEqual(m.header.right + 0.5)
  }
  for (const c of m.chips) expect(c.overflow, `${what}: «${c.name}» not cut`).toBeLessThanOrEqual(1)
  if (m.layout === 'wide') {
    expect(new Set(m.tabs.tops).size, `${what}: the pages in one line`).toBe(1)
    expect(m.tabs.overflow, `${what}: every page inside the navigation`).toBeLessThanOrEqual(1)
  }
}

test('F27 the header keeps its designed form at every width, in every language and at every level, and narrows step by step', async ({ page }) => {
  test.setTimeout(600_000)
  await loggedIn(page, 'live')
  for (const level of ['beginner', 'standard', 'expert'] as Level[]) {
    await chooseLevel(page, level)
    for (const language of ['de', 'fr', 'it', 'en'] as Language[]) {
      await chooseLanguage(page, language)
      let narrowest = 0
      // from the widest window to the narrowest: the layout never gets wider while the window gets narrower
      for (const width of [...WIDTHS].reverse()) {
        const m = await widthOf(page, width)
        const what = `${width} px, ${language}, ${level}, ${m.layout}`
        expectDesigned(m, what)
        const index = LAYOUTS.indexOf(m.layout)
        expect(index, `${what}: no wider layout than at a wider window`).toBeGreaterThanOrEqual(narrowest)
        narrowest = index
      }
      await page.setViewportSize({ width: 1280, height: 900 })
    }
  }
  await chooseLanguage(page, 'de')
  await chooseLevel(page, 'standard')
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
  const status = header.getByRole('button', { name: /Zustand der Anlage: Keine Störung gemeldet/ })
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
  for (const name of ['Raumtemperatur', 'Energiekosten', 'Änderungen', 'Fehler', 'System', 'Übersicht']) {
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
  const header = page.locator('header.top')
  const seen = new Set<string>()
  for (const width of WIDTHS) {
    const m = await widthOf(page, width)
    seen.add(m.layout)
    const what = `${width} px, ${m.layout}`
    await expect(header.getByRole('link', { name: 'SmartGuard', exact: true }), what).toBeVisible()
    await expect(header.locator('button.status'), what).toHaveAttribute('aria-label', /^Zustand der Anlage: /)
    await expect(header.locator('button.status'), what).toBeVisible()
    await expect(header.getByRole('button', { name: 'installer', exact: true }), what).toBeVisible()
    const menu = header.locator('.menu-button')
    if (m.layout === 'wide') {
      await expect(menu, what).toBeHidden()
      await expect(navigation(page).getByRole('link', { name: 'Übersicht', exact: true }), what).toBeVisible()
      continue
    }
    await expect(header.getByRole('button', { name: 'Menü', exact: true }), what).toBeVisible()
    await menu.click()
    await expect(menu, what).toHaveAttribute('aria-expanded', 'true')
    // the open menu: a panel below the header inside the window, with every page and the pages of the group without opening it
    const panel = navigation(page)
    const [headerBox, panelBox] = [await header.boundingBox(), await panel.boundingBox()]
    expect(panelBox?.y ?? 0, `${what}: the menu below the header`).toBeGreaterThanOrEqual((headerBox?.y ?? 0) + (headerBox?.height ?? 0) - 1)
    expect((panelBox?.x ?? 0) + (panelBox?.width ?? 0), `${what}: the menu inside the window`).toBeLessThanOrEqual(width + 0.5)
    for (const name of ['Übersicht', 'Raumtemperatur', 'Energiekosten', 'Änderungen', 'Fehler', 'System', 'Regler', 'Heiz-/Kühlkreis 50']) {
      const link = panel.getByRole('link', { name, exact: true })
      await expect(link, `${what}: «${name}» in the menu`).toBeVisible()
      const box = await link.boundingBox()
      expect((box?.y ?? 0) + (box?.height ?? 0), `${what}: «${name}» inside the window`).toBeLessThanOrEqual(900 + 0.5)
    }
    // each page has its symbol in the menu
    expect(await panel.locator(':scope > ul > li > a .nav-icon svg.icon').count(), `${what}: a symbol per page`).toBeGreaterThanOrEqual(5)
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
  // the mark of the brand and the band along the foot of the header: the gradient of the brand
  expect(await header.locator('.brand .mark').evaluate((e) => getComputedStyle(e).backgroundImage)).toContain('linear-gradient')
  expect(await header.evaluate((h) => getComputedStyle(h, '::after').backgroundImage)).toContain('linear-gradient')
  await expect(header.locator('.brand .mark svg.icon')).toBeVisible()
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
  const tab = navigation(page).getByRole('link', { name: 'Fehler', exact: true })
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
  await loggedIn(page, 'live')
  const header = page.locator('header.top')
  for (const width of WIDTHS) {
    await widthOf(page, width)
    // the account menu names the user at its head in every layout
    await header.locator('.account-button').click()
    await expect(page.locator('.popover:not([hidden]) .account-panel .account-name'), `${width} px: the user in the account menu`).toHaveText('installer')
    await page.keyboard.press('Escape')
    const name = header.locator('.account-button > .label')
    // The first device status can arrive while the account menu is open and change the layout.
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
