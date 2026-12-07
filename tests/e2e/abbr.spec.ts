import { test, expect, type Locator, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { base, chooseLanguage, loggedIn, reset, settled } from './stack'

test.beforeEach(async () => { await reset() })

const dictionary = (code: string): Record<string, string> => JSON.parse(readFileSync(`crates/i18n/${code}.json`, 'utf8'))
const german = dictionary('de')
const english = dictionary('en')

/** Opens the help of datapoint 2053 of the controller page and returns its popover. */
async function openHelp (page: Page): Promise<Locator> {
  await page.locator('tr[data-datapoint="2053"] button.help').click()
  const popover = page.locator('.popover:not([hidden])')
  await expect(popover.locator('.help-text')).toBeVisible()
  return popover
}

test('F11 an abbreviation on the controller page carries its expansion in the language of the interface', async ({ page }) => {
  expect(german['abbr.EVU'], 'the German expansion of EVU').toBeTruthy()
  expect(english['abbr.EVU'], 'the English expansion of EVU').toBeTruthy()
  expect(english['abbr.EVU']).not.toBe(german['abbr.EVU'])
  await loggedIn(page, 'live')
  await page.goto(`${base('live')}/controller`)
  await settled(page)

  // the name of 2053 keeps its text, and «EVU» in it is the one abbreviation, written out in German
  const name = page.locator('tr[data-datapoint="2053"] .name')
  await expect(name).toHaveText(german['dp:EVU-Sperre Status'])
  await expect(name.locator('abbr')).toHaveCount(1)
  await expect(name.locator('abbr')).toHaveText('EVU')
  await expect(name.locator('abbr')).toHaveAttribute('title', german['abbr.EVU'])
  const visibleDefinition = page.locator('tr[data-datapoint="2053"] .abbr-definitions')
  const priority = page.locator('tr[data-datapoint="1005"] .abbr-definitions')
  await expect(visibleDefinition).toHaveText('EVU = Energieversorgungsunternehmen')
  await expect(visibleDefinition).toBeVisible()
  await expect(priority).toHaveText('Prio = Priorität')
  await page.emulateMedia({ media: 'print' })
  await expect(visibleDefinition).toBeVisible()
  await expect(priority).toBeVisible()
  await page.emulateMedia({ media: 'screen' })

  // the help of 2053: its title and its first paragraph name EVU as an abbreviation
  let popover = await openHelp(page)
  await expect(popover.locator('.help-title abbr')).toHaveText('EVU')
  await expect(popover.locator('.help-title abbr')).toHaveAttribute('title', german['abbr.EVU'])
  const paragraph = popover.locator('.help-text > p').first()
  await expect(paragraph.locator('abbr', { hasText: 'EVU' }).first()).toHaveAttribute('title', german['abbr.EVU'])
  await page.keyboard.press('Escape')
  await expect(page.locator('.popover:not([hidden])')).toHaveCount(0)

  // in English the name of 2053 has no abbreviation; its help names EVU with the English expansion
  await chooseLanguage(page, 'en')
  await expect(name).toHaveText(english['dp:EVU-Sperre Status'])
  await expect(visibleDefinition).toHaveCount(0)
  await expect(priority).toHaveCount(0)
  popover = await openHelp(page)
  const abbreviation = popover.locator('.help-text abbr', { hasText: 'EVU' }).first()
  await expect(abbreviation).toHaveAttribute('title', english['abbr.EVU'])
  await expect(popover.locator(`.help-text abbr[title="${german['abbr.EVU']}"]`)).toHaveCount(0)
})
