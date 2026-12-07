import type { Locator } from '@playwright/test'

/** A link token of a help text: `[[dp:<number>]]` or `[[page:<name>]]`. */
const token = /\[\[(?:dp:\d+|page:[a-z_]+)\]\]/g

/** The link tokens of a help text, as written: `dp:5203`, `page:temperature`. */
export const helpTokens = (text: string): string[] => [...text.matchAll(token)].map((m) => m[0].slice(2, -2))

/**
 * The texts of the blocks a help text renders to, in their order: each paragraph, and each item of
 * a list. The format: an empty line ends a block, a line that starts with «- » is an item, the
 * other lines of a block form one paragraph, joined by a space. A block with a link token is a
 * pattern in which the token stands for the name the page shows in its place.
 */
export function helpParts (text: string): Array<string | RegExp> {
  const parts: string[] = []
  let paragraph: string[] = []
  const flush = (): void => {
    if (paragraph.length > 0) parts.push(paragraph.join(' '))
    paragraph = []
  }
  for (const line of text.split(/\r?\n/).map((l) => l.trim())) {
    if (line === '-' || line.startsWith('- ')) {
      flush()
      const item = line.slice(1).trim()
      if (item !== '') parts.push(item)
    } else if (line === '') {
      flush()
    } else {
      paragraph.push(line)
    }
  }
  flush()
  return parts.map((part) => {
    if (!new RegExp(token.source).test(part)) return part
    const pieces = part.split(token).map((piece) => piece.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\s+/g, '\\s+'))
    return new RegExp(`^\\s*${pieces.join('.+?')}\\s*$`)
  })
}

/** The paragraphs and list items of the help text of an open popover. */
export const helpBlocks = (popover: Locator): Locator => popover.locator('.help-text > p, .help-text > ul > li')
