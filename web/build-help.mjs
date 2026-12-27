// Build shipped operator docs and the additional published reading pages.
// Workspace Markdown gets a list of allowed section URLs without document bodies.
import { readFileSync } from 'node:fs'
import { isIP } from 'node:net'
import { posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import MarkdownIt from 'markdown-it'

const topics = {
  workspace: 'Workspace',
  models: 'Models',
  delivery: 'Delivery',
  jobs: 'Background jobs',
  admin: 'Project admin',
  tailscale: 'Tailscale and devices',
}
const chapters = Object.entries(topics).map(([name, title]) => ({ name, title, source: `docs/${name}.md` }))
const publishedChapters = [
  { name: 'start', title: 'Getting started', source: 'docs/start.md' },
  { name: 'install', title: 'Install', source: 'INSTALL.md' },
  ...chapters,
  { name: 'desktop', title: 'Desktop client', source: 'desktop/README.md' },
  { name: 'api', title: 'API reference', source: 'docs/API.md' },
  { name: 'verification', title: 'Verification', source: 'docs/verification.md' },
  { name: 'interaction-posture', title: 'Interaction principles', source: 'docs/interaction-posture.md' },
  { name: 'capabilities', title: 'Capability map', source: 'docs/capabilities.md' },
  { name: 'role-posture', title: 'Role posture', source: 'docs/research/role-posture.md' },
  { name: 'v1-transfer', title: 'v1 transfer mapping', source: 'docs/research/v1-transfer.md' },
]
const publishedGroups = [
  ['Get started', ['start', 'install', 'desktop', 'tailscale']],
  ['Use Subfloor', ['workspace', 'models', 'delivery', 'jobs', 'admin']],
  ['Reference', ['api', 'verification', 'interaction-posture', 'capabilities', 'role-posture', 'v1-transfer']],
]
const extraPreviews = ['preview/checks-configure-phone.png', 'preview/revit-preview.png', 'preview/suggested-presets.png']
const md = new MarkdownIt({ html: false })
const { escapeHtml } = md.utils
md.renderer.rules.image = (tokens, index) => escapeHtml(tokens[index].content)
md.renderer.rules.table_open = () => '<div class="table"><table>\n'
md.renderer.rules.table_close = () => '</table></div>\n'
// Markdown-it normally sets table alignment with inline CSS. Manuals disallow
// inline styles, so preserve the alignment using the shared stylesheet.
for (const rule of ['th_open', 'td_open']) {
  md.renderer.rules[rule] = (tokens, index, options, _env, renderer) => {
    const token = tokens[index]
    const style = token.attrGet('style')
    if (style) {
      const align = /^text-align:(left|center|right)$/.exec(style)?.[1]
      if (!align) throw Error('Unsupported table alignment')
      token.attrs.splice(token.attrIndex('style'), 1)
      token.attrSet('class', 'align-' + align)
    }
    return renderer.renderToken(tokens, index, options)
  }
}

// Old replies and bookmarks still point to the former section names.
const formerSections = new Map([
  ['subagents-and-independent-review', 'native-helpers-and-independent-review'],
  ['subagent-assignments-and-advice-presets', 'optional-mixed-helpers'],
])
md.renderer.rules.heading_open = (tokens, index, options, _env, renderer) => {
  const former = formerSections.get(tokens[index].attrGet('id'))
  return renderer.renderToken(tokens, index, options) + (former ? `<span id="${former}"></span>` : '')
}

function parse(chapter, text) {
  const tokens = md.parse(text, {})
  const headings = new Map()
  for (const [i, token] of tokens.entries()) {
    if (token.type !== 'heading_open') continue
    const title = tokens[i + 1].content
    const id = title.toLowerCase().replace(/[^a-z0-9 -]/g, '').replace(/ +/g, '-')
    if (!id || headings.has(id)) throw Error(`Invalid or duplicate heading in ${chapter.source} · ${title}`)
    headings.set(id, { title, level: token.tag })
    token.attrSet('id', id)
    token.attrSet('tabindex', '-1')
  }
  return { ...chapter, tokens, headings }
}

function resolveLink(href, doc, docs, previews) {
  if (href === 'feature-guide.html') return '../guide/index.html'
  if (extraPreviews.includes(href)) return href
  if (previews.has(href)) return '../guide/' + href
  const match = /^(?:([a-z]+)\.md)?(?:#([a-z0-9-]+))?$/.exec(href)
  if (!match) return
  const [, page, id] = match
  const target = page ? docs.get(page) : doc
  if (!target) return
  if (id && !target.headings.has(id)) throw Error(`Missing section in ${doc.name}.md · ${href}`)
  return (page ? page + '.html' : '') + (id ? '#' + id : '')
}

// Only the explicit public corpus can become a local link in the Pages site.
// Resolve Markdown destinations at their source location before mapping them
// into the published directory tree.
function publishedResolver(docs, previews, guideHtml) {
  const base = readFileSync(new URL('../docs/site-url.txt', import.meta.url), 'utf8').trim()
  const pageBySource = new Map([...docs.values()].map(doc => [doc.source, `help/${doc.name}.html`]))
  const otherPages = new Map([
    ['docs/README.md', 'index.html'],
    ['docs/workflows.md', 'guide/index.html'],
    ['docs/feature-guide.html', 'guide/index.html'],
    ['docs/requirements.md', 'guide/index.html#checklist'],
    ['docs/research/v1-feature-parity.md', 'guide/index.html#v1'],
    ['docs/sprint-sample.html', 'examples/sprint-sample.html'],
    ['docs/thinking.html', 'examples/thinking.html'],
    ['web/public/mark.svg', 'mark.svg'],
  ])
  const guideHeadings = new Set([...guideHtml.matchAll(/\bid="([^"]+)"/g)].map(match => match[1]))
  const staticPages = new Set(['index.html', 'mark.svg', 'examples/sprint-sample.html', 'examples/thinking.html'])

  const previewPath = path => path.startsWith('guide/preview/') && previews.has(path.slice('guide/'.length))
  const resolve = (href, doc) => {
    const fail = () => { throw Error(`Unresolved public link in ${doc.source} · ${href}`) }
    let target
    const canonical = href.startsWith(base)
    if (canonical && !base.includes('/blob/main/')) {
      target = href.slice(base.length) || 'index.html'
      if (target.startsWith('#')) target = 'index.html' + target
    } else {
      const [path, fragment] = (canonical ? href.slice(base.length) : href).split('#')
      const source = canonical ? path || 'docs/README.md' :
        path ? posix.normalize(posix.join(posix.dirname(doc.source), path)) : doc.source
      const mapped = pageBySource.get(source) ?? otherPages.get(source) ??
        (source.startsWith('docs/preview/') && 'guide/' + source.slice('docs/'.length))
      if (!mapped) return fail()
      target = mapped + (fragment ? '#' + fragment : '')
    }
    const [page, fragment, extra] = target.split('#')
    if (extra !== undefined) return fail()
    if (page.startsWith('help/') && page.endsWith('.html')) {
      const chapter = docs.get(page.slice('help/'.length, -'.html'.length))
      if (!chapter || (fragment && !chapter.headings.has(fragment))) return fail()
      return (href.startsWith('#') ? '' : page.slice('help/'.length)) + (fragment ? '#' + fragment : '')
    }
    if (page === 'guide/index.html') {
      if (fragment && !guideHeadings.has(fragment)) return fail()
    } else if (page === 'index.html') {
      if (fragment && fragment !== 'download') return fail()
    } else if (fragment || (!staticPages.has(page) && !previewPath(page))) return fail()
    return '../' + target
  }
  return { base, resolve }
}

function publicExternal(url) {
  const host = url.hostname.replace(/\.$/, '')
  return host.includes('.') && !isIP(host) && !/\.(?:localhost|local|ts\.net)$/.test(host)
}

function render(doc, docs, previews, published) {
  for (const block of doc.tokens) {
    let linked = false
    for (const token of block.children ?? []) {
      if (token.type === 'link_open') {
        const href = token.attrGet('href')
        const url = href.startsWith('https://') && URL.canParse(href) && new URL(href)
        const internal = published && (href.startsWith(published.base) || !/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(href))
        if (url && !url.username && !url.password && !internal && (!published || publicExternal(url))) {
          token.attrSet('target', '_blank')
          token.attrSet('rel', 'noopener noreferrer')
          linked = true
        } else {
          const path = published ? (internal && published.resolve(href, doc)) : resolveLink(href, doc, docs, previews)
          linked = !!path
          if (linked) token.attrSet('href', path)
          else token.type = 'text' // Keep the label when a source-only reference isn't shipped.
        }
      } else if (token.type === 'link_close' && !linked) token.type = 'text'
    }
  }
  const topicLink = ({ name, title }) =>
    `<a href="${name}.html"${name === doc.name ? ' aria-current="page"' : ''}>${escapeHtml(title)}</a>`
  const topicsList = published
    ? publishedGroups.map(([label, names]) =>
        `<div class="topic-group"><h2>${label}</h2>${names.map(name => topicLink(docs.get(name))).join('\n')}</div>`).join('\n')
    : [...docs.values()].map(topicLink).join('\n')
  const sections = [...docs.values()].map(({ name, title, headings }) => {
    const links = [...headings].map(([id, h], index) => {
      const level = index && h.level === 'h1' ? 'h2' : h.level
      return `<a class="${level}" href="${name}.html#${id}"${level === 'h1' ? ' hidden' : ''}>${escapeHtml(h.title)}</a>`
    }).join('\n')
    return `<section${name === doc.name ? ' data-current' : ' hidden'}><h2>${escapeHtml(title)}</h2>${links}</section>`
  }).join('\n')
  return `<!doctype html>
<html lang="en"${published ? ' class="public-help"' : ''}>
<head>
  <meta charset="utf-8">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self';${published ? " font-src 'self';" : ''}${published?.site ? ' connect-src https://api.github.com;' : ''} base-uri 'none'; form-action 'none'">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="referrer" content="no-referrer">
  <title>${escapeHtml(doc.title)} · Subfloor Help</title>
  <link rel="icon" href="../${published?.site ? 'favicon.svg" type="image/svg+xml' : 'mark.svg'}">
  <link rel="stylesheet" href="style.css">
  ${published?.site ? '<script src="../theme.js"></script>\n  <script defer src="../stars.js"></script>\n  ' : ''}<script defer src="script.js"></script>
</head>
<body>
  <a class="skip" href="#main">Skip to content</a>
  <header><div class="bar">
    ${published?.site ? `<a class="brand" href="../index.html" aria-label="Subfloor Next, home">${published.site.lockup}</a>` :
      `<a class="brand" href="${published ? '../index.html' : 'workspace.html'}"><img src="../mark.svg" alt="" width="27" height="27">Subfloor <span>${published ? 'Next' : 'Help'}</span></a>`}
    ${published ? '<a href="start.html#run-the-app" aria-current="true">Docs</a>' : ''}
    <a href="../guide/index.html">Feature guide</a>
    ${published?.site ? `<a href="${published.site.repo}">GitHub</a>` : ''}
    <button id="theme" hidden aria-label="Toggle light and dark themes" title="Toggle light and dark themes">
      <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="2" fill="none"/><path fill="currentColor" d="M12 3a9 9 0 0 0 0 18Z"/></svg>
    </button>
  </div></header>
  <div class="layout">
    <details open>
      <summary>Contents</summary>
      <nav aria-label="Help topics"${published ? ' class="published"' : ''}>
        <div class="search-wrap"><input hidden type="search" aria-label="Search sections" placeholder="Search sections…" autocomplete="off">${published ? '<kbd hidden aria-hidden="true">/</kbd>' : ''}</div>
        <div class="topics">${topicsList}</div>
        ${published ? '<h2 class="toc-label">On this page</h2>' : ''}
        <div class="sections">${sections}</div>
        <p hidden role="status">No matching sections</p>
      </nav>
    </details>
    <main id="main" tabindex="-1">${md.renderer.render(doc.tokens, md.options, {})}</main>
  </div>
</body>
</html>
`
}

function readDocs(files, list = chapters) {
  return new Map(list.map(chapter => {
    const file = fileURLToPath(new URL('../' + chapter.source, import.meta.url))
    files.push(file)
    return [chapter.name, parse(chapter, readFileSync(file, 'utf8'))]
  }))
}

// Build-time index for code that needs only the public page and heading names.
export function helpSections() {
  return Object.fromEntries([...readDocs([])].map(([name, { headings }]) => [
    name, Object.fromEntries([...headings].map(([slug, { title }]) => [slug, title])),
  ]))
}

export function buildHelp(previews = new Map()) {
  const files = []
  const docs = readDocs(files)
  const assets = new Map()
  for (const doc of docs.values()) assets.set(doc.name + '.html', render(doc, docs, previews))
  for (const name of ['style.css', 'script.js', ...extraPreviews]) {
    const dir = name.startsWith('preview/') ? '../docs/' : 'help/'
    const file = fileURLToPath(new URL(dir + name, import.meta.url))
    files.push(file)
    assets.set(name, readFileSync(file))
  }
  return { files, assets }
}

// The public site has additional reference pages and a complete screenshot set.
// Keep that corpus independent of the shipped agent excerpt index above.
// The website passes its own header lockup and stylesheet as `site`: { lockup, repo, style }.
export function buildPublishedHelp(previews, guideHtml = readFileSync(new URL('../docs/feature-guide.html', import.meta.url), 'utf8'), site) {
  const docs = readDocs([], publishedChapters)
  const published = { ...publishedResolver(docs, previews, guideHtml), site }
  const assets = new Map()
  for (const doc of docs.values()) assets.set(doc.name + '.html', render(doc, docs, previews, published))
  // Only the website serves the typefaces referenced by the public theme.
  assets.set('style.css', site?.style ?? ['style.css', 'published.css'].map(name =>
    readFileSync(new URL('help/' + name, import.meta.url), 'utf8')).join('\n'))
  assets.set('script.js', readFileSync(new URL('help/script.js', import.meta.url)))
  return assets
}
