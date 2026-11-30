/** The line that names why a cargo test run failed: the panic, else the last error line, else the exit code. */
export function failureCause ({ code, output }) {
  const lines = output.split('\n').map((l) => l.trim()).filter(Boolean)
  const panic = lines.findIndex((l) => /panicked at/.test(l))
  if (panic >= 0) {
    const test = lines[panic].match(/thread '([^']+)'/)?.[1]
    const message = lines[panic + 1] ?? ''
    return `${test ?? 'a test'} panicked: ${message}`.slice(0, 500)
  }
  const error = lines.findLast((l) => /^error|Error:/.test(l))
  return error ? error.slice(0, 500) : `exit code ${code}, no test summary in the output`
}
