// The npm of tests/runner.test.mjs: `npm audit` finds nothing.
import { appendLog } from './fake.mjs'

appendLog({ tool: 'npm', args: process.argv.slice(2) })
