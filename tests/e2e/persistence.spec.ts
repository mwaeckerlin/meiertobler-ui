import { test, expect, type Page } from '@playwright/test'
import { base, loggedIn, reset } from './stack'
// @ts-expect-error the stack module is plain JavaScript
import { compose, stackState, waitFor } from '../stack.mjs'

const SERIES = 'controller/1115'

async function recorded (page: Page, from: number, to: number): Promise<number[]> {
  const answer = await page.request.get(`${base('mariadb')}/api/history?series=${SERIES}&from=${from}&to=${to}`)
  const body = await answer.json()
  return (body.series?.[SERIES] ?? []).map((point: { t: number }) => point.t)
}

test('F8 the recorded history survives a restart of the app container', async ({ page }) => {
  test.setTimeout(300_000)
  await reset()
  await loggedIn(page, 'mariadb')
  // the recorder of this variant samples every 3 seconds; two samples are stored once the history holds two points
  const now = () => Math.floor(Date.now() / 1000)
  const from = now() - 60
  await expect.poll(async () => (await recorded(page, from, now())).length, { timeout: 90_000 }).toBeGreaterThan(1)
  const to = now()
  const before = await recorded(page, from, to)

  const restart = await compose(stackState(), ['restart', '--timeout', '5', 'app-mariadb'], { quiet: true })
  expect(restart.code, restart.output).toBe(0)
  await waitFor('app-mariadb', async () => (await fetch(`${base('mariadb')}/healthz`)).ok, 120)

  // the sessions lived in the memory of the restarted service, so the login is new
  await page.context().clearCookies()
  await loggedIn(page, 'mariadb')
  const after = await recorded(page, from, to)
  for (const t of before) expect(after, `the sample of second ${t} is still stored`).toContain(t)
})
