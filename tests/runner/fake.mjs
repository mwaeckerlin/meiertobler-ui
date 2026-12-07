// What the counterparts of tests/runner.test.mjs share: the scenario, the docker state and the call log in $FAKE_DIR.
import { appendFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'

const dir = process.env.FAKE_DIR
if (!dir) throw new Error('FAKE_DIR is not set')
const file = (name) => path.join(dir, name)

export const readScenario = () => (existsSync(file('scenario.json')) ? JSON.parse(readFileSync(file('scenario.json'), 'utf8')) : {})
export const readState = () => (existsSync(file('state.json')) ? JSON.parse(readFileSync(file('state.json'), 'utf8')) : { images: [], containers: [], volumes: [] })

export function writeState (state) {
  writeFileSync(file(`state.json.${process.pid}`), JSON.stringify(state, null, 2))
  renameSync(file(`state.json.${process.pid}`), file('state.json'))
}

// docker serves its calls one state at a time; the counterpart does the same with a lock around read and write
let held = false
export function lockState () {
  const end = Date.now() + 10_000
  for (;;) {
    try {
      mkdirSync(file('state.lock'))
      held = true
      return
    } catch (e) {
      if (e.code !== 'EEXIST' || Date.now() > end) throw e
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10)
    }
  }
}
export function unlockState () {
  if (held) rmSync(file('state.lock'), { recursive: true, force: true })
  held = false
}
process.on('exit', unlockState)
// a stopped command ends at once, as docker does, and frees the lock on its way out
for (const [signal, code] of [['SIGTERM', 143], ['SIGINT', 130]]) process.on(signal, () => process.exit(code))

export const appendLog = (entry) => appendFileSync(file('log.jsonl'), `${JSON.stringify(entry)}\n`)
