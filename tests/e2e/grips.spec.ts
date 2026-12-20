import { expect, test, type Locator, type Page, type Route } from '@playwright/test'
import { base, card, loggedIn, reset, resetView, uncachedSession } from './stack'

async function centre (element: Locator) {
  const rect = await element.boundingBox()
  if (!rect) throw new Error('The control has no visible rectangle')
  return { x: Math.round(rect.x + rect.width / 2), y: Math.round(rect.y + rect.height / 2) }
}

const mainScrollTop = (page: Page) => page.locator('.app-main').evaluate(el => el.scrollTop)

async function lastSavedChart (page: Page): Promise<string | undefined> {
  const response = await page.request.get(base('postgres') + '/api/view')
  expect(response.ok()).toBe(true)
  const { layout } = await response.json()
  return layout?.order?.dashboard?.filter((key: string) => key.startsWith('chart:')).at(-1)
}

async function holdRecordedHistory (initial: Page) {
  await expect(card(initial, 'chart:outdoor').locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
  // Stop the previous overview's polling before holding any request for the new page.
  await initial.goto('about:blank')
  const context = await uncachedSession(initial)
  const page = await context.newPage()
  let openGate!: () => void
  let received!: () => void
  let released = false
  const pending = new Set<Promise<void>>()
  const gate = new Promise<void>(ready => { openGate = ready })
  const waiting = new Promise<void>(ready => { received = ready })
  const release = () => {
    released = true
    openGate()
  }
  const deliver = async (route: Route) => {
    const answer = await route.fetch()
    received()
    await gate
    await route.fulfill({ response: answer })
  }
  await page.route('**/api/history?**', async route => {
    if (released) {
      await route.continue()
      return
    }
    const delivery = deliver(route)
    pending.add(delivery)
    try { await delivery }
    finally { pending.delete(delivery) }
  })
  const finish = async () => {
    release()
    try { await Promise.all(pending) }
    finally { await context.close() }
  }
  return { page, waiting, release, finish }
}

test.beforeEach(async ({ page }) => { await reset(); await loggedIn(page, 'postgres'); await resetView(page, 'postgres'); await page.reload() })
test.afterEach(async ({ page }) => { if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres') })

test('F28 the first card follows the grip to the last row by edge scrolling and stays there after reload', async ({ page }) => {
  const height = 800
  await page.setViewportSize({ width: 390, height })
  const board = page.locator('.board-cards > .plot-grid[data-card-group="history"]')
  const order = () => board.locator(':scope > [data-card]').evaluateAll(items => items.map(item => item.getAttribute('data-card')!))
  const source = card(page, 'chart:outdoor')
  const target = card(page, 'chart:timeline')
  await expect(target).toBeAttached()
  const handle = source.locator('[data-chart-grip]')
  await handle.hover()
  const start = await centre(handle)
  await page.mouse.down()
  try {
    await expect(source).toHaveAttribute('data-dragging', '')
    // A real edge gesture scrolls the board while the pointer stays down.
    const x = Math.round((await centre(target)).x)
    await page.mouse.move(x, height - 8, { steps: 10 })
    await expect.poll(() => mainScrollTop(page), { timeout: 20_000 }).toBeGreaterThan(height)
    await expect.poll(async () => {
      const rect = await target.boundingBox()
      return rect !== null && rect.y + rect.height <= height
    }, { timeout: 25_000 }).toBe(true)
    // Follow the visible lower edge across any incoming reading until it is marked.
    await expect(async () => {
      const rect = (await target.boundingBox())!
      const finish = { x: Math.round(rect.x + rect.width * .75), y: Math.round(rect.y + rect.height * .8) }
      expect(finish.y).toBeGreaterThan(0)
      expect(finish.y).toBeLessThan(height)
      await page.mouse.move(finish.x, finish.y, { steps: 4 })
      await expect(target).toHaveAttribute('data-drop-target', 'after', { timeout: 700 })
      const held = await centre(handle)
      expect(Math.max(Math.abs(held.x - finish.x), Math.abs(held.y - finish.y))).toBeLessThan(2)
      expect(Math.abs(start.y - finish.y)).toBeGreaterThan(10)
    }).toPass({ timeout: 8000 })
  } finally { await page.mouse.up() }
  await expect.poll(async () => (await order()).at(-1)).toBe('chart:outdoor')
  await expect.poll(() => lastSavedChart(page)).toBe('chart:outdoor')
  await page.reload()
  await expect.poll(async () => (await order()).at(-1)).toBe('chart:outdoor')
})

test('F28 F30 selected readings use the same grip inside the chart dialog and save their order after reload', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 700 })
  await page.locator('[data-board-action=add]').click()
  const dialog = page.getByRole('dialog')
  const title = 'Temperaturen nach Messstelle'
  await dialog.getByRole('textbox', { name: 'Titel', exact: true }).fill(title)
  const group = dialog.locator('fieldset[data-series-group="1/1"]')
  const toggle = group.locator('button[aria-expanded]')
  if (await toggle.getAttribute('aria-expanded') === 'false') await toggle.click()
  const keys = await group.locator('[data-option] input').evaluateAll(nodes => nodes.map(node => (node as HTMLInputElement).value))
  expect(keys.length).toBeGreaterThan(6)
  for (const key of keys) await group.locator('input[value="' + key + '"]').check()
  const list = dialog.locator('ol.chart-editor-selected')
  const source = list.locator('[data-chosen-series="' + keys[0] + '"]')
  const target = list.locator('[data-chosen-series="' + keys.at(-1) + '"]')
  const handle = source.locator('[data-chart-grip]')
  const chosen = () => list.locator('[data-chosen-series]').evaluateAll(xs => xs.map(x => x.getAttribute('data-chosen-series')!))
  await expect.poll(chosen).toEqual(keys)
  // Returning to the original row near its neighbour must cancel the move.
  await handle.hover()
  const original = (await source.boundingBox())!
  const neighbour = list.locator('[data-chosen-series]').nth(1)
  const there = await centre(neighbour)
  await page.mouse.down()
  try {
    await page.mouse.move(there.x, there.y, { steps: 5 })
    await expect(neighbour).toHaveAttribute('data-drop-target', 'after')
    await page.mouse.move(there.x, original.y + original.height - 3, { steps: 4 })
    await expect(list.locator('[data-drop-target]')).toHaveCount(0)
  } finally { await page.mouse.up() }
  await expect.poll(chosen).toEqual(keys)
  const scroller = dialog.locator('.chart-editor-pane:has(ol) :is(.chart-editor-selection-scroll, ol)').first()
  const initialHeight = await scroller.evaluate(el => el.scrollHeight)
  expect(initialHeight - await scroller.evaluate(el => el.clientHeight)).toBeGreaterThan(50)
  const moved = [...keys.slice(1), keys[0]]
  for (const cancel of [true, false]) {
    await handle.hover()
    await page.mouse.down()
    try {
      await expect(source).toHaveAttribute('data-dragging', '')
      const bounds = (await scroller.boundingBox())!
      await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height - 3, { steps: 6 })
      await expect.poll(() => scroller.evaluate(el => el.scrollTop + el.clientHeight), { timeout: 15_000 }).toBeGreaterThanOrEqual(initialHeight - 1)
      expect(await scroller.evaluate(el => el.scrollHeight)).toBe(initialHeight)
      const r = (await target.boundingBox())!
      const x = r.x + r.width / 2
      const y = r.y + .8 * r.height
      expect(y).toBeGreaterThan(bounds.y)
      expect(y).toBeLessThan(bounds.y + bounds.height)
      await page.mouse.move(x, y, { steps: 3 })
      expect(await target.evaluate((row, point) => row.contains(document.elementFromPoint(point.x, point.y)), { x, y })).toBe(true)
      await expect(target).toHaveAttribute('data-drop-target', 'after')
      if (cancel) await page.keyboard.press('Escape')
    } finally { await page.mouse.up() }
    await expect(dialog).toBeVisible()
    await expect(list.locator('[data-dragging], [data-drop-target]')).toHaveCount(0)
    await expect.poll(chosen).toEqual(cancel ? keys : moved)
  }
  await dialog.getByRole('button', { name: 'Grafik hinzufügen', exact: true }).click()
  const tile = page.locator('.slot').filter({ has: page.getByRole('heading', { name: title, exact: true }) })
  await expect(tile).toBeVisible()
  const cardKey = (await tile.getAttribute('data-card'))!
  await expect.poll(async () => (await (await page.request.get(base('postgres') + '/api/view')).json()).layout?.custom?.[cardKey]).toEqual(moved)
  await page.reload()
  await tile.locator('[data-chart-menu]').click()
  await tile.locator('[data-board-action=configure]').click()
  await expect.poll(chosen).toEqual(moved)
  await page.setViewportSize({ width: 390, height: 700 })
  const first = list.locator('[data-chosen-series="' + moved[0] + '"]')
  const last = list.locator('[data-chosen-series="' + moved.at(-1) + '"]')
  await first.locator('[data-chart-grip]').hover()
  const modal = (await dialog.boundingBox())!
  const geometry = (el: Element) => ({
    top: el.scrollTop,
    height: el.scrollHeight,
    rows: Array.from(el.querySelectorAll('[data-chosen-series]'), row => row.getBoundingClientRect().height),
  })
  const before = await dialog.evaluate(geometry)
  await page.mouse.down()
  try {
    await expect(first).toHaveAttribute('data-dragging', '')
    await page.mouse.move(modal.x + modal.width / 2, modal.y + modal.height - 4, { steps: 6 })
    await expect.poll(() => dialog.evaluate(el => el.scrollTop)).toBeGreaterThan(before.top)
    await expect.poll(async () => (await last.boundingBox())!.y + (await last.boundingBox())!.height, { timeout: 15_000 }).toBeLessThan(modal.y + modal.height)
    const during = await dialog.evaluate(geometry)
    expect(during.height).toBe(before.height)
    expect(during.rows).toEqual(before.rows)
    const row = (await last.boundingBox())!
    await page.mouse.move(row.x + row.width / 2, row.y + .8 * row.height, { steps: 3 })
    await expect(last).toHaveAttribute('data-drop-target', 'after')
  } finally { await page.mouse.up() }
  await expect.poll(chosen).toEqual([...moved.slice(1), moved[0]])
})

test('F28 arriving chart histories preserve the hovered last row until a long drag ends', async ({ page: initial }) => {
  await initial.setViewportSize({ width: 390, height: 850 })
  const { page, waiting, release, finish } = await holdRecordedHistory(initial)
  try {
    await page.goto(base('postgres'))
    await waiting
    const source = card(page, 'chart:outdoor')
    const last = card(page, 'chart:timeline')
    const grip = source.locator('[data-chart-grip]')
    await expect(last).toBeAttached()
    await expect(grip).toBeEnabled()
    await grip.hover()
    await page.mouse.down()
    try {
      await expect(source).toHaveAttribute('data-dragging', '')
      await page.mouse.move(175, 841, { steps: 6 })
      await expect.poll(async () => {
        const box = (await last.boundingBox())!
        return box.y + box.height < 850
      }, { timeout: 25000 }).toBe(true)
      const b = (await last.boundingBox())!
      const x = Math.round(b.x + b.width * .7)
      const y = Math.min(775, Math.round(b.y + b.height * .8))
      await page.mouse.move(x,y)
      await expect(last).toHaveAttribute('data-drop-target','after')
      const toolbar = page.locator('.overview .page-head')
      await expect(toolbar.locator('.source')).toBeVisible()
      const paintDrag = () => page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      const viewport = () => page.locator('.app-main').evaluate(el => {
        const { top, right, bottom, left, width, height } = el.getBoundingClientRect()
        const bounds = (element: Element | null) => element?.getBoundingClientRect().toJSON()
        const history = el.querySelector<HTMLElement>('.board-group[data-card-group="history"]')!
        const target = history.querySelector<HTMLElement>('[data-card="chart:timeline"]')!
        const gridStyle = getComputedStyle(history)
        const targetStyle = getComputedStyle(target)
        return {
          scrollTop: el.scrollTop,
          scrollHeight: el.scrollHeight,
          clientHeight: el.clientHeight,
          rect: { top, right, bottom, left, width, height },
          overflowAnchor: getComputedStyle(el).getPropertyValue('overflow-anchor'),
          toolbar: el.querySelector('.overview .page-head')!.getBoundingClientRect().height,
          valuesGroup: bounds(el.querySelector('.board-group[data-card-group="values"]')),
          historyGroup: bounds(history),
          historyScrollTop: history.scrollTop,
          historyRows: gridStyle.gridTemplateRows,
          heldRows: history.style.getPropertyValue('--board-drag-rows'),
          rowGap: gridStyle.rowGap,
          target: target.getBoundingClientRect().y,
          targetOffset: target.offsetTop,
          targetTranslate: targetStyle.translate,
          targetTransform: targetStyle.transform,
          previous: bounds(target.previousElementSibling),
        }
      })
      // The pointer has left the scroll edge. Let the drag's animation frame settle.
      await paintDrag()
      const before = await viewport()
      await expect(source.locator('path.series[d*="L"]')).toHaveCount(0)
      release()
      await expect(source.locator('path.series[d*="L"]').first()).toBeAttached()
      await expect(async () => {
        const after = await viewport()
        const geometry = JSON.stringify({ before, after })
        expect(after.scrollTop, geometry).toBe(before.scrollTop)
        expect(Math.abs(before.target - after.target), geometry).toBeLessThan(2)
        expect(Math.abs(before.toolbar - after.toolbar), geometry).toBeLessThan(2)
      }).toPass({ timeout: 5_000 })
      expect(await page.evaluate(({x,y}) => document.elementFromPoint(x,y)?.closest('[data-card]')?.getAttribute('data-card'), {x,y})).toBe('chart:timeline')
      await expect(last).toHaveAttribute('data-drop-target','after')
    } finally { await page.mouse.up() }
    await expect.poll(() => lastSavedChart(page)).toBe('chart:outdoor')
  } finally { await finish() }
})

test('F28 a grip under the pointer remains pressable as the first chart history arrives', async ({ page: initial }) => {
  await initial.setViewportSize({ width: 1280, height: 800 })
  const { page, waiting, release, finish } = await holdRecordedHistory(initial)
  try {
    await page.goto(base('postgres'))
    await waiting
    const tile = card(page, 'chart:timeline')
    const grip = tile.locator('[data-chart-grip]')
    await expect(grip).toBeEnabled()
    await grip.hover()
    const point = await centre(grip)
    const hit = () => grip.evaluate((element, { x, y }) => element.contains(document.elementFromPoint(x, y)), point)
    expect(await hit()).toBe(true)
    await expect(card(page, 'chart:outdoor').locator('path.series[d*="L"]')).toHaveCount(0)
    release()
    await expect(card(page, 'chart:outdoor').locator('path.series[d*="L"]').first()).toBeAttached()
    expect(await hit()).toBe(true)
    await page.mouse.down()
    try { await expect(tile).toHaveAttribute('data-dragging', '') }
    finally { await page.mouse.up() }
  } finally { await finish() }
})
