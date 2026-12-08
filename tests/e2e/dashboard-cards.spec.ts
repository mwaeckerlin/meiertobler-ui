import { expect, test, type Locator, type Page } from '@playwright/test'
import { base, card, csrf, fake, loggedIn, reset, resetView } from './stack'

const order = (page: Page) => page.locator('.board-cards[data-row="dashboard"] > .slot').evaluateAll(slots =>
  slots.map(slot => slot.getAttribute('data-card')!))
const savedOrder = async (page: Page) => (await (await page.request.get(base('postgres') + '/api/view')).json()).layout?.order?.dashboard
const actions = (slot: Locator) => slot.locator('.card-heading')
test.beforeEach(async () => { await reset() })
test.afterEach(async ({ page }) => { if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres') })

test('F28 readings and charts have one card heading with the same menu and movement controls', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  const slots = page.locator('.board-cards[data-row="dashboard"] > .slot')
  await expect(card(page, 'chart:outdoor')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Übersicht anpassen', exact: true })).toHaveCount(0)
  for (const slot of await slots.all()) {
    await expect(slot).toHaveAttribute('data-card-id', (await slot.getAttribute('data-card'))!)
    const heading = actions(slot)
    await expect(heading).toHaveCount(1)
    await expect(heading.getByRole('heading')).toHaveCount(1)
    await expect(heading.locator('[data-chart-menu]')).toHaveAccessibleName(/\S/)
    await expect(heading.locator('[data-chart-grip]')).toHaveAccessibleName(/\S/)
    expect(await heading.evaluate(el => {
      const menu = el.querySelector('[data-chart-menu]')!.getBoundingClientRect()
      const grip = el.querySelector('[data-chart-grip]')!.getBoundingClientRect()
      return menu.right <= grip.left + 1 && Math.abs((menu.top + menu.bottom - grip.top - grip.bottom) / 2) <= 2
    })).toBe(true)
  }
  const commonActions: string[][] = []
  for (const [key, title] of [['outdoor', 'Aussen am Eingang'], ['chart:outdoor', 'Temperaturverlauf Eingang']] as const) {
    const slot = card(page, key)
    const menu = actions(slot).locator('[data-chart-menu]')
    await menu.click()
    await expect(menu).toHaveAttribute('aria-expanded', 'true')
    const panel = slot.locator('.chart-options .popover:not([hidden])')
    commonActions.push(await panel.locator('[data-board-action], [data-chart-table]').evaluateAll(elements =>
      elements.map(el => el.getAttribute('data-board-action') || 'table').sort()))
    await expect(panel.locator('.popover-close')).toHaveCount(0)
    await expect(panel.getByRole('link')).toHaveCount(0)
    await expect(panel.getByRole('button',{name:'Bearbeiten',exact:true})).toBeVisible()
    await expect(panel.locator('[data-chart-table]')).toBeVisible()
    await panel.locator('[data-chart-table]').click()
    const table = panel.getByRole('table')
    await expect(table).toBeVisible()
    if (key === 'chart:outdoor') {
      await expect(table.getByRole('columnheader').first()).toHaveText('Zeit')
      await expect(table.locator('tbody tr').first()).toContainText(/\d/)
    } else {
      await expect(table.locator('tbody')).toContainText('Aussentemperatur')
      await expect(table.locator('tbody')).toContainText(/\d[.,]\d\s*°C/)
    }
    await panel.locator('[data-chart-series]').click()
    await expect(panel.locator('[data-chart-table]')).toBeVisible()
    await menu.click()
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await menu.click()
    const remove = slot.locator('[data-board-action="remove"]')
    await expect(remove).toBeVisible()
    await page.getByRole('heading',{name:'Übersicht',exact:true,level:1}).click()
    await expect(menu).toHaveAttribute('aria-expanded','false')
    await actions(slot).locator('[data-board-action="rename"]').click()
    const input = slot.locator('[data-chart-title-input]')
    await input.fill(title)
    await input.press('Enter')
    await expect(actions(slot).getByRole('heading')).toHaveText(title)
    await expect(actions(slot).locator('[data-chart-grip]')).toHaveAccessibleName(new RegExp(title))
    await expect.poll(async () => (await (await page.request.get(base('postgres') + '/api/view')).json()).layout?.titles?.[key]).toBe(title)
    await page.reload()
    await expect(actions(slot).getByRole('heading')).toHaveText(title)
  }
  expect(commonActions).toEqual(Array(2).fill(['configure', 'remove', 'table']))
  const outdoor = card(page, 'outdoor')
  await actions(outdoor).locator('[data-chart-menu]').click()
  await outdoor.locator('[data-board-action="configure"]').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('searchbox').fill('1/1/1001')
  const extra = dialog.locator('input[value="1/1/1001"]')
  await extra.check()
  await expect.poll(async () => {
    const view = await (await page.request.get(base('postgres') + '/api/view')).json()
    return view.layout?.chart_series?.outdoor
  }).toContain('1/1/1001')
  await page.keyboard.press('Escape')
  await page.reload()
  await expect(outdoor.locator('.card-body')).toContainText('Vorlauftemperatur')
  await expect(outdoor.locator('svg.plot')).toHaveCount(0)
  const display = outdoor.locator('.card-body dl')
  await expect(display.locator('dd').filter({ hasText: /°C/ })).toHaveCount(2)
  const names = await display.locator('dt').allInnerTexts()
  const values = await display.locator('dd').allInnerTexts()
  await actions(outdoor).locator('[data-chart-menu]').click()
  await outdoor.locator('[data-chart-table]').click()
  const rows = outdoor.locator('.chart-options tbody tr')
  await expect(rows).toHaveCount(names.length)
  for (const [i, name] of names.entries()) {
    await expect(rows.nth(i)).toContainText(name)
    await expect(rows.nth(i)).toContainText(values[i])
  }
  await page.keyboard.press('Escape')
  const circuit = card(page, 'circuit:1/1')
  await actions(circuit).locator('[data-chart-menu]').click()
  const panel = circuit.locator('.popover:not([hidden])')
  await expect(panel.getByRole('button', { name: 'Bearbeiten', exact: true })).toBeVisible()
  await expect(panel.getByRole('link')).toHaveCount(0)
  await actions(circuit).locator('[data-chart-menu]').click()
  const link = circuit.locator('.metric-pair[data-series="1/1/1001"] a')
  await expect(link).toHaveAttribute('href', /\/unit\/1\/1#dp-1001$/)
  await link.click()
  await expect(page).toHaveURL(/\/unit\/1\/1#dp-1001$/)
})

test('F28 the pump table reads live values only while open and opens again with current readings', async ({ page }) => {
  await fake('values', 'POST', { unit: '1007/1', id: 1050, value: 31 })
  await loggedIn(page, 'live')
  const pump = card(page, 'pump:1007/1')
  const menu = actions(pump).locator('[data-chart-menu]')
  const table = pump.locator('.chart-options table')
  const heating = pump.locator('.metric-pair[data-series="1007/1/1050"] .metric-number')
  const names = ['Heizleistung', 'Stromverbrauch', 'Wärmeleistung pro kW Strom']
  await expect(heating).toHaveText('31')
  await expect(pump.locator('dt')).toHaveText(names)
  await expect(pump.locator('.metric-number')).toHaveCount(3)
  await menu.click()
  await expect(table).toHaveCount(0)
  await pump.locator('[data-chart-table]').click()
  await expect(table.getByRole('rowheader')).toHaveText(names)
  const wattage = table.getByRole('row', { name: /Heizleistung/ }).locator('.metric-number')
  await expect(wattage).toHaveText('31')
  await fake('values', 'POST', { unit: '1007/1', id: 1050, value: 34 })
  await expect(wattage).toHaveText('34', { timeout: 60_000 })
  await pump.locator('[data-chart-series]').click()
  await expect(table).toHaveCount(0)
  await pump.locator('[data-chart-table]').click()
  await expect(wattage).toHaveText('34')
  await page.keyboard.press('Escape')
  await expect(table).toHaveCount(0)
  await expect(menu).toBeFocused()
  await fake('values', 'POST', { unit: '1007/1', id: 1050, value: 36 })
  await expect(heating).toHaveText('36', { timeout: 60_000 })
  await expect(pump.locator('.metric-number')).toHaveCount(3)
  await menu.press('Enter')
  await pump.locator('[data-chart-table]').press('Enter')
  await expect(wattage).toHaveText('36')
})

test('F28 keyboard focus follows card removal and the dashboard reset confirmation', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await expect(card(page, 'chart:timeline')).toBeVisible()
  const keep = ['outdoor', 'hot_water', 'cost']
  const hidden = (await order(page)).filter(key => !keep.includes(key))
  const save = await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { hidden, chosen: true } }
  })
  expect(save.ok()).toBe(true)
  await page.reload()
  await expect.poll(() => order(page)).toEqual(keep)
  const menu = (key: string) => actions(card(page, key)).locator('[data-chart-menu]')
  const remove = async (key: string) => {
    await menu(key).press('Enter')
    await card(page, key).getByRole('button', { name: 'Entfernen', exact: true }).press('Enter')
    await expect(card(page, key)).toHaveCount(0)
  }
  await remove('hot_water')
  await expect(menu('cost')).toBeFocused()
  await remove('cost')
  await expect(menu('outdoor')).toBeFocused()
  await remove('outdoor')
  const add = page.getByRole('button', { name: 'Kachel hinzufügen', exact: true })
  await expect(add).toBeFocused()
  await add.press('Enter')
  const dialog = page.getByRole('dialog')
  const resetLayout = dialog.getByRole('button', { name: 'Standard wiederherstellen' })
  const confirm = dialog.getByRole('alertdialog')
  const keepLayout = confirm.getByRole('button', { name: 'Abbrechen' })
  for (const key of ['Enter', 'Escape']) {
    await resetLayout.press('Enter')
    await expect(keepLayout).toBeFocused()
    await page.keyboard.press(key)
    await expect(confirm).toHaveCount(0)
    await expect(resetLayout).toBeFocused()
  }
  await resetLayout.press('Enter')
  await expect(keepLayout).toBeFocused()
  await confirm.getByRole('button', { name: 'Ersetzen' }).press('Enter')
  await expect(dialog).toHaveCount(0)
  await expect(add).toBeFocused()
  await expect(card(page, 'hot_water')).toBeVisible()
})

const box = async (item: Locator) => {
  const rect = await item.boundingBox()
  if (!rect) throw new Error('The card has no visible rectangle')
  return rect
}
type Point = { x: number, y: number }

test('F28 dropping in the free end of a board row inserts after its last card and dropping outside cancels', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  await loggedIn(page, 'postgres')
  const first = ['outdoor', 'hot_water', 'cost', 'chart:outdoor']
  expect((await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { chosen: true, order: { dashboard: first } } }
  })).ok()).toBe(true)
  await page.reload()
  const grid = page.locator('.board-cards[data-row="dashboard"]')
  const source = card(page, 'outdoor')
  const last = card(page, 'cost')
  const grip = source.locator('[data-chart-grip]')
  await expect(card(page, 'chart:outdoor')).toBeVisible()
  const original = await order(page)
  expect(original.slice(0, 4)).toEqual(first)
  for (const outside of [true, false]) {
    const [board, handle, lastTile, next] = await Promise.all([box(grid), box(grip), box(last), box(card(page, first[3]))])
    const right = lastTile.x + lastTile.width
    const gap = board.x + board.width - right
    expect(gap).toBeGreaterThan(lastTile.width / 2)
    expect(next.y).toBeGreaterThanOrEqual(lastTile.y + lastTile.height - 1)
    const blank = { x: Math.floor(right + gap / 2), y: Math.floor(lastTile.y + lastTile.height / 2) }
    expect(await grid.evaluate((el, p) => document.elementFromPoint(p.x, p.y) === el, blank)).toBe(true)
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
    await page.mouse.down()
    await page.mouse.move(blank.x, blank.y, { steps: 8 })
    await expect(last).toHaveAttribute('data-drop-target', 'after')
    if (outside) {
      const x = Math.floor(board.x) - 1
      expect(x).toBeGreaterThanOrEqual(0)
      await page.mouse.move(x, blank.y, { steps: 4 })
      await expect(grid.locator('[data-drop-target]')).toHaveCount(0)
    }
    await page.mouse.up()
    await expect(grid.locator('[data-dragging], [data-drop-target]')).toHaveCount(0)
    if (outside) {
      expect(await order(page)).toEqual(original)
      expect(await savedOrder(page)).toEqual(first)
    }
  }
  const moved = ['hot_water', 'cost', 'outdoor', ...original.slice(3)]
  await expect.poll(() => savedOrder(page)).toEqual(moved)
  await page.reload()
  await expect.poll(() => order(page)).toEqual(moved)
})

/** Delay the real discovery request after the first cached unit list triggers a device probe. */
async function duringDiscovery(page: Page, run: (start: () => Promise<void>, finish: () => Promise<void>) => Promise<void>) {
  let discovery = 0
  let resume!: () => void
  const held = new Promise<void>(done => { resume = done })
  let refreshStarted!: () => void, finishRefresh!: () => void
  const refreshing = new Promise<void>(done => { refreshStarted = done })
  const receiveRefresh = new Promise<void>(done => { finishRefresh = done })
  await page.route('**/api/units', async route => {
    const response = await route.fetch()
    if (++discovery === 1) {
      await route.fulfill({ response, headers: { ...response.headers(), 'x-smartguard-source': 'cache',
        'x-smartguard-observed-at': String(Math.floor(Date.now() / 1000) - 120), 'x-smartguard-error': 'device_unreachable' } })
    } else {
      refreshStarted()
      await receiveRefresh
      await route.fulfill({ response })
    }
  })
  await page.route('**/api/device/identity', async route => {
    const response = await route.fetch()
    await held
    await route.fulfill({ response })
  })
  try {
    await loggedIn(page, 'postgres')
    await run(async () => {
      resume()
      await refreshing
    }, async () => {
      const fresh = page.waitForResponse(response => new URL(response.url()).pathname === '/api/units')
      finishRefresh()
      expect((await fresh).ok()).toBe(true)
      expect(discovery).toBeGreaterThan(1)
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
    })
  } finally {
    resume()
    finishRefresh()
    await page.unrouteAll({ behavior: 'wait' })
  }
}

test('F28 an open card menu keeps its focus when the heating unit list is refreshed', async ({ page }) => {
  await duringDiscovery(page, async (start, finish) => {
    const tile = card(page, 'circuit:1/1')
    const menu = actions(tile).locator('[data-chart-menu]')
    await menu.click()
    const edit = tile.locator('.popover:not([hidden]) [data-board-action="configure"]')
    await edit.focus()
    for (const phase of [start, finish]) {
      await phase()
      await expect(menu).toHaveAttribute('aria-expanded', 'true')
      await expect(edit).toBeFocused()
    }
  })
})

test('F28 a dragged circuit remains attached to the pointer through a heating unit refresh', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  await duringDiscovery(page, async (start, finish) => {
    const source = card(page, 'circuit:1/1')
    const target = card(page, 'circuit:1/2')
    await expect(target).toBeVisible()
    const original = await order(page)
    const i = original.indexOf('circuit:1/1')
    expect(original[i + 1]).toBe('circuit:1/2')
    const grip = source.locator('[data-chart-grip]')
    await grip.scrollIntoViewIfNeeded()
    const [tile, handle, next] = await Promise.all([box(source), box(grip), box(target)])
    const from = { x: Math.round(handle.x + handle.width / 2), y: Math.round(handle.y + handle.height / 2) }
    const to = { x: Math.round(next.x + next.width / 2), y: Math.round(next.y + next.height / 2) }
    const heldTile = await source.elementHandle()
    if (!heldTile) throw new Error('The heating circuit tile has not been rendered')
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    try {
      await page.mouse.move(to.x, to.y, { steps: 8 })
      await expect(target).toHaveAttribute('data-drop-target', 'after')
      for (const phase of [start, finish]) {
        await phase()
        expect(await heldTile.evaluate(el => el.isConnected && el.hasAttribute('data-dragging'))).toBe(true)
        const current = await box(source)
        expect(Math.abs(current.x + from.x - tile.x - to.x)).toBeLessThan(2)
        expect(Math.abs(current.y + from.y - tile.y - to.y)).toBeLessThan(2)
        await expect(target).toHaveAttribute('data-drop-target', 'after')
      }
    } finally {
      await page.mouse.up()
      await heldTile.dispose()
    }
    const moved = [...original]
    moved.splice(i, 2, 'circuit:1/2', 'circuit:1/1')
    await expect.poll(() => savedOrder(page)).toEqual(moved)
    await page.reload()
    await expect.poll(() => order(page)).toEqual(moved)
  })
})

test('F28 F30 a held reading follows the pointer across a chart row through a live update, cancellation and reload', async ({ page, browserName }) => {
  const touch = browserName === 'chromium'
  await page.setViewportSize(touch ? { width: 430, height: 1000 } : { width: 1280, height: 1000 })
  await loggedIn(page, 'postgres')
  await page.goto(base('postgres') + '/system')
  const first = ['outdoor', 'hot_water', 'cost', 'chart:outdoor']
  expect((await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { chosen: true, order: { dashboard: first } } }
  })).ok()).toBe(true)

  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 8.6 })
  const reading = '**/api/units/controller/datapoints/1115'
  let release!: () => void
  let loaded!: () => void
  const blocked = new Promise<void>(done => { release = done })
  const received = new Promise<void>(done => { loaded = done })
  await page.route(reading, async route => {
    const response = await route.fetch()
    loaded()
    await blocked
    await route.fulfill({ response })
  })
  const cdp = touch ? await page.context().newCDPSession(page) : null
  const press = async (p: Point) => {
    if (cdp) await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [p] })
    else { await page.mouse.move(p.x, p.y); await page.mouse.down() }
  }
  const move = async (p: Point) => {
    if (cdp) await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [p] })
    else await page.mouse.move(p.x, p.y, { steps: 8 })
  }
  const end = async (cancel: boolean) => {
    if (cdp) await cdp.send('Input.dispatchTouchEvent', { type: cancel ? 'touchCancel' : 'touchEnd', touchPoints: [] })
    else { if (cancel) await page.keyboard.press('Escape'); await page.mouse.up() }
  }
  try {
    await page.goto(base('postgres'))
    await received
    const source = card(page, 'outdoor')
    const chart = card(page, 'chart:outdoor')
    const neighbor = card(page, 'hot_water')
    const grip = source.locator('[data-chart-grip]')
    await expect(grip).toBeVisible()
    const original = await order(page)
    expect(original.slice(0, 4)).toEqual(first)
    for (const cancel of [true, false]) {
      // Keep the grip and the near edge of the chart in the viewport together.
      await grip.scrollIntoViewIfNeeded()
      const s = await box(source), g = await box(grip), target = await box(chart), other = await box(neighbor)
      expect(target.y).toBeGreaterThanOrEqual(s.y + s.height - 1)
      const start = { x: Math.round(g.x + g.width / 2), y: Math.round(g.y + g.height / 2) }
      const finish = { x: Math.round(target.x + target.width / 4), y: Math.round(target.y + 18) }
      expect(finish.y).toBeLessThan(page.viewportSize()!.height - 65)
      await press(start)
      await move(finish)
      await expect(source).toHaveAttribute('data-dragging', '')
      const pointerOffset = async () => {
        const moved = await box(source)
        return { x: moved.x - s.x - finish.x + start.x, y: moved.y - s.y - finish.y + start.y }
      }
      await expect.poll(async () => {
        const delta = await pointerOffset()
        return Math.max(Math.abs(delta.x), Math.abs(delta.y))
      }).toBeLessThan(2)
      await test.info().attach(cancel ? 'pointer-before-cancel' : 'pointer-before-drop', {
        body: JSON.stringify({ input: touch ? 'touch' : 'mouse', start, finish, offset: await pointerOffset() }),
        contentType: 'application/json'
      })
      const stationary = await box(neighbor)
      expect(Math.abs(stationary.y - other.y) + Math.abs(stationary.x - other.x)).toBeLessThan(2)
      await expect(chart).toHaveAttribute('data-drop-target', 'before')
      if (cancel) {
        release()
        await expect(source).toContainText('8.6')
        await expect(source).toHaveAttribute('data-dragging', '')
        await expect(chart).toHaveAttribute('data-drop-target', 'before')
      }
      await end(cancel)
      await expect(page.locator('[data-dragging], [data-drop-target]')).toHaveCount(0)
      if (cancel) {
        expect(await order(page)).toEqual(original)
        expect(await savedOrder(page)).toEqual(first)
      }
    }
    const moved = [original[1], original[2], 'outdoor', ...original.slice(3)]
    await expect.poll(() => savedOrder(page)).toEqual(moved)
    await page.reload()
    await expect.poll(() => order(page)).toEqual(moved)
    await chart.locator('[data-chart-grip]').press('ArrowLeft')
    const afterKey = [...moved]
    ;[afterKey[2], afterKey[3]] = [afterKey[3], afterKey[2]]
    await expect.poll(() => savedOrder(page)).toEqual(afterKey)
    await expect(chart.locator('[data-chart-grip]')).toBeFocused()
    await page.reload()
    await expect.poll(() => order(page)).toEqual(afterKey)
  } finally {
    release()
    await page.unrouteAll({ behavior: 'wait' })
    await cdp?.detach()
  }
})
