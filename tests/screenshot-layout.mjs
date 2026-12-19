/** Expand the application scroll region when a README image needs the entire page or an exact crop. */
export async function withExpandedApp (page, capture) {
  const rules = [
    ['.app-layout', 'block-size', 'auto'],
    ['.app-layout', 'position', 'static'],
    ['.app-main', 'overflow', 'visible'],
    [':is(.overview, .report-page) > .page-head', 'position', 'static']
  ]
  const original = await page.evaluate(rules => {
    const main = document.querySelector('.app-main')
    const scroll = { left: main.scrollLeft, top: main.scrollTop }
    // Set individual CSSOM properties, which the application's style-src policy permits.
    const styles = rules.flatMap(([selector, property, value]) => {
      const element = document.querySelector(selector)
      if (!element) return []
      const previous = [selector, property, element.style.getPropertyValue(property), element.style.getPropertyPriority(property)]
      element.style.setProperty(property, value)
      return [previous]
    })
    return { scroll, styles, windowScroll: { left: window.scrollX, top: window.scrollY } }
  }, rules)
  try {
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    await capture()
  } finally {
    await page.evaluate(({ scroll, styles, windowScroll }) => {
      for (const [selector, property, value, priority] of styles) {
        document.querySelector(selector)?.style.setProperty(property, value, priority)
      }
      document.querySelector('.app-main')?.scrollTo(scroll)
      window.scrollTo(windowScroll)
    }, original)
  }
}
