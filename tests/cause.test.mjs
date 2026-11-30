import { test } from 'node:test'
import assert from 'node:assert/strict'
import { failureCause } from './cause.mjs'

test('a failed store run names the panicking test and its message', () => {
  const output = [
    'running 5 tests',
    'test password_from_its_own_secret_file ... FAILED',
    '',
    "thread 'password_from_its_own_secret_file' panicked at crates/server/tests/store.rs:120:10:",
    'called `Result::unwrap()` on an `Err` value: Os { code: 13, kind: PermissionDenied, message: "Permission denied" }',
    'test result: FAILED. 4 passed; 1 failed'
  ].join('\n')
  assert.equal(
    failureCause({ code: 101, output }),
    'password_from_its_own_secret_file panicked: called `Result::unwrap()` on an `Err` value: Os { code: 13, kind: PermissionDenied, message: "Permission denied" }'
  )
})

test('a run without a panic names its last error line or the exit code', () => {
  assert.equal(failureCause({ code: 1, output: 'Error: connection refused\n' }), 'Error: connection refused')
  assert.equal(failureCause({ code: 137, output: '' }), 'exit code 137, no test summary in the output')
})
