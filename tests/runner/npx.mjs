// The npx of tests/runner.test.mjs: `playwright test` over the scenario's inventory, selected as Playwright selects.
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { appendLog, readScenario } from './fake.mjs'

const args = process.argv.slice(2)
const scenario = readScenario()
const valueOf = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : args.find((a) => a.startsWith(`${name}=`))?.slice(name.length + 1) }
const inventory = scenario.inventory ?? []
const id = (t) => `e2e:${t.project}:${t.file}:${t.title}`

function report (tests, repeat, outcome) {
  const files = [...new Set(tests.map((t) => t.file))]
  const report = {
    suites: files.map((file) => ({
      title: file,
      file,
      specs: [...new Set(tests.filter((t) => t.file === file).map((t) => t.title))].map((title) => ({
        title,
        file,
        tests: tests.filter((t) => t.file === file && t.title === title).flatMap((t) => Array.from({ length: repeat }, () => {
          const status = outcome(t)
          return { projectName: t.project, status: status === 'passed' ? 'expected' : 'unexpected', results: [{ status }] }
        }))
      })),
      suites: []
    })),
    errors: scenario.reportErrors ?? []
  }
  if (scenario.anonymousDescribe) {
    for (const suite of report.suites) {
      suite.suites.push({ title: '', specs: suite.specs })
      suite.specs = []
    }
  }
  return report
}

if (args.includes('--list')) {
  await new Promise(resolve => process.stdout.write(JSON.stringify(report(inventory, 1, () => 'passed')), resolve))
  process.exit(0)
}

let selected = inventory
const list = valueOf('--test-list')
if (list) {
  const lines = readFileSync(list, 'utf8').split('\n').map((l) => l.trim()).filter(Boolean)
  selected = selected.filter((t) => lines.some((line) => {
    const [project, file, ...titles] = line.split('›').map((p) => p.trim())
    return project === `[${t.project}]` && file === t.file && titles.every((title, i) => [t.title][i] === title)
  }))
}
const projects = args.flatMap((a, i) => (a === '--project' ? [args[i + 1]] : a.startsWith('--project=') ? [a.slice(10)] : []))
if (projects.length) selected = selected.filter((t) => projects.includes(t.project))
const grep = valueOf('--grep')
if (grep) selected = selected.filter((t) => new RegExp(grep).test(`${t.file} ${t.title}`))
const repeat = Number(valueOf('--repeat-each') ?? 1)

const stackFile = process.env.TEST_STACK_STATE
const stackRun = stackFile && existsSync(stackFile) ? JSON.parse(readFileSync(stackFile, 'utf8')).run : null
appendLog({ tool: 'npx', args, ran: selected.map(id), stackOfRun: Boolean(stackRun) && stackRun === process.env.TEST_RUN })

if (scenario.npxCrash) process.exit(scenario.npxExit ?? 1)
const outcome = (t) => scenario.results?.[id(t)] ?? 'passed'
writeFileSync(process.env.PLAYWRIGHT_JSON_OUTPUT_FILE, JSON.stringify(report(selected, repeat, outcome)))
process.exit(scenario.npxExit ?? (selected.some((t) => outcome(t) !== 'passed') ? 1 : 0))
