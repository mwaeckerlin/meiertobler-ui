import { test, expect, type Locator, type Page } from '@playwright/test'
import { base, chooseLevel, editButton, loggedIn, openEditor, posts, reset, settled, username, writeValue } from './stack'

test.beforeEach(async () => { await reset() })

/** A unit page of the variant, every row answered. */
async function unitPage (page: Page, variant: 'live' | 'postgres', path: string): Promise<void> {
  await loggedIn(page, variant)
  await page.goto(`${base(variant)}${path}`)
  await settled(page)
}

const row = (page: Page, id: number): Locator => page.locator(`tr[data-datapoint="${id}"]`)
const name = async (page: Page, id: number): Promise<string> => ((await row(page, id).locator('th .name').textContent()) ?? '').trim()
const openPopover = (page: Page): Locator => page.locator('.popover:not([hidden])')

/** The text the cell of the value shows, without what only hover or focus shows. */
const shownText = (r: Locator): Promise<string> => r.locator('td.value').evaluate((td) => (td as HTMLElement).innerText)

test('F3 F5 a setting stands in one compact row, and «Bearbeiten» opens its editor with the focus in its field and closes it again', async ({ page }) => {
  await unitPage(page, 'live', '/unit/1/1')
  const setting = row(page, 5201)
  const edit = editButton(setting)
  // no line under the value: neither the level nor the history repeats itself in a row
  for (const r of await page.locator('tr[data-datapoint]').all()) {
    expect(await shownText(r)).not.toMatch(/änderbar|wechseln|Keine Änderung aufgezeichnet|Verlauf/)
    await expect(r.locator('.editor')).toHaveCount(0)
  }
  // every «Bearbeiten» of the page ends at one edge, beside the value
  const rights = await page.locator('button[data-action="edit"]').evaluateAll((all) => [...new Set(all.map((b) => Math.round(b.getBoundingClientRect().right)))])
  expect(rights, 'the pencils stand in one column').toHaveLength(1)
  await expect(edit).toHaveAttribute('aria-label', `«${await name(page, 5201)}» bearbeiten`)
  await expect(edit).toHaveAttribute('aria-expanded', 'false')
  await edit.click()
  const field = setting.locator('.editor input')
  await expect(field).toBeFocused()
  await expect(edit).toHaveAttribute('aria-expanded', 'true')
  await expect(setting.locator('.editor .unit')).toHaveText('°C')
  await edit.click()
  await expect(setting.locator('.editor')).toHaveCount(0)
  await expect(edit).toHaveAttribute('aria-expanded', 'false')
  // by keyboard: Tab from the help of the row reaches «Bearbeiten», which shows its tip, and Enter opens the editor
  await setting.locator('button.help').focus()
  await page.keyboard.press('Tab')
  await expect(edit).toBeFocused()
  await expect(edit.locator('.tip')).toBeVisible()
  await expect(edit.locator('.tip')).toHaveText('Bearbeiten')
  await page.keyboard.press('Enter')
  await expect(field).toBeFocused()
  expect(await posts(), 'opening and closing writes nothing').toHaveLength(0)
})

test('F3 F5 at the width of a phone the actions stand visible without hover, each with a hit area of 2rem', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await unitPage(page, 'live', '/unit/1/1')
  const edit = editButton(row(page, 5201))
  await expect(edit).toBeVisible()
  const size = await edit.evaluate((b) => {
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
    const box = b.getBoundingClientRect()
    return { width: box.width / rem, height: box.height / rem, opacity: getComputedStyle(b).opacity }
  })
  expect(size.width).toBeGreaterThanOrEqual(2 - 0.01)
  expect(size.height).toBeGreaterThanOrEqual(2 - 0.01)
  expect(size.opacity).toBe('1')
  await edit.click()
  await expect(row(page, 5201).locator('.editor input')).toBeFocused()
})

test('F3 F29 below its level «Bearbeiten» names the level with the switch, the help says how the setting is changed, and only the switch changes the level', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'standard')
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  const setting = row(page, 5222)
  const edit = editButton(setting)
  await expect(setting).toHaveAttribute('data-editable', 'false')
  await expect(edit.locator('.tip')).toHaveText('Ab Stufe Profi änderbar.')
  // the help of the setting says how it is changed and from which level
  await setting.locator('button.help').click()
  await expect(openPopover(page).locator('.help-facts li').first()).toHaveText('Ändern mit dem Stift neben dem Wert, ab Stufe Profi.')
  await page.keyboard.press('Escape')
  await expect(openPopover(page)).toHaveCount(0)
  // «Bearbeiten» offers the level; Escape leaves it without a change, the focus back on «Bearbeiten»
  await edit.click()
  const switchTo = openPopover(page).getByRole('button', { name: 'Zu Profi wechseln' })
  await expect(openPopover(page).locator('.level-note')).toHaveText('Ab Stufe Profi änderbar.')
  await expect(switchTo).toBeFocused()
  await expect(setting.locator('.editor')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(openPopover(page)).toHaveCount(0)
  await expect(edit).toBeFocused()
  // at «Standard» the button names the user alone (F27)
  await expect(page.locator('header.top .account-button')).toHaveText('installer')
  // the switch chooses the level and opens the editor of the same setting with the focus in its field
  await edit.click()
  await switchTo.click()
  await expect(page.locator('header.top .account-button')).toHaveText('installer · Profi')
  await expect(setting).toHaveAttribute('data-editable', 'true')
  await expect(setting.locator('.editor input')).toBeFocused()
  expect(await posts(), 'the switch writes nothing to the device').toHaveLength(0)
})

test('F3 a help link and an address with the row open the editor of the setting with the focus in its field, and below its level offer the switch', async ({ page }) => {
  await loggedIn(page, 'live')
  await chooseLevel(page, 'standard')
  // the help of the flow temperature links the heating curve 5222, a setting of «Profi»
  await page.goto(`${base('live')}/unit/1/1`)
  await settled(page)
  await row(page, 1001).locator('button.help').click()
  await openPopover(page).locator('.help-text a[data-datapoint="5222"]').click()
  await expect(row(page, 5222)).toHaveAttribute('data-revealed', 'true')
  await expect(openPopover(page).getByRole('button', { name: 'Zu Profi wechseln' })).toBeFocused()
  await page.keyboard.press('Escape')
  // a help link to a setting of the level in effect opens its editor
  await row(page, 1001).locator('button.help').click()
  await openPopover(page).locator('.help-text a[data-datapoint="5203"]').click()
  await expect(row(page, 5203).locator('.editor input')).toBeFocused()
  // the address with the row, as a link from another page leads there
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await page.goto(`${base('live')}/unit/1/1#dp-5201`)
  await expect(row(page, 5201)).toHaveAttribute('data-revealed', 'true')
  await expect(row(page, 5201).locator('.editor input')).toBeFocused()
  await page.goto(`${base('live')}/controller`)
  await settled(page)
  await page.goto(`${base('live')}/unit/1/1#dp-5222`)
  const offer = openPopover(page).getByRole('button', { name: 'Zu Profi wechseln' })
  await expect(offer).toBeFocused()
  await offer.click()
  await expect(row(page, 5222).locator('.editor input')).toBeFocused()
  expect(await posts()).toHaveLength(0)
})

test('F3 F19 «Verlauf» beside the value names the last change in its tip and leads to the log of that datapoint; a datapoint without a change leads to the empty log', async ({ page }) => {
  await loggedIn(page, 'postgres')
  // two writes: the second differs from the stored value whatever the earlier tests left
  await writeValue(page, '/unit/1/1', 5201, '21', '21.0 °C', base('postgres'))
  await writeValue(page, '/unit/1/1', 5201, '22.5', '22.5 °C', base('postgres'))
  const history = row(page, 5201).locator('a[data-action="history"]')
  await expect(history).toHaveAttribute('aria-label', `Verlauf von «${await name(page, 5201)}»`)
  await expect(history).toHaveAttribute('href', /\/changes\?unit=1\/1&datapoint=5201$/)
  await expect(history.locator('.tip')).toContainText('Verlauf')
  await expect(history.locator('.tip')).toContainText(`von ${username()}`)
  // the tip is the description of the link for assistive technology
  const described = await history.getAttribute('aria-describedby')
  expect(described).toBeTruthy()
  await expect(history.locator('.tip')).toHaveAttribute('id', described ?? '')
  // by keyboard from «Bearbeiten»: the tip shows on focus
  await editButton(row(page, 5201)).focus()
  await page.keyboard.press('Tab')
  await expect(history).toBeFocused()
  await expect(history.locator('.tip')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/\/changes\?unit=1\/1&datapoint=5201$/)
  const entry = page.locator('table.changes tbody tr').first()
  await expect(entry.locator('.user .actor')).toHaveText(username())
  await expect(entry.locator('.user .sign-in')).toHaveText('SmartGuard-Anmeldung')
  // circuit 70 is not in use on the simulator: nothing ever changed it, and its tip claims nothing
  await page.goto(`${base('postgres')}/unit/1/3`)
  await settled(page)
  const unchanged = row(page, 5201).locator('a[data-action="history"]')
  await expect(unchanged.locator('.tip')).toHaveText('Verlauf')
  await unchanged.click()
  await expect(page).toHaveURL(/\/changes\?unit=1\/3&datapoint=5201$/)
  await expect(page.locator('[data-changes="empty"]')).toHaveText('Noch keine Änderung aufgezeichnet.')
})

/** Label and value of every line of a form, grouped by the panel they stand on. */
async function formColumns (page: Page, panels: string): Promise<Array<Array<{ labelLeft: number, labelRight: number, labelBottom: number, valueLeft: number, valueTop: number, controlLeft: number | null }>>> {
  return page.locator(panels).evaluateAll((all) => all.map((panel) => Array.from(panel.querySelectorAll('.form-row'))
    .filter((r) => r.getBoundingClientRect().width > 0)
    .map((r) => {
      const label = (r.querySelector(':scope > .form-label') as HTMLElement).getBoundingClientRect()
      const value = (r.querySelector(':scope > .form-value') as HTMLElement).getBoundingClientRect()
      const control = r.querySelector(':scope > .form-value > :is(input, select, label)')?.getBoundingClientRect()
      return {
        labelLeft: Math.round(label.left),
        labelRight: Math.round(label.right),
        labelBottom: Math.round(label.bottom),
        valueLeft: Math.round(value.left),
        valueTop: Math.round(value.top),
        controlLeft: control ? Math.round(control.left) : null
      }
    })).filter((rows) => rows.length > 0))
}

/** The font sizes of every shown text and control of the content, in rem. */
const fontSizes = (page: Page): Promise<number[]> => page.evaluate(() => {
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
  const sizes = new Set<number>()
  for (const element of Array.from(document.querySelectorAll('main *'))) {
    const style = getComputedStyle(element)
    const box = element.getBoundingClientRect()
    const text = Array.from(element.childNodes).some((n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? '').trim() !== '')
    if (!(text || element.matches('input, select, button')) || box.width === 0 || box.height === 0 || style.visibility === 'hidden') continue
    sizes.add(Math.round(parseFloat(style.fontSize) / rem * 1000) / 1000)
  }
  return [...sizes].sort((a, b) => a - b)
})

/** At most three sizes, each one of the tokens: 0.875rem, 1rem and 1.25rem. */
async function expectThreeSizes (page: Page, where: string): Promise<void> {
  const sizes = await fontSizes(page)
  expect(sizes.length, `${where}: ${sizes.join(', ')}`).toBeLessThanOrEqual(3)
  for (const size of sizes) expect([0.875, 1, 1.25], `${where}: ${size}rem`).toContain(size)
}

for (const width of [1280, 390]) {
  test(`F20 F23 the forms of «Einstellungen» set label and value in aligned columns, the unit beside the value, in at most three text sizes at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await loggedIn(page, 'postgres')
    await page.goto(`${base('postgres')}/settings?all`)
    await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
    await expect(page.locator('#energy [data-field="assignment/hot_water_rise"] input')).toBeVisible()
    // the bar with «Speichern» and «Abbrechen» stays inside the window
    const bar = await page.locator('form.settings-form .form-actions').boundingBox()
    expect(bar !== null && bar.x >= 0 && bar.x + bar.width <= width + 0.5, `the action bar inside ${width} px`).toBe(true)
    const cleanBar = page.locator('form.settings-form .form-actions[data-state="clean"]')
    await expect(cleanBar).toHaveCSS('position', 'static')
    const actionTops = await cleanBar.locator('button').evaluateAll(buttons => buttons.map(button => Math.round(button.getBoundingClientRect().top)))
    expect(actionTops, 'save and cancel share one line').toHaveLength(2)
    expect(new Set(actionTops).size).toBe(1)
    const panels = await formColumns(page, '.operating-fields, #energy .energy-group, #energy fieldset[data-section]')
    expect(panels.length, 'the operating groups and the panels of the energy costs').toBeGreaterThanOrEqual(3)
    const fees = (await page.locator('#energy fieldset[data-section="fees"]').boundingBox())!
    const assignment = (await page.locator('#energy fieldset[data-section="assignment"]').boundingBox())!
    if (width === 1280) {
      expect(assignment.x, 'independent settings share the available width').toBeGreaterThan(fees.x + fees.width)
    } else {
      expect(assignment.y, 'on the phone the groups follow the order of their fields').toBeGreaterThan(fees.y + fees.height)
    }
    for (const [index, rows] of panels.entries()) {
      const where = `panel ${index + 1} at ${width} px`
      expect([...new Set(rows.map((r) => r.labelLeft))], `${where}: the labels start at one edge`).toHaveLength(1)
      expect([...new Set(rows.map((r) => r.valueLeft))], `${where}: the values start at one edge`).toHaveLength(1)
      for (const r of rows) {
        if (r.controlLeft !== null) expect(r.controlLeft, `${where}: the control starts its column`).toBe(r.valueLeft)
        if (width === 1280) expect(r.valueLeft, `${where}: the value stands right of its label`).toBeGreaterThanOrEqual(r.labelRight)
        else expect([r.valueLeft, r.valueTop >= r.labelBottom - 1], `${where}: the value stands under its label`).toEqual([r.labelLeft, true])
      }
    }
    // a long name wraps within its label: the help button stands beside the name, never on a line of its own
    const apart = await page.locator('.form-label:has(button.help)').evaluateAll((labels) => labels.filter((l) => l.getBoundingClientRect().width > 0).flatMap((l) => {
      const name = l.querySelector('.name')!.getBoundingClientRect()
      const help = l.querySelector('button.help')!.getBoundingClientRect()
      return help.top < name.bottom && help.bottom > name.top ? [] : [(l.textContent ?? '').trim()]
    }))
    expect(apart, `the help stands beside its name at ${width} px`).toEqual([])
    // a unit stands beside its field, never in the label
    const rise = page.locator('#energy [data-field="assignment/hot_water_rise"]')
    await expect(rise.locator('label .name')).toHaveText('Anstieg der Warmwassertemperatur')
    await expect(rise.locator('.form-value > .unit')).toHaveText('K/h')
    const [field, unit] = [await rise.locator('input').boundingBox(), await rise.locator('.form-value > .unit').boundingBox()]
    expect((unit?.x ?? 0) >= (field?.x ?? 0) + (field?.width ?? 0) - 0.5, 'the unit stands right of the field').toBe(true)
    expect(Math.abs((unit?.y ?? 0) + (unit?.height ?? 0) / 2 - ((field?.y ?? 0) + (field?.height ?? 0) / 2)), 'the unit stands on the line of the field').toBeLessThan(8)
    // no frame around a single field: a line has no border of its own
    const borders = await page.locator('.form-row').evaluateAll((rows) => rows.filter((r) => ['Top', 'Right', 'Bottom', 'Left'].some((side) => parseFloat(getComputedStyle(r).getPropertyValue(`border-${side.toLowerCase()}-width`)) > 0)).length)
    expect(borders, 'a line of a form has no frame').toBe(0)
    await expectThreeSizes(page, `«Einstellungen» at ${width} px`)
  })

  test(`F3 F5 the open editors of a part page stand in the column of the values, in at most three text sizes at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await unitPage(page, 'live', '/unit/1/1')
    for (const id of [5201, 5202, 5004]) await openEditor(row(page, id))
    const edges = await page.locator('tr[data-datapoint="5201"], tr[data-datapoint="5202"], tr[data-datapoint="5004"]').evaluateAll((trs) => trs.map((tr) => ({
      name: Math.round((tr.querySelector('th') as HTMLElement).getBoundingClientRect().left),
      reading: Math.round((tr.querySelector('.reading') as HTMLElement).getBoundingClientRect().left),
      control: Math.round((tr.querySelector('.editor :is(input, select)') as HTMLElement).getBoundingClientRect().left)
    })))
    expect([...new Set(edges.map((e) => e.reading))], 'the values start at one edge').toHaveLength(1)
    expect([...new Set(edges.map((e) => e.control))], 'the fields start at one edge').toHaveLength(1)
    expect(edges[0].control, 'the field starts where its value starts').toBe(edges[0].reading)
    if (width === 1280) expect(edges[0].reading, 'the value stands right of the name').toBeGreaterThan(edges[0].name)
    else expect(edges[0].reading, 'the value stands under the name').toBe(edges[0].name)
    await expectThreeSizes(page, `the part page at ${width} px`)
  })
}

// on both sides of 35rem of a line, where the column of the control reaches 20rem: 624 px gives a line of exactly 35rem
test('F20 F23 a line of a form stands under its name wherever the column of its control would be narrower than 20rem, at 481, 560, 624, 640 and 800 px', async ({ page }) => {
  await loggedIn(page, 'postgres')
  for (const width of [481, 560, 624, 640, 800]) {
    await page.setViewportSize({ width, height: 900 })
    await page.goto(`${base('postgres')}/settings?all`)
    await expect(page.locator('.operating-field[data-setting]').first()).toBeVisible()
    await expect(page.locator('#energy [data-field="assignment/hot_water_rise"] input')).toBeVisible()
    const lines = await page.locator('.form-row').evaluateAll((rows) => {
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
      return rows.filter((r) => r.getBoundingClientRect().width > 0).map((r) => {
        const label = (r.querySelector(':scope > .form-label') as HTMLElement).getBoundingClientRect()
        const value = (r.querySelector(':scope > .form-value') as HTMLElement).getBoundingClientRect()
        return {
          name: (r.querySelector('.name')?.textContent ?? '').trim(),
          stacked: value.top >= label.bottom - 1 && Math.abs(value.left - label.left) < 1,
          control: value.width / rem
        }
      })
    })
    expect(lines.length, `the lines of the form at ${width} px`).toBeGreaterThan(10)
    const cramped = lines.filter((l) => !l.stacked && l.control < 20 - 0.01).map((l) => `${l.name}: ${l.control.toFixed(2)}rem`)
    expect(cramped, `no control column beside its name is narrower than 20rem at ${width} px`).toEqual([])
    // 481 and 560 px leave lines narrower than 35rem, 640 and 800 px wider ones
    if (width <= 560) expect(lines.every((l) => l.stacked), `every line stacked at ${width} px`).toBe(true)
    if (width >= 640) expect(lines.every((l) => !l.stacked), `every line side by side at ${width} px`).toBe(true)
  }
})
