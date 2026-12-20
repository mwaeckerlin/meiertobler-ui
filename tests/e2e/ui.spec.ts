import { test, expect, type Locator, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { accountMenu, amountField, base, card, chooseLanguage, chooseLevel, closeAccountMenu, fake, loggedIn, navigation, observedDatapoint, openEditor, openMenu, openPage, overviewReady, posts, reset, settled } from './stack'
import { clippedFindings, contrastFindings, overlapFindings } from './audit'
import { helpBlocks, helpParts, helpTokens } from './help'

test.beforeEach(async () => { await reset() })

/** The colour a token of the stylesheet has in the page. */
const colour = (page: Page, token: string): Promise<string> => page.evaluate((name) => {
  const probe = document.createElement('div')
  probe.style.background = `var(--${name})`
  document.body.append(probe)
  const resolved = getComputedStyle(probe).backgroundColor
  probe.remove()
  return resolved
}, token)

type Box = { x: number, y: number, width: number, height: number }
const boxOf = async (locator: Locator): Promise<Box> => {
  const box = await locator.boundingBox()
  if (!box) throw new Error('the element has no box')
  return box
}

async function expectInView (page: Page, locator: Locator, what: string): Promise<Box> {
  const box = await boxOf(locator)
  const size = page.viewportSize()
  if (!size) throw new Error('no viewport')
  expect(box.x, `${what} starts left of the window`).toBeGreaterThanOrEqual(-0.5)
  expect(box.y, `${what} starts above the window`).toBeGreaterThanOrEqual(-0.5)
  expect(box.x + box.width, `${what} ends right of the window`).toBeLessThanOrEqual(size.width + 0.5)
  expect(box.y + box.height, `${what} ends below the window`).toBeLessThanOrEqual(size.height + 0.5)
  return box
}

/** Top and height of every datapoint row of the page: a table that jumps changes them. */
const rowBoxes = (page: Page): Promise<number[][]> => page.locator('tr[data-datapoint]').evaluateAll((rows) => rows.map((row) => {
  const box = row.getBoundingClientRect()
  return [Math.round(box.top + row.closest('main')!.scrollTop), Math.round(box.height)]
}))

/** Waits until no transition runs any more, so a computed colour is the one the stylesheet sets. */
const animationsDone = (page: Page): Promise<unknown> => page.waitForFunction(() => document.getAnimations().length === 0)

async function openUnit (page: Page, path: string): Promise<void> {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}${path}`)
  await settled(page)
}

/** The overview after its first round, with all recorded state tracks drawn. */
async function overviewDrawn (page: Page): Promise<void> {
  await overviewReady(page)
  await expect(page.locator('figure[data-chart="timeline"]').locator('.timeline-rows .bar').first()).toBeAttached({ timeout: 60_000 })
}

/** The pages of the navigation at the level «Standard», in their order; «Anlagenteile» is the button of the group of the unit pages. */
const TOP_LEVEL = ['Übersicht', 'Temperaturanpassung', 'Anlagenteile', 'Energiekosten']
const PROFILE_PAGES = ['Änderungen', 'Fehler', 'System', 'Einstellungen']
/** The unit pages in the group «Anlagenteile»: the parts in use of the fake, in the order of the discovery. */
const UNIT_PAGES = ['SmartGuard 2.0', '50 FBH Haus', '60 Radiatoren', 'Heizpuffer', 'Warmwasser', 'Zirkulation', 'Panasonic']

/** The texts of the entries of the first level of the navigation: a link, or the button of a group. */
const topLevel = (page: Page): Promise<string[]> => navigation(page).locator(':scope > ul > li').evaluateAll((items) => items.map((li) => (li.querySelector(':scope > a, :scope > button.group-toggle')?.textContent ?? '').trim()))

test('F4 F27 the navigation shows the current page as the active tab, and a unit page in the group «Anlagenteile»', async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 900 })
  await loggedIn(page, 'live')
  const header = page.locator('header.top')
  await expect(header.locator('.status[data-state="ok"]')).toBeVisible()
  const grouped = () => header.evaluate(el => el.matches('[data-layout="wide"]:not([data-inline-groups])'))
  const useGroupedLayout = async () => {
    if (await grouped()) return
    // The active tab and the installation status both affect the width of the header.
    for (const width of [1024, 1080, 1170, 1280, 1440]) {
      await page.setViewportSize({ width, height: 900 })
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      if (await grouped()) return
    }
    await expect.poll(grouped).toBe(true)
  }
  await useGroupedLayout()
  await expect(header).toHaveAttribute('data-layout', 'wide')
  await expect(header).not.toHaveAttribute('data-inline-groups', '')
  const tabs = navigation(page)
  expect(await topLevel(page)).toEqual(TOP_LEVEL)
  const group = tabs.locator('li.group')
  const toggle = group.locator('button.group-toggle')
  await expect(group.locator('.group-links a')).toHaveText(UNIT_PAGES)
  // the group stays closed until its button opens it
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(group.locator('.group-links a').first()).toBeHidden()
  const accent = await colour(page, 'accent')
  const links = TOP_LEVEL.filter((name) => name !== 'Anlagenteile')
  for (const name of links) {
    await tabs.getByRole('link', { name, exact: true }).click()
    const current = tabs.locator('a[aria-current="page"]')
    await expect(current, `the tab of «${name}» is the one current tab`).toHaveCount(1)
    await expect(current).toHaveText(name)
    await useGroupedLayout()
    await expect(current, `the current tab «${name}» is filled with the accent`).toHaveCSS('background-color', accent)
    await expect(toggle).toHaveAttribute('data-current', 'false')
    await animationsDone(page)
    const others = await tabs.locator(':scope > ul > li > a:not([aria-current]), :scope > ul > li > button.group-toggle').evaluateAll((els) => els.map((e) => getComputedStyle(e).backgroundColor))
    expect(others).toHaveLength(TOP_LEVEL.length - 1)
    for (const other of others) expect(other, 'a tab that is not current has no accent').not.toBe(accent)
  }
  // a unit page: the group opens, the link leads there, the group closes and its button carries the accent
  for (const name of UNIT_PAGES) {
    await useGroupedLayout()
    await toggle.click()
    await expect(group).toHaveAttribute('data-open', 'true')
    await expect(toggle).toHaveAttribute('aria-expanded', 'true')
    const link = group.getByRole('link', { name, exact: true })
    await expect(link).toBeVisible()
    await expectInView(page, link, `the unit page «${name}» in the open group`)
    await link.click()
    await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()
    await useGroupedLayout()
    await expect(group).toHaveAttribute('data-open', 'false')
    await expect(tabs.locator('a[aria-current="page"]')).toHaveCount(1)
    await expect(tabs.locator('a[aria-current="page"]')).toHaveText(name)
    await expect(toggle, `the group holds the current page «${name}»`).toHaveAttribute('data-current', 'true')
    await animationsDone(page)
    await expect(toggle).toHaveCSS('background-color', accent)
  }
  // Escape and a click outside close the open group
  await toggle.click()
  await expect(group).toHaveAttribute('data-open', 'true')
  await page.keyboard.press('Escape')
  await expect(group).toHaveAttribute('data-open', 'false')
  await toggle.click()
  await expect(group).toHaveAttribute('data-open', 'true')
  // The heading spans the page. The menu covers its centre; its left edge stays outside the menu.
  await page.getByRole('heading', { level: 1 }).click({ position: { x: 1, y: 1 } })
  await expect(group).toHaveAttribute('data-open', 'false')
  // the entries of the first level never stand on each other and stay inside the header
  const headerBox = await boxOf(header)
  const tabBoxes = await tabs.locator(':scope > ul > li').evaluateAll((els) => els.map((e) => {
    const r = e.getBoundingClientRect()
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }
  }))
  for (const t of tabBoxes) {
    expect(t.left).toBeGreaterThanOrEqual(headerBox.x - 0.5)
    expect(t.right).toBeLessThanOrEqual(headerBox.x + headerBox.width + 0.5)
  }
  for (let i = 0; i < tabBoxes.length; i++) {
    for (let j = i + 1; j < tabBoxes.length; j++) {
      const a = tabBoxes[i]
      const b = tabBoxes[j]
      expect(a.right <= b.left + 0.5 || b.right <= a.left + 0.5 || a.bottom <= b.top + 0.5 || b.bottom <= a.top + 0.5, `${TOP_LEVEL[i]} and ${TOP_LEVEL[j]} overlap`).toBe(true)
    }
  }
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await animationsDone(page)
    expect(await contrastFindings(page, 'header.top'), `the header in the ${scheme} theme`).toEqual([])
  }
  await page.setViewportSize({ width: 2560, height: 1080 })
  await expect(header).toHaveAttribute('data-inline-groups', '')
  await expect(toggle).toBeHidden()
  for (const name of UNIT_PAGES) {
    const link = tabs.getByRole('link', { name, exact: true })
    await expect(link).toBeVisible()
    await expectInView(page, link, `the inline equipment link «${name}»`)
  }
  await tabs.getByRole('link', { name: '60 Radiatoren' }).click()
  await expect(tabs.getByRole('link', { name: '60 Radiatoren' })).toHaveAttribute('aria-current', 'page')
  await page.setViewportSize({ width: 1024, height: 900 })
  await useGroupedLayout()
  await expect(toggle).toBeVisible()
  await expect(toggle).toHaveAttribute('data-current', 'true')
})

test('F4 F27 on a phone the main and account menus keep every destination reachable', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  await loggedIn(page, 'live')
  const button = page.locator('header.top .menu-button')
  const tabs = navigation(page)
  await expect(button).toBeVisible()
  await expect(button).toHaveText('Menü')
  await expect(button).toHaveAttribute('aria-expanded', 'false')
  await expect(tabs.locator('a').first()).toBeHidden()
  const status = page.locator('header.top').getByRole('button', { name: 'Zustand der Anlage: Keine Störung' })
  await expect(status.locator('.status-ok-symbol svg')).toBeVisible()
  await expect(status.locator('.text')).toBeHidden()
  expect((await boxOf(page.locator('header.top'))).height, 'the header of a phone is compact').toBeLessThan(130)
  expect(await topLevel(page)).toEqual(TOP_LEVEL)
  const names = [...TOP_LEVEL.filter((name) => name !== 'Anlagenteile'), ...UNIT_PAGES]
  await button.click()
  await expect(button).toHaveAttribute('aria-expanded', 'true')
  // the open menu shows the unit pages of the group inline, without opening the group
  for (const name of names) {
    const link = tabs.getByRole('link', { name, exact: true })
    await expect(link).toBeVisible()
    await expectInView(page, link, `the entry «${name}»`)
  }
  await tabs.getByRole('link', { name: '60 Radiatoren', exact: true }).click()
  await expect(page).toHaveURL(/\/unit\/1\/2$/)
  await expect(button).toHaveAttribute('aria-expanded', 'false')
  const profile = await accountMenu(page)
  await expect(profile.getByRole('link')).toHaveText(PROFILE_PAGES)
  for (const name of PROFILE_PAGES) {
    await expect(tabs.getByRole('link', { name, exact: true, includeHidden: true })).toHaveCount(0)
    await expectInView(page, profile.getByRole('link', { name, exact: true }), `the account entry «${name}»`)
  }
  await profile.getByRole('link', { name: 'System', exact: true }).click()
  await expect(page).toHaveURL(/\/system$/)
  await expect(button).toHaveAttribute('aria-expanded', 'false')
  await expect(tabs.locator('a').first()).toBeHidden()
  await expect((await accountMenu(page)).locator('a[aria-current="page"]')).toHaveText('System')
  await closeAccountMenu(page)
  await button.click()
  await page.keyboard.press('Escape')
  await expect(button).toHaveAttribute('aria-expanded', 'false')
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await openMenu(page)
    await animationsDone(page)
    expect(await contrastFindings(page, 'header.top'), `the open menu in the ${scheme} theme`).toEqual([])
    await page.keyboard.press('Escape')
    await accountMenu(page)
    await animationsDone(page)
    expect(await contrastFindings(page, 'header.top'), `the account menu in the ${scheme} theme`).toEqual([])
    await closeAccountMenu(page)
  }
})

test('F5 the confirmation and the result stand in a popover at the button, in view, without moving the table', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  await openEditor(row)
  const save = row.getByRole('button', { name: 'Speichern' })
  const before = await rowBoxes(page)
  await amountField(row).fill('21.5')
  await save.click()
  const dialog = row.getByRole('alertdialog')
  await expect(dialog).toContainText('auf 21.5 °C setzen?')
  expect(await rowBoxes(page), 'no row moved while the confirmation is open').toEqual(before)
  const panel = page.locator('.popover:not([hidden])')
  await expect(panel).toHaveCount(1)
  expect(await panel.evaluate((e) => getComputedStyle(e).position), 'the popover lies over the page').toBe('fixed')
  const button = await boxOf(save)
  const open = await expectInView(page, panel, 'the confirmation')
  const below = open.y >= button.y + button.height - 1
  expect(below ? open.y - (button.y + button.height) : button.y - (open.y + open.height), 'the confirmation hangs at the button').toBeLessThan(40)
  // the keyboard: the focus is in the confirmation, Escape cancels, the focus returns to the button
  await expect(dialog.getByRole('button', { name: 'Bestätigen' })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(save).toBeFocused()
  expect(await posts()).toHaveLength(0)
  expect(await rowBoxes(page)).toEqual(before)
  // again: Enter confirms, the result stands in the popover
  await save.click()
  await expect(dialog.getByRole('button', { name: 'Bestätigen' })).toBeFocused()
  await page.keyboard.press('Enter')
  const result = row.locator('.message.success')
  await expect(result).toHaveText('Gespeichert. Der SmartGuard meldet jetzt: 21.5 °C')
  await expectInView(page, page.locator('.popover:not([hidden])'), 'the result')
  expect(await rowBoxes(page), 'no row moved with the result').toEqual(before)
  expect(await posts()).toHaveLength(1)
  await page.keyboard.press('Escape')
  await expect(result).toHaveCount(0)
  await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)
})

test('F5 a refused value is told in the popover and a value the device refuses does not move the table', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const row = page.locator('tr[data-datapoint="5201"]')
  const other = page.locator('tr[data-datapoint="5202"]')
  await openEditor(row)
  await openEditor(other)
  const before = await rowBoxes(page)
  await amountField(row).fill('31')
  await row.getByRole('button', { name: 'Speichern' }).click()
  await expect(row.getByRole('alert')).toHaveText('Der Wert liegt über dem Maximum 30.0.')
  expect(await rowBoxes(page), 'no row moved with the refusal').toEqual(before)
  await expectInView(page, page.locator('.popover:not([hidden])'), 'the refusal')
  // typing goes on: the refusal leaves
  await amountField(row).fill('21')
  await expect(row.getByRole('alert')).toHaveCount(0)
  await fake('faults', 'POST', { kind: 'refuse', path: '/5202', method: 'POST' })
  await amountField(other).fill('22')
  await other.getByRole('button', { name: 'Speichern' }).click()
  await other.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(other.getByRole('alert')).toContainText('Der SmartGuard hat den Wert abgelehnt (Status 400)')
  // where a row moved, the message names what stands above the table and how high each part is now
  const parts = await page.evaluate(() => ({
    scrollY: Math.round(document.querySelector('main')!.scrollTop),
    header: Math.round(document.querySelector('header.top')?.getBoundingClientRect().height ?? -1),
    main: Array.from(document.querySelectorAll('main > .unit > *')).map((e) => `${e.tagName.toLowerCase()}${e.className ? `.${e.className}` : ''}:${Math.round(e.getBoundingClientRect().height)}`)
  }))
  expect(await rowBoxes(page), `no row moved with the answer of the device; above the table now ${JSON.stringify(parts)}`).toEqual(before)
  await expectInView(page, page.locator('.popover:not([hidden])'), 'the answer of the device')
})

for (const width of [1280, 400]) {
  test(`F5 a popover at the lower edge of the window opens above its button and stays in view at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 500 })
    await openUnit(page, '/unit/1/1')
    // the last setting the level «Standard» changes: the settings of «Profi» below it offer the level instead of an editor
    const rows = page.locator('section.datapoints').filter({ has: page.getByRole('heading', { name: 'Einstellungen' }) }).locator('tr[data-datapoint][data-editable="true"]')
    const row = rows.last()
    await openEditor(row)
    const save = row.getByRole('button', { name: 'Speichern' })
    // Use a different value inside this datapoint's range so that Save opens a confirmation.
    const field = amountField(row)
    const id = Number(await row.getAttribute('data-datapoint'))
    const catalogue: { subsystem: number, id: number, min: number, max: number }[] = JSON.parse(readFileSync('crates/catalogue/datapoints.json', 'utf8'))
    const point = catalogue.find(point => point.subsystem === 1 && point.id === id)
    if (!point || !Number.isFinite(point.min) || !Number.isFinite(point.max) || point.min >= point.max) throw new Error(`Expected a numeric range for heating circuit datapoint ${id}`)
    await field.fill(String(Number(await field.inputValue()) === point.min ? point.max : point.min))
    // Leave the bottom two pixels of the button outside the window. Its centre is
    // clickable, but an automatic scroll before the click could centre the whole row.
    await save.evaluate((e) => {
      const bottom = e.getBoundingClientRect().bottom
      e.closest('main')!.scrollBy({ top: bottom - document.documentElement.clientHeight - 2, behavior: 'instant' })
    })
    const edge = await boxOf(save)
    const viewport = await page.evaluate(() => document.documentElement.clientHeight)
    expect(edge.y + edge.height).toBeGreaterThanOrEqual(viewport + 1)
    expect(edge.y + edge.height / 2).toBeLessThan(viewport)
    await save.click({ scroll: 'none' })
    const panel = page.locator('.popover:not([hidden])')
    await expect(panel.getByRole('button', { name: 'Bestätigen' })).toBeFocused()
    const open = await expectInView(page, panel, 'the confirmation')
    const button = await boxOf(save)
    expect(Math.abs(button.y - edge.y), 'opening the confirmation keeps the button at the lower edge').toBeLessThanOrEqual(1)
    expect(open.y + open.height, 'the confirmation lies above the button, as there is no room below it').toBeLessThanOrEqual(button.y + 1)
    await page.keyboard.press('Escape')
    await expect(panel).toHaveCount(0)
  })
}

const unitPages = ['/controller', '/unit/1/1', '/unit/5/1', '/unit/1007/1']

/** The widths of the header cells of every datapoint table of the page. */
const columnWidths = (page: Page) => page.locator('table.datapoints-table:visible').evaluateAll(tables => tables.map(table => ({
  width: table.getBoundingClientRect().width,
  columns: Array.from(table.querySelectorAll('thead th'), th => th.getBoundingClientRect().width)
})))

test('F3 the datapoint tables have one column layout, the same on every page and whatever their rows hold', async ({ page }) => {
  await loggedIn(page, 'live')
  await fake('status', 'POST', { unit: '5/1', id: 4801, status: 503 })
  for (const path of unitPages) {
    await page.goto(`${base('live')}${path}`)
    await expect(page.locator('tr[data-datapoint]').first()).toBeVisible()
    const loading = await columnWidths(page)
    await settled(page)
    if (path === '/unit/5/1') {
      const row = page.locator('tr[data-datapoint="4801"]')
      await expect(row.getByRole('rowheader')).toBeVisible()
      const marker = row.locator('button[data-reading-diagnostic="error"]')
      await marker.click()
      const diagnostic = page.getByRole('group', { name: 'Technische Angaben' })
      await expect(diagnostic).toContainText(dictionary('de')['error.device_status'].replace('{status}', '503'))
      await diagnostic.getByRole('button', { name: 'Schliessen' }).click()
    }
    const layout = await columnWidths(page)
    expect(layout.length, `the tables of ${path}`).toBeGreaterThanOrEqual(1)
    expect(layout, `the columns of ${path} while its rows load and when they have answered`).toEqual(loading)
    // Tables can sit side by side or occupy the full row, with the same column proportions.
    const proportions = [0.40, 0.30, 0.30]
    for (const { width, columns } of layout) {
      expect(columns).toHaveLength(proportions.length)
      for (const [index, size] of columns.entries()) {
        expect(Math.abs(size - width * proportions[index]), `${path}: width of column ${index + 1}`).toBeLessThanOrEqual(1)
      }
    }
    // every cell of every row stands under its header
    const misplaced = await page.locator('table.datapoints-table').evaluateAll((tables) => tables.flatMap((table) => {
      const heads = Array.from(table.querySelectorAll('thead th')).map((th) => th.getBoundingClientRect())
      return Array.from(table.querySelectorAll('tbody tr')).flatMap((tr) => Array.from(tr.children).flatMap((cell, i) => {
        const box = cell.getBoundingClientRect()
        return Math.abs(box.left - heads[i].left) > 0.5 || Math.abs(box.width - heads[i].width) > 0.5 ? [`${tr.getAttribute('data-datapoint')} column ${i}`] : []
      }))
    }))
    expect(misplaced, `cells beside their column on ${path}`).toEqual([])
  }
})

test('F3 the cells of a row stand on one line, and the lines of the rows span the whole table', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const problems = await page.locator('table.datapoints-table').evaluateAll((tables) => tables.flatMap((table) => {
    const tableBox = table.getBoundingClientRect()
    return Array.from(table.querySelectorAll('tbody tr')).flatMap((tr) => {
      const row = tr.getBoundingClientRect()
      const cells = Array.from(tr.children)
      const found: string[] = []
      let covered = 0
      for (const cell of cells) {
        const box = cell.getBoundingClientRect()
        const style = getComputedStyle(cell)
        const name = `${tr.getAttribute('data-datapoint')} ${cell.className || cell.tagName}`
        if (style.display !== 'table-cell') found.push(`${name} is displayed as ${style.display}`)
        if (Math.abs(box.top - row.top) > 0.5 || Math.abs(box.bottom - row.bottom) > 0.5) found.push(`${name} spans ${box.top.toFixed(1)}..${box.bottom.toFixed(1)} in a row of ${row.top.toFixed(1)}..${row.bottom.toFixed(1)}`)
        if (parseFloat(style.borderBottomWidth) <= 0) found.push(`${name} has no row line`)
        covered += box.width
      }
      if (Math.abs(covered - tableBox.width) > 3) found.push(`${tr.getAttribute('data-datapoint')}: the cells cover ${covered.toFixed(1)} of ${tableBox.width.toFixed(1)}`)
      return found
    })
  }))
  expect(problems).toEqual([])
})

test('F3 numbers stand right-aligned with their unit in a column of its own', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const edges = await page.locator('table.datapoints-table').evaluateAll((tables) => tables.map((table) => {
    const nums = Array.from(table.querySelectorAll('tbody .reading .num'))
    const units = Array.from(table.querySelectorAll('tbody .reading .unit'))
    return {
      count: nums.length,
      numberRights: [...new Set(nums.map((n) => Math.round(n.getBoundingClientRect().right)))],
      unitLefts: [...new Set(units.map((u) => Math.round(u.getBoundingClientRect().left)))],
      aligned: nums.every((n) => getComputedStyle(n).textAlign === 'right'),
      unitsStayWhole: units.every((u) => getComputedStyle(u).whiteSpace === 'nowrap'),
      cellsKeepWords: Array.from(table.querySelectorAll('th, td')).every((cell) => getComputedStyle(cell).hyphens === 'none'),
      valuesStayInColumn: Array.from(table.querySelectorAll('tbody .reading .num, tbody .reading .unit, tbody .reading .text')).every((item) => {
        const cell = item.closest('td')!
        const text = document.createRange()
        text.selectNodeContents(item)
        return Array.from(text.getClientRects()).every((box) => box.width === 0 || box.right <= cell.getBoundingClientRect().right + 1)
      }),
      unitRight: units.every((u) => u.getBoundingClientRect().left >= (u.previousElementSibling?.getBoundingClientRect().right ?? 0) - 0.5)
    }
  }))
  const numeric = edges.filter((e) => e.count > 0)
  expect(numeric.length).toBeGreaterThanOrEqual(2)
  for (const table of numeric) {
    expect(table.aligned, 'numbers are right-aligned').toBe(true)
    expect(table.numberRights, 'the numbers of a table end at one edge').toHaveLength(1)
    expect(table.unitLefts, 'the units of a table start at one edge').toHaveLength(1)
    expect(table.unitRight, 'the unit stands right of its number').toBe(true)
    expect(table.unitsStayWhole, 'a unit stays on one line').toBe(true)
    expect(table.cellsKeepWords, 'table cells do not hyphenate words').toBe(true)
    expect(table.valuesStayInColumn, 'the table keeps readings in the value column').toBe(true)
  }
})

test('F3 a negative value reads with the minus sign of the language in the table, the range and the input, and the input takes both minus signs and both decimal marks', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const minus = await page.evaluate(() => (-1).toLocaleString('de-CH')[0])
  const row = page.locator('tr[data-datapoint="5203"]')
  await openEditor(row)
  const input = amountField(row)
  await expect(input).toHaveValue('0.0')
  // The simulator's update reaches the row over WebSocket while the individual browser GET waits.
  const reading = (url: URL) => url.pathname === '/api/units/1/1/datapoints/5203'
  let release!: () => void
  const held = new Promise<void>(resolve => { release = resolve })
  await page.route(reading, async route => {
    if (route.request().method() === 'GET') await held
    await route.continue()
  })
  try {
    await fake('panel', 'POST', { unit: '1/1', id: 5203, value: -2 })
    await expect(row.locator('.reading')).toHaveText(`${minus}2.0 K`, { timeout: 60_000 })
    await expect(input).toHaveValue(`${minus}2.0`)
    await input.fill('−3.5')
    await fake('panel', 'POST', { unit: '1/1', id: 5203, value: -1 })
    await expect(row.locator('.reading')).toHaveText(`${minus}1.0 K`, { timeout: 60_000 })
    await expect(input).toHaveValue('−3.5')
  } finally {
    release()
    await page.unrouteAll({ behavior: 'wait' })
  }
  await expect(row.locator('.range')).toHaveText(`${minus}5.0 K … 5.0 K`)
  const write = async (typed: string, sent: number): Promise<void> => {
    const count = (await posts()).length
    await amountField(row).fill(typed)
    await row.locator('button.save').click()
    await row.locator('.confirm button.primary').click()
    await expect(row.locator('.message.success')).toBeVisible()
    const all = await posts()
    expect(all).toHaveLength(count + 1)
    expect(JSON.parse(all.at(-1)?.body ?? '')).toEqual({ value: sent })
    await page.keyboard.press('Escape')
    await expect(row.locator('.message.success')).toHaveCount(0)
  }
  await write('−3.5', -3.5)
  await expect(row.locator('.reading')).toHaveText(`${minus}3.5 K`)
  await write('-1.5', -1.5)
  await expect(row.locator('.reading')).toHaveText(`${minus}1.5 K`)
  await write('−0,5', -0.5)
  await expect(row.locator('.reading')).toHaveText(`${minus}0.5 K`)
  // in French the decimal mark is the comma of that language, and the point is accepted as well
  await chooseLanguage(page, 'fr')
  const [minusFr, comma] = await page.evaluate(() => [(-1).toLocaleString('fr-CH')[0], (1.5).toLocaleString('fr-CH')[1]])
  await expect(amountField(row)).toHaveValue(`${minusFr}0${comma}5`)
  await write('1,5', 1.5)
  await write('2.5', 2.5)
})

test('F3 a boolean on an integer datapoint reads Ja or Nein, in the language of the user, without a note', async ({ page }) => {
  await fake('values', 'POST', { unit: '1007/1', id: 1114, value: true })
  await openUnit(page, '/unit/1007/1')
  const row = page.locator('tr[data-datapoint="1114"]')
  await expect(row.locator('.reading')).toHaveText('Ja')
  await expect(row.locator('.reading')).toHaveAttribute('data-state', 'ok')
  await expect(row.locator('.note')).toHaveCount(0)
  await expect(row).not.toContainText('Gerät sendet')
  await chooseLanguage(page, 'en')
  await expect(row.locator('.reading')).toHaveText('Yes')
  await chooseLanguage(page, 'de')
  await fake('values', 'POST', { unit: '1007/1', id: 1114, value: false })
  await expect(row.locator('.reading')).toHaveText('Nein', { timeout: 60_000 })
  await expect(row.locator('.note')).toHaveCount(0)
  // the datapoint with options keeps its option label, also without a note
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  const gridStatus = page.locator('tr[data-datapoint="2053"]')
  await expect(gridStatus).toHaveCount(0)
  await page.goto(`${base('live')}/controller#dp-2053`)
  await expect(gridStatus.locator('.reading')).toHaveText('Deaktiviert')
  await expect(gridStatus.locator('.note')).toHaveCount(0)
})

test('F10 the tab «Fehler» lists the datapoints the device did not answer, with a sentence for the reason, and the unit pages have no row for the unsupported ones',async ({ page }) => {
  // 1106 of the controller answers 416 in the simulator; a second point does as well
  await fake('status', 'POST', { unit: '2/1', id: 3191, status: 416 })
  await loggedIn(page, 'live')
  await expect.poll(() => observedDatapoint(page, 'live', '2/1', 3191)).toMatchObject({
    status: 502, body: { code: 'device_not_available' }
  })
  await page.goto(`${base('live')}/unit/2/1`)
  await settled(page)
  // not supported: the point has no row at all on its page
  await expect(page.locator('tr[data-datapoint="3106"]')).toBeVisible()
  await expect(page.locator('tr[data-datapoint="3191"]')).toHaveCount(0)
  // The connection stays unavailable during retries and background reads until the recovery below.
  await fake('drop', 'POST', { count: 1_000_000, path: '/5/1/datapoints/4801' })
  await page.goto(`${base('live')}/unit/5/1`)
  await settled(page)
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await openPage(page, 'Fehler')
  await expect(page).toHaveURL(/\/errors$/)
  await expect(page.getByRole('heading', { level: 1, name: 'Fehler' })).toBeVisible()
  const notSupported = page.locator('table.problems tr[data-unit="controller"][data-datapoint="1106"]')
  await expect(notSupported).toContainText('Der SmartGuard stellt diesen Datenpunkt auf dieser Anlage nicht bereit (Status 416).')
  await expect(notSupported).not.toContainText('abgelehnt')
  await expect(page.locator('table.problems tr[data-unit="2/1"][data-datapoint="3191"]')).toHaveAttribute('data-code', 'device_not_available')
  await expect(page.locator('table.problems tr[data-unit="5/1"][data-datapoint="4801"]')).toContainText('Der SmartGuard ist nicht erreichbar')
  // a read that succeeds later takes the datapoint off the list
  await fake('drop', 'POST', { count: 0 })
  await page.goto(`${base('live')}/unit/5/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="4801"] .reading')).toHaveAttribute('data-state', 'ok')
  await page.goto(`${base('live')}/errors`)
  await expect(page.locator('table.problems tr[data-datapoint]').first()).toBeVisible()
  await expect(page.locator('table.problems tr[data-datapoint="4801"]')).toHaveCount(0)
  await expect(page.locator('table.problems tr[data-datapoint="1106"]')).toHaveCount(1)
})

const dictionary = (code: string): Record<string, string> => JSON.parse(readFileSync(`crates/i18n/${code}.json`, 'utf8'))
const helpPages = [
  { path: '/controller', kind: 'controller' },
  { path: '/unit/1/1', kind: 'circuit' },
  { path: '/unit/1/2', kind: 'circuit' },
  { path: '/unit/2/1', kind: 'heating_buffer' },
  { path: '/unit/3/1', kind: 'hot_water' },
  { path: '/unit/4/1', kind: 'cooling_buffer' },
  { path: '/unit/5/1', kind: 'circulation' },
  ...[1002, 1003, 1004, 1005, 1007, 1008, 1009].map((model) => ({ path: `/unit/${model}/1`, kind: 'heat_pump' }))
]

test('F3 every datapoint with a help text has an (i) button that opens it in the language of the user, and no other has one', async ({ page }) => {
  const german = dictionary('de')
  const english = dictionary('en')
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
  await fake('values', 'POST', { unit: '1/2', id: 5804, value: true })
  await loggedIn(page, 'live')
  // the simulator answers 1106 with 416, which takes its row away; here the device offers it
  await chooseLevel(page, 'expert')
  await fake('status', 'POST', { unit: 'controller', id: 1106 })
  await expect.poll(async () => (await observedDatapoint(page, 'live', 'controller', 1106)).status).toBe(200)
  const opened = new Set<string>()
  for (const { path, kind } of helpPages) {
    await page.goto(`${base('live')}${path}`)
    await settled(page)
    for (const row of await page.locator('tr[data-datapoint]').all()) {
      const key = `help.${kind}.${await row.getAttribute('data-datapoint')}`
      const button = row.locator('button.help')
      if (!(key in german)) {
        await expect(button, `${path}: no help text ${key}, no button`).toHaveCount(0)
        continue
      }
      await expect(button, `${path}: the button of ${key}`).toHaveCount(1)
      const identifier = row.locator('.help-attachment > small.id')
      await expect(identifier).toHaveText((await row.getAttribute('data-datapoint'))!)
      expect(await identifier.evaluate(element => element.nextElementSibling?.matches('button.help'))).toBe(true)
      await expect(button).toHaveAttribute('aria-label', /^Hilfe zu «.+»$/)
      await expect(button).toHaveAttribute('aria-expanded', 'false')
      await button.click()
      await expect(button).toHaveAttribute('aria-expanded', 'true')
      await expect(helpBlocks(page.locator('.popover:not([hidden])')), key).toHaveText(helpParts(german[key]))
      await page.keyboard.press('Escape')
      await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)
      opened.add(key)
    }
  }
  // a key shared by several models is opened on each of them; the set names a key no page reaches
  expect([...opened].sort(), 'every help text of the dictionary is reached through a page').toEqual(Object.keys(german).filter((k) => /^help\.[a-z_]+\.\d+$/.test(k)).sort())
  // the language of the user, by keyboard, and a click elsewhere closes it
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  await chooseLanguage(page, 'en')
  const button = page.locator('tr[data-datapoint="5201"] button.help')
  await expect(button).toHaveAccessibleName(english['ui.popover.help_for'].replace('{name}', english['dp:Raumtemperatur SOLL Heizen']))
  await button.focus()
  await page.keyboard.press('Enter')
  const text = page.locator('.popover:not([hidden]) .help-text')
  await expect(helpBlocks(page.locator('.popover:not([hidden])'))).toHaveText(helpParts(english['help.circuit.5201']))
  // the popover stands in the bold row head: the name it explains is bold, its text is not
  await expect(page.locator('.popover:not([hidden]) .help-title')).toHaveCSS('font-weight', '600')
  for (const weight of await helpBlocks(page.locator('.popover:not([hidden])')).evaluateAll((els) => els.map((e) => getComputedStyle(e).fontWeight))) {
    expect(weight, 'the help text is set in the weight of body text').toBe('400')
  }
  await expectInView(page, page.locator('.popover:not([hidden])'), 'the help text')
  await page.locator('section.unit .device-heading').getByRole('status').click()
  await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)
  await button.focus()
  await page.keyboard.press('Enter')
  await expect(text).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(text).toHaveCount(0)
  await expect(button).toBeFocused()
  await button.press('Enter')
  const popup = page.locator('.popover:not([hidden])')
  const close = popup.getByRole('button', { name: 'Close', exact: true })
  await expect(close.locator('svg[aria-hidden="true"]')).toBeVisible()
  await close.press('Enter')
  await expect(popup).toHaveCount(0)
  await expect(button).toBeFocused()
})

test('F3 a link of a help text leads to the setting it names on the same part, and a page address with the row does the same', async ({ page }) => {
  const german = dictionary('de')
  expect(helpTokens(german['help.circuit.1001']), 'help.circuit.1001 names the room-temperature correction').toContain('dp:5203')
  await openUnit(page, '/unit/1/1')
  const name = (await page.locator('tr[data-datapoint="5203"] th .name').textContent())?.trim() ?? ''
  expect(name).not.toBe('')
  await page.locator('tr[data-datapoint="1001"] button.help').click()
  const link = page.locator('.popover:not([hidden]) .help-text a[data-datapoint="5203"]')
  await expect(link, 'the link names the setting as its row does').toHaveText(name)
  await link.click()
  await expect(page.locator('.popover:not([hidden])'), 'following the link closes the help').toHaveCount(0)
  const row = page.locator('#dp-5203')
  await expect(row).toHaveAttribute('data-revealed', 'true')
  await expect(amountField(row), 'the field of the setting has the focus').toBeFocused()
  await expectInView(page, row.locator('th'), 'the row of the setting')
  await expect(row).not.toHaveAttribute('data-revealed', 'true', { timeout: 5000 })
  // the address with the row, as a link from another page leads here
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await page.goto(`${base('live')}/unit/1/1#dp-5203`)
  // the mark lasts two seconds from the arrival, whatever the other rows still read
  await expect(page.locator('#dp-5203')).toHaveAttribute('data-revealed', 'true')
  await expect(amountField(page.locator('#dp-5203'))).toBeFocused()
  await settled(page)
  await expect(page.locator('#dp-5203')).not.toHaveAttribute('data-revealed', 'true', { timeout: 5000 })
  // the page «Raumtemperatur» of the help of a circuit: the section of the same circuit
  expect(helpTokens(german['help.circuit.1001'])).toContain('page:temperature')
  await page.goto(`${base('live')}/unit/1/2`)
  await settled(page)
  await page.locator('tr[data-datapoint="1001"] button.help').click()
  const section = page.locator('.popover:not([hidden]) .help-text a[data-page="temperature"]')
  await expect(section).toHaveText('Temperaturanpassung')
  await expect(section).toHaveAttribute('href', /\/temperature#shift-1-2$/)
  await section.click()
  await expect(page).toHaveURL(/\/temperature#shift-1-2$/)
  await expect(page.locator('#shift-1-2')).toHaveAttribute('data-revealed', 'true')
  await expectInView(page, page.locator('#shift-1-2'), 'the section of circuit 60')
})

test('F3 a help text names a setting the installation does not offer without a link', async ({ page }) => {
  await openUnit(page, '/unit/1/1')
  const name = (await page.locator('tr[data-datapoint="5203"] th .name').textContent())?.trim() ?? ''
  // the device answers 5203 with 416: its row leaves the page, the help names it as text
  await fake('status', 'POST', { unit: '1/1', id: 5203, status: 416 })
  await expect.poll(() => observedDatapoint(page, 'live', '1/1', 5203)).toMatchObject({
    status: 502, body: { code: 'device_not_available' }
  })
  await page.reload()
  await settled(page)
  await expect(page.locator('tr[data-datapoint="5203"]')).toHaveCount(0)
  await page.locator('tr[data-datapoint="1001"] button.help').click()
  const text = page.locator('.popover:not([hidden]) .help-text')
  await expect(text).toContainText(name)
  await expect(text.locator('a[data-datapoint="5203"]')).toHaveCount(0)
})

test('F3 the help text of a datapoint stays in view on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 700 })
  await openUnit(page, '/unit/1/1')
  const button = page.locator('tr[data-datapoint="5201"] button.help')
  await button.click()
  const panel = page.locator('.popover:not([hidden])')
  await expect(panel).toHaveCount(1)
  await expectInView(page, panel, 'the help text')
})

test('F6 F28 F32 on a phone the cards stand in one column and the reading fits below its heading', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 900 })
  await loggedIn(page, 'live')
  await overviewDrawn(page)
  await expect(page.locator('section.board .board-cards')).toHaveAttribute('data-row', 'dashboard')
  // every card of every row takes the whole width of its row: one column
  const rows = await page.locator('section.board .board-cards > .plot-grid').evaluateAll((all) => all.map((row) => {
    const style = getComputedStyle(row)
    const paddingLeft = parseFloat(style.paddingLeft)
    const left = row.getBoundingClientRect().left + row.clientLeft + paddingLeft
    return {
      row: row.getAttribute('data-card-group'),
      width: row.clientWidth - paddingLeft - parseFloat(style.paddingRight),
      slots: Array.from(row.querySelectorAll(':scope > .slot')).map((slot) => {
        const bounds = slot.getBoundingClientRect()
        return { key: slot.getAttribute('data-card'), left: bounds.left - left, width: bounds.width }
      })
    }
  }))
  expect(rows.map(group => group.row)).toEqual(['values', 'history'])
  expect(rows.every(group => group.slots.length > 0)).toBe(true)
  for (const row of rows) {
    for (const slot of row.slots) {
      expect(Math.abs(slot.left), `${slot.key} starts at the start of the row ${row.row}`).toBeLessThanOrEqual(1)
      expect(Math.abs(slot.width - row.width), `${slot.key} spans the row ${row.row}`).toBeLessThanOrEqual(1)
    }
  }
  await expect(card(page, 'cost')).toHaveCount(0)
  for (const key of ['outdoor', 'hot_water']) {
    const tile = card(page, key)
    const reading = tile.locator('.reading-primary > .value')
    const name = await boxOf(tile.getByRole('heading', { level: 3 }))
    const value = await boxOf(reading)
    expect(name.y + name.height, `the reading of ${key} has its own content area below the heading`).toBeLessThanOrEqual(value.y + 1)
    const cardBox = await boxOf(tile)
    const menu = await boxOf(tile.locator('[data-chart-menu]'))
    const grip = await boxOf(tile.locator('[data-chart-grip]'))
    expect(value.x + value.width).toBeLessThanOrEqual(cardBox.x + cardBox.width)
    expect(value.x).toBeGreaterThanOrEqual(cardBox.x)
    expect(menu.x + menu.width).toBeLessThanOrEqual(grip.x + 1)
    expect(grip.x + grip.width).toBeLessThanOrEqual(cardBox.x + cardBox.width)
    expect(await reading.evaluate(e => parseFloat(getComputedStyle(e).fontSize))).toBeGreaterThan(await tile.locator('h3').evaluate(e => parseFloat(getComputedStyle(e).fontSize)))
  }
  expect(await clippedFindings(page, 'section.board')).toEqual([])
  // the rows stand on the screen in the order of the document
  const tops = await page.locator('.plot-grid > .slot').evaluateAll((els) => els.map((e) => e.getBoundingClientRect().top))
  expect(tops, 'the document has the order of the screen').toEqual([...tops].sort((a, b) => a - b))
})

test('F4 the model instances are grouped by model in details, and every instance stays reachable', async ({ page }) => {
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/system`)
  await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
  const models = page.locator('details.model')
  await expect(models).toHaveCount(7)
  await expect(page.locator('details.model[open]')).toHaveCount(0)
  await expect(page.locator('details.model a')).toHaveCount(63)
  await expect(page.locator('details.model a').first()).toBeHidden()
  await expect(page.locator('.system-inventory .system-unit-card')).toHaveCount(2)
  await expect(page.locator('.system-inventory table.units.enabled')).toBeVisible()
  await expect(page.locator('.system-inventory table.units.disabled')).toBeVisible()
  await expect(page.locator('.system-tools section.recorder')).toBeVisible()
  await expect(page.locator('.system-tools section.export')).toBeVisible()
  for (const model of await models.all()) {
    const subsystem = await model.getAttribute('data-model')
    await model.locator('summary').click()
    const links = model.locator('a')
    await expect(links).toHaveCount(9)
    for (let i = 1; i <= 9; i++) {
      const link = links.nth(i - 1)
      await expect(link).toBeVisible()
      await expect(link).toHaveAttribute('href', `/unit/${subsystem}/${i}`)
    }
    await model.locator('summary').click()
    await expect(links.first()).toBeHidden()
  }
})

for (const width of [1280, 400]) {
  test(`F7 F30 the labels of the charts do not touch each other and stay inside their cards at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'postgres')
    await overviewDrawn(page)
    await expect(card(page, 'chart:curve:1/1').locator('circle.dot').first()).toBeVisible()
    expect(await overlapFindings(page, 'figure.chart')).toEqual([])
    expect(await clippedFindings(page, 'figure.chart')).toEqual([])
  })
}
