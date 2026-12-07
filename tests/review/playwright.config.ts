import { defineConfig } from '@playwright/test'

// The review screenshots: one test that opens its own browsers, run by `npm run screenshots:review`.
export default defineConfig({
  testDir: '.',
  timeout: 40 * 60_000,
  expect: { timeout: 60_000 },
  workers: 1,
  fullyParallel: false,
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  outputDir: '../../test-results/review'
})
