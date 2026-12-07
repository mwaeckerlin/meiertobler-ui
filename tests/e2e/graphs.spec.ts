import { test, expect, type Locator, type Page } from '@playwright/test'
import { base, card, cardRows, chooseLanguage, csrf, loggedIn, openPage, overviewReady, reset, type Variant } from './stack'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

test.beforeEach(async () => { await reset() })

const chart = (page: Page, title: string) => page.locator('figure.chart').filter({ has: page.getByRole('heading', { name: title, exact: true }) })

/**
 * A line with at least two points has an `L` command in its path. A line of equal values is
 * flat and has no height, which Playwright counts as invisible, so the test asks for the path.
 */
async function hasLine (page: Page, title: string): Promise<void> {
  await expect(chart(page, title).locator('svg path.series[d*="L"]').first()).toBeAttached({ timeout: 60_000 })
}

async function sql (statement: string): Promise<string> {
  const result = await compose(stackState(), ['exec', '-T', 'postgres', 'psql', '-qAt', '-v', 'ON_ERROR_STOP=1', '-U', 'recorder', '-d', 'history'], { input: statement, quiet: true })
  if (result.code !== 0) throw new Error(result.output)
  return result.output.trim()
}

test('F7 switching recorder cadence keeps temperature peaks connected and draws an isolated reading after a gap (postgres)', async ({ page }, testInfo) => {
  const state = stackState()
  const restart = async () => {
    const result = await compose(state, ['restart', '--timeout', '5', 'app-postgres'], { quiet: true })
    expect(result.code, result.output).toBe(0)
    await waitFor('app-postgres', async () => (await fetch(`${base('postgres')}/healthz`)).ok, 120)
  }
  // Use an empty historical window. The test recorder keeps writing today's measurements.
  const boundary = Math.floor(Date.now() / 1000) - 23 * 3600
  const start = Number(await sql(`SELECT t FROM generate_series(${boundary}, ${boundary + 21 * 3600}, 4800) AS t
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
    await expect(page.locator('.source[data-recorder="active"]')).toHaveText('Aufgezeichneter Verlauf mit einzelnen Messwerten.')
    const figure = chart(page, 'Aussen und Wärmepumpe')
    const line = figure.locator('path.series[data-series="controller/1115"]')
    await expect(line).toBeAttached()
    await figure.scrollIntoViewIfNeeded()
    const screenshot = testInfo.outputPath('recorder-cadence.png')
    await figure.screenshot({ path: screenshot, animations: 'disabled' })
    await testInfo.attach('recorder-cadence', { path: screenshot, contentType: 'image/png' })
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
      // All these peaks must appear, in time order, in the same stroke.
      const expected = [12, 24, 9, 18, 10, 28, 16, 17, 19, 21, 23, 27, 13]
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
      const scale = svg.getScreenCTM()?.a ?? 0
      const expected = parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.875
      const frame = svg.closest('figure')!.getBoundingClientRect()
      const box = svg.getBoundingClientRect()
      const title = svg.getAttribute('aria-label')
      const errors = box.left < frame.left || box.right > frame.right ? [`${title}: drawing outside card`] : []
      for (const text of Array.from(svg.querySelectorAll<SVGTextElement>('text:not(.tooltip-text)'))) {
        const size = parseFloat(getComputedStyle(text).fontSize) * scale
        const textBox = text.getBBox()
        if (Math.abs(size - expected) > 0.5) errors.push(`${title}: ${text.textContent}: size ${size}, expected ${expected}`)
        if (textBox.x < -1 || textBox.x + textBox.width > svg.viewBox.baseVal.width + 1) errors.push(`${title}: ${text.textContent}: outside viewBox`)
      }
      return errors
    }))
    expect(findings).toEqual([])
  }).toPass({ timeout: 30_000 })
}

async function commonCharts (page: Page): Promise<void> {
  await hasLine(page, 'Aussen und Wärmepumpe')
  await hasLine(page, 'Heiz-/Kühlkreis 50: Vorlauf, Rücklauf, Sollwerte und Grenzen')
  await hasLine(page, 'Warmwasser')
  await hasLine(page, 'Elektrische Leistung und Heizleistung')
  await expect(chart(page, 'Elektrische Leistung und Heizleistung')).toContainText('ganzen Kilowatt')
  await hasLine(page, 'Leistungszahl')
  await expect(chart(page, 'Laufstunden pro Tag').locator('path.fill')).toHaveCount(1)
  await expect(chart(page, 'Schaltungen pro Tag').locator('path.fill')).toHaveCount(1)
  await expect(chart(page, 'Heiz-/Kühlkreis 50: Vorlauf in Abhängigkeit von der Aussentemperatur').locator('circle.dot').first()).toBeVisible()
  // the heating curve names its limits with their values, in the drawing or below it
  const curve = chart(page, 'Heiz-/Kühlkreis 50: Vorlauf in Abhängigkeit von der Aussentemperatur')
  for (const name of ['Vorlauf Max.', 'Vorlauf Min. normal', 'Vorlauf Min. reduziert']) {
    await expect(curve.locator('text.ref-label, p.facts[data-facts="outside"]').filter({ hasText: new RegExp(`${name.replace(/\./g, '\\.')} \\d+\\.\\d`) })).toHaveCount(1)
  }
  const timeline = chart(page, 'Betriebszustände über die Zeit')
  // the rows that changed in the period are drawn, the others are folded; together they are the rows of the table
  await expect(timeline.locator('.timeline-rows .bar, details.unchanged').first()).toBeAttached()
  await expect(async () => {
    const counts = await timeline.evaluate((figure) => ({
      table: new Set(Array.from(figure.querySelectorAll('details.table tbody th')).map((th) => (th.textContent ?? '').trim())).size,
      drawn: figure.querySelectorAll('.timeline-rows .timeline-row:not(.timeline-axis)').length,
      folded: figure.querySelectorAll('details.unchanged dt').length
    }))
    expect(counts.table).toBeGreaterThanOrEqual(8)
    expect(counts.drawn + counts.folded, `rows of bars and folded rows: ${JSON.stringify(counts)}`).toBe(counts.table)
  }).toPass({ timeout: 30_000 })
  // the device refuses 1106, so its row stays out; the states it answers have theirs
  await expect(timeline).toContainText('EVU-Sperre Status')
  await expect(timeline).toContainText('Smart Grid Status')
  await expect(timeline).not.toContainText('Betriebsart von SmartGuard')
  // the disabled circuit 70 and the disabled cooling buffer have no series
  await expect(page.getByRole('heading', { name: 'Heiz-/Kühlkreis 70: Vorlauf, Rücklauf, Sollwerte und Grenzen' })).toHaveCount(0)
  await expect(chart(page, 'Speicher').locator('path.series[data-series="4/1/1001"]')).toHaveCount(0)
  // no line chart has a legend: each line ends in its name
  await expect(page.locator('figure.line-chart .legend')).toHaveCount(0)
  // the crosshair names every line at the hovered time
  const svg = chart(page, 'Aussen und Wärmepumpe').locator('svg[role="img"]')
  // the box exists once the drawing is laid out: wait for that state, the box of a drawing not yet visible is null
  await expect(svg).toBeVisible()
  const box = await svg.boundingBox()
  if (!box) throw new Error('the chart has no box')
  // hover() scrolls the chart into view; the position is relative to the chart
  await svg.hover({ position: { x: box.width * 0.9, y: box.height / 2 } })
  const tooltip = chart(page, 'Aussen und Wärmepumpe').locator('.chart-tooltip .tooltip-text').filter({ hasText: 'Aussentemperatur' })
  await expect(tooltip).toBeVisible()
  // the overview draws its charts anew in place with every new reading, which changes the path of
  // the line; the crosshair stays while the pointer stays
  const line = svg.locator('path.series').first()
  const before = await line.getAttribute('d')
  await expect(line).not.toHaveAttribute('d', before ?? '', { timeout: 30_000 })
  await expect(tooltip).toBeVisible({ timeout: 1000 })
  // the table opens with its summary: wait for the open state of the details, then for its first row; the overview draws its
  // charts anew with every reading, so the click is repeated while the details is not open, under a total bound of 30 s, the
  // limit the expectation had; the whole case took 10 to 15 s in the measurements of 2026-12-01 (artifacts/measure-context-*)
  const details = chart(page, 'Aussen und Wärmepumpe').locator('details.table')
  await expect(async () => {
    if (!(await details.evaluate((el) => (el as HTMLDetailsElement).open))) await chart(page, 'Aussen und Wärmepumpe').getByText('Tabelle').click()
    await expect(details).toHaveJSProperty('open', true, { timeout: 2000 })
  }).toPass({ timeout: 30_000 })
  await expect(details.locator('table tbody tr').first()).toBeVisible()
}

for (const variant of ['postgres', 'mariadb', 'mysql'] as Variant[]) {
  test(`F7 F8 graphs from the recorder history in ${variant}`, async ({ page }) => {
    await loggedIn(page, variant)
    await expect(page.locator('.source[data-recorder="active"]')).toHaveText('Aufgezeichneter Verlauf mit einzelnen Messwerten.')
    await commonCharts(page)
    // no fault: the status of the header is in order, and the overview has no fault banner
    await expect(page.locator('header.top .status')).toHaveAttribute('data-state', 'ok')
    await expect(page.locator('section.message.alarm')).toHaveCount(0)
    await page.getByRole('button', { name: '7 Tage' }).click()
    await expect(page.getByRole('button', { name: '7 Tage' })).toHaveAttribute('aria-pressed', 'true')
    await expect(page.locator('.source')).toHaveText('Aufgezeichneter Verlauf mit Mittelwerten über 15 Minuten.')
  })
}

test('F7 F30 charts fit their cards; series controls stay together below the drawing and preserve the chosen series after resize and reload', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1080 })
  await loggedIn(page, 'postgres')
  await overviewReady(page)
  await hasLine(page, 'Aussen und Wärmepumpe')
  const figure = chart(page, 'Aussen und Wärmepumpe')
  const details = figure.locator('details.series')
  const selected = figure.locator('label.series-row[data-series="1007/1/1008"] input')
  await expect(async () => {
    for (const list of await page.locator('figure.chart details.series').all()) {
      if (!(await list.evaluate(el => (el as HTMLDetailsElement).open))) await list.locator('summary').click()
    }
    await expect(selected).toBeVisible()
  }).toPass()
  const seriesName = figure.locator('label.series-row[data-series="1007/1/1008"] .series-name')
  await expect(seriesName).toHaveText(/\S/)
  const fullName = await seriesName.innerText()
  await selected.uncheck()
  await expect(figure.locator('path.series[data-series="1007/1/1008"]')).toHaveCount(0)
  await expect(figure.locator('details.table').getByRole('columnheader', { name: fullName, exact: true, includeHidden: true })).toHaveCount(1)
  const highlighted = figure.locator('svg path.series').first()
  const highlightedKey = await highlighted.getAttribute('data-series')
  await figure.locator(`label.series-row[data-series="${highlightedKey}"]`).hover()
  await expect(highlighted).toHaveClass(/highlighted/)
  await expect(figure.locator('svg path.series.dimmed').first()).toBeAttached()
  await figure.locator(`label.series-row[data-series="${highlightedKey}"] input`).focus()
  await expect(highlighted).toHaveClass(/highlighted/)
  await selected.focus()
  await figure.locator('figcaption').hover()
  await expect(highlighted).not.toHaveClass(/highlighted/)
  const titles = await page.locator('figure.chart h3').allTextContents()
  for (const width of [1720, 1024, 768, 390, 320, 1720]) {
    await page.setViewportSize({ width, height: 1080 })
    await expect(page.locator('figure.chart h3')).toHaveText(titles)
    await expect(async () => {
      const measurements = await page.locator('figure.chart').evaluateAll(figures => figures.flatMap(figure => {
        const plot = figure.querySelector<SVGSVGElement>('svg[role="img"]')
        if (!plot) return []
        const frame = figure.getBoundingClientRect()
        const drawing = plot.getBoundingClientRect()
        const ticks = Array.from(plot.querySelectorAll<SVGTextElement>('text.tick'))
        const small = parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.875
        const scale = plot.getScreenCTM()?.a ?? 0
        const controls = figure.querySelector('details.series')?.getBoundingClientRect()
        const rows = Array.from(figure.querySelectorAll('label.series-row')).map(row => {
          const bounds = row.getBoundingClientRect()
          const key = row.querySelector('.key')!.getBoundingClientRect()
          const name = row.querySelector('.series-name')!.getBoundingClientRect()
          const value = row.querySelector('.series-value')!.getBoundingClientRect()
          return { fits: bounds.left >= frame.left && bounds.right <= frame.right && name.right <= bounds.right && value.right <= bounds.right,
            grouped: key.width < bounds.width / 8 && key.right <= name.left && key.left >= bounds.left }
        })
        return [{ title: figure.querySelector('h3')?.textContent, fits: drawing.left >= frame.left && drawing.right <= frame.right,
          readable: ticks.every(tick => parseFloat(getComputedStyle(tick).fontSize) * scale >= small - 0.5),
          plotFirst: !controls || controls.top >= drawing.bottom, rows }]
      }))
      expect(measurements.length).toBeGreaterThan(3)
      for (const measurement of measurements) {
        expect(measurement.fits, JSON.stringify(measurement)).toBe(true)
        expect(measurement.readable, JSON.stringify(measurement)).toBe(true)
        expect(measurement.plotFirst, JSON.stringify(measurement)).toBe(true)
        expect(measurement.rows.every(row => row.fits && row.grouped), JSON.stringify(measurement)).toBe(true)
      }
    }).toPass({ timeout: 30_000 })
    await expect(selected).not.toBeChecked()
    await expect(details).toHaveJSProperty('open', true)
  }
  await page.reload()
  await expect(selected).not.toBeChecked()
  await expect(async () => {
    if (!(await details.evaluate(el => (el as HTMLDetailsElement).open))) await details.locator('summary').click()
    await expect(selected).toBeVisible()
  }).toPass()
  await selected.check()
  await expect(figure.locator('path.series[data-series="1007/1/1008"]')).toBeAttached()
  await details.locator('summary').click()
  await figure.locator('.chart-ends li[data-series="1007/1/1008"]').hover()
  await expect(figure.locator('path.series[data-series="1007/1/1008"]')).toHaveClass(/highlighted/)
  await figure.locator('figcaption').hover()
})

test('F30 the chart names every selected series and distinguishes a missing reading from zero at the inspected time', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  let firstReading: number | undefined
  await page.route(url => url.pathname === '/api/history', async route => {
    const response = await route.fetch()
    const answer = await response.json()
    const query = new URL(route.request().url()).searchParams
    if (Object.hasOwn(answer.series, 'controller/1115')) {
      const time = firstReading ??= Number(query.get('from')) + 3600
      for (const [key, readings] of Object.entries({
        'controller/1115': [[0, 0], [120, 2]],
        '1007/1/1008': [[60, 41], [120, 42]],
        '1007/1/1009': [[0, 39], [120, 40]]
      })) {
        answer.series[key] = readings.map(([offset, v]) => ({ t: time + offset, v }))
      }
    }
    await route.fulfill({ response, json: answer })
  })
  await loggedIn(page, 'postgres')
  const figure = chart(page, 'Aussen und Wärmepumpe')
  const slider = figure.getByRole('slider')
  await expect(slider).toHaveAttribute('aria-valuemax', '3')
  await slider.press('Home')
  const entries = figure.locator('.chart-tooltip dd')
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
  await expect(figure.locator('.chart-tooltip')).toBeVisible()
  await cursor.press('ArrowRight')
  await expect(cursor).toHaveAttribute('aria-valuenow', '2')
  await cursor.press('End')
  await expect.poll(async () => cursor.evaluate(element => element.getAttribute('aria-valuenow') === element.getAttribute('aria-valuemax'))).toBe(true)
  await cursor.press('Escape')
  await expect(figure.locator('.chart-tooltip')).toHaveCount(0)
  const details = figure.locator('details.series')
  if (!await details.evaluate(element => (element as HTMLDetailsElement).open)) await details.locator('summary').click()
  const switches = await details.getByRole('switch').all()
  const original = await Promise.all(switches.map(control => control.isChecked()))
  try {
    for (const control of switches) await control.uncheck()
    await expect(figure.locator('.chart-no-series')).toHaveText(/Datenreihen/)
    await expect(figure.locator('svg.plot')).toHaveCount(0)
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
      for (const width of [1720, 390]) {
        await page.setViewportSize({ width, height: 1080 })
        await readableCharts(page)
      }
    }
  }
  const outdoor = chart(page, 'Aussen und Wärmepumpe')
  const plot = outdoor.locator('svg[role="img"]')
  const plotBox = await plot.boundingBox()
  if (!plotBox) throw new Error('the outdoor plot has no box')
  await plot.hover({ position: { x: plotBox.width / 2, y: plotBox.height / 2 } })
  const readout = outdoor.locator('.chart-tooltip')
  await expect(readout).toBeVisible()
  await expect(readout.locator('dt')).toHaveCount(await outdoor.locator('input[role="switch"]:checked').count())
  const fits = await readout.evaluate(tooltip => {
    const frame = tooltip.closest('figure')!.getBoundingClientRect()
    return [tooltip, ...Array.from(tooltip.querySelectorAll('dt, dd, .tooltip-text'))].every(element => {
      const box = element.getBoundingClientRect()
      return box.left >= frame.left && box.right <= frame.right
    })
  })
  expect(fits, 'the complete tooltip and its full names fit the narrow card at doubled base font').toBe(true)
  await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
  for (const language of ['de', 'fr', 'it', 'en'] as const) {
    await chooseLanguage(page, language)
    await expect(page.locator('figure.chart svg[role="img"]').first()).toBeVisible()
    await expect(page.locator('figure.chart .chart-axis-unit').first()).toBeVisible()
  }
  await chooseLanguage(page, 'de')
  await checkHistoricalEnergyCharts(page)
})

async function checkHistoricalEnergyCharts (page: Page): Promise<void> {
  // One completed day with 2 kW for heating throughout, at CHF 0.30/kWh.
  // The recorder stores one amount and its measurement coverage per quarter hour.
  const day = '2019-03-11'
  const first = Date.parse(`${day}T00:00:00+01:00`) / 1000
  const last = first + 86_400
  const settings = `${base('postgres')}/api/energy/settings`
  const response = await page.request.get(settings)
  expect(response.ok()).toBe(true)
  const { settings: original } = await response.json()
  const headers = { 'x-csrf-token': await csrf(page, base('postgres')) }
  const periods = [{ valid_from: day, name: 'Messtarif', components: [{ name: 'Strom', price: 30 }], vat_included: true, vat_percent: 0 }]
  expect(await sql(`SELECT COUNT(*) FROM energy_quarter WHERE bucket >= ${first} AND bucket < ${last}`)).toBe('0')
  await sql(`INSERT INTO energy_quarter (bucket, consumer, amount, covered)
    SELECT t, 'heating', 0.5, 900 FROM generate_series(${first}, ${last - 900}, 900) AS t`)
  try {
    expect((await page.request.post(settings, { headers, data: { ...original, periods } })).status()).toBe(200)
    await checkEnergyChartLayout(page, day)
  } finally {
    try {
      expect((await page.request.post(settings, { headers, data: original })).status()).toBe(200)
    } finally {
      await sql(`DELETE FROM energy_quarter WHERE consumer = 'heating' AND bucket >= ${first} AND bucket < ${last}`)
    }
  }
}

async function checkEnergyChartLayout (page: Page, day: string): Promise<void> {
  await openPage(page, 'Energiekosten')
  await page.getByRole('button', { name: 'Tag', exact: true }).click()
  await page.locator('input[name="day"]').fill(day)
  const consumerTable = page.locator('table.energy-costs')
  await expect(consumerTable).toHaveAttribute('data-range', `${day} ${day}`)
  await expect(consumerTable.locator('tfoot [data-field="kwh"]')).toHaveAttribute('data-value', '48')
  await expect.poll(async () => Number(await consumerTable.locator('tfoot [data-field="chf"]').getAttribute('data-value'))).toBeCloseTo(14.4, 5)
  const cost = chart(page, 'Kosten pro Stunde')
  await expect(cost.locator('svg[role="img"]')).toBeVisible({ timeout: 60_000 })
  const currencyTotals = cost.locator('.series-total .series-value abbr')
  await expect(currencyTotals.first()).toBeVisible()
  for (const abbreviation of await currencyTotals.all()) {
    await expect(abbreviation).toHaveText('CHF')
    await expect(abbreviation).toHaveAttribute('title', 'Schweizer Franken')
  }
  const drawnTotals = cost.locator('svg .end-label text.label.end').filter({ hasText: 'CHF' })
  await expect(drawnTotals.first()).toBeVisible()
  const lastColumn = Number(await cost.locator('g.end-label[data-column]').getAttribute('data-column'))
  const intervalSum = await cost.locator('details.table tbody tr').nth(lastColumn).locator('td').last().textContent()
  await expect(drawnTotals).toHaveCount(1)
  await expect(drawnTotals.locator('.number')).toHaveText(`${intervalSum} CHF`)
  await expect(cost.locator('.period-totals')).toHaveText('Summe je Datenreihe im gewählten Zeitraum')
  for (const total of await drawnTotals.all()) await expect(total.locator('..').locator('title')).toHaveText('CHF: Schweizer Franken')
  await expect(cost.locator('svg rect[data-value] title').first()).toContainText('\nCHF: Schweizer Franken')
  await cost.locator('details.table summary').click()
  await expect(cost.locator('details.table tbody tr').first()).toBeVisible()
  await expect(consumerTable.locator('thead th')).toHaveCount(7)
  const francs = consumerTable.locator('thead abbr').filter({ hasText: /^CHF$/ })
  await expect(francs).toHaveCount(2)
  for (const abbreviation of await francs.all()) await expect(abbreviation).toHaveAttribute('title', 'Schweizer Franken')
  const columnNames = await consumerTable.locator('thead th').allTextContents()
  const labelledValues = await consumerTable.locator('td[data-field]').evaluateAll(cells => cells.map(cell => ({
    column: (cell as HTMLTableCellElement).cellIndex, label: cell.getAttribute('data-label')
  })))
  expect(labelledValues.length).toBeGreaterThan(6)
  for (const cell of labelledValues) expect(cell.label).toBe(columnNames[cell.column])
  const consumerInventory = await consumerTable.locator('tr').allTextContents()
  for (const fontSize of ['100%', '200%']) {
    await page.evaluate(size => { document.documentElement.style.fontSize = size }, fontSize)
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      for (const width of [1720, 390]) {
        await page.setViewportSize({ width, height: 1080 })
        await readableCharts(page, 2)
        await expect(consumerTable.locator('tr')).toHaveText(consumerInventory)
        const measured = await consumerTable.evaluate(table => {
          const frame = table.parentElement!
          const runs: { text: string, lines: number }[] = []
          const walker = document.createTreeWalker(table, NodeFilter.SHOW_TEXT)
          while (walker.nextNode()) {
            const text = walker.currentNode.textContent!.trim()
            if (!text) continue
            const range = document.createRange()
            range.selectNode(walker.currentNode)
            runs.push({ text, lines: new Set(Array.from(range.getClientRects()).map(box => box.top)).size })
          }
          return { runs, frameLeft: frame.getBoundingClientRect().left, frameRight: frame.getBoundingClientRect().right,
            viewport: document.documentElement.clientWidth, overflow: getComputedStyle(frame).overflowX,
            unknown: Array.from(table.querySelectorAll('[data-state="unassigned"]')).map(cell => ({
              text: cell.textContent!.trim(), label: cell.querySelector('span')!.getAttribute('aria-label'),
              marker: getComputedStyle(cell, '::before').content
            })) }
        })
        expect(measured.runs.length).toBeGreaterThan(20)
        expect(measured.runs.every(run => run.lines === 1), JSON.stringify(measured.runs)).toBe(true)
        expect(measured.frameLeft).toBeGreaterThanOrEqual(0)
        expect(measured.frameRight).toBeLessThanOrEqual(measured.viewport)
        expect(measured.overflow).toBe('auto')
        expect(measured.unknown.length).toBeGreaterThan(0)
        for (const cell of measured.unknown) {
          expect(cell.text).toMatch(/^(Nicht zugeordnet|—)$/)
          expect(cell.label).toBe('Nicht zugeordnet')
          expect(cell.marker).toBe('none')
        }
        await consumerTable.locator('thead th').first().scrollIntoViewIfNeeded()
        await consumerTable.evaluate(table => { table.parentElement!.scrollLeft = table.parentElement!.scrollWidth })
        await expectVisibleColumn(consumerTable.locator('thead th').last(), 'right')
        await consumerTable.evaluate(table => { table.parentElement!.scrollLeft = 0 })
        await expectVisibleColumn(consumerTable.locator('thead th').first(), 'left')
      }
    }
  }
  await page.evaluate(() => { document.documentElement.style.removeProperty('font-size') })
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
    await expect(cost.locator('details.table')).toHaveJSProperty('open', true)
    await expect(consumerTable.locator('tr')).toHaveText(consumerInventory)
    if (media === 'print') {
      const printed = await consumerTable.evaluate(table => ({
        width: table.clientWidth, contentWidth: table.scrollWidth,
        rows: Array.from(table.querySelectorAll('tbody tr, tfoot tr')).map(row => getComputedStyle(row).display),
        cells: Array.from(table.querySelectorAll('td[data-field]')).map(cell => {
          const value = cell.querySelector('.energy-amount')!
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

async function expectVisibleColumn (column: Locator, edge: 'left' | 'right'): Promise<void> {
  await expect(column).toBeInViewport()
  const visible = await column.evaluate((cell, edge) => {
    const frame = cell.closest('table')!.parentElement!
    const frameBox = frame.getBoundingClientRect()
    const left = Math.max(frameBox.left + frame.clientLeft, 0)
    const right = Math.min(frameBox.left + frame.clientLeft + frame.clientWidth, document.documentElement.clientWidth)
    const top = Math.max(frameBox.top + frame.clientTop, 0)
    const bottom = Math.min(frameBox.top + frame.clientTop + frame.clientHeight, document.documentElement.clientHeight)
    const content = document.createRange()
    content.selectNodeContents(cell)
    const text = content.getBoundingClientRect()
    const box = cell.getBoundingClientRect()
    // At 200% the consumer column can be wider than a phone; scrolling to its start
    // must reveal the full heading and the left edge, just as the end reveals the right edge.
    const fits = box.width <= right - left
    return {
      text: text.left >= left && text.right <= right && text.top >= top && text.bottom <= bottom,
      clipped: Math.max(0, fits || edge === 'left' ? left - box.left : 0, fits || edge === 'right' ? box.right - right : 0, top - box.top, box.bottom - bottom)
    }
  }, edge)
  expect(visible.text, 'the full heading lies inside the visible scroll frame').toBe(true)
  expect(visible.clipped, 'clipped pixels at the outermost cell edge').toBeLessThanOrEqual(1)
}

test('F7 F9 graphs without recorder show the values since the page opened', async ({ page }) => {
  await loggedIn(page, 'live')
  await expect(page.locator('.source[data-recorder="inactive"]')).toContainText('Ohne Aufzeichnung')
  await expect(page.getByRole('button', { name: '7 Tage' })).toHaveCount(0)
  await commonCharts(page)
  const outdoor = card(page, 'outdoor').locator('article.card.figure')
  await expect(outdoor.locator('h3')).toHaveText('Aussentemperatur IST')
  await expect(outdoor.locator('p.value')).toContainText('°C')
  const pump = card(page, 'pump:1007/1')
  await expect(pump.locator('dt')).toHaveText(['Heizleistung Wärmepumpe', 'Elektrische Leistung Wärmepumpe', 'Leistungszahl'])
  await expect.poll(async () => (await cardRows(pump)).find((r) => r.name === 'Leistungszahl')?.value).toMatch(/^\d+\.\d$/)
  // 2053 arrives as a boolean, the form the interface expects: the value stands in the card «Stromnetz» without a note
  const grid = card(page, 'grid')
  await expect.poll(async () => (await cardRows(grid)).find((r) => r.name === 'EVU-Sperre Status')?.value).toBe('Deaktiviert')
  await expect(grid.locator('.note')).toHaveCount(0)
  // no fault: the status panel says so, and the overview has no fault banner
  await expect(page.locator('section.message.alarm')).toHaveCount(0)
  await page.locator('header.top .status').click()
  await expect(page.locator('.popover:not([hidden]) .status-panel section').first().locator('p.dot')).toHaveText('Keine Störung gemeldet.')
})
