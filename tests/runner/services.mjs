// node services.mjs <marker> <port>…: answers on every port until `compose down` removes the marker, three minutes at most.
import { createServer } from 'node:http'
import { appendFileSync, existsSync } from 'node:fs'

const [marker, ...ports] = process.argv.slice(2)
const note = (text) => appendFileSync(`${marker}.log`, `${new Date().toISOString()} ${text}\n`)
const servers = ports.map((port) => createServer((request, response) => {
  if (request.url.endsWith('/_fake/trust')) return response.end(JSON.stringify({ leaf_sha256: 'a'.repeat(64) }))
  if (request.url === '/') return response.end('<html><body>login</body></html>')
  response.end('{}')
}))
try {
  await Promise.all(servers.map((server, i) => new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(Number(ports[i]), '127.0.0.1', resolve)
  })))
} catch (e) {
  note(`listen failed: ${e.message}`)
  process.stdout.write(`failed ${e.message}\n`)
  process.exit(1)
}
note(`listening on ${ports.join(' ')}`)
process.stdout.write('ready\n')
const started = Date.now()
setInterval(() => {
  if (!existsSync(marker)) process.exit(0)
  if (Date.now() - started > 180_000) {
    note('ended after three minutes')
    process.exit(0)
  }
}, 200)
