import { test, expect } from '@playwright/test'
import { base, fake, loggedIn, reset } from './stack'

test('F2 the first document shows SmartGuard while WebAssembly loads, including on a narrow deep link', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 })
  let release!: () => void
  const held = new Promise<void>(resolve => { release = resolve })
  await page.route('**/pkg/frontend_bg.wasm', async route => {
    await held
    await route.continue()
  })
  try {
    await page.goto(`${base('live')}/temperature`, { waitUntil: 'commit' })
    const opening = page.locator('#startup')
    await expect(opening.getByRole('heading', { name: 'SmartGuard' })).toBeInViewport()
    await expect(opening.getByRole('status')).toBeVisible()
    await expect(opening.getByRole('alert')).toHaveCount(0)
    await opening.locator('.startup-retry').evaluate(element => element.getAnimations().forEach(animation => animation.finish()))
    await expect(opening.getByRole('button', { name: 'Erneut versuchen' })).toBeHidden()
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
  } finally {
    release()
  }
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await expect(page.locator('#startup')).toBeHidden()
})

test('F2 F27 a reopened tab shows cached readings after session validation while the server snapshot is pending', async ({ page, context }) => {
  await reset()
  const address = `${base('live')}/controller`
  await fake('values', 'POST', { unit: 'controller', id: 1115, value: 7.5 })
  await loggedIn(page, 'live')
  await page.goto(address)
  await expect(page.locator('header.top button.status')).toHaveAttribute('data-state', 'ok', { timeout: 60_000 })
  await expect(page.locator('tr[data-datapoint="1115"] .reading')).toHaveText('7.5 °C', { timeout: 60_000 })
  await page.close()
  const reopened = await context.newPage()
  const reading = reopened.locator('tr[data-datapoint="1115"] .reading')
  const status = reopened.locator('header.top button.status')

  let validate!: () => void
  let releaseAuth!: () => void
  let refresh!: () => void
  const validation = new Promise<void>(resolve => { validate = resolve })
  const auth = new Promise<void>(resolve => { releaseAuth = resolve })
  const snapshot = new Promise<void>(resolve => { refresh = resolve })
  let forward = false
  await reopened.routeWebSocket('**/api/live', browser => {
    const server = browser.connectToServer()
    server.onMessage(message => { if (forward) browser.send(message) })
  })
  await reopened.route('**/api/auth', async route => {
    await auth
    await route.continue()
  })
  await reopened.route(url => url.pathname === '/api/session', async route => {
    await validation
    await route.continue()
  })
  await reopened.route(url => ['/api/units', '/api/view'].includes(url.pathname) || /^\/api\/units\/.+\/datapoints\/\d+$/.test(url.pathname), async route => {
    await snapshot
    await route.continue()
  })
  try {
    await reopened.goto(address, { waitUntil: 'commit' })
    await expect(reopened.locator('#startup')).toBeVisible()
    await expect(reading).toHaveCount(0)
    validate()
    await expect(reopened.locator('header.top')).toBeVisible()
    await expect(reopened.locator('#startup')).toBeHidden()
    await expect(reading).toHaveText('7.5 °C')
    await expect(status).toHaveAttribute('data-state', 'loading')
    await fake('values', 'POST', { unit: 'controller', id: 1115, value: 8.75 })
  } finally {
    validate()
    releaseAuth()
    forward = true
    refresh()
  }
  await expect(reading).toHaveText('8.8 °C', { timeout: 60_000 })
  await expect(status).toHaveAttribute('data-state', 'ok', { timeout: 60_000 })
})

test('F2 a failed frontend download offers a persistent retry on the same address', async ({ page }) => {
  const address = `${base('live')}/temperature?probe=1#circuit`
  await page.route('**/pkg/frontend.js', route => route.abort(), { times: 1 })
  await page.goto(address)
  const opening = page.locator('#startup')
  await expect(opening.getByRole('alert')).toBeVisible()
  await opening.getByRole('button', { name: 'Erneut versuchen' }).click()
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await expect(page).toHaveURL(address)
  await expect(opening).toBeHidden()
})
