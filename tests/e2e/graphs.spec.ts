import { test, expect, type Locator, type Page } from '@playwright/test'
import { base, card, cardRows, chooseLanguage, chooseLevel, csrf, fake, loggedIn, openChartMenu, openChartTable, openPage, postgresSql as sql, overviewReady, reset, resetView, type Variant } from './stack'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

test.beforeEach(async () => { await reset() })

test('F7 one chart compares house and pool readings and states with a selectable horizontal axis', async ({ page }) => {
  await fake('config', 'POST', { unit: '1/2', config: { enabled: true, label: '60: Pool Anforderung extern' } })
  const latest = Math.floor(Date.now() / 1000) - 20 * 60
  const history = [
    ['controller/1115', [4, 6, 8]],
    ['1007/1/1038', [100, 101, 102]],
    ['1/1/1001', [31, 29, 27]],
    ['1/2/1001', [45, 36, 30]],
    ['1/2/5003', [1, 0, 0]]
  ] as const
  const series = history.map(([key]) => `'${key}'`).join(',')
  const start = Number(await sql(`SELECT t FROM generate_series(${latest - 20 * 3600}, ${latest}, 180) AS t
    WHERE NOT EXISTS (SELECT FROM history_raw WHERE series IN (${series}) AND history_raw.t BETWEEN t.t AND t.t + 120)
    ORDER BY t DESC LIMIT 1;`))
  expect(start, 'the comparison fixture has an unused time window').toBeGreaterThan(0)
  const values = history.flatMap(([key, values]) => values.map((value, index) => `('${key}',${start + index * 60},${value})`))
  await sql(`INSERT INTO history_raw (series,t,v) VALUES ${values.join(',')};`)
  try {
    await loggedIn(page, 'postgres')
    await resetView(page, 'postgres')
    await page.reload()
    const comparison = card(page, 'chart:curve:comparison')
    const temperaturePlot = comparison.locator('svg.scatter-plot')
    await expect(temperaturePlot).toHaveCount(1)
    await expect(temperaturePlot.locator('circle[data-series="1/1/1001"]').first()).toBeVisible()
    await expect(temperaturePlot.locator('circle[data-series="1/2/1001"]').first()).toBeVisible()
    await expect(temperaturePlot.locator('.axis-label').last()).toContainText(/Aussentemperatur.*°C/)
    const counter = card(page, 'chart:cycles:1007/1')
    const counterPlot = counter.locator('svg.plot')
    await expect(counterPlot.locator('.plot-ground')).toBeVisible()
    await expect.poll(() => page.evaluate(() => {
      const fontScale = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16
      const geometry = (key: string, captionSelector: string) => {
        const svg = document.querySelector<SVGSVGElement>(`section.board .slot[data-card="${key}"] svg.plot`)
        if (!svg) return null
        const drawing = svg.getBoundingClientRect()
        // A chart starts at its default viewBox width before measuring its own card.
        if (Math.abs(drawing.width - svg.viewBox.baseVal.width * fontScale) > 1) return null
        const ground = svg.querySelector('.plot-ground')?.getBoundingClientRect()
        const caption = svg.querySelector(captionSelector)?.getBoundingClientRect()
        const legend = svg.closest('figure')?.querySelector('.chart-ends')?.getBoundingClientRect()
        if (!ground?.height || !caption?.height || !legend?.height) return null
        return { plotTop: ground.top - drawing.top, plotHeight: ground.height, legendTop: legend.top - drawing.top, captionLeft: caption.left - drawing.left }
      }
      const scatter = geometry('chart:curve:comparison', '.axis-label')
      const bars = geometry('chart:cycles:1007/1', '.tick.unit')
      if (!scatter || !bars) return ['Both charts must have responsive geometry']
      const differences = []
      for (const coordinate of ['plotTop', 'plotHeight', 'legendTop', 'captionLeft'] as const) {
        const difference = Math.abs(scatter[coordinate] - bars[coordinate])
        if (difference >= 1) differences.push(`${coordinate} differs by ${difference}px`)
      }
      return differences
    })).toEqual([])

    const edit = async () => {
      await openChartMenu(comparison)
      await comparison.getByRole('button', { name: 'Bearbeiten', exact: true }).click()
      return page.getByRole('dialog', { name: 'Bearbeiten' })
    }
    const dialog = await edit()
    const axes = dialog.getByRole('group', { name: 'X-Achse' })
    await expect(axes.getByRole('radio')).toHaveCount(2)
    await expect(axes.getByRole('radio', { name: '1. Datenreihe' })).toBeChecked()
    await expect(dialog.locator('[data-chosen-series]').first()).toHaveAttribute('data-chosen-series', 'controller/1115')
    await dialog.getByRole('searchbox').fill('Betriebsstatus aktuell')
    await dialog.locator('input[type=checkbox][value="1/2/5003"]').check()
    await page.keyboard.press('Escape')
    await expect(comparison.locator('svg.scatter-plot circle[data-series="1/2/5003"]').first()).toBeVisible()
    await expect(comparison.locator('svg.scatter-plot .tick', { hasText: 'Bereitschaft' }).first()).toBeVisible()
    const change = await edit()
    const stateGrip = change.locator('[data-chosen-series="1/2/5003"] [data-chart-grip]')
    for (let i = 0; i < 3; i += 1) await stateGrip.press('ArrowUp')
    await expect(change.locator('[data-chosen-series]').first()).toHaveAttribute('data-chosen-series', '1/2/5003')
    await page.keyboard.press('Escape')
    await expect(comparison.locator('svg.scatter-plot .tick', { hasText: 'Bereitschaft' }).first()).toBeVisible()
    await expect.poll(async () => (await (await page.request.get(`${base('postgres')}/api/view`)).json()).layout.chart_x?.['chart:curve:comparison']).toBe('1/2/5003')

    await page.reload()
    await expect(comparison.locator('svg.scatter-plot .axis-label', { hasText: 'Betriebsstatus aktuell' }).first()).toBeVisible()
    const next = await edit()
    const nextAxes = next.getByRole('group', { name: 'X-Achse' })
    await expect(nextAxes.getByRole('radio', { name: '1. Datenreihe' })).toBeChecked()
    await expect(next.locator('[data-chosen-series]').first()).toHaveAttribute('data-chosen-series', '1/2/5003')
    await nextAxes.getByRole('radio', { name: 'Zeit', exact: true }).check()
    await page.keyboard.press('Escape')
    await expect(comparison.locator('path.series[data-series="1/1/1001"]').first()).toBeVisible()
    await expect(comparison.locator('svg.scatter-plot')).toHaveCount(0)
    await expect(comparison.locator('.timeline-track').first()).toBeVisible()
  } finally {
    await sql(`DELETE FROM history_raw WHERE (series,t,v) IN (${values.join(',')});`)
    if (page.url().startsWith(base('postgres'))) await resetView(page, 'postgres')
  }
})

const chart = (page: Page, title: string) => page.locator('.slot[data-plot], figure.chart:not(.slot *)').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

/**
 * A line with at least two points has an `L` command in its path. A line of equal values is
 * flat and has no height, which Playwright counts as invisible, so the test asks for the path.
 */
async function hasLine (page: Page, title: string): Promise<void> {
  await expect(chart(page, title).locator('svg path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
}


test('F7 switching recorder cadence keeps temperature peaks connected and draws an isolated reading after a gap (postgres)', async ({ page }, testInfo) => {
  const state = stackState()
  const restart = async () => {
    const result = await compose(state, ['restart', '--timeout', '5', 'app-postgres'], { quiet: true })
    expect(result.code, result.output).toBe(0)
    await waitFor('app-postgres', async () => (await fetch(`${base('postgres')}/healthz`)).ok, 120)
  }
  // Keep the fixture separate from the live recorder's samples on the previous day.
  const sampleDate = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10)
  const boundary = Date.parse(`${sampleDate}T03:00:00Z`) / 1000
  const start = Number(await sql(`SELECT t FROM generate_series(${boundary}, ${boundary + 12 * 3600}, 4800) AS t
    WHERE NOT EXISTS (SELECT FROM history_raw WHERE series='controller/1115' AND history_raw.t BETWEEN t.t - 1000 AND t.t + 4800)
      AND NOT EXISTS (SELECT FROM recorder_timing WHERE since BETWEEN t.t AND t.t + 4800)
    ORDER BY t DESC LIMIT 1;`))
  expect(start, 'the fixture has an unused time window').toBeGreaterThan(0)
  const samples = new Map<number, number>([[0, 12], [300, 24], [600, 9], [900, 18], [1200, 10]])
  const timings = new Map<number, number>([[0, 300], [1200, 3]])
  let t = 1200
  for (let i = 1; i <= 80; ++i) {
    t += 3
    samples.set(t, i === 39 ? 28 : i % 2 ? 12 : 14)
  }
  for (const [interval, temperature] of [[6, 16], [12, 17], [24, 19], [48, 21], [96, 23], [192, 27], [300, 13]]) {
    timings.set(t, interval)
    t += interval
    samples.set(t, temperature)
  }
  samples.set(t + 1800, 31)
  const times = (entries: Map<number, number>) => [...entries.keys()].map(offset => start + offset).join(',')
  const rows = [...samples].map(([offset, value]) => `('controller/1115',${start + offset},${value})`)
  const changes = [...timings].map(([offset, interval]) => `(${start + offset},${interval},${interval})`)
  await sql(`BEGIN; INSERT INTO history_raw (series,t,v) VALUES ${rows.join(',')};
    INSERT INTO recorder_timing (since,interval_seconds,keepalive_seconds) VALUES ${changes.join(',')}; COMMIT;`)
  try {
    // The service loads historical recorder intervals on startup.
    await restart()
    await loggedIn(page, 'postgres')
    await page.getByRole('button', { name: 'Eigener Zeitraum', exact: true }).click()
    await page.locator('.period-custom input[name="from"]').fill(sampleDate)
    await page.locator('.period-custom input[name="to"]').fill(sampleDate)
    const figure = chart(page, 'Aussen und Wärmepumpe')
    const line = figure.locator('path.series[data-series="controller/1115"]')
    await expect(line).toBeAttached()
    await expect(page.locator('.overview .page-head .source')).toHaveCount(0)
    await figure.scrollIntoViewIfNeeded()
    await expect(async () => {
      const segments = await line.evaluate(el => {
        const svg = el.closest('svg')!
        const ticks = Array.from(svg.querySelectorAll('.gridlines line + text.tick')).filter(tick => tick.previousElementSibling?.hasAttribute('y1'))
        const y1 = Number(ticks[0].previousElementSibling!.getAttribute('y1'))
        const y2 = Number(ticks[1].previousElementSibling!.getAttribute('y1'))
        const v1 = Number(ticks[0].textContent)
        const v2 = Number(ticks[1].textContent)
        const style = getComputedStyle(el)
        return (el.getAttribute('d') ?? '').split('M').filter(Boolean).map(part => {
          const coordinates = Array.from(part.matchAll(/(?:^|L)([-.\d]+),([-.\d]+)/g), match => ({ x: Number(match[1]), y: Number(match[2]) }))
          return {
            values: coordinates.map(({ y }) => Math.round(v1 + (v2 - v1) * (y - y1) / (y2 - y1))),
            firstX: coordinates[0].x, lastX: coordinates.at(-1)!.x,
            dot: /l\s*0(?:\.0+)?[ ,]+0(?:\.0+)?\s*$/.test(part) && style.strokeLinecap === 'round' && parseFloat(style.strokeWidth) > 0 && style.stroke !== 'none'
          }
        })
      })
      // The start, extrema and end must appear in time order in the same stroke.
      const expected = [12, 24, 9, 18, 10, 28, 27, 13]
      const index = segments.findIndex(({ values }) => {
        let match = 0
        for (const value of values) if (value === expected[match]) ++match
        return match === expected.length
      })
      expect(index, 'slow, fast and gradually slowing samples form one line').toBeGreaterThanOrEqual(0)
      const isolated = segments[index + 1]
      expect(isolated?.values, 'the next segment contains only the reading after the outage').toEqual([31])
      expect(isolated.firstX).toBeGreaterThan(segments[index].lastX)
      expect(isolated.dot, 'a visible dot paints that isolated measurement').toBe(true)
    }).toPass({ timeout: 30_000 })
    const screenshot = testInfo.outputPath('recorder-cadence.png')
    await figure.screenshot({ path: screenshot, animations: 'disabled' })
    await testInfo.attach('recorder-cadence', { path: screenshot, contentType: 'image/png' })
  } finally {
    await sql(`BEGIN; DELETE FROM history_raw WHERE series='controller/1115' AND t IN (${times(samples)});
      DELETE FROM recorder_timing WHERE since IN (${times(timings)}); COMMIT;`)
    await restart()
  }
})

/** Checks the text after the browser has applied the viewBox transform and current base font. */
async function readableCharts (page: Page, minimum = 3): Promise<void> {
  await expect(async () => {
    expect(await page.locator('figure.chart svg[role="img"]').count()).toBeGreaterThanOrEqual(minimum)
    const findings = await page.locator('figure.chart svg[role="img"]').evaluateAll(plots => plots.flatMap(plot => {
      const svg = plot as SVGSVGElement
      const toScreen = svg.getScreenCTM()
      if (!toScreen) return ['The chart has no screen transform.']
      const scale = toScreen.a
      const toViewBox = toScreen.inverse()
      const viewBox = svg.viewBox.baseVal
      const expected = parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.875
      const frame = svg.closest('figure')!.getBoundingClientRect()
      const box = svg.getBoundingClientRect()
      const title = svg.getAttribute('aria-label')
      const errors = box.left < frame.left || box.right > frame.right ? [`${title}: drawing outside card`] : []
      const titleButton = svg.closest('.slot')?.querySelector<HTMLElement>('.card-heading [data-board-action="rename"]')
      if (titleButton) {
        const bounds = titleButton.getBoundingClientRect()
        const text = document.createRange()
        text.selectNodeContents(titleButton)
        if (Array.from(text.getClientRects()).some(line => line.top < bounds.top - 1 || line.bottom > bounds.bottom + 1))
          errors.push(`${title}: partly visible title line`)
        if (!titleButton.title) errors.push(`${title}: missing full title`)
      }
      for (const text of Array.from(svg.querySelectorAll<SVGTextElement>('text:not(.tooltip-text)'))) {
        const size = parseFloat(getComputedStyle(text).fontSize) * scale
        // A scatter panel translates its labels before they reach the chart's viewBox.
        const textBox = text.getBoundingClientRect()
        const start = new DOMPoint(textBox.left, textBox.top).matrixTransform(toViewBox)
        const end = new DOMPoint(textBox.right, textBox.bottom).matrixTransform(toViewBox)
        if (Math.abs(size - expected) > 0.5) errors.push(`${title}: ${text.textContent}: size ${size}, expected ${expected}`)
        if (start.x < viewBox.x - 1 || end.x > viewBox.x + viewBox.width + 1) errors.push(`${title}: ${text.textContent}: outside viewBox`)
        if (text.classList.contains('axis-label') && (start.y < viewBox.y - 1 || end.y > viewBox.y + viewBox.height + 1)) {
          errors.push(`${title}: ${text.textContent}: above or below viewBox`)
        }
      }
      return errors
    }))
    expect(findings).toEqual([])
  }).toPass({ timeout: 30_000 })
}

async function enableTimelineSignals (): Promise<void> {
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  await fake('values', 'POST', { unit: 'controller', id: 2703, value: 1 })
}

async function commonCharts (page: Page): Promise<void> {
  await hasLine(page, 'Aussen und Wärmepumpe')
  await hasLine(page, '50 FBH Haus: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  await hasLine(page, 'Warmwasser')
  await hasLine(page, 'Stromverbrauch und Heizleistung')
  await expect(chart(page, 'Stromverbrauch und Heizleistung')).toContainText('ganzen Kilowatt')
  await hasLine(page, 'Effizienz der Wärmepumpe')
  // The rolling 24-hour window can contain samples on two different Swiss calendar days.
  await expect(chart(page, 'Betriebsstunden Verdichter').locator('g.bar path.fill[d^="M"]').first()).toBeAttached()
  await expect(chart(page, 'Schaltzyklen Verdichter').locator('g.bar path.fill[d^="M"]').first()).toBeAttached()
  await expect(chart(page, '50 FBH Haus: Vorlauf in Abhängigkeit von der Aussentemperatur').locator('circle.dot').first()).toBeVisible()
  // the heating curve names its limits with their values, in the drawing or below it
  const curve = chart(page, '50 FBH Haus: Vorlauf in Abhängigkeit von der Aussentemperatur')
  for (const name of ['Vorlauf Max.', 'Vorlauf Min. normal', 'Vorlauf Min. reduziert']) {
    const listed = curve.locator('.chart-ends li').filter({ hasText: name })
    const outside = curve.locator('p.facts[data-facts="outside"]').filter({ hasText: name })
    await expect(listed.or(outside)).toHaveCount(1)
    if (await listed.count()) await expect(listed.locator('.series-value')).toHaveText(/\d+[.,]\d\s*°C/)
    else await expect(outside).toContainText(new RegExp(`${name.replace(/\./g, '\\.')} \\d+\\.\\d`))
  }
  const timeline = chart(page, 'Betriebszustände über die Zeit')
  await expect(timeline.locator('.timeline-rows .bar').first()).toBeAttached()
  await expect(async () => {
    const names = await timeline.evaluate((figure) => ({
      table: [...new Set(Array.from(figure.querySelectorAll('.chart-options .table tbody th > .name')).map(th => th.textContent?.trim()))],
      drawn: Array.from(figure.querySelectorAll('.timeline-row[data-row] > .timeline-label'), label => label.textContent?.trim())
    }))
    expect(names.table.length).toBeGreaterThanOrEqual(9)
    expect(names.drawn).toEqual(names.table)
  }).toPass({ timeout: 30_000 })
  // Reset makes the simulator refuse 1106. A reading from an earlier session still belongs on the timeline.
  await expect(timeline).toContainText('EVU-Sperre Status')
  await expect(timeline).toContainText('Smart Grid Status')
  const now = Math.floor(Date.now() / 1000)
  const operatingHistory = await page.request.get(new URL('/api/history', page.url()).href, {
    params: { series: 'controller/1106', from: now - 86_400, to: now + 1 }
  })
  expect(operatingHistory.ok()).toBeTruthy()
  const operatingSamples = (await operatingHistory.json()).series['controller/1106'] ?? []
  const operatingRow = timeline.locator('.chart-options .table tbody th', { hasText: 'Betriebsart von SmartGuard' })
  if (operatingSamples.some((sample: { v: number | null }) => sample.v !== null)) {
    await expect(operatingRow.first()).toBeAttached()
  } else {
    await expect(operatingRow).toHaveCount(0)
  }
  // the disabled circuit 70 and the disabled cooling buffer have no series
  await expect(page.locator('[data-card="chart:circuit:1/3"]')).toHaveCount(0)
  await expect(page.locator('path.series[data-series="4/1/1001"]')).toHaveCount(0)
  await expect(chart(page, 'Aussen und Wärmepumpe').locator('.chart-ends')).toBeVisible()
  // the crosshair names every line at the hovered time
  const svg = chart(page, 'Aussen und Wärmepumpe').locator('svg[role="img"]')
  const drawing = chart(page, 'Aussen und Wärmepumpe').getByRole('slider')
  const readout = chart(page, 'Aussen und Wärmepumpe').locator('[data-chart-readout]')
  // Recheck the hit point if the live drawing was replaced or moved by the sticky toolbar.
  await expect.poll(async () => {
    if (!await drawing.isVisible()) return false
    const point = await drawing.evaluate(area => {
      area.scrollIntoView({ block: 'center' })
      const plot = area.querySelector('svg.plot')
      const ground = plot?.querySelector('.plot-ground')?.getBoundingClientRect()
      if (!ground?.width || !ground.height) return null
      const x = ground.left + ground.width * 0.9
      const y = ground.top + ground.height / 2
      return plot?.contains(document.elementFromPoint(x, y)) ? { x, y } : null
    })
    if (!point) return false
    // Leaving the plot between attempts lets a newly mounted plot receive pointer entry.
    await page.mouse.move(0, 0)
    await page.mouse.move(point.x, point.y)
    return readout.isVisible()
  }, { timeout: 15_000 }).toBe(true)
  // the overview draws its charts anew in place with every new reading, which changes the path of
  // the line; the crosshair stays while the pointer stays
  const line = svg.locator('path.series').first()
  const before = await line.getAttribute('d')
  await expect(line).not.toHaveAttribute('d', before ?? '', { timeout: 30_000 })
  await expect(readout).toBeVisible({ timeout: 1000 })
  const outdoor = chart(page, 'Aussen und Wärmepumpe')
  await openChartTable(outdoor)
  await expect(outdoor.locator('.chart-options .table tbody tr').first()).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(outdoor.locator('.chart-options .popover')).toBeHidden()
  await expect(outdoor.locator('[data-chart-menu]')).toBeFocused()
}

test('F7 F8 an unavailable controller mode appears on the timeline only after a recorded observation', async ({ page }) => {
  const unit = 'controller', id = 1106
  const now = Math.floor(Date.now() / 1000)
  const before = Number(await sql(`SELECT t FROM generate_series(${now - 2 * 86400}, ${now - 9 * 86400}, -86400) AS t
    WHERE NOT EXISTS (SELECT FROM history_raw WHERE series IN ('controller/2053','controller/1106')
      AND history_raw.t BETWEEN t.t - 2 * 86400 AND t.t + 3600) ORDER BY t DESC LIMIT 1;`))
  expect(before, 'an unused historical window in the isolated test database').toBeGreaterThan(0)
  const referenceTime = before - 30
  // An active lock marks the historical window even when the controller currently reports an idle lock.
  await sql(`INSERT INTO history_raw (series,t,v) VALUES ('controller/2053',${referenceTime},1);`)
  const refused = async () => {
    const answer = await page.request.get(`${base('postgres')}/api/units/controller/datapoints/1106`)
    expect(await answer.json()).toMatchObject({ code: 'device_not_available', params: { status: 416 } })
  }
  const timeline = chart(page, 'Betriebszustände über die Zeit')
  const mode = timeline.locator('.chart-options .table tbody th', { hasText: 'Betriebsart von SmartGuard' })
  try {
    await page.clock.setFixedTime(new Date(before * 1000))
    await loggedIn(page, 'postgres')
    await refused()
    await expect(timeline.locator('.chart-options .table tbody th', { hasText: 'EVU-Sperre Status' }).first()).toBeAttached()
    await expect(mode).toHaveCount(0)

    const previous = await sql("SELECT t,v FROM history_raw WHERE series='controller/1106' AND v IS NOT NULL ORDER BY t DESC LIMIT 1;")
    const [lastObservation, lastValue] = previous.split('|').map(Number)
    const value = lastValue === 1 ? 2 : 1
    const label = value === 1 ? 'Handbetrieb' : 'Notbetrieb'
    await fake('values', 'POST', { unit, id, value })
    await fake('status', 'POST', { unit, id })
    const firstObservation = () => sql(`SELECT MIN(t) FROM history_raw
      WHERE series='controller/1106' AND t > ${lastObservation} AND v=${value};`)
    await expect.poll(firstObservation, { timeout: 60_000 }).toMatch(/^\d+$/)
    const recordedAt = await firstObservation()
    await fake('status', 'POST', { unit, id, status: 416 })
    await refused()
    await page.clock.setFixedTime(new Date())
    await page.reload()
    const track = timeline.locator('.timeline-row[data-series="controller/1106"]')
    await expect(track.locator('.timeline-label')).toHaveText('SmartGuard 2.0 · Betriebsart von SmartGuard')
    const bar = track.locator(`.bar[data-from="${recordedAt}"]`)
    await expect(bar).toContainText(label)
    const rows = timeline.locator('.chart-options .table tbody tr').filter({ has: page.locator('th', { hasText: 'Betriebsart von SmartGuard' }) })
    await expect(rows.getByText(label, { exact: true }).first()).toBeAttached()
  } finally {
    await reset()
    await sql(`DELETE FROM history_raw WHERE series='controller/2053' AND t=${referenceTime};`)
  }
})

for (const variant of ['postgres', 'mariadb', 'mysql'] as Variant[]) {
  test(`F7 F8 graphs from the recorder history in ${variant}`, async ({ page }) => {
    await enableTimelineSignals()
    await loggedIn(page, variant)
    await commonCharts(page)
    await expect(page.locator('.overview .page-head .source')).toHaveCount(0)
    // no fault: the status of the header is in order, and the overview has no fault banner
    await expect(page.locator('header.top .status')).toHaveAttribute('data-state', 'ok')
    await expect(page.locator('section.message.alarm')).toHaveCount(0)
    await page.getByRole('button', { name: '7 Tage' }).click()
    await expect(page.getByRole('button', { name: '7 Tage' })).toHaveAttribute('aria-pressed', 'true')
    await expect(page.locator('.source')).toHaveText('15-Minuten-Mittelwerte')
  })
}

test('F7 F30 the legend follows its chart; menu, data table and persistent switches work without changing card geometry', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1080 })
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  const figure = chart(page, 'Aussen und Wärmepumpe')
  await hasLine(page, 'Aussen und Wärmepumpe')
  const menu = figure.locator('[data-chart-menu]'), plot = figure.locator('svg.plot')
  const legend = figure.locator('.chart-ends'), target = '1007/1/1008'
  const row = figure.locator(`.series-row[data-series="${target}"]`)
  const line = plot.locator(`path[data-series="${target}"]`)
  const neighbour = card(page, 'chart:circuit:1/1').locator('figure')
  const name = await row.locator('.series-name').textContent()
  await expect(legend).toBeVisible()
  await expect(neighbour.locator('svg.plot path.series').first()).toHaveAttribute('d', /^M/)
  await expect(menu).toHaveAttribute('aria-expanded', 'false')
  await expect(plot.locator('g.end-label, text.ref-label')).toHaveCount(0)
  let height = 0
  await expect.poll(async () => {
    height = await neighbour.evaluate(el => el.getBoundingClientRect().height)
    return height
  }).toBeGreaterThan(0)
  await menu.focus()
  await menu.press('Enter')
  await expect(row).toBeVisible()
  await row.hover()
  await expect(line).toHaveClass(/highlighted/)
  await row.locator('input').focus()
  await expect(line).toHaveClass(/highlighted/)
  await row.getByRole('switch').uncheck()
  await expect(line).toHaveCount(0)
  await expect(legend.locator(`li[data-series="${target}"]`)).toHaveCount(0)
  await openChartTable(figure)
  await expect(figure.getByRole('columnheader', { name: name!, exact: true })).toBeVisible()
  expect(await neighbour.evaluate(el => el.getBoundingClientRect().height)).toBeCloseTo(height, 0)
  await page.keyboard.press('Escape')
  await expect(menu).toBeFocused()
  for (const width of [1720, 1024, 768, 390, 320, 1720]) {
    await page.setViewportSize({ width, height: 900 })
    await expect(legend).toBeVisible()
    const geometry = await figure.evaluate(el => {
      const box = el.getBoundingClientRect(), svg = el.querySelector('svg.plot')!.getBoundingClientRect()
      const list = el.querySelector('.chart-ends')!.getBoundingClientRect()
      return { plot: svg.width > 0 && svg.left >= box.left && svg.right <= box.right + 1, legend: list.top >= svg.bottom - 1 && list.right <= box.right + 1 }
    })
    expect(geometry).toEqual({ plot: true, legend: true })
    await openChartMenu(figure)
    await expect(row.getByRole('switch')).not.toBeChecked()
    await page.keyboard.press('Escape')
  }
  await page.reload()
  await hasLine(page, 'Aussen und Wärmepumpe')
  await openChartMenu(figure)
  await expect(row.getByRole('switch')).not.toBeChecked()
  await row.getByRole('switch').check()
  await expect(line).toBeAttached()
  await page.keyboard.press('Escape')
  await legend.locator(`li[data-series="${target}"]`).hover()
  await expect(line).toHaveClass(/highlighted/)
})

test('F30 the chart names every selected series and distinguishes a missing reading from zero at the inspected time', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  let firstReading: number | undefined
  let emptySeries = false
  await page.route(url => url.pathname === '/api/history', async route => {
    const response = await route.fetch()
    const answer = await response.json()
    const query = new URL(route.request().url()).searchParams
    if (Object.hasOwn(answer.series, 'controller/1115')) {
      const time = firstReading ??= Number(query.get('from')) + 3600
      for (const [key, readings] of Object.entries({
        'controller/1115': [[0, 0], [120, 2]],
        '1007/1/1008': [[60, 41], [120, 42]],
        '1007/1/1009': emptySeries ? [] : [[0, 39], [120, 40]]
      })) {
        answer.series[key] = readings.map(([offset, v]) => ({ t: time + offset, v }))
      }
    }
    await route.fulfill({ response, json: answer })
  })
  await loggedIn(page, 'postgres')
  await resetView(page, 'postgres')
  await page.reload()
  const figure = chart(page, 'Aussen und Wärmepumpe')
  const slider = figure.getByRole('slider')
  await figure.scrollIntoViewIfNeeded()
  await expect(slider).toHaveAttribute('aria-valuemax', '3')
  await slider.focus()
  await expect(slider).toBeFocused()
  await page.keyboard.press('Home')
  const entries = figure.locator('[data-chart-readout] dd')
  const marks = figure.locator('svg g.hover circle')
  await expect(entries).toHaveText([/0[.,]0\s*°C/, 'Kein Messwert', /39[.,]0\s*°C/])
  await expect(slider).toHaveAttribute('aria-valuetext', /Kein Messwert/)
  await expect(marks).toHaveCount(2)
  await slider.press('ArrowRight')
  await expect(entries).toHaveText(['Kein Messwert', /41[.,]0\s*°C/, 'Kein Messwert'])
  await expect(marks).toHaveCount(1)
  const before = await figure.locator('svg.plot').getAttribute('viewBox')
  await page.setViewportSize({ width: 400, height: 900 })
  await expect(figure.locator('svg.plot')).not.toHaveAttribute('viewBox', before!)
  await expect(slider).toBeFocused()
  await expect(entries).toHaveText(['Kein Messwert', /41[.,]0\s*°C/, 'Kein Messwert'])
  await page.keyboard.press('End')
  await expect(entries).toHaveText([/2[.,]0\s*°C/, /42[.,]0\s*°C/, /40[.,]0\s*°C/])
  emptySeries = true
  await page.reload()
  const absent = figure.locator('.chart-ends li[data-series="1007/1/1009"]')
  const missingOption = figure.locator('.series-row[data-series="1007/1/1009"]')
  for (const level of ['standard', 'expert'] as const) {
    await chooseLevel(page, level)
    await expect(figure.locator('.chart-ends .series-value')).toHaveCount(2)
    await expect(absent).toHaveCount(0)
    await expect(figure.locator('svg .series[data-series="1007/1/1009"]')).toHaveCount(0)
    await openChartMenu(figure)
    await expect(figure.getByRole('switch')).toHaveCount(2)
    await expect(missingOption).toHaveCount(0)
    await openChartTable(figure)
    await expect(figure.getByRole('columnheader')).toHaveCount(3)
    await page.keyboard.press('Escape')
  }
  await chooseLevel(page, 'standard')
})

test('F30 an actual history refresh preserves the inspected measurement and the focused series switch', async ({ page }) => {
  test.setTimeout(180_000)
  await loggedIn(page, 'postgres')
  const figure = card(page, 'chart:circuit:1/1')
  const cursor = figure.getByRole('slider')
  await expect.poll(async () => Number(await cursor.getAttribute('aria-valuemax'))).toBeGreaterThan(2)
  const afterHistoryRefresh = async (old: Locator) => {
    const node = await old.elementHandle()
    if (!node) throw new Error('Missing focused chart control before the poll')
    await page.waitForResponse(response => new URL(response.url()).pathname === '/api/history' && response.ok(), { timeout: 75_000 })
    await expect.poll(() => node.evaluate(element => !element.isConnected), { timeout: 10_000 }).toBe(true)
    await node.dispose()
  }
  await cursor.press('End')
  await page.keyboard.press('ArrowLeft')
  const selected = await cursor.getAttribute('data-inspected-time')
  expect(selected).toMatch(/^\d+/)
  const shown = await figure.locator('[data-chart-readout] p').innerText()
  await afterHistoryRefresh(cursor)
  await expect(cursor).toBeFocused()
  await expect(cursor).toHaveAttribute('data-inspected-time', selected!)
  await expect(figure.locator('[data-chart-readout] p')).toHaveText(shown)

  await openChartMenu(figure)
  const row = figure.locator('.series-row[data-series="1/1/1002"]')
  const control = row.getByRole('switch')
  await control.focus()
  await afterHistoryRefresh(control)
  await expect(figure.locator('[data-chart-menu]')).toHaveAttribute('aria-expanded', 'true')
  await expect(control).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(figure.locator('[data-chart-menu]')).toBeFocused()
  const week = page.getByRole('button', { name: '7 Tage', exact: true })
  await Promise.all([page.waitForResponse(response => new URL(response.url()).pathname === '/api/history' && response.ok()), week.click()])
  await expect(week).toBeFocused()
  await expect(figure.locator('[data-chart-readout]')).toHaveCount(0)
})

test.describe(() => {
  test.use({ hasTouch: true })

  test('F7 F30 the heating curve names its axes and reads both temperatures from the same point by keyboard and pointer', async ({ page }, testInfo) => {
    // These successive readings lie less than one marker width apart on screen.
    const cluster = Array.from({ length: 80 }, (_, i) => [-3 + i * 0.04, 36])
    const samples = [[-5.5, 42], [-5.5, 38.5], ...cluster, [2.5, 31.5]]
    let start: number | undefined
    await page.route(url => url.pathname === '/api/history', async route => {
      const response = await route.fetch()
      const answer = await response.json()
      const query = new URL(route.request().url()).searchParams
      const from = start ??= Number(query.get('from')) + 3600
      for (const [index, key] of ['controller/1115', '1/1/1001'].entries()) {
        if (Object.hasOwn(answer.series, key)) answer.series[key] = samples.map((pair, i) => ({ t: from + i * 120, v: pair[index] }))
      }
      await route.fulfill({ response, json: answer })
    })
    await loggedIn(page, 'postgres')
    const figure = card(page, 'chart:curve:1/1')
    const reader = figure.getByRole('slider')
    const axes = figure.locator('svg .axis-label')
    async function shows (x: string, y: string): Promise<void> {
      // Intl chooses the minus glyph for the browser's Swiss locale.
      const value = (n: string): string => n.replace('−', '[−-]').replace('.', '\\.')
      await expect(reader).toHaveAttribute('aria-valuetext', new RegExp(value(x) + '.*' + value(y)))
      await expect(figure.locator('[data-chart-readout] dd')).toHaveText([new RegExp(value(x)), new RegExp(value(y))])
    }
    await expect(axes).toHaveText(['Vorlauftemperatur (°C)', 'Aussentemperatur (°C)'])
    const flow = figure.locator('.chart-ends li').filter({ has: page.locator('[data-edit-label="1/1/1001"]') })
    await expect(flow.locator('[data-edit-label="1/1/1001"]')).toHaveText('Vorlauftemperatur')
    await expect(flow.locator('.series-value')).toHaveText(/31[.,]5\s*°C/)
    await reader.press('Home')
    await shows('−5.5', '42.0')
    await reader.press('ArrowRight')
    await shows('−5.5', '38.5')
    await expect.poll(async () => figure.evaluate(el => {
      const dot = el.querySelectorAll('circle.dot')[1]
      const ring = el.querySelector('circle.scatter-selection')
      return !!dot && !!ring && ['cx', 'cy'].every(key => dot.getAttribute(key) === ring.getAttribute(key))
    })).toBe(true)
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await expect(figure.locator('.scatter-selection')).toBeVisible()
      await expect(figure.locator('svg .gridlines .tick').filter({hasText:/^32\.5$/})).toBeVisible()
      const dots = figure.locator('circle.dot')
      await expect(dots).toHaveCount(samples.length)
      const overlapping = await dots.nth(2).evaluate(dot => {
        const next = dot.nextElementSibling!.getBoundingClientRect()
        return dot.getBoundingClientRect().right > next.left
      })
      expect(overlapping, 'adjacent measurements overlap at the plotted scale').toBe(true)
      await expect.poll(() => dots.nth(2).evaluate(dot => {
        const style = getComputedStyle(dot)
        return style.stroke === 'none' || style.stroke === style.fill || parseFloat(style.strokeWidth) === 0
      }), {message:'the outline of a later reading must never erase an earlier reading'}).toBe(true)
      await expect(figure.locator('.scatter-selection')).not.toHaveCSS('stroke', 'none')
      const screenshot = testInfo.outputPath('heating-curve-' + colorScheme + '.png')
      await figure.screenshot({ path: screenshot })
      await testInfo.attach('heating-curve-' + colorScheme, { path: screenshot, contentType: 'image/png' })
    }
    await reader.press('End')
    await shows('2.5', '31.5')
    await figure.locator('circle.dot').first().hover()
    await shows('−5.5', '42.0')
    await page.mouse.move(1, 1)
    await reader.press('End')
    await figure.locator('circle.dot').first().tap()
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    await shows('−5.5', '42.0')
    await chooseLanguage(page, 'fr')
    await expect(axes).toHaveText(['Température de départ (°C)', 'Température extérieure (°C)'])
    await reader.press('Home')
    await shows('−5,5', '42,0')
    // The numerical outdoor-temperature scale still has to fit after the width
    // of the vertical scale and the enlarged glyphs have been accounted for.
    const plot = figure.locator('svg.plot')
    const xLabels = plot.locator(':scope > text.tick:not(.axis-label)').filter({ hasNotText: /^$/ })
    const xAxis = async () => xLabels.evaluateAll(labels => labels.map(el => {
      const r = el.getBoundingClientRect()
      return { left: r.left, right: r.right, label: el.textContent }
    }))
    expect((await xAxis()).length).toBeGreaterThanOrEqual(2)
    await page.setViewportSize({width:320,height:900})
    await page.evaluate(() => document.documentElement.style.setProperty('font-size','200%','important'))
    await expect.poll(() => plot.evaluate(svg => Math.abs(svg.getBoundingClientRect().width - (svg as SVGSVGElement).viewBox.baseVal.width * 2))).toBeLessThan(2)
    await expect.poll(async () => {
      const labels = await xAxis()
      return labels.length > 0 && labels.every((label, i) => i === 0 || label.left >= labels[i-1].right + 1)
    }, {message:'adjacent outdoor-temperature labels have separate space at 320 px and 200% font size'}).toBe(true)
    await reader.press('Home')
    const lastPoint = figure.locator('circle.dot').last()
    await lastPoint.evaluate(point => point.scrollIntoView({ block: 'center' }))
    await lastPoint.hover()
    await shows('2,5', '31,5')
  })
})

test('F30 a reader can inspect the first, next and last measurement with the keyboard and restore a chart after hiding every series', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const figure = chart(page, 'Aussen und Wärmepumpe')
  const cursor = figure.getByRole('slider')
  await expect(cursor).toBeVisible()
  await expect.poll(async () => Number(await cursor.getAttribute('aria-valuemax'))).toBeGreaterThan(1)
  await cursor.focus()
  await cursor.press('Home')
  await expect(cursor).toHaveAttribute('aria-valuenow', '1')
  await expect(cursor).toHaveAttribute('aria-valuetext', /\d.*°C/)
  await expect(figure.locator('[data-chart-readout]')).toBeVisible()
  await cursor.press('ArrowRight')
  await expect(cursor).toHaveAttribute('aria-valuenow', '2')
  await cursor.press('End')
  await expect.poll(async () => cursor.evaluate(element => element.getAttribute('aria-valuenow') === element.getAttribute('aria-valuemax'))).toBe(true)
  await cursor.press('Escape')
  await expect(figure.locator('[data-chart-readout]')).toHaveCount(0)
  await openChartMenu(figure)
  const switches = await figure.getByRole('switch').all()
  const original = await Promise.all(switches.map(control => control.isChecked()))
  try {
    for (const control of switches) await control.uncheck()
    await expect(figure.locator('.chart-no-series')).toHaveText(/Datenreihen/)
    await expect(figure.locator('svg.plot')).toHaveCount(0)
    await figure.locator('button[data-chart-menu]').click()
    await figure.getByRole('button', { name: 'Datenreihen auswählen' }).click()
    await expect(switches[0]).toBeVisible()
    await switches[0].check()
    await expect(figure.locator('svg.plot')).toBeVisible()
  } finally {
    for (const [index, control] of switches.entries()) await control.setChecked(original[index])
  }
})

test('F7 F24 F30 chart labels keep the Small font size and fit the card in both themes, with a doubled base font and in print media', async ({ page }) => {
  await loggedIn(page, 'postgres')
  await overviewReady(page)
  await hasLine(page, 'Aussen und Wärmepumpe')
  // The browser's base font is a presentation preference; the real chart and data flow stay in use.
  for (const fontSize of ['100%', '200%']) {
    await page.evaluate(size => { document.documentElement.style.fontSize = size }, fontSize)
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      for (const width of [1720, 320, 390]) {
        await page.setViewportSize({ width, height: 1080 })
        await readableCharts(page)
        if (width === 320 && fontSize === '200%') {
          const firstReading = card(page, 'chart:power:1007/1').locator('.live-legend li').first()
          await expect.poll(() => firstReading.evaluate(row => {
            const region = row.closest('.live-legend')!.getBoundingClientRect()
            return ['.key', 'span:not(.series-value)', '.series-value'].every(key => {
              const part = row.querySelector(key)?.getBoundingClientRect()
              return !!part && part.top >= region.top - 1 && part.bottom <= region.bottom + 1
            })
          }), { message: 'The first series name, colour and measured power fit the enlarged phone legend.' }).toBe(true)
        }
      }
    }
  }
  const outdoor = chart(page, 'Aussen und Wärmepumpe')
  const plot = outdoor.locator('svg[role="img"]')
  const frame = outdoor.locator('figure')
  const legend = outdoor.locator('.live-legend')
  const geometry = () => frame.evaluate(figure => {
    const box = figure.getBoundingClientRect()
    const legend = figure.querySelector('.live-legend')!.getBoundingClientRect()
    return { width: box.width, height: box.height, legendTop: legend.top - box.top, legendHeight: legend.height }
  })
  await plot.scrollIntoViewIfNeeded()
  const before = await geometry()
  const plotBox = await plot.boundingBox()
  if (!plotBox) throw new Error('the outdoor plot has no box')
  await plot.hover({ position: { x: plotBox.width / 2, y: plotBox.height / 2 } })
  const readout = outdoor.locator('[data-chart-readout]')
  await expect(readout).toBeVisible()
  await expect(readout.locator('p')).toBeVisible()
  await expect(readout.locator('dt')).toHaveCount(await legend.locator('li[data-series]').count())
  await expect.poll(geometry).toEqual(before)
  const fits = await readout.evaluate(tooltip => {
    const frame = tooltip.closest('figure')!.getBoundingClientRect()
    return [tooltip, ...Array.from(tooltip.querySelectorAll('p, dt, dd'))].every(element => {
      const box = element.getBoundingClientRect()
      return box.left >= frame.left && box.right <= frame.right
    })
  })
  expect(fits, 'the readout fits the narrow chart at doubled base font').toBe(true)
  await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
  for (const [language, horizontal, vertical] of [['de','Waagrecht','Senkrecht'], ['fr','Axe horizontal','Axe vertical'], ['it','Asse orizzontale','Asse verticale'], ['en','Horizontal','Vertical']] as const) {
    await chooseLanguage(page, language)
    await expect(card(page, 'chart:outdoor').locator('svg .tick.unit')).toHaveText('°C')
    const curve = card(page, 'chart:curve:1/1')
    const axes = curve.locator('svg .axis-label')
    await expect(axes).toHaveCount(2)
    for (const axis of await axes.all()) {
      await expect(axis).toBeVisible()
      await expect(axis).toHaveText(/.+ \(°C\)/)
    }
    const reader = curve.getByRole('slider')
    await expect(reader).toHaveAttribute('aria-valuetext', new RegExp(horizontal + ' · .+' + vertical + ' · .+'))
  }
  await chooseLanguage(page, 'de')
  await checkHistoricalEnergyCharts(page)
})

test('F30 printing an open chart table returns the panel to the document and restores its options afterwards', async ({ page }) => {
  await loggedIn(page, 'postgres')
  const figure = card(page, 'chart:circuit:1/1')
  await openChartTable(figure)
  const panel = figure.locator('.chart-options .popover')
  const table = panel.locator('table')
  await expect(table.locator('tbody tr').first()).toBeVisible()
  await expect(panel).toHaveAttribute('popover', 'manual')
  await page.evaluate(() => window.dispatchEvent(new Event('beforeprint')))
  await page.emulateMedia({ media: 'print' })
  await expect(panel).not.toHaveAttribute('popover', 'manual')
  await expect(panel).toHaveCSS('position', 'static')
  await expect(figure.locator('[data-chart-menu]')).toBeHidden()
  const names = await table.locator('thead th').allTextContents()
  const cells = table.locator('tbody tr').first().locator('td')
  expect(names.length).toBeGreaterThan(4)
  await expect(cells).toHaveCount(names.length - 1)
  for (const cell of await cells.all()) await expect(cell).toHaveAttribute('data-label', /\S/)
  if (names.length < 10) await expect(table.locator('thead')).toBeVisible()
  else expect(await cells.first().evaluate(el => getComputedStyle(el, '::before').content)).not.toBe('none')
  await page.emulateMedia({ media: 'screen' })
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')))
  await expect(panel).toHaveAttribute('popover', 'manual')
  await expect(table).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(panel).toBeHidden()
})

async function checkHistoricalEnergyCharts (page: Page): Promise<void> {
  // Both days use 48 kWh at CHF 0.30/kWh. The first has only historic heating totals.
  // On the second day the recorder also identified two individual circuits and hot water.
  const day = '2019-03-11'
  const mixed = '2019-03-12'
  const first = Date.parse(`${day}T00:00:00+01:00`) / 1000
  const last = first + 86_400
  const settings = `${base('postgres')}/api/energy/settings`
  const response = await page.request.get(settings)
  expect(response.ok()).toBe(true)
  const { settings: original } = await response.json()
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  const periods = [{ valid_from: day, name: 'Messtarif', components: [{ name: 'Strom', price: 30 }], vat_included: true, vat_percent: 0 }]
  // A new recorder first computes from raw samples. Wait for its archive watermark and
  // startup migration before inserting historical buckets with no raw samples.
  await expect.poll(() => sql(`SELECT COUNT(*) FROM history_meta
    WHERE (name = 'energy_until' AND amount >= ${last + 86400}) OR name = 'energy_calculation'`), {
    timeout: 60_000,
  }).toBe('2')
  expect(await sql(`SELECT COUNT(*) FROM energy_quarter WHERE bucket >= ${first} AND bucket < ${last + 86400}`)).toBe('0')
  await sql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT t, 'heating', 0.5, 900 FROM generate_series(${first}, ${last - 900}, 900) AS t
    UNION ALL SELECT t, v.name, v.amount, 900 FROM generate_series(${last}, ${last + 86400 - 900}, 900) AS t
    CROSS JOIN (VALUES ('circuit_1_1',0.125),('circuit_1_2',0.0625),('hot_water',0.0625),('heating@3',0.25)) AS v(name,amount)`)
  try {
    expect((await page.request.post(settings, { headers, data: { ...original, periods } })).status()).toBe(200)
    const historical = await page.request.get(`${base('postgres')}/api/energy/report?from=${day}&to=${day}&step=hour`)
    expect(historical.ok()).toBe(true)
    const { report } = await historical.json()
    expect(report.total.kwh).toBeCloseTo(48, 6)
    expect(report.total.shared_kwh).toBeCloseTo(0, 6)
    const historicalCircuitKwh = Object.entries(report.total.consumers)
      .filter(([code]) => code.startsWith('circuit_')).map(([, amounts]) => (amounts as { kwh: number }).kwh)
    expect(historicalCircuitKwh.length).toBeGreaterThanOrEqual(2)
    expect(historicalCircuitKwh.reduce((sum, kwh) => sum + kwh, 0)).toBeCloseTo(48, 6)
    expect(report.total.chf).toBeCloseTo(14.4, 6)
    expect(report.consumers).not.toContain('heating')
    expect(report.consumers).not.toContain('cooling')
    await checkEnergyChartLayout(page, mixed)
  } finally {
    try {
      expect((await page.request.post(settings, { headers, data: original })).status()).toBe(200)
    } finally {
      await sql(`DELETE FROM energy_quarter WHERE consumer IN ('heating','heating@3','circuit_1_1','circuit_1_2','hot_water') AND bucket >= ${first} AND bucket < ${last + 86400}`)
    }
  }
}

async function checkEnergyChartLayout (page: Page, day: string): Promise<void> {
  await openPage(page, 'Energiekosten')
  await page.getByRole('button', { name: '24 Stunden', exact: true }).click()
  const period = page.locator('.report-page .period-control')
  await period.locator('.period-date').click()
  await period.locator('.period-picker input[type="date"]').fill(day)
  await page.keyboard.press('Escape')
  const consumerTable = page.locator('table.energy-costs')
  await expect(consumerTable).toHaveAttribute('data-range', `${day} ${day}`)
  await expect(consumerTable.locator('tfoot [data-field="kwh"]')).toHaveAttribute('data-value', '48')
  await expect.poll(async () => Number(await consumerTable.locator('tfoot [data-field="chf"]').getAttribute('data-value'))).toBeCloseTo(14.4, 5)
  await expect(consumerTable.locator('tr[data-consumer="heating"], tr[data-consumer="cooling"]')).toHaveCount(0)
  const cost = page.locator('figure.chart').filter({ has: page.getByRole('heading', { name: 'Kosten', exact: true }) })
  const energy = page.locator('figure.chart').filter({ has: page.getByRole('heading', { name: /Energie pro Stunde/ }) })
  // The archive identifies both circuits. The report distributes the shared heating.
  const bars = (figure: Locator): Promise<number> => figure.locator('g.bar rect[data-value]').evaluateAll(rects =>
    rects.reduce((total, rect) => total + Number(rect.getAttribute('data-value')), 0))
  await expect.poll(() => bars(energy)).toBeCloseTo(48, 5)
  await expect.poll(() => bars(cost)).toBeCloseTo(14.4, 5)
  await expect(cost.locator('svg[role="img"]')).toBeVisible({ timeout: 60_000 })
  await expect(cost.locator('.chart-ends, .series-total')).toHaveCount(0)
  await cost.getByRole('slider').press('Home')
  const costReadout = cost.locator('[data-chart-readout]')
  await expect(costReadout.locator('dt').last()).toHaveText('Summe')
  await expect(costReadout.locator('dd').last()).toHaveText('0.60 CHF')
  await cost.getByRole('slider').press('Escape')
  await expect(costReadout).toHaveCount(0)
  const menu = cost.locator('[data-chart-menu]')
  const panel = cost.locator('.chart-options .popover')
  await menu.click()
  await expect(panel).toBeVisible()
  await panel.getByRole('button', { name: 'Schliessen', exact: true }).click()
  await expect(panel).toBeHidden()
  await expect(menu).toBeFocused()
  await menu.click()
  await page.getByRole('heading', { level: 1 }).click()
  await expect(panel).toBeHidden()
  await expect(cost.locator('svg .end-label')).toHaveCount(0)
  const part = cost.locator('g.bar:has(rect[data-value])').last()
  const column = Number(await part.getAttribute('data-column'))
  await openChartTable(cost)
  const tableRow = cost.locator('.chart-options .table tbody tr').nth(column)
  const label = await part.getAttribute('aria-label')
  const values = await tableRow.locator('td[data-label]').filter({ hasText: /\d/ }).evaluateAll(cells => cells.map(item => ({
    consumer: item.getAttribute('data-label'), amount: item.textContent?.trim()
  })))
  expect(values.length).toBeGreaterThan(1)
  for (const { consumer, amount } of values) expect(label).toContain(`${consumer} ${amount} CHF`)
  await expect(cost.locator('.chart-options .table tbody tr').first()).toBeVisible()
  await page.keyboard.press('Escape')
  const fields = ['kwh', 'kwh_share', 'chf', 'chf_share']
  const summaryColumns = consumerTable.locator('thead th')
  await expect(summaryColumns).toHaveCount(1 + fields.length)
  const exactValues = async (row: Locator, amounts: number[]) => {
    for (const [i, field] of ['kwh', 'chf'].entries()) {
      const cell = row.locator(`[data-field="${field}"]`)
      await expect(cell).toHaveAttribute('data-value', /\d/)
      expect(Number(await cell.getAttribute('data-value')), field).toBeCloseTo(amounts[i], 5)
    }
  }
  await exactValues(consumerTable.locator('tbody tr[data-consumer="hot_water"]'), [6, 1.8])
  await expect(consumerTable.locator('[data-energy="shared_heat"]')).toHaveCount(0)
  await exactValues(consumerTable.locator('tfoot tr'), [48, 14.4])
  const consumers = ['circuit_1_1', 'circuit_1_2', 'hot_water']
  const response = await page.request.get(`${base('postgres')}/api/energy/report?from=${day}&to=${day}&step=hour`)
  expect(response.ok()).toBe(true)
  const { report } = await response.json()
  const allocations = consumers.map(code => {
    const part = report.total.consumers[code]
    return [part.kwh + (part.projected_kwh ?? 0) + (part.modelled_kwh ?? 0),
      part.chf + (part.projected_chf ?? 0) + (part.modelled_chf ?? 0)]
  })
  for (const [index, code] of consumers.entries()) {
    await exactValues(consumerTable.locator(`tbody tr[data-consumer="${code}"]`), allocations[index])
  }
  for (const [index, field] of ['kwh_share', 'chf_share'].entries()) {
    await expect(consumerTable.locator(`tfoot [data-field="${field}"]`)).toHaveText('100%')
    const amounts = await Promise.all(consumers.map(async consumer =>
      Number(await consumerTable.locator(`tr[data-consumer="${consumer}"] [data-field="${field}"]`).getAttribute('data-value'))))
    const total = index === 0 ? 48 : 14.4
    for (const [part, amount] of amounts.entries()) {
      expect(Math.abs(amount - 100 * allocations[part][index] / total), consumers[part]).toBeLessThanOrEqual(1)
    }
    expect(amounts.reduce((sum, amount) => sum + amount, 0)).toBe(100)
  }
  await expect(page.locator('table.energy-source-amounts')).toHaveCount(0)
  const consumerInventory = await consumerTable.locator('tr').allTextContents()
  const horizontal = (locator: Locator) => locator.evaluate(table => {
    const frame = table.parentElement!
    const left = frame.getBoundingClientRect().left
    const right = Math.min(frame.getBoundingClientRect().right, document.documentElement.clientWidth)
    const cells = [...table.querySelectorAll('tbody th, tbody td, tfoot td')].filter(c => c.getBoundingClientRect().width > 0)
    return { overflow: frame.scrollWidth - frame.clientWidth, outside: cells.flatMap(c => {
      const r = document.createRange()
      r.selectNodeContents(c)
      return [...r.getClientRects()].filter(b => b.width && (b.left < left - 1 || b.right > right + 1)).map(() => c.textContent)
    }) }
  })
  for (const fontSize of ['100%', '200%']) {
    await page.evaluate(size => { document.documentElement.style.fontSize = size }, fontSize)
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      for (const width of [1720, 390, 320]) {
        await page.setViewportSize({ width, height: 1080 })
        await readableCharts(page, 2)
        await expect(consumerTable.locator('tr')).toHaveText(consumerInventory)
        const warmWater = consumerTable.locator('tbody tr[data-consumer="hot_water"]')
        for (const field of fields) await expect(warmWater.locator(`td[data-field="${field}"]`)).toBeVisible()
        expect(await horizontal(consumerTable)).toEqual({ overflow: 0, outside: [] })
      }
    }
  }
  await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
  await openChartTable(cost)
  for (const media of ['print', 'screen'] as const) {
    await page.emulateMedia({ media })
    await expect(async () => {
      const fits = await page.locator('figure.chart svg[role="img"]').evaluateAll(plots => plots.every(plot => {
        const svg = plot as SVGSVGElement
        const style = getComputedStyle(svg.closest('figure')!)
        const expected = svg.closest('figure')!.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
        return Math.abs(svg.viewBox.baseVal.width - expected) <= 1
      }))
      expect(fits).toBe(true)
    }).toPass()
    if (media === 'screen') await openChartTable(cost)
    await expect(cost.locator('.chart-options .table table')).toBeVisible()
    await expect(consumerTable.locator('tr')).toHaveText(consumerInventory)
    await expect(page.locator('table.energy-source-amounts')).toHaveCount(0)
    if (media === 'print') {
      const warmWater = consumerTable.locator('tr[data-consumer="hot_water"]')
      for (const field of fields) await expect(warmWater.locator(`[data-field="${field}"]`)).toBeVisible()
      const printed = await consumerTable.evaluate(table => ({
        width: table.clientWidth, contentWidth: table.scrollWidth,
        rows: Array.from(table.querySelectorAll('tbody tr, tfoot tr')).map(row => getComputedStyle(row).display),
        cells: Array.from(table.querySelectorAll('td[data-field]')).map(cell => {
          const value = cell.querySelector('.report-amount')!
          const frame = cell.getBoundingClientRect()
          const bounds = value.getBoundingClientRect()
          return { label: cell.getAttribute('data-label')!, prefix: getComputedStyle(cell, '::before').content,
            columns: getComputedStyle(cell).gridTemplateColumns.split(' ').map(Number.parseFloat),
            right: bounds.right, frameRight: frame.right, valueLeft: bounds.left, frameLeft: frame.left,
            align: getComputedStyle(value).textAlign, size: parseFloat(getComputedStyle(value).fontSize) }
        }),
        small: parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.875
      }))
      expect(printed.contentWidth).toBeLessThanOrEqual(printed.width + 1)
      expect(printed.rows.every(display => display === 'block')).toBe(true)
      const rightEdge = printed.cells[0].right
      for (const cell of printed.cells) {
        expect(cell.prefix).toContain(cell.label)
        expect(cell.columns).toHaveLength(2)
        expect(cell.columns.every(width => width > 0)).toBe(true)
        expect(cell.valueLeft).toBeGreaterThan(cell.frameLeft)
        expect(cell.right).toBeLessThanOrEqual(cell.frameRight + 1)
        expect(Math.abs(cell.right - rightEdge)).toBeLessThanOrEqual(1)
        expect(cell.align).toBe('end')
        expect(cell.size).toBeGreaterThanOrEqual(printed.small)
      }
    }
  }
}


test('F7 F9 graphs without recorder show the values since the page opened', async ({ page }) => {
  await enableTimelineSignals()
  await loggedIn(page, 'live')
  await expect(page.locator('.source[data-recorder="inactive"]')).toHaveText('Live seit Seitenaufruf')
  await expect(page.getByRole('button', { name: '7 Tage' })).toHaveCount(0)
  await commonCharts(page)
})

test('F7 F9 live cards show the outdoor temperature, aligned pump readings and grid status without a recorder', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('.source[data-recorder="inactive"]')).toHaveText('Live seit Seitenaufruf')
  const outdoor = card(page, 'outdoor')
  await expect(outdoor.locator('h3')).toHaveText('Aussentemperatur')
  await expect(outdoor.locator('p.value')).toContainText(/\d+(?:[.,]\d+)?\s*°C/)
  const pump = card(page, 'pump:1007/1')
  await expect(pump.locator('.reading-rows > .metric-pair > dt')).toHaveText(['Heizleistung', 'Stromverbrauch', 'Effizienz'])
  await expect.poll(async () => (await cardRows(pump)).find((r) => r.name === 'Effizienz')?.value).toMatch(/^\d+\.\d\s*×$/)
  for (const width of [1720, 390, 320]) {
    await page.setViewportSize({ width, height: 900 })
    const edges = await pump.locator('.metric-quantity').evaluateAll(nodes => nodes.map(node => {
      const range = document.createRange()
      range.selectNodeContents(node)
      return range.getBoundingClientRect().right
    }))
    expect(edges).toHaveLength(3)
    expect(Math.max(...edges) - Math.min(...edges)).toBeLessThanOrEqual(1)
  }
  await page.setViewportSize({ width: 1280, height: 900 })
  // The controller has no active grid signal and the setup does not offer operating mode 1106.
  await expect(card(page, 'grid')).toHaveCount(0)
  // no fault: the status panel says so, and the overview has no fault banner
  await expect(page.locator('header.top .status[data-state="ok"]')).toBeVisible()
  await expect(page.locator('section.message.alarm')).toHaveCount(0)
  await page.locator('header.top .status').click()
  await expect(page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')).toHaveText('Keine Störung')
})
