import { expect } from '@playwright/test'
import { withExpandedApp } from './screenshot-layout.mjs'

/** Photograph both compressor charts, even when a row break initially separates them. */
export async function captureCompressorCharts (page, capture) {
  const board = page.locator('.board-cards[data-row="dashboard"] > .board-group[data-card-group="history"]')
  const hours = board.locator('.slot[data-card^="chart:hours:"]')
  const starts = board.locator('.slot[data-card^="chart:cycles:"]')
  await expect(hours).toHaveCount(1)
  await expect(starts).toHaveCount(1)
  const [a, b] = await Promise.all([hours.boundingBox(), starts.boundingBox()])
  const split = Math.abs(a.x - b.x) > 1 && Math.abs(a.y - b.y) > 1
  const move = async (tile, direction) => {
    const siblings = board.locator(':scope > .slot')
    const key = await tile.getAttribute('data-card')
    const index = await siblings.evaluateAll((items, key) => items.findIndex(item => item.dataset.card === key), key)
    await tile.locator('[data-chart-grip]').press(direction < 0 ? 'ArrowLeft' : 'ArrowRight')
    await expect(siblings.nth(index + direction)).toHaveAttribute('data-card', key)
  }
  if (split) {
    await move(hours, -1)
    await move(starts, -1)
  }
  try {
    await withExpandedApp(page, async () => {
      await page.mouse.move(0, 0)
      await capture([hours, starts])
    })
  } finally {
    if (split) {
      await move(starts, 1)
      await move(hours, 1)
    }
  }
}
