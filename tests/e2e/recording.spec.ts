import { test, expect, type Page } from '@playwright/test'
import { base, csrf, fake, loggedIn, reset, username } from './stack'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

const SERIES = 'controller/1115'

/**
 * The sample times of one series from an answer of /api/history. A database that is set up
 * answers 200 with `active: true` and an array for every series asked for, empty where nothing is
 * stored (crates/server/src/app.rs `history`, recorder.rs `Store::history`); every other answer
 * is a failed observation and throws, so it never counts as zero samples.
 */
export function samplesOf (status: number, body: unknown): number[] {
  if (status !== 200) throw new Error(`the history answer has status ${status}: ${JSON.stringify(body)}`)
  const answer = body as { active?: unknown, series?: Record<string, unknown> } | null
  if (answer === null || typeof answer !== 'object' || answer.active !== true || typeof answer.series !== 'object' || answer.series === null) {
    throw new Error(`the history answer is no answer of an active store: ${JSON.stringify(body)}`)
  }
  const points = answer.series[SERIES]
  if (!Array.isArray(points)) throw new Error(`the history answer has no series ${SERIES}: ${JSON.stringify(body)}`)
  return points.map((point: { t?: unknown }) => {
    if (typeof point?.t !== 'number') throw new Error(`a point of ${SERIES} has no time: ${JSON.stringify(point)}`)
    return point.t
  })
}

async function recorded (page: Page): Promise<number[]> {
  const now = Math.floor(Date.now() / 1000)
  const answer = await page.request.get(`${base('recording')}/api/history?series=${SERIES}&from=${now - 86400}&to=${now + 5}`)
  return samplesOf(answer.status(), await answer.json())
}

async function loginState (page: Page): Promise<{ state: string, user: string | null, source: string | null }> {
  const answer = await page.request.get(`${base('recording')}/api/recorder`)
  return (await answer.json()).login
}

/**
 * Restarts or starts the service, waits until it answers, lets 75 seconds pass with nobody
 * signed in and then signs in; returns the samples stored between the start and the sign-in.
 * Unchanged values are stored again after RECORDER_KEEPALIVE, which is 1 minute for the
 * recording variants, so one stored sample of the series proves a round of the recorder.
 * Only the recorder of this service writes them: app-recording has a database of its own.
 */
async function samplesWithoutSession (page: Page, command: string[], service: string): Promise<{ between: number[], all: number[], restartedAt: number, signInAt: number }> {
  const started = await compose(stackState(), command, { quiet: true })
  expect(started.code, started.output).toBe(0)
  await waitFor(service, async () => (await fetch(`${base('recording')}/healthz`)).ok, 120)
  const restartedAt = Math.floor(Date.now() / 1000)
  // nobody signs in for longer than the storage interval of 1 minute
  await new Promise((resolve) => setTimeout(resolve, 75_000))
  const signInAt = Math.floor(Date.now() / 1000)
  await page.context().clearCookies()
  await loggedIn(page, 'recording')
  const all = await recorded(page)
  return { between: all.filter((t) => t > restartedAt && t < signInAt), all, restartedAt, signInAt }
}

/** Stops the variant without the key and starts the variant of the positive case again. */
async function restorePositiveService (): Promise<void> {
  const stopNegative = await compose(stackState(), ['--profile', 'negative', 'stop', '--timeout', '5', 'app-recording-nokey'], { quiet: true })
  const start = await compose(stackState(), ['start', 'app-recording'], { quiet: true })
  const failures: string[] = []
  if (stopNegative.code !== 0) failures.push(`stop app-recording-nokey: ${stopNegative.output}`)
  if (start.code !== 0) failures.push(`start app-recording: ${start.output}`)
  if (failures.length === 0) {
    try {
      await waitFor('app-recording', async () => (await fetch(`${base('recording')}/healthz`)).ok, 120)
    } catch (error) {
      failures.push(`app-recording does not answer: ${String(error)}`)
    }
  }
  if (failures.length) throw new Error(`the positive service is not restored: ${failures.join('; ')}`)
}

// the controls of the observation: a failed or malformed answer never counts as zero samples
test('F8 a failed history answer is no observation of zero samples', () => {
  expect(() => samplesOf(403, { code: 'no_session', message: 'sign in' })).toThrow(/status 403/)
  expect(() => samplesOf(500, { code: 'internal' })).toThrow(/status 500/)
  expect(() => samplesOf(200, { active: true, resolution: 'raw', series: {} })).toThrow(/no series/)
  expect(() => samplesOf(200, { active: false, resolution: 'raw', series: {} })).toThrow(/active store/)
  expect(() => samplesOf(200, null)).toThrow(/active store/)
  expect(() => samplesOf(200, { active: true, series: { [SERIES]: [{ v: 1 }] } })).toThrow(/no time/)
  expect(samplesOf(200, { active: true, resolution: 'raw', series: { [SERIES]: [] } })).toEqual([])
  expect(samplesOf(200, { active: true, resolution: 'raw', series: { [SERIES]: [{ t: 5, v: 1 }, { t: 8, v: null }] } })).toEqual([5, 8])
})

test('F8 a recorder update reaches the overview and the controller table without a new device read', async ({ page }) => {
  await reset()
  const frames: { round: number, at: string, value: number }[] = []
  page.on('websocket', socket => {
    if (!socket.url().endsWith('/api/live')) return
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const data = JSON.parse(payload)
      const value = data.readings?.[SERIES]?.value
      if (typeof value === 'number') frames.push({ round: data.at, at: data.observed_at?.[SERIES], value })
    })
  })
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const origin = new URL(root).origin
  const token = await csrf(page, root)
  const upgrade = {
    connection: 'Upgrade', upgrade: 'websocket', 'sec-websocket-version': '13',
    'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ=='
  }
  for (const [requestOrigin, protocol] of [['http://other.example', `smartguard-live, ${token}`], [origin, 'smartguard-live, invalid']]) {
    const refused = await page.request.get(`${root}/api/live`, { headers: {
      ...upgrade, origin: requestOrigin, 'sec-websocket-protocol': protocol
    } })
    expect(refused.status()).toBe(403)
  }
  const controller = await page.context().newPage()
  try {
    const reads = [page, controller].map(tab => {
      const requests: string[] = []
      tab.on('request', request => {
        if (request.url().endsWith('/api/units/controller/datapoints/1115')) requests.push(request.url())
      })
      return requests
    })
    await controller.goto(`${root}/controller`)
    const value = controller.locator('#dp-1115 .reading')
    const card = page.locator('.slot[data-card="outdoor"] .reading-primary > .value')
    await expect(value).toBeVisible()
    await expect(card).toBeVisible()
    await expect.poll(() => frames.length).toBeGreaterThan(0)
    await expect.poll(() => reads[1].length).toBe(1)
    const previousReads = reads.map(requests => requests.length)
    const history = page.waitForResponse(async response => {
      if (!response.ok() || !new URL(response.url()).pathname.endsWith('/api/history')) return false
      const body = await response.json()
      return body.series?.[SERIES]?.some((point: { v: number }) => point.v === 17.1) ?? false
    })
    await fake('values', 'POST', { unit: 'controller', id: 1115, value: 17.1 })
    await expect.poll(() => frames.find(frame => frame.value === 17.1)).toBeDefined()
    const observed = frames.find(frame => frame.value === 17.1)!
    expect(Number(observed.at)).toBeGreaterThanOrEqual(observed.round)
    await expect(value).toContainText('17.1')
    await expect(card).toContainText('17.1')
    await history
    expect(reads.map(requests => requests.length)).toEqual(previousReads)
    const cached = await page.request.get(`${root}/api/units/controller/datapoints/1115?renew=false`)
    expect(cached.ok()).toBe(true)
    expect((await cached.json()).reading.value).toBe(17.1)
    const at = cached.headers()['x-smartguard-observed-at']
    expect(at).toBeTruthy()
    await expect.poll(() => frames.some(frame => frame.at === at)).toBe(true)
  } finally {
    await controller.close()
    await reset()
  }
})

// app-recording has no variable for the recorder's login and a database of its own
test('F8 the first sign-in becomes the recorder login, recording continues after a restart without anyone signed in, and without the key the stored login is not restored', async ({ page }) => {
  test.setTimeout(600_000)
  await reset()
  await loggedIn(page, 'recording')
  // the recorder of this variant reads every 3 seconds and stores an unchanged value after 1 minute
  await expect.poll(async () => (await recorded(page)).length, { timeout: 150_000 }).toBeGreaterThan(1)
  const before = await recorded(page)
  expect(await loginState(page)).toEqual({ state: 'recording', user: username(), source: 'stored' })

  await page.goto(`${base('recording')}/settings`)
  await expect(page.locator('[data-recorder-login="recording"]')).toContainText(`Die Aufzeichnung verwendet den Benutzer ${username()}.`)

  // positive: the restart keeps the login, and samples appear while nobody is signed in
  const restarted = await samplesWithoutSession(page, ['restart', '--timeout', '5', 'app-recording'], 'app-recording')
  for (const t of before) expect(restarted.all, `the sample of second ${t} is still stored`).toContain(t)
  expect(restarted.between.length, `samples between the restart (${restarted.restartedAt}) and the sign-in (${restarted.signInAt}): ${restarted.all.join(',')}`).toBeGreaterThan(0)

  // counterfactual: the same database with the stored login, a data volume without the key; the
  // same assertion finds no sample, because the stored login cannot be restored. The variant
  // holds the host port of the positive service, so the positive one is restored afterwards, also
  // where an assertion fails.
  let failure: unknown
  try {
    const stop = await compose(stackState(), ['stop', '--timeout', '5', 'app-recording'], { quiet: true })
    expect(stop.code, stop.output).toBe(0)
    const lost = await samplesWithoutSession(page, ['--profile', 'negative', 'up', '-d', 'app-recording-nokey'], 'app-recording-nokey')
    expect(lost.between, `no sample may be stored without a restored login: ${lost.all.join(',')}`).toHaveLength(0)
    // the sign-in after the loss renews the stored login
    expect((await loginState(page)).state).toBe('recording')

    // removing the stored login stops the recording until the next sign-in
    await page.goto(`${base('recording')}/settings`)
    await page.getByRole('button', { name: 'Gespeicherte Zugangsdaten löschen' }).click()
    await expect(page.locator('[data-recorder-login="waiting"]')).toContainText('Für die Aufzeichnung einmal mit dem SmartGuard-Benutzer anmelden.')
    await expect(page.getByRole('button', { name: 'Gespeicherte Zugangsdaten löschen' })).toHaveCount(0)
    expect((await loginState(page)).state).toBe('waiting')
  } catch (error) {
    failure = error
  }
  try {
    await restorePositiveService()
  } catch (restoration) {
    // a failed restoration never turns the test green, and the original failure stays in view
    throw failure === undefined ? restoration : new AggregateError([failure, restoration], `the test failed and the positive service is not restored: ${String(failure)}`)
  }
  if (failure !== undefined) throw failure
})
