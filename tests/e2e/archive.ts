// A reader for the archive of the export, independent of the service that writes it: it reads the
// central directory, accepts files without compression only, and checks every file against its
// checksum and its data descriptor.

const table = (() => {
  const t = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    t[n] = c >>> 0
  }
  return t
})()

export function crc32 (data: Uint8Array): number {
  let c = 0xffffffff
  for (const byte of data) c = table[(c ^ byte) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

/** The files of a ZIP archive by name; a file the central directory does not vouch for is an error. */
export function unzip (data: Buffer): Map<string, Buffer> {
  let end = -1
  for (let at = data.length - 22; at >= 0; at--) {
    if (data.readUInt32LE(at) === 0x06054b50) {
      end = at
      break
    }
  }
  if (end < 0) throw new Error('the archive has no end of central directory: it is no ZIP file')
  let count = data.readUInt16LE(end + 10)
  let directory = data.readUInt32LE(end + 16)
  if (count === 0xffff || directory === 0xffffffff) {
    if (data.readUInt32LE(end - 20) !== 0x07064b50) throw new Error('the ZIP64 locator is missing')
    const zip64 = Number(data.readBigUInt64LE(end - 12))
    if (data.readUInt32LE(zip64) !== 0x06064b50) throw new Error('the ZIP64 end of central directory is missing')
    count = Number(data.readBigUInt64LE(zip64 + 32))
    directory = Number(data.readBigUInt64LE(zip64 + 48))
  }
  const files = new Map<string, Buffer>()
  let at = directory
  for (let n = 0; n < count; n++) {
    if (data.readUInt32LE(at) !== 0x02014b50) throw new Error(`no central directory entry at byte ${at}`)
    const method = data.readUInt16LE(at + 10)
    const crc = data.readUInt32LE(at + 16)
    let size = data.readUInt32LE(at + 24)
    const nameLength = data.readUInt16LE(at + 28)
    const extraLength = data.readUInt16LE(at + 30)
    const commentLength = data.readUInt16LE(at + 32)
    let offset = data.readUInt32LE(at + 42)
    const name = data.toString('utf8', at + 46, at + 46 + nameLength)
    const extra = data.subarray(at + 46 + nameLength, at + 46 + nameLength + extraLength)
    for (let field = 0; field + 4 <= extra.length; field += 4 + extra.readUInt16LE(field + 2)) {
      if (extra.readUInt16LE(field) !== 1) continue
      let place = field + 4
      if (size === 0xffffffff) {
        size = Number(extra.readBigUInt64LE(place))
        place += 16
      }
      if (offset === 0xffffffff) offset = Number(extra.readBigUInt64LE(place))
    }
    if (method !== 0) throw new Error(`${name} is compressed with method ${method}; the export stores its files`)
    if (data.readUInt32LE(offset) !== 0x04034b50) throw new Error(`no local header of ${name} at byte ${offset}`)
    const start = offset + 30 + data.readUInt16LE(offset + 26) + data.readUInt16LE(offset + 28)
    const body = data.subarray(start, start + size)
    if (body.length !== size) throw new Error(`the data of ${name} is cut off`)
    if (crc32(body) !== crc) throw new Error(`the checksum of ${name} differs`)
    if (data.readUInt32LE(start + size) !== 0x08074b50 || data.readUInt32LE(start + size + 4) !== crc) throw new Error(`the data descriptor of ${name} differs`)
    files.set(name, Buffer.from(body))
    at += 46 + nameLength + extraLength + commentLength
  }
  return files
}

/** The records of a CSV file of the export: byte order mark, semicolons, CR LF, quotation marks where a text needs them. */
export function csvRecords (data: Buffer): string[][] {
  const text = data.toString('utf8')
  if (!text.startsWith('\uFEFF')) throw new Error('the CSV file has no byte order mark')
  const records: string[][] = []
  let record: string[] = []
  let field = ''
  let quoted = false
  const characters = Array.from(text.slice(1))
  for (let i = 0; i < characters.length; i++) {
    const c = characters[i]
    if (quoted) {
      if (c === '"' && characters[i + 1] === '"') {
        field += '"'
        i++
      } else if (c === '"') quoted = false
      else field += c
    } else if (c === '"') quoted = true
    else if (c === ';') {
      record.push(field)
      field = ''
    } else if (c === '\n') {
      record.push(field)
      records.push(record)
      record = []
      field = ''
    } else if (c !== '\r') field += c
  }
  return records
}

/** The rows of a table of an area of the JSON file by column name. */
export function tableRows (exported: any, area: string, name: string): Array<Record<string, any>> {
  const table = exported[area].tables[name]
  const columns: string[] = table.columns.map((c: { name: string }) => c.name)
  return table.rows.map((row: any[]) => Object.fromEntries(columns.map((column, i) => [column, row[i]])))
}

/** The tables of each area of the export. */
export const SERIES_TABLES = ['history_raw', 'history_aggregate', 'history_meta', 'recorder_timing', 'energy_quarter', 'energy_pause', 'energy_model_topology']
export const LOG_TABLES = ['settings_history', 'change_log']
export const CONFIG_TABLES = ['operating_settings', 'energy_settings', 'user_view']
