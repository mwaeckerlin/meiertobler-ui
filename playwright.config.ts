import { defineConfig } from '@playwright/test'

// The tests share one fake SmartGuard and reset it before each test, so they run one at a time.
export default defineConfig({
  testDir: 'tests/e2e',
  timeout: 120_000,
  expect: { timeout: 30_000 },
  workers: 1,
  fullyParallel: false,
  retries: 0,
  forbidOnly: true,
  use: { trace: 'retain-on-failure', screenshot: 'only-on-failure', locale: 'de-CH' },
  outputDir: 'test-results',
  // the test Authentik is `authentik` inside the stack and on 127.0.0.1 for the browser
  projects: [
    { name: 'chromium', use: { browserName: 'chromium', launchOptions: { args: ['--host-resolver-rules=MAP authentik 127.0.0.1'] } } },
    // the metrics tests call the metrics port and Prometheus without a page, so one browser runs them
    { name: 'firefox', testIgnore: 'metrics.spec.ts', use: { browserName: 'firefox', launchOptions: { firefoxUserPrefs: { 'network.dns.localDomains': 'authentik' } } } }
  ]
})
