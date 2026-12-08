import { test, expect } from '@playwright/test'
import { base } from './stack'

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
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
  } finally {
    release()
  }
  await expect(page.getByRole('button', { name: 'Anmelden' })).toBeVisible()
  await expect(page.locator('#startup')).toBeHidden()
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
