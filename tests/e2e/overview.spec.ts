import { test, expect, type Locator, type Page } from '@playwright/test'
import { base, card, cardRows, chooseLanguage, chooseLevel, csrf, fake, loggedIn, observedDatapoint, openChartTable, openEditor, overviewReady as cardsReady, reset, resetView, settled, uncachedSession, useHttpReadings } from './stack'
import { clippedFindings, contrastFindings, smallestText, tickProblems } from './audit'

test.beforeEach(async () => { await reset() })

const timeline = (page: Page) => card(page, 'chart:timeline')

async function timelineTableNames (figure: Locator, minimum: number): Promise<string[]> {
  await openChartTable(figure)
  const headers = figure.locator('.chart-options .table tbody th[scope="row"] > .name')
  let names: string[] = []
  await expect.poll(async () => {
    names = [...new Set(await headers.allTextContents())]
    return names.length
  }, { timeout: 60_000 }).toBeGreaterThanOrEqual(minimum)
  return names
}

/** The overview after its first round: the status is known, every card has answered, the state timeline is drawn. */
async function overviewReady (page: Page): Promise<void> {
  await cardsReady(page)
  await expect(timeline(page).locator('.timeline-rows .bar').first()).toBeAttached({ timeout: 60_000 })
}

/** The rows of the card «Stromnetz», once the device has answered both of its signals. */
async function gridRows (page: Page): Promise<Array<{ name: string, value: string, small: string }>> {
  await expect(card(page, 'grid').locator('.card.grid')).not.toHaveAttribute('data-state', 'loading')
  return cardRows(card(page, 'grid'))
}

/** The states the fake holds for the timeline, each with another value the test sets; 1106 is refused, and the alarm 1168 would be a fault. */
const STATE_CHANGES: Array<{ unit: string, id: number, value: unknown }> = [
  { unit: 'controller', id: 2053, value: true },
  { unit: 'controller', id: 2703, value: 2 },
  ...['1/1', '1/2'].flatMap((unit) => [{ unit, id: 5003, value: 1 }, { unit, id: 5004, value: 2 }, { unit, id: 5009, value: 2 }])
]

/** Wait for a complete baseline sampled after the dashboard has opened. */
async function timelineBaseline (page: Page): Promise<Locator> {
  let baseline = 0
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const { at, readings } = JSON.parse(payload)
      if (STATE_CHANGES.every(({ unit, id, value }) => {
        const reading = readings?.[`${unit}/${id}`]
        return reading?.state === 'value' && reading.value !== value
      })) baseline = at
    })
  })
  await loggedIn(page, 'live')
  await overviewReady(page)
  const opened = await page.evaluate(() => Math.floor(Date.now() / 1000))
  await expect.poll(() => baseline, { timeout: 60_000 }).toBeGreaterThanOrEqual(opened)
  const figure = timeline(page)
  for (const { unit, id } of STATE_CHANGES.slice(2)) {
    await expect(figure.locator(`.timeline-row[data-series="${unit}/${id}"] .bar`).first()).toBeAttached()
  }
  return figure
}

async function changeStates (page: Page): Promise<number> {
  const statePaths = new Set(STATE_CHANGES.map(({ unit, id }) => `/api/units/${unit}/datapoints/${id}`))
  // Measure a complete socket round without mixing its time with individual HTTP reads.
  await page.route(url => statePaths.has(url.pathname), route => route.fulfill({
    status: 503, json: { code: 'device_data_pending', message: 'Waiting for the server observation' },
  }))
  const figure = await timelineBaseline(page)
  const before = await page.evaluate(() => Date.now() / 1000)
  for (const change of STATE_CHANGES) await fake('values', 'POST', change)
  await expect(async () => {
    for (const { unit, id } of STATE_CHANGES) {
      const segments = await figure.locator(`.timeline-row[data-series="${unit}/${id}"] .bar-text`).allTextContents()
      expect(new Set(segments).size, `${unit}/${id} records both states`).toBeGreaterThanOrEqual(2)
    }
  }).toPass({ timeout: 60_000 })
  return before
}


test('the overview arrows request the previous history window and the date menu restores today', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const controls = page.locator('.overview .page-head .period-control')
  const endDate = controls.locator('.period-date')
  const day = (offset: number) => new Intl.DateTimeFormat('de-CH', { day: '2-digit', month: '2-digit', year: 'numeric', timeZone: 'Europe/Zurich' }).format(Date.now() + offset * 86_400_000)
  const requested = (offset: number) => page.waitForRequest(request => {
    const url = new URL(request.url())
    const end = Number(url.searchParams.get('to'))
    return url.pathname.endsWith('/api/history') && !url.searchParams.has('whole_intervals') &&
      Math.abs(end - Date.now() / 1000 - offset * 86_400) < 60
  })
  await expect(endDate).toHaveText(day(0))
  await controls.getByRole('button', { name: '7 Tage' }).click()
  const previous = requested(-7)
  const energy = page.waitForResponse(response => {
    const url = new URL(response.url())
    return url.pathname === '/api/energy/report' && url.searchParams.get('step') === 'day' &&
      Math.abs(Number(url.searchParams.get('until')) - Date.now() / 1000 + 7 * 86_400) < 60
  })
  await controls.getByRole('button', { name: 'Früher' }).click()
  const window = new URL((await previous).url()).searchParams
  const from = Number(window.get('from'))
  const to = Number(window.get('to'))
  expect(to - from).toBe(7 * 86_400)
  const answer = await energy
  expect(answer.ok()).toBe(true)
  const costs = new URL(answer.url()).searchParams
  expect(Number(costs.get('since'))).toBe(from)
  expect(Number(costs.get('until'))).toBe(to)
  const { report } = await answer.json()
  expect(report.rows[0].start).toBe(from)
  expect(report.rows.at(-1).end).toBe(to)
  await expect(endDate).toHaveText(day(-7))
  const current = requested(0)
  await endDate.click()
  await controls.getByRole('button', { name: 'Zu heute springen' }).click()
  await current
  await expect(endDate).toHaveText(day(0))
  await expect(controls.getByRole('button', { name: '7 Tage' })).toHaveAttribute('aria-pressed', 'true')
})

async function prepareCircuitChart (page: Page): Promise<void> {
  await loggedIn(page, 'postgres')
  const chart = card(page, 'chart:circuit:1/1')
  // A fresh database needs a recorded circuit reading before its chart can be opened.
  await expect(chart.locator('svg.plot')).toBeVisible({ timeout: 90_000 })
  await page.goto(`${base('postgres')}/system`)
}

test('F28 F30 the first daily energy report preserves a press on the chart menu at phone width', async ({ page: initial }) => {
  test.setTimeout(180_000)
  await initial.setViewportSize({ width: 390, height: 844 })
  await prepareCircuitChart(initial)
  const saved = await initial.request.post(`${base('postgres')}/api/view`, {
    headers: { 'x-csrf-token': await csrf(initial, base('postgres')) },
    data: { level: 'standard', layout: { chosen: true, added: ['chart:energy_day'] } }
  })
  expect(saved.ok()).toBe(true)
  const uncached = await uncachedSession(initial)
  const page = await uncached.newPage()
  const list = card(page, 'chart:circuit:1/1')

  const isOverviewReport = (url: URL) => url.pathname === '/api/energy/report' && url.searchParams.get('step') === 'hour'
  let release!: () => void
  const held = new Promise<void>(resolve => { release = resolve })
  let ready!: () => void
  const received = new Promise<void>(resolve => { ready = resolve })
  await page.route(isOverviewReport, async route => {
    const response = await route.fetch()
    ready()
    await held
    await route.fulfill({ response })
  })
  try {
    await page.goto(base('postgres'))
    const summary = list.locator('[data-chart-menu]')
    const daily = card(page, 'chart:energy_day').getByRole('heading', { name: 'Energie pro Tag' })
    const cost = card(page, 'cost').locator('.card-body > .card')
    await expect(page.locator('header.top .status[data-state="ok"]')).toBeVisible({ timeout: 60_000 })
    await expect(list.locator('svg.plot')).toBeVisible({ timeout: 60_000 })
    await expect(page.locator('.slot:not([data-card="cost"]) .card[data-state="loading"]')).toHaveCount(0, { timeout: 60_000 })
    await received
    await expect(cost).toHaveCount(0)
    await expect(summary).toHaveAttribute('aria-expanded', 'false')
    await expect(daily).toHaveCount(0)
    await summary.scrollIntoViewIfNeeded()
    const box = (await summary.boundingBox())!
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
    await page.mouse.down()
    await expect(list).toHaveAttribute('data-chart-press', '')
    const delivered = page.waitForResponse(response => isOverviewReport(new URL(response.url())))
    release()
    const response = await delivered
    expect(response.ok()).toBe(true)
    const { active, report } = await response.json()
    expect(active).toBe(true)
    expect(report).toBeTruthy()
    await expect(daily).toHaveCount(0)
    await page.mouse.up()
    await expect(cost).toHaveAttribute('data-state', /^(ok|warning)$/)
    await expect(daily).toBeVisible()
    await expect(list.getByRole('switch', { name: /Vorlauftemperatur IST/ })).toBeVisible({ timeout: 5000 })
  } finally {
    release()
    await page.unrouteAll({ behavior: 'wait' })
    await page.mouse.up()
    await uncached.close()
    await resetView(initial, 'postgres')
  }
})

for (const [source, action] of [['grid reading', 'open'], ['grid reading', 'drag away'], ['cost report', 'open'], ['fault', 'open']] as const) {
  test(`F30 a ${source} during a chart press at 430 pixels lets the user ${action}`, async ({ page: initial }) => {
    await initial.setViewportSize({ width: 430, height: 932 })
    if (source === 'cost report') {
      test.setTimeout(180_000)
      await prepareCircuitChart(initial)
    }
    const uncached = source === 'cost report' ? await uncachedSession(initial) : null
    const page = uncached ? await uncached.newPage() : initial
    await page.emulateMedia({ colorScheme: 'dark' })
    if (source !== 'cost report') await useHttpReadings(page)
    if (source === 'grid reading') await fake('status', 'POST', { unit: 'controller', id: 1106 })
    const series = card(page, 'chart:circuit:1/1')
    const hourly = (url: URL) => url.pathname === '/api/energy/report' && url.searchParams.has('until')
    const match = (url: URL) => source === 'cost report' ? hourly(url) : url.pathname === `/api/units/controller/datapoints/${source === 'fault' ? 1004 : 1106}`
    let release!: () => void
    const held = new Promise<void>(resolve => { release = resolve })
    let ready!: () => void
    const received = new Promise<void>(resolve => { ready = resolve })
    let gridChangeStarted = false
    await page.route(match, async route => {
      const response = await route.fetch()
      if (source === 'grid reading' && (!gridChangeStarted || response.ok() || (await response.json()).code !== 'device_not_available')) {
        await route.fulfill({ response })
        return
      }
      if (source === 'fault' && (!response.ok() || (await response.json()).reading?.value !== true)) {
        await route.fulfill({ response })
        return
      }
      ready()
      await held
      await route.fulfill({ response })
    })
    try {
      if (source === 'cost report') {
        await page.goto(base('postgres'))
        await received
        await expect(series.locator('svg.plot')).toBeVisible({ timeout: 60_000 })
      } else {
        await loggedIn(page, 'postgres')
      }
      const grid = card(page, 'grid')
      const operatingMode = grid.locator('.metric-pair').filter({ has: page.getByText('Betriebsart von SmartGuard', { exact: true }) })
      const costs = card(page, 'cost').locator('.card-body > .card')
      const alarm = page.locator('.overview .alarm')
      if (source === 'grid reading') {
        await expect.poll(() => observedDatapoint(page, 'postgres', 'controller', 1106), { timeout: 60_000 }).toMatchObject({
          status: 200, body: { reading: { state: 'value' } }
        })
        await expect(operatingMode.locator('dd')).toHaveText('Automatikbetrieb')
      }
      if (source === 'cost report') await expect(costs).toHaveCount(0)
      if (source === 'fault') {
        await expect(page.locator('header.top .status[data-state="ok"]')).toBeVisible({ timeout: 60_000 })
        await expect(series.locator('svg.plot')).toBeVisible({ timeout: 60_000 })
        await expect(alarm).toHaveCount(0)
      }
      const summary = series.locator('[data-chart-menu]')
      await expect(summary).toHaveAttribute('aria-expanded', 'false')
      await summary.scrollIntoViewIfNeeded()
      const box = (await summary.boundingBox())!
      const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
      await page.mouse.move(point.x, point.y)
      await page.mouse.down()
      await expect(series).toHaveAttribute('data-chart-press', '')
      const pressed = (await summary.boundingBox())!
      expect(Math.abs(pressed.y - box.y)).toBeLessThan(1)
      if (source === 'grid reading') {
        gridChangeStarted = true
        await fake('status', 'POST', { unit: 'controller', id: 1106, status: 416 })
        await received
      }
      if (source === 'fault') {
        await fake('values', 'POST', { unit: 'controller', id: 1004, value: true })
        await received
        await expect(alarm).toHaveCount(0)
      }
      const delivery = page.waitForResponse(response => match(new URL(response.url())) &&
        (source !== 'grid reading' || !response.ok()))
      release()
      const response = await delivery
      if (source === 'grid reading') {
        expect((await response.json()).code).toBe('device_not_available')
        await expect(grid).toHaveCount(0)
      } else if (source === 'cost report') {
        expect(response.ok()).toBe(true)
      } else {
        expect(response.ok()).toBe(true)
        expect((await response.json()).reading.value).toBe(true)
        await expect(alarm).toBeVisible()
      }
      await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
      expect(Math.abs((await summary.boundingBox())!.y - pressed.y)).toBeLessThan(1)
      expect(await summary.evaluate((el, p) => el.contains(document.elementFromPoint(p.x, p.y)), point)).toBe(true)
      if (action === 'drag away') await page.mouse.move(2, 2)
      await page.mouse.up()
      if (source === 'cost report') await expect(costs).toContainText(/CHF|kWh/)
      await expect(series).not.toHaveAttribute('data-chart-press', '')
      await expect(summary).toHaveAttribute('aria-expanded', String(action === 'open'))
      if (action === 'open') await expect(series.getByRole('switch', { name: /Vorlauftemperatur IST/ })).toBeVisible()
    } finally {
      release()
      await page.unrouteAll({ behavior: 'wait' })
      await page.mouse.up()
      await uncached?.close()
    }
  })
}

test('F6 an unsupported datapoint is omitted and another refusal has a diagnostic on its row', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect.poll(() => observedDatapoint(page, 'live', 'controller', 1106)).toMatchObject({
    status: 502, body: { code: 'device_not_available' }
  })
  await overviewReady(page)
  // the device refuses 1106 with 416: the card «Stromnetz» has no row for it, and the overview shows no error as a value
  await expect(card(page, 'grid')).toHaveCount(0)
  await expect(page.locator('section.board .slot').filter({ hasText: 'Betriebsart von SmartGuard' })).toHaveCount(0)
  await expect(page.locator('.slot .card[data-state="error"]')).toHaveCount(0)
  await expect(page.locator('.slot .card').filter({ hasText: 'abgelehnt' })).toHaveCount(0)
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  // status 416 is a legal answer: the point has no row on its page, and the page «Fehler» lists it
  await expect(page.locator('tr[data-datapoint="1106"]')).toHaveCount(0)
  await expect(page.locator('tr[data-datapoint="1101"] .reading')).toBeVisible()
  await page.goto(`${base('live')}/errors`)
  await expect(page.locator('table.problems tr[data-unit="controller"][data-datapoint="1106"]')).toContainText('(Status 416)')
  // another refusal keeps its row and opens the exact reason at its marker
  await fake('faults', 'POST', { kind: 'not_found', path: '/datapoints/1115' })
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  const row = page.locator('tr[data-datapoint="1115"]')
  const diagnostic = row.locator('button[data-reading-diagnostic="error"]')
  await expect(diagnostic).toBeVisible()
  await expect(row.locator('.message.error')).toHaveCount(0)
  await diagnostic.click()
  await expect(page.getByRole('group', { name: 'Technische Angaben' })).toContainText('Der SmartGuard bietet diesen Wert auf dieser Anlage nicht an.')
  // the datapoint answers on a device that offers it: the card «Stromnetz» has its row with its value
  await fake('status', 'POST', { unit: 'controller', id: 1106 })
  await page.goto(base('live'))
  await overviewReady(page)
  await expect.poll(async () => (await gridRows(page)).map((r) => [r.name, r.value])).toEqual([
    ['Betriebsart von SmartGuard', 'Automatikbetrieb']
  ])
})

test('F6 F3 a state the device names in English reads in the words of the user: the Smart Grid status is «Kein Signal»', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  await expect(card(page, 'grid')).toHaveCount(0)
  const values = [
    ...await page.locator('.slot .card p.value').allTextContents(),
    ...await page.locator('.slot .card dd').evaluateAll((dds) => dds.map((dd) => Array.from(dd.childNodes).filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? '').join('').trim()))
  ]
  expect(values.length).toBeGreaterThanOrEqual(10)
  expect(values.filter((f) => /^(None|Forced|Off)$/.test(f))).toEqual([])
  // the options of 2702 stand in its editor, which «Profi» opens with «Bearbeiten»
  await chooseLevel(page, 'expert')
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="2703"] .reading')).toHaveText('Kein Signal')
  await openEditor(page.locator('tr[data-datapoint="2702"]'))
  const options = await page.locator('tr[data-datapoint="2702"] select option').allTextContents()
  expect(options).toContain('Kein Signal')
  expect(options).not.toContain('None')
  await page.goto(`${base('live')}/unit/1009/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1024"] .reading')).toHaveText('Keine Anforderung über die Datenverbindung')
  await page.goto(`${base('live')}/unit/1002/1`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="1024"] .reading')).toHaveText('Aus')
})

test('F6 F3 F27 an idle lock is listed under System and an active lock reappears on the controller', async ({ page }) => {
  // Keep the grid card available through its supported operating mode.
  await fake('status', 'POST', { unit: 'controller', id: 1106 })
  await loggedIn(page, 'live')
  await overviewReady(page)
  const grid = card(page, 'grid').locator('.card.grid')
  await expect(card(page, 'grid').getByRole('heading')).toHaveText('Stromnetz')
  await expect(grid.locator('dt').filter({ hasText: 'EVU-Sperre Status' })).toHaveCount(0)
  // no note of the type the device sent, and the card is in order
  await expect(grid.locator('.note')).toHaveCount(0)
  await expect(grid).toHaveAttribute('data-state', 'ok')
  // the marker of the card has the colour of success
  const colours = await card(page, 'grid').locator('.card-heading .metric-symbol').evaluate((symbol) => {
    const probe = document.createElement('div')
    probe.style.background = 'var(--state-success)'
    document.body.append(probe)
    const success = getComputedStyle(probe).backgroundColor
    probe.remove()
    return { marker: getComputedStyle(symbol, '::after').backgroundColor, success }
  })
  expect(colours.marker).toBe(colours.success)
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await expect(page.locator('tr[data-datapoint="2053"]')).toHaveCount(0)
  await page.goto(`${base('live')}/system`)
  await expect(page.locator('.inactive-datapoints tr[data-unit="controller"][data-datapoint="2053"]')).toContainText('EVU-Sperre Status')
  await fake('values', 'POST', STATE_CHANGES[0])
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await expect.poll(() => observedDatapoint(page, 'live', 'controller', 2053), { timeout: 60_000 }).toMatchObject({
    status: 200, body: { reading: { state: 'value', value: true } }
  })
  await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveText('Aktiviert', { timeout: 60_000 })
})

for (const width of [1280, 400]) {
  test(`F7 F30 the state timeline shows the name of every row in full at ${width} px`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: 900 })
    const figure = await timelineBaseline(page)
    await fake('values', 'POST', STATE_CHANGES[0])
    await fake('values', 'POST', STATE_CHANGES[1])
    for (const { unit, id } of STATE_CHANGES.slice(0, 2)) {
      await expect(figure.locator(`.timeline-row[data-series="${unit}/${id}"] .bar`).first()).toBeVisible({ timeout: 60_000 })
    }
    const names = await timelineTableNames(figure, 8)
    await page.keyboard.press('Escape')
    await expect(async () => {
      const problems = await figure.evaluate((chart, all) => {
        const found: string[] = []
        for (const name of all) {
          const shown = Array.from(chart.querySelectorAll('.timeline-row[data-row] .timeline-label')).filter((e) => (e.textContent ?? '').trim() === name)
          if (shown.length !== 1) { found.push(`«${name}» appears ${shown.length} times in the chart`); continue }
          const box = shown[0].getBoundingClientRect()
          const outer = chart.getBoundingClientRect()
          if (box.width === 0) found.push(`«${name}» has no box`)
          if (box.left < outer.left - 0.5) found.push(`«${name}» starts outside its panel`)
          if (box.right > outer.right + 0.5) found.push(`«${name}» ends outside its panel`)
        }
        return found
      }, names)
      expect(problems).toEqual([])
      expect(await clippedFindings(page, 'figure[data-chart="timeline"]')).toEqual([])
      const smallest = await smallestText(page, 'figure[data-chart="timeline"]')
      expect(smallest.size, `«${smallest.text}» is set at ${smallest.size}px`).toBeGreaterThanOrEqual(10)
    }).toPass({ timeout: 30_000 })
  })
}

test('F7 F30 each bar of the state timeline starts at the time of its first value, and the time axis names the times', async ({ page }) => {
  test.setTimeout(180_000)
  // the rows that changed are drawn: eight states change after their first value
  const before = await changeStates(page)
  const figure = timeline(page)
  const starts = await figure.locator('figure.timeline').evaluate(chart => {
    const from = Number(chart.getAttribute('data-from'))
    const to = Number(chart.getAttribute('data-to'))
    return [...chart.querySelectorAll('.timeline-row[data-series]')].flatMap(row => {
      const first = row.querySelector('.bar')
      if (!first) return []
      const track = first.parentElement!.getBoundingClientRect()
      const at = Number(first.getAttribute('data-from'))
      const fraction = Math.min(1, Math.max(0, (at - from) / (to - from)))
      return [{ key: row.getAttribute('data-series'), at, actual: first.getBoundingClientRect().left, expected: track.left + fraction * track.width }]
    })
  })
  expect(starts.length).toBeGreaterThanOrEqual(8)
  for (const start of starts) expect(Math.abs(start.actual - start.expected), `${start.key} begins at its first reading`).toBeLessThanOrEqual(1.5)
  const stateKeys = new Set(STATE_CHANGES.map(({ unit, id }) => `${unit}/${id}`))
  const sameRound = starts.filter(({ key }) => key && stateKeys.has(key))
  expect(sameRound).toHaveLength(stateKeys.size)
  expect(new Set(sameRound.map(({ at }) => at)).size).toBe(1)
  for (const start of sameRound) expect(start.at, `${start.key} has a baseline before the change`).toBeLessThanOrEqual(before)
  // the axis names the times: distinct, in order, side by side
  const readTicks = () => figure.locator('svg text.tick:visible, .timeline-tick:visible').evaluateAll((els) => els
    .map((e) => ({ text: (e.textContent ?? '').trim(), box: e.getBoundingClientRect() }))
    .filter((t) => /^\d{2}:\d{2}(:\d{2})?$/.test(t.text))
    .map((t) => ({ text: t.text, left: t.box.left, right: t.box.right })))
  // the live axis starts when the page opened and grows with the time since; it names at least three times once the page ran a few seconds
  await expect.poll(async () => (await readTicks()).length, { timeout: 30_000 }).toBeGreaterThanOrEqual(3)
  const ticks = await readTicks()
  expect(new Set(ticks.map((t) => t.text)).size).toBe(ticks.length)
  ticks.sort((a, b) => a.left - b.left)
  for (let i = 1; i < ticks.length; i++) expect(ticks[i].left, `${ticks[i - 1].text} and ${ticks[i].text} overlap`).toBeGreaterThanOrEqual(ticks[i - 1].right)
})

test('F7 F30 the recorded history starts a few minutes ago, so every bar of the 24 hours stands at the right end of its row', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const now = Math.floor(Date.now() / 1000)
  for (const value of [true, false]) {
    await fake('values', 'POST', { ...STATE_CHANGES[0], value })
    await expect.poll(async () => {
      const answer = await (await page.request.get(`${base('postgres')}/api/history?series=controller/2053&from=${now - 300}&to=${now + 3600}`)).json()
      return answer.series?.['controller/2053']?.at(-1)?.v
    }, { timeout: 60_000 }).toBe(Number(value))
  }
  // Use just the recent part of the recorded history, keeping the full chart range.
  await page.route(url => url.pathname === '/api/history', async route => {
    const response = await route.fetch()
    const history = await response.json()
    for (const series of Object.keys(history.series)) {
      history.series[series] = history.series[series].filter((point: { t: number }) => point.t >= now - 300)
    }
    await route.fulfill({ response, json: history })
  })
  await page.reload()
  await overviewReady(page)
  await expect(timeline(page).locator('.timeline-row[data-series="controller/2053"] .bar').nth(1)).toBeAttached({ timeout: 60_000 })
  const places = await timeline(page).locator('.timeline-rows .bar').evaluateAll((els) => els.map((e) => {
    const bar = e.getBoundingClientRect()
    const track = e.closest('.timeline-track')!.getBoundingClientRect()
    return { start: (bar.left - track.left) / track.width }
  }))
  expect(places.length).toBeGreaterThanOrEqual(2)
  for (const p of places) expect(p.start, 'the bar starts at its first value, minutes before the end of 24 hours').toBeGreaterThan(0.9)
  const ticks = await timeline(page).locator('.timeline-tick:visible').evaluateAll((els) => els.map((e) => e.getBoundingClientRect().left))
  expect(ticks.length, 'labels on the axis of 24 hours').toBeGreaterThanOrEqual(3)
  expect(new Set(ticks.map(Math.round)).size,'the labels of the axis stand at different places').toBe(ticks.length)
})

test('F7 F30 the text in the bars of the state timeline reaches 4.5:1 in the light and in the dark theme', async ({ page }) => {
  test.setTimeout(180_000)
  await changeStates(page)
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    const texts = await timeline(page).locator('text.inside, .bar-text').evaluateAll((els) => els.filter((e) => e.getBoundingClientRect().width > 0 && parseFloat(getComputedStyle(e).fontSize) > 0).length)
    expect(texts, `texts inside bars in the ${scheme} theme`).toBeGreaterThanOrEqual(3)
    expect(await contrastFindings(page, 'figure[data-chart="timeline"]'), `the ${scheme} theme`).toEqual([])
  }
})

test('F7 the table of the state timeline has a header row in every language', async ({ page }) => {
  test.setTimeout(180_000)
  await loggedIn(page, 'live')
  await expect(timeline(page).locator('.timeline-rows .bar').first()).toBeAttached({ timeout: 60_000 })
  await openChartTable(timeline(page))
  const header = timeline(page).locator('.chart-options .table table thead th')
  await expect(header).toHaveText(['Zustand', 'Wert', 'Von', 'Bis'])
  await expect(timeline(page).locator('.chart-options .table table tbody tr').first().locator('th, td')).toHaveCount(4)
  for (const [code, words] of [['en', ['State', 'Value', 'From', 'To']], ['fr', ['État', 'Valeur', 'De', 'À']], ['it', ['Stato', 'Valore', 'Da', 'A']]] as const) {
    await page.keyboard.press('Escape')
    await chooseLanguage(page, code)
    await openChartTable(timeline(page))
    await expect(header).toHaveText([...words])
  }
})

test('F30 the state timeline draws both constant and changing states in their own rows', async ({ page }) => {
  test.setTimeout(180_000)
  const figure = await timelineBaseline(page)
  const all = await timelineTableNames(figure, 7)
  const lockName = 'SmartGuard 2.0 · EVU-Sperre Status'
  expect(all).not.toContain(lockName)
  expect(all).not.toContain('SmartGuard 2.0 · Smart Grid Status')
  await page.keyboard.press('Escape')
  const rows = figure.locator('.timeline-row[data-row]')
  await expect(rows.locator('.timeline-label')).toHaveText(all)
  for (const row of await rows.all()) {
    const values = await row.locator('.bar-text').allTextContents()
    expect(new Set(values).size).toBe(1)
    expect(values[0]?.trim()).toBeTruthy()
    await expect(row.locator('.bar').first()).toBeVisible()
  }
  // The lock enters the chart once it has an active reading, with both recorded intervals.
  await fake('values', 'POST', STATE_CHANGES[0])
  await expect(rows).toHaveCount(all.length + 1, { timeout: 60_000 })
  const lock = figure.locator('.timeline-row[data-series="controller/2053"]')
  await expect(lock.locator('.timeline-label')).toHaveText(lockName)
  await expect(lock.locator('.bar-text')).toHaveText(['Deaktiviert', 'Aktiviert'])
  const palette = await figure.evaluate(el => {
    const bars = Array.from(el.querySelectorAll('.timeline-row[data-row] .bar'), bar => ({
      state: bar.querySelector('.bar-text')!.textContent!.trim(), colour: getComputedStyle(bar).backgroundColor,
    }))
    const legend = Array.from(el.querySelectorAll('.state-legend li'), li => ({
      state: li.textContent!.trim(), colour: getComputedStyle(li.querySelector('.state-swatch')!).backgroundColor,
    }))
    return { bars, legend }
  })
  const states = [...new Set(palette.bars.map(bar => bar.state))]
  expect(palette.bars.length, 'the same state occurs in more than one track or interval').toBeGreaterThan(states.length)
  expect(palette.legend.map(entry => entry.state).sort()).toEqual([...states].sort())
  expect(new Set(palette.legend.map(entry => entry.colour)).size).toBe(states.length)
  for (const bar of palette.bars) expect(palette.legend).toContainEqual(bar)
  await expect(figure.locator('.state-legend [data-edit-label], .state-legend .series-value')).toHaveCount(0)
  const table = figure.locator('.chart-options .table')
  const lockHeading = table.getByRole('rowheader').filter({ has: page.locator('[data-edit-label="controller/2053"]') }).first()
  const definition = lockHeading.locator('.abbr-definitions')
  await openChartTable(figure)
  await expect(definition).toBeVisible()
  await expect(definition).toHaveText('EVU = Energieversorgungsunternehmen')
  await expect(figure.locator('.timeline-row[data-row]:not([data-series="controller/2053"]) > .timeline-label')).toHaveText(all)
  const names = await timelineTableNames(figure, all.length + 1)
  expect(names).toContain(lockName)
  expect(names.filter(name => name !== lockName), 'the table keeps every existing row').toEqual(all)
})

test('F7 the ticks of every axis differ from each other', async ({ page }) => {
  await loggedIn(page, 'live')
  await overviewReady(page)
  await expect(card(page, 'chart:curve:1/1').locator('circle.dot').first()).toBeVisible()
  expect(await tickProblems(page)).toEqual([])
})

test('F7 a chart already drawn takes the width of its card when resized, without a new history answer', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  // once the history is drawn, every later request for it waits without an answer
  let hold = false
  let held = 0
  let answers = 0
  await page.route('**/api/history?**', async (route) => {
    if (hold) {
      held++
      return
    }
    await route.continue()
  })
  page.on('response', (response) => { if (new URL(response.url()).pathname === '/api/history') answers++ })
  await loggedIn(page, 'postgres')
  await overviewReady(page)
  const drawings = page.locator('figure.chart svg[data-drawing]')
  await expect(drawings.locator('path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
  hold = true
  // the next round asks again and waits; the answer before it was drawn a round earlier
  await expect.poll(() => held, { timeout: 30_000 }).toBeGreaterThan(0)
  const before = answers
  const drawingCount = await drawings.count()
  const shapes = async (): Promise<Array<{ card: number, drawing: number, logical: number, scale: number }>> => drawings.evaluateAll((els) => els.map((e) => {
    const svg = e as SVGSVGElement
    const figure = svg.closest('figure')!
    const style = getComputedStyle(figure)
    return { card: figure.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight), drawing: svg.getBoundingClientRect().width,
      logical: svg.viewBox.baseVal.width, scale: parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 }
  }))
  const fitted = async (): Promise<void> => {
    expect(await drawings.count(), 'every drawn chart survives resizing').toBe(drawingCount)
    for (const shape of await shapes()) {
      expect(Math.abs(shape.drawing - shape.card), JSON.stringify(shape)).toBeLessThanOrEqual(1)
      expect(Math.abs(shape.logical * shape.scale - shape.card), JSON.stringify(shape)).toBeLessThanOrEqual(1)
    }
  }
  expect(await drawings.count(), 'line charts, bar charts and the heating curve').toBeGreaterThanOrEqual(3)
  await expect(fitted).toPass()
  const beforeWidths = (await shapes()).map(shape => shape.logical)
  await page.setViewportSize({ width: 400, height: 900 })
  await expect(fitted).toPass()
  expect((await shapes()).map(shape => shape.logical)).not.toEqual(beforeWidths)
  await page.setViewportSize({ width: 1280, height: 900 })
  await expect(fitted).toPass()
  await expect.poll(async () => (await shapes()).map(shape => shape.logical)).toEqual(beforeWidths)
  expect(answers, 'no history answer arrived while the window changed').toBe(before)
})

const audited = ['/', '/controller', '/unit/1/1', '/unit/1007/1', '/system', '/changes', '/errors', '/settings']

async function pageReady (page: Page, path: string): Promise<void> {
  if (path === '/') return overviewReady(page)
  if (path === '/system') {
    await expect(page.locator('[data-field="serialNumber"]')).toBeVisible()
    await expect(page.locator('table.units.enabled tr[data-unit="controller"]')).toBeVisible()
    return
  }
  if (path === '/changes') {
    await expect(page.getByRole('heading', { level: 1, name: 'Änderungen' })).toBeVisible()
    await expect(page.locator('.message[role="status"]')).toHaveCount(0)
    return
  }
  if (path === '/errors') {
    await expect(page.getByRole('heading', { level: 1, name: 'Fehler' })).toBeVisible()
    await expect(page.locator('table.problems, [data-errors="empty"]').first()).toBeVisible()
    return
  }
  if (path === '/settings') {
    await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
    return
  }
  await settled(page)
}

test('F3 F6 F7 every text of the overview and the data pages reaches 4.5:1 in both themes and shows no raw backend value', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const findings: string[] = []
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    for (const path of audited) {
      await page.goto(`${base('postgres')}${path}`)
      await pageReady(page, path)
      for (const f of await contrastFindings(page)) findings.push(`${scheme} ${path} ${f.element} «${f.text}»: ${f.problem}`)
      // the lowest ratio of the page: a minimum of 21 lists every text with its ratio
      const ratios = (await contrastFindings(page, 'body', 21)).map((f) => Number(/contrast ([\d.]+):1/.exec(f.problem)?.[1])).filter((n) => !Number.isNaN(n))
      console.log(`lowest contrast ${scheme} ${path}: ${Math.min(...ratios).toFixed(2)}:1 of ${ratios.length} texts`)
      const text = await page.locator('body').innerText()
      for (const raw of text.match(/⟦|\b(None|Forced|BUS cooling|BUS heating|No BUS demand)\b|Some\(|Number\(/g) ?? []) findings.push(`${scheme} ${path}: raw value «${raw}»`)
    }
  }
  expect(findings).toEqual([])
})

test('F3 F6 F7 nothing of the overview and the data pages is cut off or scrolls sideways at 1280 px and at 400 px', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const findings: string[] = []
  for (const width of [1280, 400]) {
    await page.setViewportSize({ width, height: 900 })
    for (const path of audited) {
      await page.goto(`${base('postgres')}${path}`)
      await pageReady(page, path)
      for (const f of await clippedFindings(page)) findings.push(`${width}px ${path} ${f.element} «${f.text}»: ${f.problem}`)
    }
  }
  expect(findings).toEqual([])
})

test('F3 F28 current readings, circuit settings and full values fit their cards at double text size', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await cardsReady(page)
  const cards = page.locator('.overview .slot .card-body > .card')
  const setpoint = card(page, 'circuit:1/2').locator('.metric-pair[data-series="1/2/effective_heating_target"]')
  for (const [width, percent] of [[320, 200], [390, 100], [1280, 100]]) {
    await page.setViewportSize({ width, height: 900 })
    await page.evaluate(size => {
      document.documentElement.style.fontSize = size + '%'
      document.body.style.fontFamily = '"DejaVu Sans", sans-serif'
    }, percent)
    await expect(setpoint.locator('dt')).toBeVisible()
    await expect(setpoint.locator('dd .metric-quantity')).toBeVisible()
    await expect(cards.locator('a')).toHaveCount(0)
    await expect(cards.locator('.metric-quantity').first()).toBeVisible()
    const pageWidth = await page.evaluate(() => document.documentElement.scrollWidth)
    expect(pageWidth, `${width} px, ${percent}% text: the page fits the window`).toBeLessThanOrEqual(width + 1)
    const overflow = await cards.evaluateAll(elements => elements.filter(card => {
      const bounds = card.getBoundingClientRect()
      const range = document.createRange()
      range.selectNodeContents(card)
      return card.scrollWidth > card.clientWidth + 1 || Array.from(range.getClientRects())
        .some(rect => rect.width > 0 && (rect.left < bounds.left - 1 || rect.right > bounds.right + 1))
    }).map(card => card.closest('.slot')?.getAttribute('data-card')))
    expect(overflow, `${width} px, ${percent}% text`).toEqual([])
  }
})

test('F3 the check of cut-off text passes only the visually hidden name of the ui-kit, and reports a tiny text without that style', async ({ page }) => {
  await loggedIn(page, 'live')
  await cardsReady(page)
  // Both spans use the shipped tight-header label rule. Only its intentional clip is removed on the second.
  const metrics = await page.evaluate(() => {
    const probe = document.createElement('header')
    probe.id = 'clip-probe'
    probe.className = 'top'
    probe.dataset.layout = 'tight'
    const button = document.createElement('button')
    button.className = 'account-button'
    const hidden = document.createElement('span')
    hidden.className = 'label'
    hidden.textContent = 'hidden name of the kit'
    const clipped = hidden.cloneNode() as HTMLSpanElement
    clipped.textContent = 'text cut by accident'
    clipped.style.clipPath = 'none'
    button.append(hidden, clipped)
    probe.append(button)
    document.querySelector('main')!.append(probe)
    return [hidden, clipped].map(label => ({
      width: label.clientWidth, height: label.clientHeight, textOverflows: label.scrollWidth > label.clientWidth,
      overflow: getComputedStyle(label).overflow, clip: getComputedStyle(label).clipPath
    }))
  })
  expect(metrics).toEqual(['inset(50%)', 'none'].map(clip => ({ width: 1, height: 1, textOverflows: true, overflow: 'hidden', clip })))
  const texts = (await clippedFindings(page, '#clip-probe')).map((f) => f.text)
  expect(texts).toContain('text cut by accident')
  expect(texts).not.toContain('hidden name of the kit')
})
