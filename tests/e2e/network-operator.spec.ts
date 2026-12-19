import { test, expect } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { base, chooseLanguage, csrf, fake, loggedIn, observedDatapoint, reset, useHttpReadings, waitForSettingsSave } from './stack'

type Language = 'de' | 'en' | 'fr' | 'it'
type Sheet = { city: string, utility: string, tariff_profile: string, products: Array<{ name: string }> }
const dictionary = (language: Language): Record<string, string> => JSON.parse(readFileSync(`crates/i18n/${language}.json`, 'utf8'))
const overviewSource = 'https://stadtwerk.winterthur.ch/Kundendienst/Auskunft/Rundsteuerung'

test.beforeEach(async () => { await reset() })

test('F35 the selected current tariff supplies sourced guidance in four languages, keeps an active lock visible and changes immediately after a tariff save', async ({ page }) => {
  test.setTimeout(150_000)
  await fake('values', 'POST', { unit: 'controller', id: 2053, value: true })
  await useHttpReadings(page)
  await loggedIn(page, 'postgres')
  const root = base('postgres')
  const blockingSignal = () => observedDatapoint(page, 'postgres', 'controller', 2053)
  await expect.poll(blockingSignal).toMatchObject({ status: 200, body: { reading: { value: true } } })
  const openStatusPanel = async () => {
    const button = page.locator('header.top button.status')
    await button.press('Enter')
    await expect(button).toHaveAttribute('aria-expanded', 'true')
    const panel = page.locator('.popover:not([hidden]) .status-panel')
    await expect(panel).toBeVisible()
    return panel
  }
  const openControllerHelp = async (id: number) => {
    const row = page.locator(`tr[data-datapoint="${id}"]`)
    await expect(row.locator('.reading'), `datapoint ${id} has loaded`).toHaveAttribute('data-state', /^(ok|warning)$/)
    const button = row.locator('button.help')
    await button.click()
    await expect(button, `help for datapoint ${id} is open`).toHaveAttribute('aria-expanded', 'true')
    const panel = row.locator('.popover:not([hidden])')
    await expect(panel).toBeVisible()
    return panel
  }

  const headers = { 'x-csrf-token': await csrf(page, root) }
  const answer = await (await page.request.get(`${root}/api/energy/settings`)).json()
  const originalSettings = answer.settings
  const operating = await (await page.request.get(`${root}/api/operating`)).json()
  const originalInterval = operating.fields.find((field: { name: string }) => field.name === 'RECORDER_INTERVAL').dialog
  const sheet = (answer.templates as Sheet[]).find((sheet) => sheet.utility === 'Stadtwerk Winterthur' && sheet.products.some((product) => product.name === 'KlimaBronze'))
  expect(sheet).toBeDefined()
  const other = (answer.templates as Sheet[]).find((sheet) => sheet.city !== 'Winterthur' && sheet.utility !== 'Stadtwerk Winterthur' && sheet.products.length > 0)
  expect(other).toBeDefined()
  const settings = {
    ...originalSettings,
    periods: [{
      valid_from: '1970-01-01', name: 'Operator test', time_of_use: false,
      components: [{ name: 'Energy', price: 30, price_low: 30 }], high_windows: [], low_dates: [], fees: [], vat_included: true, vat_percent: 8.1,
      template: { data: answer.template_data, city: sheet!.city, utility: sheet!.utility, tariff: sheet!.tariff_profile, product: 'KlimaBronze', options: [], source: '' }
    }]
  }
  let releaseOld = (): void => {}
  try {
    expect((await page.request.post(`${root}/api/energy/settings`, { headers, data: settings })).status()).toBe(200)
    // A day's status interval makes a stale context observable without waiting for another poll.
    expect((await page.request.post(`${root}/api/operating`, { headers, data: { name: 'RECORDER_INTERVAL', value: '1d' } })).status()).toBe(200)
    await page.reload()
    await expect(page.locator('header.top .status-area button.command').first()).toBeVisible()
    const recorder = await (await page.request.get(`${root}/api/recorder`)).json()
    expect(recorder.interval_seconds).toBe(86400)
    expect(recorder.network_operator).toMatchObject({ id: 'stadtwerk_winterthur', utility: sheet!.utility, source: 'selected_tariff', announced_shutdown: '2028-01-01' })
    for (const language of ['de', 'en', 'fr', 'it'] as Language[]) {
      await chooseLanguage(page, language)
      const text = dictionary(language)
      const notice = text['operator.selected_tariff'].replace('{utility}', sheet!.utility).replace('{notice}', text[recorder.network_operator.notice])
      const panel = await openStatusPanel()
      await expect(panel).toContainText(notice)
      await expect(panel.locator(`a[href="${overviewSource}"]`)).toHaveText(text['operator.source_overview'])
      await expect(panel.locator('a[href*="Fragen%20und%20Antworten"]')).toHaveText(text['operator.source_faq'])
      await expect(panel.locator(`a[href="${overviewSource}"] .menu-item-label > svg.icon`)).toBeVisible()
      await expect(panel.locator('a[href*="Fragen%20und%20Antworten"] .menu-item-label > svg.icon')).toBeVisible()
      await page.keyboard.press('Escape')
      await page.goto(`${root}/controller`)
      for (const id of [2052, 2053]) {
        const help = await openControllerHelp(id)
        await expect(help.locator('.help-facts'), `${language} guidance for datapoint ${id}`).toContainText(notice)
        await page.keyboard.press('Escape')
      }
      await expect(page.locator('tr[data-datapoint="2053"] .reading')).toHaveAttribute('data-state', 'ok')
      await expect(page.locator('header.top .status-area button.command').first()).toBeVisible()
    }
    await chooseLanguage(page, 'de')
    let saving = false
    let heldResponses = 0
    let releasedResponses = 0
    const gate = new Promise<void>((resolve) => { releaseOld = resolve })
    page.on('request', (request) => { if (request.url() === `${root}/api/settings` && request.method() === 'POST') saving = true })
    await page.route(url => url.pathname === '/api/recorder', async (route) => {
      const hold = !saving
      const response = await route.fetch()
      if (hold) {
        expect((await response.json()).network_operator).toMatchObject({ id: 'stadtwerk_winterthur' })
        heldResponses += 1
        await gate
      }
      await route.fulfill({ response })
      if (hold) releasedResponses += 1
    })
    // Hold the real old responses of both the status loop and the settings login panel.
    await page.goto(`${root}/settings#energy`)
    await expect.poll(() => heldResponses).toBeGreaterThanOrEqual(2)
    const period = page.locator('fieldset.schedule-panel[data-period="1970-01-01"]')
    await period.locator('[data-field$="/template/city"] select').selectOption(other!.city)
    await period.locator('[data-field$="/template/tariff"] select').selectOption({ index: 1 })
    const refreshed = page.waitForRequest((request) => saving && request.url() === `${root}/api/recorder` && request.method() === 'GET').then(async (request) => await request.response())
    await waitForSettingsSave(page)
    expect((await (await refreshed)!.json()).network_operator).toBeNull()
    releaseOld()
    await expect.poll(() => releasedResponses).toBe(heldResponses)
    expect(await blockingSignal()).toMatchObject({ status: 200, body: { reading: { value: true } } })
    await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
    await expect(page.locator('header.top .status-area button.command').first()).toBeVisible()
    const panel = await openStatusPanel()
    await expect(panel).not.toContainText('Netzbetreiber laut gewähltem Tarif: Stadtwerk Winterthur.')
    await expect(panel.locator(`a[href="${overviewSource}"]`)).toHaveCount(0)
    await expect(page.locator('header.top .status-area button.command').first()).toBeVisible()
    await page.keyboard.press('Escape')
    await page.goto(`${root}/controller`)
    const help = await openControllerHelp(2053)
    await expect(help).not.toContainText('Netzbetreiber laut gewähltem Tarif: Stadtwerk Winterthur.')
  } finally {
    releaseOld()
    await page.unrouteAll({ behavior: 'wait' })
    expect((await page.request.post(`${root}/api/energy/settings`, { headers, data: originalSettings })).status()).toBe(200)
    expect((await page.request.post(`${root}/api/operating`, { headers, data: { name: 'RECORDER_INTERVAL', value: originalInterval ?? null } })).status()).toBe(200)
    await fake('values', 'POST', { unit: 'controller', id: 2053, value: false })
  }
})
