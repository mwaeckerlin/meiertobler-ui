import { readFileSync } from 'node:fs'
import { expect, type Page } from '@playwright/test'

type Stack = { ports: Record<string, number>, username: string, password: string, pin: string }

// artifacts/stack.json is written by tests/stack.mjs when it starts the compose stack
const stack = (): Stack => JSON.parse(readFileSync('artifacts/stack.json', 'utf8'))

export type Variant = 'postgres' | 'mariadb' | 'mysql' | 'live' | 'expiry' | 'badtrust' | 'down' | 'oidc' | 'oidcgroup'

export const base = (variant: Variant): string => `http://127.0.0.1:${stack().ports[variant]}`
export const username = (): string => stack().username
export const password = (): string => stack().password

const control = (path: string): string => `http://127.0.0.1:${stack().ports.fake}/_fake/${path}`

export async function fake (path: string, method = 'GET', body?: unknown): Promise<any> {
  const response = await fetch(control(path), {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body)
  })
  if (!response.ok) throw new Error(`fake ${method} ${path}: ${response.status}`)
  const text = await response.text()
  return text ? JSON.parse(text) : null
}

export type Received = { method: string, path: string, body?: string, status: number }

export const reset = async (): Promise<void> => { await fake('reset', 'POST') }
export const requests = async (): Promise<Received[]> => fake('requests')
export const posts = async (): Promise<Received[]> => (await requests()).filter((r) => r.method === 'POST')
export const deviceValue = async (unit: string, id: number): Promise<unknown> => (await fake(`values/${unit.replace('/', '-')}/${id}`)).value

export async function login (page: Page, variant: Variant, secret = password()): Promise<void> {
  await page.goto(base(variant))
  await page.getByLabel('Benutzername').fill(username())
  await page.getByLabel('Passwort').fill(secret)
  await page.getByRole('button', { name: 'Anmelden' }).click()
}

export async function loggedIn (page: Page, variant: Variant): Promise<void> {
  await login(page, variant)
  await expect(page.getByRole('heading', { level: 1, name: 'Übersicht' })).toBeVisible()
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Heiz-/Kühlkreis 50' })).toBeVisible()
}

/** Waits until every datapoint row of the page has its answer. */
export async function settled (page: Page): Promise<void> {
  await expect(page.locator('tr[data-datapoint]').first()).toBeVisible()
  await expect(page.locator('tr[data-datapoint] [data-state="loading"]')).toHaveCount(0)
}

/** Writes a value through the editor of a datapoint and waits for the confirmed read-back. */
export async function writeValue (page: Page, unitPath: string, datapoint: number, value: string, shown: string, prefix = ''): Promise<void> {
  await page.goto(`${prefix}${unitPath}`)
  await settled(page)
  const row = page.locator(`tr[data-datapoint="${datapoint}"]`)
  await row.locator('input[type="number"]').fill(value)
  await row.getByRole('button', { name: 'Speichern' }).click()
  await row.getByRole('button', { name: 'Bestätigen' }).click()
  await expect(row.locator('.message.success')).toHaveText(`Gespeichert. Der SmartGuard meldet jetzt: ${shown}`)
}

/** The CSRF token of the session the page holds at the service below `service`. */
export async function csrf (page: Page, service: string): Promise<string> {
  return (await (await page.request.get(`${service}/api/session`)).json()).csrf
}

type Entry = { kind: string, subsystem: number | null, instances: string, id: number, access: string }

export function datapointsOf (unit: string): number {
  const catalogue: Entry[] = JSON.parse(readFileSync('crates/catalogue/datapoints.json', 'utf8')).filter((e: Entry) => e.kind === 'datapoint')
  if (unit === 'controller') return catalogue.filter((d) => d.subsystem === null).length
  const [subsystem, instance] = unit.split('/').map(Number)
  return catalogue.filter((d) => {
    if (d.subsystem !== subsystem) return false
    const [low, high] = d.instances.includes('..') ? d.instances.split('..').map(Number) : [Number(d.instances), Number(d.instances)]
    return instance >= low && instance <= high
  }).length
}
