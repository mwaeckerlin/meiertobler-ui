import type { Page } from '@playwright/test'

export type Finding = { element: string, text: string, problem: string }

/**
 * Every text that is rendered, against the background it stands on: the colours come from the
 * computed styles of the browser, the ratio is the WCAG contrast ratio. `within` limits the
 * check to the elements below a selector. A text of an SVG chart takes the colour of the shape
 * under its centre; a text that is drawn with an outline (a stroke) is a finding of its own.
 */
export async function contrastFindings (page: Page, within = 'body', minimum = 4.5): Promise<Finding[]> {
  return page.evaluate(([scope, minimumRatio]) => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 1
    const context = canvas.getContext('2d', { willReadFrequently: true })!
    // any CSS colour, as sRGB with an alpha
    const rgba = (css: string): number[] => {
      context.clearRect(0, 0, 1, 1)
      context.fillStyle = '#000'
      context.fillStyle = css
      context.fillRect(0, 0, 1, 1)
      const d = context.getImageData(0, 0, 1, 1).data
      return [d[0], d[1], d[2], d[3] / 255]
    }
    const over = (top: number[], bottom: number[]): number[] => {
      const a = top[3]
      return [0, 1, 2].map((i) => top[i] * a + bottom[i] * (1 - a)).concat([1])
    }
    const luminance = (c: number[]): number => {
      const [r, g, b] = c.slice(0, 3).map((v) => {
        const s = v / 255
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
      })
      return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    const ratio = (a: number[], b: number[]): number => {
      const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
      return (hi + 0.05) / (lo + 0.05)
    }
    const htmlBackground = (start: Element | null): number[] => {
      const layers: number[][] = []
      for (let node = start; node; node = node.parentElement) {
        const c = rgba(getComputedStyle(node).backgroundColor)
        if (c[3] > 0) layers.push(c)
        if (c[3] >= 0.999) break
      }
      return layers.reduceRight((below, layer) => over(layer, below), [255, 255, 255, 1])
    }
    const describe = (el: Element): string => `${el.tagName.toLowerCase()}${el.getAttribute('class') ? `.${el.getAttribute('class')!.split(' ').join('.')}` : ''}`
    const found: { element: string, text: string, problem: string }[] = []
    const roots = Array.from(document.querySelectorAll(scope))
    const seen = new Set<Element>()
    for (const root of roots) {
      for (const el of [root, ...Array.from(root.querySelectorAll('*'))]) {
        if (seen.has(el)) continue
        seen.add(el)
        if (['SCRIPT', 'STYLE', 'OPTION', 'TITLE', 'NOSCRIPT'].includes(el.tagName)) continue
        const own = Array.from(el.childNodes).filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? '').join('').trim()
        if (!own) continue
        if (el.closest(':disabled, [aria-disabled="true"]')) continue
        const box = el.getBoundingClientRect()
        if (box.width === 0 || box.height === 0) continue
        const style = getComputedStyle(el)
        if (style.visibility === 'hidden' || style.display === 'none' || parseFloat(style.fontSize) === 0) continue
        const svg = el instanceof SVGElement
        const scale = svg && (el as SVGGraphicsElement).getScreenCTM ? ((el as SVGGraphicsElement).getScreenCTM()?.a ?? 1) : 1
        const size = parseFloat(style.fontSize) * scale
        const foreground = rgba(svg ? style.fill : style.color)
        let background: number[]
        if (svg) {
          const at = document.elementsFromPoint(box.left + box.width / 2, box.top + box.height / 2)
          let behind: number[] | null = null
          for (const other of at) {
            if (other === el) continue
            if (other instanceof SVGElement && !(other instanceof SVGSVGElement)) {
              const fill = getComputedStyle(other).fill
              const c = fill && fill !== 'none' ? rgba(fill) : [0, 0, 0, 0]
              if (c[3] > 0 && !(other.tagName === 'text')) { behind = c; break }
            } else {
              behind = htmlBackground(other)
              break
            }
          }
          background = behind ?? htmlBackground(el.parentElement)
          if (style.stroke !== 'none' && parseFloat(style.strokeWidth) > 0) {
            found.push({ element: describe(el), text: own, problem: `the text is drawn with an outline of ${style.stroke}` })
          }
        } else {
          background = htmlBackground(el)
        }
        // every text, large or small, reaches the ratio
        const limit = minimumRatio
        const r = ratio(over(foreground, background), background)
        if (r < limit) {
          found.push({ element: describe(el), text: own.slice(0, 60), problem: `contrast ${r.toFixed(2)}:1 below ${limit}:1 (text ${style.color}/${style.fill}, background rgb(${background.slice(0, 3).map(Math.round).join(',')}), ${size.toFixed(1)}px)` })
        }
      }
    }
    return found
  }, [within, minimum] as const)
}

/**
 * Text that is cut off: an element whose content is wider than its box where it clips, an element
 * that lies outside an ancestor that clips, an SVG text outside its drawing, and a page that
 * scrolls sideways. Text a table scrolls on purpose (`overflow: auto`) is no finding.
 */
export async function clippedFindings (page: Page, within = 'body'): Promise<Finding[]> {
  return page.evaluate((scope) => {
    const found: { element: string, text: string, problem: string }[] = []
    const describe = (el: Element): string => `${el.tagName.toLowerCase()}${el.getAttribute('class') ? `.${el.getAttribute('class')!.split(' ').join('.')}` : ''}`
    const clips = (style: CSSStyleDeclaration): boolean => ['hidden', 'clip'].includes(style.overflowX) || ['hidden', 'clip'].includes(style.overflowY)
    for (const root of Array.from(document.querySelectorAll(scope))) {
      for (const el of Array.from(root.querySelectorAll('*'))) {
        const own = Array.from(el.childNodes).filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? '').join('').trim()
        if (!own || ['SCRIPT', 'STYLE', 'OPTION', 'TITLE'].includes(el.tagName)) continue
        const box = el.getBoundingClientRect()
        const style = getComputedStyle(el)
        if (box.width === 0 || box.height === 0 || style.visibility === 'hidden' || parseFloat(style.fontSize) === 0) continue
        // the visually hidden name of the ui-kit (the account name in the tight header: one pixel, out of the flow, its overflow
        // hidden and `clip-path: inset(50%)`) is not shown, so nothing of it is cut off; any other tiny text still counts
        const hiddenByKit = style.position === 'absolute' && box.width <= 1 && box.height <= 1 && style.overflowX === 'hidden' && style.overflowY === 'hidden' && style.clipPath === 'inset(50%)'
        if (hiddenByKit) continue
        if (el instanceof HTMLElement && clips(style) && el.scrollWidth > el.clientWidth + 1) {
          found.push({ element: describe(el), text: own.slice(0, 60), problem: `content ${el.scrollWidth}px in a box of ${el.clientWidth}px` })
        }
        for (let up = el.parentElement; up; up = up.parentElement) {
          const upStyle = getComputedStyle(up)
          if (!clips(upStyle)) continue
          const outer = up.getBoundingClientRect()
          if (box.left < outer.left - 0.5 || box.right > outer.right + 0.5) {
            found.push({ element: describe(el), text: own.slice(0, 60), problem: `lies outside ${describe(up)} (${box.left.toFixed(0)}..${box.right.toFixed(0)} against ${outer.left.toFixed(0)}..${outer.right.toFixed(0)})` })
            break
          }
        }
        if (el instanceof SVGTextElement && el.ownerSVGElement) {
          const drawing = el.ownerSVGElement.getBoundingClientRect()
          if (box.left < drawing.left - 0.5 || box.right > drawing.right + 0.5 || box.top < drawing.top - 0.5 || box.bottom > drawing.bottom + 0.5) {
            found.push({ element: describe(el), text: own.slice(0, 60), problem: `outside its drawing (${box.left.toFixed(0)}..${box.right.toFixed(0)} against ${drawing.left.toFixed(0)}..${drawing.right.toFixed(0)})` })
          }
        }
      }
    }
    if (scope === 'body' && document.documentElement.scrollWidth > window.innerWidth + 1) {
      found.push({ element: 'html', text: '', problem: `the page scrolls sideways: ${document.documentElement.scrollWidth}px in a window of ${window.innerWidth}px` })
    }
    return found
  }, within)
}

/**
 * Texts of one chart that touch or cover each other: the labels of the axes, the units, the labels
 * of the reference lines and the times of the timeline. Two texts closer than `gap` pixels are a
 * finding; a text that lies outside its card is one as well.
 */
export async function overlapFindings (page: Page, within = 'figure.chart', gap = 1): Promise<Finding[]> {
  return page.evaluate(([scope, spacing]) => {
    const found: { element: string, text: string, problem: string }[] = []
    for (const figure of Array.from(document.querySelectorAll(scope))) {
      const title = figure.querySelector('h3')?.textContent ?? '?'
      const card = figure.getBoundingClientRect()
      const items = Array.from(figure.querySelectorAll('svg text, .timeline-tick, .timeline-label'))
        .filter((el) => (el.textContent ?? '').trim() !== '' && !el.closest('.hover, details'))
        .map((el) => ({ el, box: el.getBoundingClientRect() }))
        .filter(({ el, box }) => box.width > 0 && box.height > 0 && getComputedStyle(el).display !== 'none' && getComputedStyle(el).visibility !== 'hidden')
      for (const { el, box } of items) {
        const scroller = figure.scrollWidth > figure.clientWidth + 1
        if (!scroller && (box.left < card.left - 0.5 || box.right > card.right + 0.5)) {
          found.push({ element: title, text: (el.textContent ?? '').trim().slice(0, 40), problem: `lies outside its card (${box.left.toFixed(0)}..${box.right.toFixed(0)} against ${card.left.toFixed(0)}..${card.right.toFixed(0)})` })
        }
      }
      for (let i = 0; i < items.length; i++) {
        for (let j = i + 1; j < items.length; j++) {
          const a = items[i].box
          const b = items[j].box
          const apart = a.right + spacing <= b.left || b.right + spacing <= a.left || a.bottom + spacing <= b.top || b.bottom + spacing <= a.top
          if (!apart) {
            found.push({ element: title, text: `${(items[i].el.textContent ?? '').trim().slice(0, 30)} | ${(items[j].el.textContent ?? '').trim().slice(0, 30)}`, problem: `the texts touch or overlap (${a.left.toFixed(0)},${a.top.toFixed(0)},${a.right.toFixed(0)},${a.bottom.toFixed(0)} and ${b.left.toFixed(0)},${b.top.toFixed(0)},${b.right.toFixed(0)},${b.bottom.toFixed(0)})` })
          }
        }
      }
    }
    return found
  }, [within, gap] as const)
}

/** The rendered size of the smallest text of an area, in pixels of the screen. */
export async function smallestText (page: Page, within: string): Promise<{ size: number, text: string }> {
  return page.evaluate((scope) => {
    let smallest = { size: Infinity, text: '' }
    for (const root of Array.from(document.querySelectorAll(scope))) {
      for (const el of Array.from(root.querySelectorAll('*'))) {
        const own = Array.from(el.childNodes).filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? '').join('').trim()
        const box = el.getBoundingClientRect()
        const style = getComputedStyle(el)
        if (!own || box.width === 0 || parseFloat(style.fontSize) === 0 || style.visibility === 'hidden') continue
        const scale = el instanceof SVGElement && (el as SVGGraphicsElement).getScreenCTM ? ((el as SVGGraphicsElement).getScreenCTM()?.a ?? 1) : 1
        const size = parseFloat(style.fontSize) * scale
        if (size < smallest.size) smallest = { size, text: own.slice(0, 40) }
      }
    }
    return smallest
  }, within)
}

/**
 * The labels of the axes of every chart: those of one axis differ from each other. The x ticks of
 * a line chart stand at one height and anchor in the middle, the y ticks anchor at their end; the
 * ticks of the timeline are its own elements.
 */
export async function tickProblems (page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const problems: string[] = []
    for (const figure of Array.from(document.querySelectorAll('figure.chart'))) {
      const title = figure.querySelector('h3')?.textContent ?? '?'
      const groups: Record<string, string[]> = { x: [], y: [], timeline: [] }
      for (const tick of Array.from(figure.querySelectorAll('svg text.tick:not(.unit, .axis-label)'))) {
        const axis = tick.getAttribute('text-anchor') === 'end' ? 'y' : 'x'
        groups[axis].push((tick.textContent ?? '').trim())
      }
      for (const tick of Array.from(figure.querySelectorAll('.timeline-tick'))) groups.timeline.push((tick.textContent ?? '').trim())
      for (const [axis, labels] of Object.entries(groups)) {
        if (new Set(labels).size !== labels.length) problems.push(`${title}, ${axis} axis: ${labels.join(' ')}`)
      }
    }
    return problems
  })
}
