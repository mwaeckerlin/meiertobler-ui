import { test, expect } from '@playwright/test'
import { mkdirSync, writeFileSync } from 'node:fs'
import { base, deviceValue, fake, metricsToken, port, reset } from './stack'

const CONTENT_TYPE = 'text/plain; version=0.0.4; charset=utf-8'
const metricsUrl = (): string => `http://127.0.0.1:${port('metrics')}/metrics`

async function scrape (authorization?: string): Promise<Response> {
  return fetch(metricsUrl(), { headers: authorization === undefined ? {} : { authorization } })
}

async function exposition (): Promise<string> {
  const response = await scrape(`Bearer ${metricsToken()}`)
  expect(response.status).toBe(200)
  expect(response.headers.get('content-type')).toBe(CONTENT_TYPE)
  return response.text()
}

/** The value of the sample with exactly this name and these labels. */
function value (text: string, series: string): number | undefined {
  const line = text.split('\n').find((l) => l.startsWith(`${series} `))
  return line === undefined ? undefined : Number(line.slice(series.length + 1))
}

/**
 * Scrapes until the exposition reaches the state `holds` describes. The recorder of app-metrics reads
 * every 3s; 60s covers a round, a rediscovery and a round on a loaded machine.
 */
async function until (what: string, holds: (text: string) => boolean): Promise<string> {
  const end = Date.now() + 60_000
  let text = ''
  while (Date.now() < end) {
    text = await exposition()
    if (holds(text)) return text
    await new Promise((resolve) => setTimeout(resolve, 500))
  }
  throw new Error(`/metrics did not show ${what} within 60s:\n${text}`)
}

/**
 * Resets the fake to the given heat pump model and lets the recorder of app-metrics discover it: every
 * read of the outdoor temperature fails until the recorder reported a failed round, so its next round
 * discovers the installation again.
 */
async function useModel (model: 1007 | 1004): Promise<string> {
  await reset()
  if (model === 1004) {
    await fake('values', 'POST', { unit: 'controller', id: 1101, value: 1004 })
    await fake('config', 'POST', { unit: '1004/1', config: { label: 'Wärmepumpe', enabled: true } })
  }
  await fake('drop', 'POST', { count: 1_000_000, path: '/datapoints/1115' })
  await until('a failed round', (t) => value(t, 'meiertobler_device_reachable') === 0)
  await fake('drop', 'POST', { count: 0 })
  const marker = model === 1004 ? 'meiertobler_heat_pump_status{heat_pump="1",status="off"} 1' : 'meiertobler_compressor_starts_total{heat_pump="1"} '
  return until(`a round of model ${model}`, (t) => value(t, 'meiertobler_device_reachable') === 1 && t.includes(marker))
}

/** The exposition of a round, for the alert rules of the monitoring deployment (tests/fixtures). */
function keep (name: string, text: string): void {
  mkdirSync('artifacts', { recursive: true })
  writeFileSync(`artifacts/${name}`, text)
}

const asNumber = (v: unknown): number => (typeof v === 'boolean' ? (v ? 1 : 0) : Number(v))

test('F25 without METRICS_PORT nothing answers on the metrics port, and the web port never serves the exposition', async () => {
  await expect(fetch(`http://127.0.0.1:${port('metricsoff')}/metrics`)).rejects.toThrow()
  for (const address of [`${base('live')}/metrics`, `${base('metricsapp')}/metrics`]) {
    const response = await fetch(address, { headers: { authorization: `Bearer ${metricsToken()}` } })
    expect(response.headers.get('content-type') ?? '').not.toContain('version=0.0.4')
    const body = await response.text()
    expect(body).not.toContain('# TYPE')
    expect(body).not.toContain('meiertobler_')
  }
})

test('F25 /metrics answers 401 without the token and with another token', async () => {
  for (const authorization of [undefined, 'Bearer another-token', `Basic ${metricsToken()}`, `Bearer ${metricsToken()}x`]) {
    const response = await scrape(authorization)
    expect(response.status, String(authorization)).toBe(401)
    expect(response.headers.get('www-authenticate')).toBe('Bearer realm="meiertobler-ui metrics"')
    const body = await response.text()
    expect(body).not.toContain('meiertobler_')
    expect(body).not.toContain(metricsToken())
  }
})

test('F25 with the token /metrics shows the values of the SmartGuard, and Prometheus scrapes them', async () => {
  test.setTimeout(240_000)
  const natural = await useModel(1007)
  keep('metrics-exposition-1007.txt', natural)
  // every name the installation of the fake (model 1007) offers has a sample
  for (const name of [
    'meiertobler_ui_build_info', 'meiertobler_device_reachable', 'meiertobler_last_successful_poll_timestamp_seconds', 'meiertobler_poll_errors_total',
    'meiertobler_recorder_last_write_timestamp_seconds', 'meiertobler_recorder_interval_seconds', 'meiertobler_recorder_login_usable',
    'meiertobler_recorder_errors_total', 'meiertobler_outdoor_celsius', 'meiertobler_flow_celsius', 'meiertobler_return_celsius', 'meiertobler_actual_celsius',
    'meiertobler_setpoint_celsius', 'meiertobler_room_setpoint_celsius', 'meiertobler_flow_limit_celsius', 'meiertobler_circuit_mode', 'meiertobler_evu_lock',
    'meiertobler_smart_grid_state', 'meiertobler_heat_pump_alarm_code', 'meiertobler_device_errors_known', 'meiertobler_reading_missing',
    'meiertobler_compressor_starts_total', 'meiertobler_compressor_running_seconds_total', 'meiertobler_electrical_power_watts', 'meiertobler_heating_power_watts'
  ]) {
    expect(natural.split('\n').some((l) => l.startsWith(`${name}{`) || l.startsWith(`${name} `)), name).toBe(true)
  }
  for (const series of ['meiertobler_return_celsius{circuit="50"}', 'meiertobler_actual_celsius{circuit="hot_water"}', 'meiertobler_actual_celsius{circuit="heating_buffer"}']) {
    expect(value(natural, series), series).toBeDefined()
  }
  expect(value(natural, 'meiertobler_recorder_last_write_timestamp_seconds')).toBeGreaterThan(0)
  expect(value(natural, 'meiertobler_recorder_errors_total{source="database"}')).toBe(0)
  const forced: Array<[string, number, unknown]> = [
    ['1/1', 1001, 41.2], ['1007/1', 1009, 36.4], ['1007/1', 1049, 3], ['1007/1', 1050, 9],
    ['1007/1', 1168, 17], ['1007/1', 1038, 5300], ['controller', 1005, true], ['controller', 2053, 1], ['controller', 1115, -15.5]
  ]
  for (const [unit, id, v] of forced) await fake('values', 'POST', { unit, id, value: v })
  // The first round showing −15.5°C can already have read the fault inputs when they changed.
  // The following complete round reads every datapoint after the last change.
  const first = await until('the forced outdoor temperature', t => value(t, 'meiertobler_outdoor_celsius') === -15.5)
  const timestamp = 'meiertobler_last_successful_poll_timestamp_seconds'
  const started = value(first, timestamp) ?? 0
  expect(started, timestamp).toBeGreaterThan(0)
  const text = await until('a complete round after the outdoor temperature changed', t => (value(t, timestamp) ?? 0) > started)
  const expected: Array<[string, number | undefined]> = [
    ['meiertobler_device_reachable', 1],
    ['meiertobler_outdoor_celsius', -15.5],
    ['meiertobler_flow_celsius{circuit="50"}', 41.2],
    ['meiertobler_flow_celsius{circuit="heat_pump_1"}', 36.4],
    ['meiertobler_actual_celsius{circuit="heat_pump_1"}', 36.4],
    ['meiertobler_electrical_power_watts{heat_pump="1"}', 3000],
    ['meiertobler_heating_power_watts{heat_pump="1"}', 9000],
    ['meiertobler_compressor_starts_total{heat_pump="1"}', 5300],
    ['meiertobler_device_error{source="heat_pump_1",code="17",text="Alarm"}', 1],
    ['meiertobler_device_error{source="controller",code="1005",text="Sammelstörung Prio 1 (Eingang)"}', 1],
    ['meiertobler_evu_lock', 1],
    ['meiertobler_device_errors_known', 1],
    ['meiertobler_reading_missing{unit="1/2",datapoint="1002"}', 1],
    ['meiertobler_return_celsius{circuit="60"}', undefined],
    ['meiertobler_controller_mode{mode="auto"}', undefined],
    ['meiertobler_recorder_login_usable', 1],
    ['meiertobler_recorder_interval_seconds', 3]
  ]
  for (const [series, v] of expected) expect(value(text, series), series).toBe(v)
  // the values the fake keeps as they are equal its datapoints
  const stable: Array<[string, string, number, number]> = [
    ['meiertobler_room_setpoint_celsius{circuit="50",mode="heating"}', '1/1', 5201, 1],
    ['meiertobler_room_setpoint_celsius{circuit="60",mode="cooling"}', '1/2', 5202, 1],
    ['meiertobler_flow_limit_celsius{circuit="50",limit="design"}', '1/1', 5222, 1],
    ['meiertobler_flow_limit_celsius{circuit="60",limit="min_normal"}', '1/2', 5223, 1],
    ['meiertobler_flow_limit_celsius{circuit="50",limit="max"}', '1/1', 5224, 1],
    ['meiertobler_flow_limit_celsius{circuit="60",limit="min_reduced"}', '1/2', 5225, 1],
    ['meiertobler_setpoint_celsius{circuit="hot_water"}', '1007/1', 1131, 1],
    ['meiertobler_setpoint_celsius{circuit="heat_pump_1"}', '1007/1', 1026, 1]
  ]
  for (const [series, unit, id, factor] of stable) expect(value(text, series), series).toBe(asNumber(await deviceValue(unit, id)) * factor)
  expect(text).not.toContain('circuit="70"')
  expect(text).not.toContain('circuit="room"')
  expect(text).not.toContain('meiertobler_heat_pump_status')

  const prometheus = async (query: string): Promise<Array<{ metric: Record<string, string>, value: [number, string] }>> => {
    const response = await fetch(`http://127.0.0.1:${port('prometheus')}/api/v1/query?query=${encodeURIComponent(query)}`)
    expect(response.status).toBe(200)
    return (await response.json()).data.result
  }
  // Prometheus scrapes every 3s; 60s cover its first scrapes on a loaded machine
  await expect.poll(async () => {
    const alarms = await prometheus('meiertobler_device_error{code=~"17|1005"} == 1')
    return alarms.map(({ metric }) => [metric.source, metric.code, metric.text]).sort()
  }, { timeout: 60_000, intervals: [1000] }).toEqual([
    ['controller', '1005', 'Sammelstörung Prio 1 (Eingang)'],
    ['heat_pump_1', '17', 'Alarm']
  ])
  expect((await prometheus('up{job="meiertobler-ui"}')).map((r) => r.value[1])).toEqual(['1'])
})

test('F25 a lost connection to the SmartGuard shows reachability 0 and counts its cause', async () => {
  test.setTimeout(240_000)
  const before = value(await useModel(1007), 'meiertobler_poll_errors_total{reason="unreachable"}') ?? 0
  await fake('drop', 'POST', { count: 1_000_000, path: '/datapoints/1115' })
  const lost = await until('a lost connection', (t) => value(t, 'meiertobler_device_reachable') === 0)
  expect(value(lost, 'meiertobler_device_errors_known')).toBe(0)
  expect(value(lost, 'meiertobler_poll_errors_total{reason="unreachable"}')).toBeGreaterThan(before)
  expect(lost).not.toContain('meiertobler_outdoor_celsius')
  expect(lost).not.toContain('meiertobler_reading_missing')
  expect(value(lost, 'meiertobler_last_successful_poll_timestamp_seconds')).toBeGreaterThan(0)
  await fake('drop', 'POST', { count: 0 })
  await until('the SmartGuard again', (t) => value(t, 'meiertobler_device_reachable') === 1 && value(t, 'meiertobler_device_errors_known') === 1)
})

test('F25 model 1004 reports its status and defrosting', async () => {
  test.setTimeout(240_000)
  keep('metrics-exposition-1004.txt', await useModel(1004))
  await fake('values', 'POST', { unit: '1004/1', id: 1154, value: 10 })
  const text = await until('the defrost', (t) => value(t, 'meiertobler_defrost_active{heat_pump="1"}') === 1)
  expect(value(text, 'meiertobler_heat_pump_status{heat_pump="1",status="defrost"}')).toBe(1)
  expect(value(text, 'meiertobler_heat_pump_status{heat_pump="1",status="off"}')).toBe(0)
  expect(value(text, 'meiertobler_defrosts_total{heat_pump="1"}')).toBeGreaterThanOrEqual(1)
  expect(text).not.toContain('meiertobler_compressor_starts_total')
  await useModel(1007)
})
