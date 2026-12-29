import { strict as assert } from 'node:assert'

// Measure the rendered controls, not the height tokens they are meant to follow.
export async function controls(page) {
  const issues = await page.evaluate(() => {
    const textTypes = new Set(['text', 'search', 'email', 'password', 'url', 'tel', 'number',
      'date', 'time', 'datetime-local', 'month', 'week'])
    const toolbar = '.page-toolbar, .page-tools, .pane-bar, .pool-tools'
    const toolbarHeight = matchMedia('(max-width: 860px)').matches ? 36 : 34
    // A native modal makes everything behind the active dialog inert, but still visible.
    const surface = document.activeElement?.closest('dialog:modal') ?? document.querySelector('dialog:modal') ?? document
    const failures = []
    for (const element of surface.querySelectorAll('input, select, span.picker, .picker-button, .btn.beside')) {
      if (element instanceof HTMLInputElement && !textTypes.has(element.type)) continue
      // The borderless attachment combobox is part of the composer's one-off slab.
      if (element.matches('.composer input.path[role=combobox]')) continue
      if (!element.checkVisibility({ visibilityProperty: true })) continue
      const { height, width } = element.getBoundingClientRect()
      if (!width || !height) continue
      const picker = element.matches('span.picker')
      const control = picker ? element.querySelector(':scope > select') : element
      const name = control?.getAttribute('aria-label') || control?.labels?.[0]?.textContent?.trim() || element.outerHTML.split('>')[0] + '>'
      if (element instanceof HTMLSelectElement) {
        if (!element.matches('span.picker > select')) failures.push(`${name}: bare select (${height}px)`)
        continue
      }
      const expected = picker && element.classList.contains('sm') ? 28 : element.closest(toolbar) ? toolbarHeight : 38
      const wrap = picker && element.classList.contains('wrap')
      if (height < expected - 0.5 || (!wrap && height > expected + 0.5)) {
        failures.push(`${name}: ${height}px, expected ${wrap ? 'at least ' : ''}${expected}px`)
      }
    }
    return failures
  })
  assert.deepEqual(issues, [], `Control standards on ${page.url()}:\n${issues.join('\n')}`)
}
