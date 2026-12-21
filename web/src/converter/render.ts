import DOMPurify from 'dompurify'
import type { Output } from '../api'
import { resolveLink } from '../links'
import { parse } from '../vendor/md-converter/lib/parser'
import { renderTokens } from '../vendor/md-converter/lib/renderer/render-html'

// Markdown-it escapes raw HTML. Strip everything except presentation markup,
// then replace references with buttons *only* for sections or sibling outputs.
// Never place a document-controlled URL in the frame.
function sanitize(html: string, sections: Set<string>, outputs: Output[]) {
  const fragment = DOMPurify.sanitize(html, {
    RETURN_DOM_FRAGMENT: true,
    ALLOWED_TAGS: ['b','blockquote','br','code','del','div','em','h1','h2','h3','h4','h5','h6',
      'hr','i','li','ol','p','pre','s','span','strong','table','tbody','td','th','thead','tr','ul'],
    ALLOWED_ATTR: ['class','start','data-reference'],
    ALLOW_DATA_ATTR: false, ALLOW_ARIA_ATTR: false,
  })
  if (!fragment) throw new Error('Unable to render Markdown.')
  // The only author-controlled class is the optional fence language.
  for (const code of fragment.querySelectorAll('code[class]')) {
    if (!/^language-[\w.+#-]{1,48}$/.test(code.className)) code.removeAttribute('class')
  }
  for (const ref of fragment.querySelectorAll<HTMLElement>('[data-reference]')) {
    const raw = ref.dataset.reference ?? ''
    const section = raw.startsWith('#') && sections.has(raw.slice(1)) ? raw.slice(1) : ''
    const output = !section && outputs.length ? resolveLink(raw, outputs, location.origin)?.output : undefined
    if ((!section && !output) || ref.closest('button')) {
      ref.replaceWith(...ref.childNodes)
      continue
    }
    const button = document.createElement('button')
    button.type = 'button'
    button.className = 'reference'
    if (output) button.dataset.output = output.id
    else button.dataset.section = section
    button.append(...ref.childNodes)
    ref.replaceWith(button)
  }
  // Restore the original animation timing from the number of steps. Inline
  // styles in the input itself are never accepted.
  for (const flow of fragment.querySelectorAll('.linear.md-animate')) {
    const steps = flow.querySelectorAll<HTMLElement>('.linear-step')
    const interval = Math.min(850, 4000 / steps.length)
    steps.forEach((step, index) => { step.style.animationDelay = index * interval + 'ms' })
  }
  // Insert only sanitized DOM nodes. Never reparse a serialized HTML string.
  return (node: Element) => { node.append(fragment.cloneNode(true)) }
}

export function convert(source: string, title: string, outputs: Output[]) {
  const ir = parse(source)
  ir.title ||= title
  const sections = new Set(ir.tabs.map(tab => tab.slug))
  const bodies = ir.tabs.map(tab => sanitize(renderTokens(tab.tokens), sections, outputs))
  return { ir, bodies }
}
