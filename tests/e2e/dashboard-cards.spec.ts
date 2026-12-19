import { expect, test, type Locator, type Page } from '@playwright/test'
import { base, card, csrf, fake, loggedIn, overviewReady, postgresSql, reset, resetView, saveDashboardWithoutCost, useHttpReadings } from './stack'

const order = (page: Page) => page.locator('.board-cards[data-row="dashboard"] .board-group > .slot').evaluateAll(slots =>
  slots.map(slot => slot.getAttribute('data-card')!))
const savedOrder = async (page: Page) => (await (await page.request.get(base('postgres') + '/api/view')).json()).layout?.order?.dashboard
const actions = (slot: Locator) => slot.locator('.card-heading')
test.beforeEach(async () => { await reset() })
test.afterEach(async ({ page }) => { if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres') })

/** A board edit stores the defaults, including cards whose readings have yet to arrive. */
async function defaultCardKeys (page: Page): Promise<string[]> {
  const key = 'chart:timeline'
  const timeline = card(page, key)
  const layout = async (): Promise<{ hidden: string[], known: string[] }> =>
    (await (await page.request.get(base('postgres') + '/api/view')).json()).layout ?? {}
  await actions(timeline).locator('[data-chart-menu]').click()
  await timeline.getByRole('button', { name: 'Entfernen', exact: true }).click()
  await expect.poll(async () => (await layout()).hidden ?? []).toContain(key)
  const { known } = await layout()
  expect(known).toContain(key)
  return known
}

test('F22 a building shows its effective heating target and an external pool shows both targets', async ({ page }) => {
  await fake('config', 'POST', { unit: '1/2', config: { enabled: true, label: '60: Pool Anforderung extern' } })
  await fake('values', 'POST', { unit: '1/1', id: 5201, value: 20 })
  await fake('values', 'POST', { unit: '1/1', id: 5203, value: -1 })
  await fake('values', 'POST', { unit: '1/2', id: 5803, value: 45 })
  await fake('values', 'POST', { unit: '1/2', id: 5801, value: 30 })
  await loggedIn(page, 'postgres')
  const target = card(page, 'circuit:1/1').locator('.metric-pair[data-series="1/1/effective_heating_target"]')
  await expect(target.locator('dt')).toHaveText('Raumtemperatur SOLL Heizen')
  await expect(target.locator('.metric-value')).toHaveText(/19\.0\s*°C/)
  const pool = card(page, 'circuit:1/2')
  await expect(pool.getByText('Vorlauftemperatur (Vorgabe)', { exact: true })).toBeVisible()
  await expect(pool.getByText('Raumtemperatur SOLL Heizen', { exact: true })).toHaveCount(0)
  const poolTarget = pool.locator('[data-series="1/2/5801"]')
  await expect(poolTarget.getByText('Beckentemperatur (Soll)', { exact: true })).toBeVisible()
  await expect(poolTarget.locator('.metric-value')).toHaveText(/30\.0\s*°C/)
})

test('F28 dashboard readings, charts and System cards share title typography', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const titleStyle = async (heading: Locator) => {
    let style: { typography: string[], insets: string[] } | undefined
    await expect.poll(async () => {
      style = await heading.evaluate(el => {
        if (!el.isConnected) return undefined
        const box = getComputedStyle(el)
        const text = getComputedStyle(el.querySelector('button') ?? el)
        return {
          typography: [text.fontFamily, text.fontSize, text.fontWeight, text.lineHeight, text.color],
          insets: [box.paddingBlockStart, box.paddingBlockEnd, box.paddingInlineStart, box.paddingInlineEnd]
        }
      })
      return style
    }, 'the title stays connected while its computed style is measured').toBeDefined()
    return style!
  }
  for (const width of [390, 1440]) {
    await page.setViewportSize({ width, height: 900 })
    await page.goto(base('postgres'))
    const reading = card(page, 'outdoor').locator('.card-heading h3')
    const chart = card(page, 'chart:outdoor').locator('.card-heading h3')
    await expect(reading).toBeVisible()
    const expected = await titleStyle(reading)
    expect(await titleStyle(chart)).toEqual(expected)
    await page.goto(base('postgres') + '/energy')
    const standalone = page.locator('.report-page figure .card-heading h3').first()
    await expect(standalone).toBeVisible()
    expect(await titleStyle(standalone)).toEqual(expected)
    await page.goto(base('postgres') + '/system')
    const systemTitles = page.locator('.system').getByRole('heading', { level: 2 })
    await expect(systemTitles).toHaveCount(8)
    for (const title of await systemTitles.all()) {
      await expect(title).toBeVisible()
      await expect(title).toHaveClass('card-title')
      const style = await titleStyle(title)
      expect(style.typography).toEqual(expected.typography)
      expect(style.insets).toEqual(['0px', '0px', '0px', '0px'])
    }
  }
})

test('F28 readings and charts have one card heading with the same menu and movement controls', async ({ page }) => {
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 8.6 })
  await fake('values', 'POST', { unit: '1/1', id: 1001, value: 35.7 })
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  await overviewReady(page)
  await expect(card(page, 'chart:outdoor')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Übersicht anpassen', exact: true })).toHaveCount(0)
  const slots = await page.locator('.board-cards[data-row="dashboard"]').evaluate(board =>
    Array.from(board.querySelectorAll('.board-group > .slot'), slot => {
      const headings = slot.querySelectorAll('.card-heading')
      const heading = headings[0]
      const menu = heading?.querySelector('[data-chart-menu]')
      const grip = heading?.querySelector('[data-chart-grip]')
      const menuRect = menu?.getBoundingClientRect()
      const gripRect = grip?.getBoundingClientRect()
      return {
        key: slot.getAttribute('data-card'),
        id: slot.getAttribute('data-card-id'),
        headings: headings.length,
        titles: heading?.querySelectorAll('h3').length,
        menuName: menu?.getAttribute('aria-label'),
        gripName: grip?.getAttribute('aria-label'),
        aligned: menuRect && gripRect && menuRect.right <= gripRect.left + 1
          && Math.abs((menuRect.top + menuRect.bottom - gripRect.top - gripRect.bottom) / 2) <= 2
      }
    }))
  expect(slots.length).toBeGreaterThan(1)
  for (const { key, ...slot } of slots) {
    expect(slot, key ?? 'card').toMatchObject({
      id: key, headings: 1, titles: 1, menuName: expect.stringMatching(/\S/), gripName: expect.stringMatching(/\S/), aligned: true
    })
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
    for (const command of ['Tabelle', 'Bearbeiten', 'Entfernen']) {
      const item = panel.getByRole('button', { name: command, exact: true })
      await expect(item).toBeVisible()
      await expect(item.locator('.menu-item-label svg[aria-hidden="true"]')).toBeVisible()
      await expect(item.locator('.menu-item-label > span')).toHaveText(command)
    }
    await expect(panel.getByRole('button', { name: 'Schliessen', exact: true })).toBeVisible()
    await expect(panel.getByRole('link')).toHaveCount(0)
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
    await expect(panel.locator('.chart-table-tools').getByRole('button', { name: 'Schliessen', exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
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
  await dialog.getByRole('checkbox', { name: '1. Wert', exact: true }).uncheck()
  await expect.poll(async () => {
    const view = await (await page.request.get(base('postgres') + '/api/view')).json()
    return view.layout?.chart_series?.outdoor
  }).toContain('1/1/1001')
  await page.keyboard.press('Escape')
  await page.reload()
  await expect(outdoor.locator('.card-body')).toContainText('Vorlauftemperatur')
  await expect(outdoor.locator('svg.plot')).toHaveCount(0)
  const readings = outdoor.locator('.card-body .metric-pair[data-series]')
  await expect(readings).toHaveCount(2)
  const expected = [
    { series: 'controller/1115', name: /Aussentemperatur/, value: /^8[.,]6\s*°C$/ },
    { series: '1/1/1001', name: /Vorlauftemperatur/, value: /^35[.,]7\s*°C$/ },
  ]
  for (const [i, reading] of expected.entries()) {
    const row = readings.nth(i)
    await expect(row).toHaveAttribute('data-series', reading.series)
    await expect(row.locator(':scope > dt')).toHaveText(reading.name)
    await expect(row.locator(':scope > dd > .metric-quantity')).toHaveText(reading.value)
    await expect(row.locator(':scope > dd a')).toHaveCount(0)
  }
  await actions(outdoor).locator('[data-chart-menu]').click()
  await outdoor.locator('[data-chart-table]').click()
  const rows = outdoor.locator('.chart-options tbody tr')
  await expect(rows).toHaveCount(expected.length)
  for (const [i, reading] of expected.entries()) {
    await expect(rows.nth(i).getByRole('rowheader')).toHaveText(await readings.nth(i).locator(':scope > dt').innerText())
    await expect(rows.nth(i).getByRole('cell')).toHaveText(reading.value)
  }
  await page.keyboard.press('Escape')
  const circuit = card(page, 'circuit:1/1')
  await actions(circuit).locator('[data-chart-menu]').click()
  const panel = circuit.locator('.popover:not([hidden])')
  await expect(panel.getByRole('button', { name: 'Bearbeiten', exact: true })).toBeVisible()
  await expect(panel.getByRole('link')).toHaveCount(0)
  await actions(circuit).locator('[data-chart-menu]').click()
  const flow = circuit.locator('.metric-pair[data-series="1/1/1001"] > dd > .metric-quantity')
  await expect(flow).toContainText('°C')
  await expect(flow.getByRole('link')).toHaveCount(0)
})

test('F28 the pump table reads live values only while open and opens again with current readings', async ({ page }) => {
  // The live stack queues device reads. Leave time for all three changes to reach the browser.
  test.setTimeout(240_000)
  await fake('values', 'POST', { unit: '1007/1', id: 1050, value: 31 })
  await fake('values', 'POST', { unit: '1007/1', id: 1049, value: 10 })
  await loggedIn(page, 'live')
  const pump = card(page, 'pump:1007/1')
  const menu = actions(pump).locator('[data-chart-menu]')
  const table = pump.locator('.chart-options table')
  const heating = pump.locator('.metric-pair[data-series="1007/1/1050"] .metric-number')
  const names = ['Heizleistung', 'Stromverbrauch', 'Effizienz']
  await expect(heating).toHaveText('31')
  await expect(pump.locator('.reading-rows > .metric-pair > dt')).toHaveText(names)
  const efficiency = pump.locator('.metric-pair').filter({ has: page.locator('dt', { hasText: 'Effizienz' }) })
  await expect(efficiency.locator('.metric-number')).toHaveText('3.1')
  await expect(efficiency.locator('.metric-unit')).toHaveText('×')
  await expect(pump.locator('.metric-number')).toHaveCount(3)
  await menu.click()
  await expect(table).toHaveCount(0)
  await pump.locator('[data-chart-table]').click()
  await expect(table.getByRole('rowheader')).toHaveText(names)
  const wattage = table.getByRole('row', { name: /Heizleistung/ }).locator('.metric-number')
  await expect(wattage).toHaveText('31')
  await fake('values', 'POST', { unit: '1007/1', id: 1050, value: 34 })
  await expect(wattage).toHaveText('34', { timeout: 60_000 })
  await page.keyboard.press('Escape')
  await expect(table).toHaveCount(0)
  await menu.click()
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
  await fake('values', 'POST', { unit: '1007/1', id: 1049, value: 0 })
  await expect(table.getByRole('row', { name: /Stromverbrauch/ })).toContainText('0 kW', { timeout: 60_000 })
  await expect(table.getByRole('rowheader')).toHaveText(names.slice(0, 2), { timeout: 60_000 })
})

test('F28 keyboard focus follows card removal and the dashboard reset confirmation', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  const keep = ['outdoor', 'hot_water', 'cost']
  const hidden = (await defaultCardKeys(page)).filter(key => !keep.includes(key))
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

test('F28 the first chart uses two free value slots and one free slot shows the illustration', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  await loggedIn(page, 'postgres')
  const api = base('postgres') + '/api/view'
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  const values = ['outdoor', 'hot_water', 'cost', 'circuit:1/1', 'circuit:1/2', 'pump:1007/1']
  const plots = ['chart:outdoor', 'chart:timeline']
  const known = await defaultCardKeys(page)
  const configure = async (visible: string[]) => {
    const hidden = [...new Set(['grid', ...known.filter(key => !visible.includes(key)), ...values.filter(key => !visible.includes(key))])]
    expect((await page.request.post(api, { headers, data: {
      level: 'standard', layout: { chosen: true, hidden, order: { dashboard: visible } }
    } })).ok()).toBe(true)
    await page.reload()
  }
  await configure([...values, ...plots])
  const board = page.locator('.board-cards')
  await expect(board).toHaveAttribute('data-share-row', '')
  const [last, first, second] = await Promise.all([box(card(page, values[5])), box(card(page, plots[0])), box(card(page, plots[1]))])
  expect(Math.abs(last.y - first.y)).toBeLessThan(2)
  expect(first.x).toBeGreaterThan(last.x + last.width)
  expect(second.y).toBeGreaterThan(first.y + first.height)
  await card(page, plots[0]).locator('[data-chart-grip]').press('ArrowRight')
  const moved = [...values, ...plots.slice().reverse()]
  await expect.poll(() => order(page)).toEqual(moved)
  await expect.poll(() => savedOrder(page)).toEqual(moved)

  await configure([...values.slice(0, 5), ...plots])
  await expect(board).toHaveAttribute('data-illustration', '')
  await expect(board).toHaveAttribute('data-share-row', '')
  const art = page.locator('.board-gap-illustration')
  await expect(art).toBeVisible()
  await expect(art).toHaveAttribute('aria-hidden', 'true')
  const position = await box(art)
  const plot = await box(card(page, plots[0]))
  expect(Math.abs(position.y - plot.y)).toBeLessThan(2)
  expect(position.x).toBeGreaterThan(plot.x + plot.width)
  await page.setViewportSize({ width: 390, height: 850 })
  await expect(board).not.toHaveAttribute('data-share-row', '')
  await expect(art).toBeHidden()
})

test('F28 dropping in the free end of a board row inserts after its last card and dropping outside cancels', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  await loggedIn(page, 'postgres')
  const first = ['outdoor', 'hot_water', 'cost', 'chart:outdoor']
  const hidden = (await defaultCardKeys(page)).filter(key => !first.includes(key))
  expect((await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { chosen: true, hidden, order: { dashboard: first } } }
  })).ok()).toBe(true)
  await page.reload()
  const grid = page.locator('.board-group[data-card-group="values"]')
  const source = card(page, 'outdoor')
  const last = card(page, 'cost')
  const grip = source.locator('[data-chart-grip]')
  await expect(card(page, 'chart:outdoor')).toBeVisible()
  await expect.poll(() => order(page)).toEqual(first)
  const original = first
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

/** Hold the refresh after delivering the first available server snapshot as stale. */
async function duringDiscovery(
  page: Page,
  run: (start: () => Promise<void>, finish: () => Promise<void>) => Promise<void>,
  openOverview = () => loggedIn(page, 'postgres')
) {
  let discovery = 0
  let resume!: () => void
  const held = new Promise<void>(done => { resume = done })
  let refreshStarted!: () => void, finishRefresh!: () => void
  const refreshing = new Promise<void>(done => { refreshStarted = done })
  const receiveRefresh = new Promise<void>(done => { finishRefresh = done })
  await page.route(url => url.pathname === '/api/units', async route => {
    const response = await route.fetch()
    if (!response.ok()) {
      await route.fulfill({ response })
      return
    }
    if (++discovery === 1) {
      await route.fulfill({ response, headers: { ...response.headers(), 'x-smartguard-source': 'cache',
        'x-smartguard-observed-at': String(Math.floor(Date.now() / 1000) - 120), 'x-smartguard-error': 'device_unreachable' } })
    } else {
      refreshStarted()
      await receiveRefresh
      await route.fulfill({ response })
    }
  })
  await page.route(url => url.pathname === '/api/device/identity', async route => {
    const response = await route.fetch()
    await held
    await route.fulfill({ response })
  })
  try {
    await openOverview()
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
    const panel = tile.locator('.popover:popover-open')
    await expect(panel).toBeVisible()
    const edit = panel.locator('[data-board-action="configure"]')
    await edit.focus()
    await expect(edit).toBeFocused()
    for (const [stage, phase] of [['while the request is pending', start], ['after the response', finish]] as const) {
      await phase()
      await expect(menu, stage).toHaveAttribute('aria-expanded', 'true')
      await expect(edit, stage).toBeFocused()
    }
  })
})

test('F28 a dragged circuit remains attached to the pointer through a heating unit refresh', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1440 })
  // Keep the grid card present while the initial status readings and discovery arrive.
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  await page.goto(base('postgres') + '/system')
  await saveDashboardWithoutCost(page)
  await page.goto('about:blank')
  await duringDiscovery(page, async (start, finish) => {
    const source = card(page, 'circuit:1/1')
    const target = card(page, 'circuit:1/2')
    await expect(target).toBeVisible()
    const gridStatus = card(page, 'grid').locator('.metric-pair[data-series="controller/2703"] > .metric-value')
    await expect(gridStatus).toHaveText('Normalbetrieb')
    await expect(card(page, 'chart:timeline')).toBeVisible()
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
    await expect.poll(async () => (await (await page.request.get(base('postgres') + '/api/view')).json()).layout)
      .toMatchObject({ hidden: ['cost'], order: { dashboard: moved } })
    await page.reload()
    await expect.poll(() => order(page)).toEqual(moved)
  }, async () => {
    await page.goto(base('postgres'))
  })
})

test('F28 a held reading follows the pointer within its group through a live update, cancellation and reload', async ({ page, browserName }) => {
  const touch = browserName === 'chromium'
  await page.setViewportSize(touch ? { width: 430, height: 1000 } : { width: 1280, height: 1000 })
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 7.4 })
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  await page.goto(base('postgres') + '/system')
  const first = ['outdoor', 'hot_water', 'cost', 'chart:outdoor']
  expect((await page.request.post(base('postgres') + '/api/view', {
    headers: { 'x-csrf-token': await csrf(page, base('postgres')) },
    data: { level: 'standard', layout: { chosen: true, hidden: ['grid'], order: { dashboard: first } } }
  })).ok()).toBe(true)

  await page.goto(base('postgres'))
  await overviewReady(page)
  await expect(card(page, 'chart:timeline')).toBeVisible()
  const source = card(page, 'outdoor')
  const targetCard = card(page, 'hot_water')
  const neighbor = card(page, 'cost')
  const grip = source.locator('[data-chart-grip]')
  await expect(source.locator('.metric-number')).toHaveText('7.4')
  const reading = (url: URL) => url.pathname === '/api/units/controller/datapoints/1115'
  let release!: () => void
  let loaded!: () => void
  const blocked = new Promise<void>(done => { release = done })
  const received = new Promise<void>(done => { loaded = done })
  await page.route(reading, async route => {
    const response = await route.fetch()
    if (response.ok() && (await response.json()).reading?.value === 8.6) {
      loaded()
      await blocked
    }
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
    await fake('values', 'POST', { unit: 'controller', id: 1115, value: 8.6 })
    await received
    await expect(source.locator('.metric-number')).toHaveText('7.4')
    await expect(grip).toBeVisible()
    const original = await order(page)
    expect(original.slice(0, 3)).toEqual(first.slice(0, 3))
    for (const cancel of [true, false]) {
      await grip.scrollIntoViewIfNeeded()
      const s = await box(source), g = await box(grip), target = await box(targetCard), other = await box(neighbor)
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
      await expect(targetCard).toHaveAttribute('data-drop-target', 'after')
      if (cancel) {
        release()
        await expect(source).toContainText('8.6')
        await expect(source).toHaveAttribute('data-dragging', '')
        await expect(targetCard).toHaveAttribute('data-drop-target', 'after')
      }
      await end(cancel)
      await expect(page.locator('[data-dragging], [data-drop-target]')).toHaveCount(0)
      if (cancel) {
        expect(await order(page)).toEqual(original)
        expect(await savedOrder(page)).toEqual(first)
      }
    }
    const moved = [original[1], 'outdoor', ...original.slice(2)]
    await expect.poll(() => savedOrder(page)).toEqual(moved)
    await page.reload()
    await expect.poll(() => order(page)).toEqual(moved)
    await source.locator('[data-chart-grip]').press('ArrowLeft')
    await expect.poll(() => savedOrder(page)).toEqual(original)
    await expect(source.locator('[data-chart-grip]')).toBeFocused()
    await page.reload()
    await expect.poll(() => order(page)).toEqual(original)
  } finally {
    release()
    await page.unrouteAll({ behavior: 'wait' })
    await cdp?.detach()
  }
})

test('current measurement rows align values and give status and numbers the same text size', async ({ page }) => {
  await page.setViewportSize({ width: 1170, height: 900 })
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: -12.3 })
  await postgresSql(`
    INSERT INTO history_raw (series, t, v)
    SELECT series, extract(epoch FROM now())::bigint - age, value
      FROM (VALUES ('controller/1115', -17.2), ('1/1/1001', 29.3), ('1007/1/1049', 7.0)) AS reading(series, value)
      CROSS JOIN (VALUES (1200), (900), (600)) AS sample(age)
    ON CONFLICT DO NOTHING;
  `)
  await loggedIn(page, 'postgres')
  const circuit = card(page, 'circuit:1/1')
  const rows = circuit.locator('.reading-rows > .metric-pair')
  await expect.poll(() => rows.locator('dd > .metric-quantity > .metric-number').count()).toBeGreaterThan(1)
  await expect(rows.filter({ has: page.locator('dt', { hasText: 'Betriebsstatus' }) }).locator('.metric-value')).toBeVisible()
  const range = rows.locator('[data-extrema-for="1/1/1001"]')
  await expect(range).toContainText(/29[.,]3/)
  const directions = range.locator('dt')
  await expect(directions).toHaveText(['↑', '↓'])
  await expect(directions.nth(0)).toHaveAttribute('aria-label', 'Max.')
  await expect(directions.nth(1)).toHaveAttribute('aria-label', 'Min.')
  const placement = await range.evaluate(extrema => {
    const dl = extrema.querySelector('dl')!
    const [high, low] = Array.from(dl.children, element => element.getBoundingClientRect())
    const row = extrema.closest('.metric-pair')!
    const value = row.querySelector('.metric-value')!
    const column = extrema.closest<HTMLElement>('.metric-extrema')!
    const height = row.getBoundingClientRect().height
    const reserved = column.style.inlineSize
    column.style.inlineSize = `${column.getBoundingClientRect().width}px`
    dl.style.display = 'none'
    const withoutExtrema = row.getBoundingClientRect().height
    dl.style.removeProperty('display')
    column.style.inlineSize = reserved
    return {
      nextColumn: extrema.getBoundingClientRect().left >= value.getBoundingClientRect().right,
      stacked: low.top > high.top,
      equalHalves: high.height > 0 && Math.abs(high.height - low.height) <= 1,
      sameRowHeight: Math.abs(height - withoutExtrema) <= 1,
    }
  })
  expect(placement).toEqual({ nextColumn: true, stacked: true, equalHalves: true, sameRowHeight: true })
  await expect(rows.filter({ has: page.locator('dt', { hasText: /Raumtemperatur SOLL|Betriebsstatus/ }) }).locator('.temperature-range')).toHaveCount(0)
  const metrics = await circuit.locator('.reading-rows').evaluate(list => Array.from(list.children, item => {
    const value = item.querySelector('dd')!
    const quantity = value.querySelector(':scope > .metric-quantity')
    const number = quantity?.querySelector('.metric-number')
    const unit = quantity?.querySelector('.metric-unit')
    const style = getComputedStyle(number ?? value)
    const pair = number && unit ? {
      gap: unit.getBoundingClientRect().left - number.getBoundingClientRect().right,
      baselineDifference: unit.getBoundingClientRect().bottom - number.getBoundingClientRect().bottom,
    } : null
    return { size: parseFloat(style.fontSize), weight: Number(style.fontWeight), labelSize: parseFloat(getComputedStyle(item.querySelector('dt')!).fontSize), edge: quantity?.getBoundingClientRect().right ?? null, pair }
  }))
  expect(new Set(metrics.map(row => row.size)).size).toBe(1)
  for (const row of metrics) {
    expect(row.size).toBeGreaterThan(row.labelSize)
    expect(row.weight).toBeGreaterThanOrEqual(700)
    if (row.pair) {
      expect(row.pair.gap).toBeGreaterThanOrEqual(-1)
      expect(row.pair.gap).toBeLessThanOrEqual(row.size * .35)
      expect(Math.abs(row.pair.baselineDifference)).toBeLessThanOrEqual(1)
    }
  }
  expect(metrics.filter(row => row.pair).length).toBeGreaterThan(1)
  const edges = metrics.flatMap(row => row.edge === null ? [] : [row.edge])
  expect(edges.length).toBeGreaterThan(1)
  expect(Math.max(...edges) - Math.min(...edges)).toBeLessThanOrEqual(1)
  const figureKeys = ['outdoor', 'hot_water', 'cost']
  const figures = figureKeys.map(key => card(page, key).locator('.reading-primary > .value'))
  for (const figure of figures) await expect(figure.locator('.metric-number')).toBeVisible()
  await expect(figures[2]).toHaveText(/^[\d.,’']+\s+(?:CHF|kWh)$/)
  await expect(figures[0].locator('.metric-number')).toHaveText(/[-−]12[.,]3/)
  await expect(card(page, 'outdoor').locator('.temperature-range')).toContainText(/[-−]17[.,]2/)
  for (const width of [320, 1170, 1720]) {
    await page.setViewportSize({ width, height: 900 })
    const measurements = await page.evaluate(async keys => {
      await document.fonts.ready
      await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
      return keys.map(key => {
        const el = document.querySelector(`section.board .slot[data-card="${key}"] .reading-primary > .value`)
        const parent = el?.closest('.reading-feature')
        const quantity = el?.querySelector('.metric-quantity')
        const number = quantity?.querySelector('.metric-number')
        const unit = quantity?.querySelector('.metric-unit')
        if (!el?.isConnected || !parent || !quantity || !number || !unit) {
          throw new Error(`Reading unavailable for ${key}`)
        }
        const sizes = [number, unit].map(part => parseFloat(getComputedStyle(part).fontSize))
        const area = parent.getBoundingClientRect()
        const value = el.getBoundingClientRect()
        const current = quantity.getBoundingClientRect()
        if (!sizes.every(size => Number.isFinite(size) && size > 0) || current.width <= 0 || current.height <= 0) {
          throw new Error(`Reading has no rendered dimensions for ${key}`)
        }
        const range = parent.querySelector(':scope > .temperature-range')?.getBoundingClientRect()
        const stacked = range && range.top >= value.bottom - 1
        const gap = parseFloat(getComputedStyle(parent).columnGap)
        const right = range && !stacked ? range.left - gap : area.right
        const featureTop = range ? Math.min(value.top, range.top) : value.top
        const featureBottom = range ? Math.max(value.bottom, range.bottom) : value.bottom
        const offset = {
          x: Math.abs(current.left + current.right - area.left - right) / 2,
          y: Math.abs(featureTop + featureBottom - area.top - area.bottom) / 2,
          within: current.left >= area.left - 1 && current.right <= right + 1,
          rangeWithin: !range || (range.left >= area.left - 1 && Math.abs(range.right - area.right) <= 1),
          hasRange: Boolean(range),
          yAlignment: range && !stacked ? Math.abs(value.top + value.bottom - range.top - range.bottom) / 2 : 0,
          stacked: Boolean(stacked),
          fitsTogether: !range || Math.ceil(current.width + range.width + gap) <= Math.floor(area.width),
          valueWidth: current.width,
          availableWidth: right - area.left
        }
        return { key, sizes, offset }
      })
    }, figureKeys)
    const sizes = measurements.flatMap(measurement => measurement.sizes)
    expect(Math.max(...sizes) - Math.min(...sizes), `featured font sizes at ${width} px`).toBeLessThan(.25)
    for (const { key, offset } of measurements) {
      const cardAtWidth = `${key} at ${width} px`
      expect(offset.x, cardAtWidth).toBeLessThanOrEqual(2)
      expect(offset.y, cardAtWidth).toBeLessThanOrEqual(2)
      expect(offset.within, `${cardAtWidth}, ${offset.valueWidth} px in ${offset.availableWidth} px`).toBe(true)
      expect(offset.rangeWithin, cardAtWidth).toBe(true)
      if (key === 'outdoor') {
        expect(offset.hasRange, cardAtWidth).toBe(true)
        expect(offset.yAlignment, cardAtWidth).toBeLessThanOrEqual(2)
        if (width === 1720 || offset.fitsTogether) expect(offset.stacked, cardAtWidth).toBe(false)
      }
    }
  }
  for (const [width, scale] of [[400, '150%'], [320, '200%']] as const) {
    await page.setViewportSize({ width, height: 900 })
    await page.evaluate(fontSize => { document.documentElement.style.fontSize = fontSize }, scale)
    for (const [index, figure] of figures.entries()) {
      await expect.poll(() => figure.evaluate(el => {
        const card = el.closest('.dashboard-card')?.getBoundingClientRect()
        const quantity = el.querySelector('.metric-quantity')
        if (!card || !quantity) return false
        const extrema = el.closest('.reading-feature')?.querySelector('.temperature-range')?.getBoundingClientRect()
        const text = document.createRange()
        text.selectNodeContents(quantity)
        const lines = Array.from(text.getClientRects()).filter(rect => rect.width > 0)
        return lines.length > 0 && lines.every(rect =>
          rect.left >= card.left - 1 && rect.right <= card.right + 1
          && (!extrema || rect.right <= extrema.left + 1 || rect.bottom <= extrema.top + 1))
      }), `${figureKeys[index]} fits at ${width} px with ${scale} text`).toBe(true)
    }
  }
})
