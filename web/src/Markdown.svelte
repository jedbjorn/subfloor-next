<script module lang="ts">
  import { Marked } from 'marked'
  import DOMPurify from 'dompurify'
  import { helpLinks } from './documentation'
  import { workspace as ws } from './workspace.svelte'
  import type { Output } from './api'
  import { resolveLink } from './links'

  // Treat all model and project content as untrusted. Images open on request.
  const parser = new Marked({
    gfm: true,
    breaks: true,
    renderer: {
      html: ({ text }) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;'),
      checkbox: ({ checked }) => checked ? '[x] ' : '[ ] ',
      image({ href, text }) {
        return '<a href="' + href.replaceAll('&', '&amp;').replaceAll('"', '&quot;') + '">' +
          (text || 'Image').replaceAll('<', '&lt;') + '</a>'
      },
    },
  })

  const workspace = {
    help: helpLinks,
    get project() { return ws.route.ops ? undefined : ws.project?.id },
    get plan() { return ws.plan },
  }

  function addCopy(pre: HTMLPreElement) {
    const row = document.createElement('div')
    row.className = 'code-block'
    const button = document.createElement('button')
    button.type = 'button'
    button.textContent = 'Copy'
    button.setAttribute('aria-label', 'Copy code')
    button.setAttribute('aria-live', 'polite')
    button.onclick = async () => {
      try {
        await navigator.clipboard.writeText(pre.textContent.replace(/\n$/, ''))
        button.textContent = 'Copied'
      } catch {
        button.textContent = 'Copy failed'
      }
    }
    pre.before(row)
    row.append(pre, button)
  }
</script>

<script lang="ts">
  import type { Attachment } from 'svelte/attachments'
  let { text, outputs = [], live = false, receipt }: {
    text: string; outputs?: Output[]; live?: boolean; receipt?: Attachment<HTMLDivElement>
  } = $props()
  let content = $derived(text)

  function render(node: HTMLDivElement) {
    const fragment = DOMPurify.sanitize(parser.parse(content, { async: false }), {
      RETURN_DOM_FRAGMENT: true,
      ALLOWED_TAGS: ['a','b','blockquote','br','code','del','em','h1','h2','h3','h4','h5','h6',
        'hr','i','li','ol','p','pre','s','strong','table','tbody','td','th','thead','tr','ul'],
      ALLOWED_ATTR: ['href', 'title', 'start'],
      ALLOW_DATA_ATTR: false, ALLOW_ARIA_ATTR: false,
    })
    if (!fragment) return node.replaceChildren(content)
    // Keep partial messages inert. When attachments or plan records change,
    // recheck destinations without disturbing selections or reparsing text.
    const refs = Array.from(fragment.querySelectorAll('a'), link => {
      const label = document.createElement('span')
      label.append(...link.childNodes)
      link.replaceWith(label)
      return { link, label, raw: link.getAttribute('href') ?? '' }
    })
    if (!live) {
      for (const pre of fragment.querySelectorAll('pre')) addCopy(pre)
      if (refs.length) $effect(() => {
        for (const { link, label, raw } of refs) {
          const target = resolveLink(raw, outputs, location.origin, workspace)
          if (!target) {
            if (link.parentNode) link.replaceWith(label)
            continue
          }
          const href = target.output ? ws.outputLink(target.output.id) : target.reading ?? target.external
          if (link.parentNode && link.getAttribute('href') === href) continue
          link.href = href
          if (target.output) {
            link.dataset.output = target.output.id
          } else {
            link.target = '_blank'
            link.rel = 'noopener noreferrer'
          }
          if (!link.parentNode) {
            label.replaceWith(link)
            link.append(label)
          }
        }
      })
    }
    node.replaceChildren(fragment)
  }
</script>

<div class={['prose', live ? 'activity' : 'markdown']} {@attach render} {@attach receipt}></div>

<style>
  .prose { overflow-wrap: anywhere; line-height: 1.65 }
  .prose :global(:is(p, .code-block, ul, ol, blockquote, table, hr)) { margin: .65em 0 }
  .prose :global(:is(em,i)) { font-synthesis: style }
  .prose :global(:is(h1, h2, h3, h4, h5, h6)) { margin: 1.15em 0 .4em; font-weight: 640; line-height: 1.3 }
  .prose :global(h1) { font-size: 1.5em }
  .prose :global(h2) { font-size: 1.3em }
  .prose :global(h3) { font-size: 1.15em }
  .prose :global(hr) { border: 0; border-top: 1px solid var(--edge) }
  .prose :global(:is(ul,ol)) { padding-left: 1.6em }
  .prose :global(li) { margin: .2em 0 }
  .prose :global(blockquote) { margin-left: 0; padding-left: 1em; border-left: 3px solid var(--edge) }
  .prose :global(code) { font-size: .9em; border-radius: 4px; background: var(--code, #ffffff0f); padding: .08em .25em }
  .prose :global(.code-block) {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    background: var(--canvas);
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  .prose :global(.code-block button) { color: var(--accent); font: 500 12px Inter, sans-serif; padding: 1em .9em }
  .prose :global(.code-block button:hover) { text-decoration: underline }
  .prose :global(pre) { overflow: auto; padding: .7em .8em }
  .prose :global(pre code) { background: none; padding: 0 }
  @media (max-width: 600px) {
    .prose :global(pre) { white-space: pre-wrap }
  }
  .prose :global(table) { border-collapse: collapse; display: block; overflow: auto; font-size: .94em }
  .prose :global(:is(th,td)) { padding: .35em .6em; border: 1px solid var(--edge); text-align: left; vertical-align: top; overflow-wrap: normal }
  .prose :global(th) { background: var(--code, #ffffff0f); font-weight: 600 }
  .prose :global(a) { color: var(--accent); text-decoration-color: color-mix(in srgb, currentColor 50%, transparent) }
  .prose :global(a:hover) { text-decoration-color: currentColor }
  .prose :global(a[target="_blank"])::after { content: '\00a0↗'; font-size: .8em }
  .prose :global(:first-child) { margin-top: 0 }
  .prose :global(:last-child) { margin-bottom: 0 }
</style>
