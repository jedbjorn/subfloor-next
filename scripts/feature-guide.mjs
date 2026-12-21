// Run node scripts/feature-guide.mjs to update the standalone copy.
// Vite serves the same guide with a separate script and on-demand images.
import { existsSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = new URL('../', import.meta.url)
const escape = text => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;')
  .replaceAll('>', '&gt;').replaceAll('"', '&quot;')
const slug = title => title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
const statuses = ['Available', 'Partial', 'Open', 'Later', 'Retired']
const badge = status => `<span class="badge ${status}">${status}</span>`
const cells = line => line.trim().slice(1,-1).split(/(?<!\\)\|/).map(s => s.trim().replaceAll('\\|', '|'))
const chapters = source => source.trim().split(/^## /m).slice(1).map(text => {
  const [title, ...lines] = text.trim().split('\n')
  return { title, lines }
})

function requirements(source) {
  const seen = new Set()
  const groups = chapters(source).map(({title, lines}) => {
    const rows = lines.filter(line => line.startsWith('|')).slice(2).map(line => {
      const row = cells(line)
      const [id, status, title, route, check] = row
      if (row.length !== 5 || row.includes('') || !/^[A-Z]+\d+$/.test(id) || seen.has(id) || !statuses.includes(status)) {
        throw new Error('Invalid or duplicate requirement ' + line)
      }
      seen.add(id)
      return {id, status, title, route, check}
    })
    if (!rows.length) throw new Error('Missing requirements for ' + title)
    return {title, rows, id: 'group-' + slug(title)}
  })
  if (!seen.size) throw new Error('Missing requirements')
  return groups
}

// Only local fragment links can navigate. Repository references remain text.
function inline(text) {
  return escape(text).replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, label, url) =>
    /^#[a-zA-Z0-9-]+$/.test(url) ? `<a href="${url}">${label}</a>` : label)
    .replace(/`([^`]+)`|\*\*(.+?)\*\*/g, (_, code, strong) =>
      code ? `<code>${code}</code>` : statuses.includes(strong) ? badge(strong) : `<strong>${strong}</strong>`)
}

function renderText(lines, id) {
  let html = ''
  for (let i = 0; i < lines.length;) {
    const line = lines[i++].trim()
    if (!line) continue
    if (line.startsWith('### ')) {
      const title = line.slice(4)
      const anchor = id + '-' + slug(title)
      html += `<h3 id="${anchor}"><a href="#${anchor}">${inline(title)}</a></h3>`
    } else if (line.startsWith('|')) {
      const keys = cells(line)
      if (!lines[i++]?.match(/^\|[ :|-]+\|$/)) throw new Error('Expected table header after ' + line)
      html += `<table><thead><tr>${keys.map(s => `<th scope="col">${inline(s)}</th>`).join('')}</tr></thead><tbody>`
      while (lines[i]?.startsWith('|')) {
        const row = cells(lines[i++])
        if (row.length !== keys.length) throw new Error('Data does not match columns in ' + lines[i - 1])
        html += '<tr>' + row.map((s, j) => `<td data-label="${escape(keys[j])}">${inline(s)}</td>`).join('') + '</tr>\n'
      }
      html += '</tbody></table>'
    } else if (/^(?:\d+\.|-) /.test(line)) {
      const tag = line.startsWith('-') ? 'ul' : 'ol'
      html += `<${tag}>`
      const prefix = tag === 'ul' ? /^- / : /^\d+\. /
      i--
      while (prefix.test(lines[i])) html += '<li>' + inline(lines[i++].replace(prefix, '')) + '</li>\n'
      html += `</${tag}>`
    } else {
      html += `<p>${inline(line)}</p>`
    }
  }
  return html
}

const icons = {
  search: '<circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/>',
  moon: '<path d="M20.9 13A9 9 0 0 1 11 3a9 9 0 1 0 10 10Z"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M4.93 4.93l1.42 1.42m11.3 11.3 1.42 1.42m0-14.14-1.42 1.42m-11.3 11.3-1.42 1.42"/>',
  print: '<path d="M6 9V3h12v6M6 18H3V9h18v9h-3M6 14h12v7H6z"/>',
  close: '<path d="M6 6l12 12M6 18 18 6"/>',
  expand: '<path d="M8 3H3v5m13-5h5v5M3 16v5h5m8 0h5v-5"/>',
  external: '<path d="M13 5H5v14h14v-8M13 3h8v8M21 3 11 13"/>',
  download: '<path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/>',
  report: '<path d="M14 3H5v18h14V8zM14 3v5h5M9 12h6M9 16h6"/>',
  play: '<circle cx="12" cy="12" r="9"/><path d="m10 8 6 4-6 4Z"/>',
  arrow: '<path d="M3 12h17m-6-6 6 6-6 6"/>',
}
const icon = name => `<svg class="${name}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"
  stroke-linejoin="round" stroke-linecap="round" aria-hidden="true">${icons[name]}</svg>`

function gallery(images, preview) {
  if (!images.length) return ''
  const caption = ([,label]) => escape(label)
  return `<figure>
    ${images.map((match, index) => {
      const {width, height, source} = preview(match[2])
      return `<button class="shot${height > width * 1.25 ? ' portrait' : width < 720 ? ' compact' : ''}" style="aspect-ratio:${width}/${height}" aria-label="Enlarge ${caption(match)}" aria-haspopup="dialog" ${index ? 'hidden' : ''}>
        <img alt="${caption(match)}" ${source} decoding="async" width="${width}" height="${height}">
        <span>${icon('expand')}</span></button>`
    }).join('')}
    <figcaption>${images.length === 1 ? caption(images[0]) : images.map((match, i) =>
      `<button aria-pressed="${!i}">${caption(match)}</button>`).join('')}</figcaption>
  </figure>`
}

const number = i => String(i + 1).padStart(2, '0')
const heading = ({id,title}) => `<h2><a href="#${id}">${inline(title)}</a></h2>`

const examples = {
  'sprint-sample': { label: 'Sample sprint report', detail: 'V1 analytics replay with Firefox proof', icon: 'report' },
  thinking: { label: 'Activity demo', detail: 'Try the seven sprint phases', icon: 'play' },
}
function exampleLinks(key, full = false) {
  const {label, detail, icon: symbol} = examples[key]
  return `<div class="example" data-example="${key}">
    <a class="preview" target="_blank" rel="noopener noreferrer" aria-label="${label} (opens in a new tab)">
      ${icon(symbol)}<span>${label}${full ? `<span>${detail}</span>` : ''}</span>${icon('external')}</a>
    <a class="save" download="${key}.html" title="Save ${label} as HTML" aria-label="Save ${label} as HTML">${icon('download')}</a>
  </div>`
}

function tour(source, preview, rows) {
  return chapters(source).map(({title, lines}, i) => {
    const id = slug(title)
    const images = lines.filter(s => s.startsWith('!')).map(s => s.match(/^!\[([^\]]+)\]\(preview\/([\w-]+\.png)\)$/))
    const text = renderText(lines.filter(s => !/^(?:!|Checks |Example )/.test(s)), id)
    const checks = lines.find(s => s.startsWith('Checks ')).split(' ').slice(1)
    const sample = lines.find(s => s.startsWith('Example '))?.slice(8)
    const links = checks.map(key => {
      const row = rows.find(row => row.id === key)
      if (!row) throw new Error('Unknown requirement in workflow ' + key)
      const label = escape(key + ' · ' + row.title)
      return `<a href="#${key}" title="${label}" aria-label="${label}">${key}</a>`
    })
    return {title, id, checks, body: `
      <section id="${id}" class="workflow">
        <div><h2><a href="#${id}"><span>${number(i)}</span>${inline(title)}</a></h2>${text}
          <div class="checks">Checklist ${links.join(' ')}</div>
          ${sample ? exampleLinks(sample) : ''}
        </div>
        ${gallery(images, preview)}
      </section>`}
  })
}

function checklist(groups, workflows) {
  function paths(key) {
    const links = workflows.filter(item => item.checks.includes(key))
      .map(item => `<a href="#${item.id}">${escape(item.title)}${icon('arrow')}</a>`)
    if (!links.length) return ''
    if (links.length === 1) return `<span class="paths">${links[0]}</span>`
    return `<details class="paths"><summary>${links.length} walkthroughs</summary>${links.join('')}</details>`
  }
  return groups.map(group => `<section class="group" id="${group.id}">
    ${heading(group)}
    ${group.rows.map(({id,status,title,route,check}) => `
      <article id="${id}" data-status="${status}">
        <div><a href="#${id}">${id}</a>${badge(status)}</div>
        <div><h3>${inline(title)}</h3><p class="route">${inline(route)}</p>${paths(id)}</div>
        <p>${inline(check)}</p>
      </article>`).join('')}
    </section>`).join('')
}

function contents(label, items, extra = '') {
  return `<nav class="contents" aria-label="${label}">
    <h2>${label}</h2>
    ${items.map(({id,title,rows}, i) => `
      <a href="#${id}">${rows ? '' : '<span>' + number(i) + '</span>'}
        ${inline(title)}${rows ? '<small>' + rows.length + '</small>' : ''}</a>`).join('')}
    ${extra}
  </nav>
  <select class="jump" aria-label="${label}">
    <option value="">${label}…</option>
    ${items.map(({id,title}) => `<option value="${id}">${escape(title)}</option>`).join('')}
  </select>`
}

export function buildGuide({ standalone = false } = {}) {
  const files = []
  const previews = new Map()
  function read(name) {
    const path = fileURLToPath(new URL(name, root))
    files.push(path)
    return readFileSync(path)
  }
  const text = name => read(name).toString().replaceAll('\r\n', '\n')
  function preview(name) {
    const path = 'preview/' + name
    const file = read('docs/' + path)
    if (!standalone) previews.set(path, file)
    const source = standalone ? `src="data:image/png;base64,${file.toString('base64')}"` : `data-src="${path}"`
    return {width: file.readUInt32BE(16), height: file.readUInt32BE(20), source}
  }
  const {version} = JSON.parse(text('web/package.json'))
  const groups = requirements(text('docs/requirements.md'))
  const rows = groups.flatMap(group => group.rows)
  const labels = new Map(rows.map(row => [row.id, escape(row.id + ' · ' + row.title)]))
  const totals = statuses.map(status => [status, rows.filter(row => row.status === status).length])
  const counts = `<div class="summary"><a href="#checklist">${rows.length} requirements ${icon('arrow')}</a>
    ${totals.map(([status, count]) => `<a href="#status-${status}">${badge(status)}<small>${count}</small></a>`).join('')}
    </div>`
  const workflows = tour(text('docs/workflows.md'), preview, rows)
  const results = chapters(text('docs/verification.md')).find(({ title }) => title === 'Linux test results')
  if (!results) throw new Error('Missing Linux test results in docs/verification.md')
  const reference = 'docs/research/v1-feature-parity.md'
  const original = existsSync(new URL(reference, root)) ? text(reference) : ''
  const topics = chapters(original).map(({title, lines}) => ({title, lines, id: 'v1-' + slug(title)}))
  const referenceText = topic => renderText(topic.lines, topic.id)
    .replace(/<code>[^<]+<\/code>|<[^>]+>|\b[A-Z]+\d{2,}\b/g, match =>
      labels.has(match) ? `<a class="ref" href="#${match}" title="${labels.get(match)}" aria-label="${labels.get(match)}">${match}</a>` : match)
  const script = text('scripts/guide/guide.js')
  const scriptHash = createHash('sha256').update(script).digest('base64')
  const mark = 'data:image/svg+xml;base64,' + read('web/public/mark.svg').toString('base64')
  const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="referrer" content="no-referrer">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self' 'sha256-${scriptHash}'; img-src ${standalone ? '' : "'self' "}data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Feature guide · Subfloor Next ${version}</title>
  <link rel="icon" href="${mark}">
  <style>${text('scripts/guide/guide.css')}</style>
</head>
<body>
  <a class="skip" href="#main">Skip to content</a>
  <header><div class="bar">
    <a href="#guide" class="brand"><img width="29" height="29" src="${mark}" alt="">Subfloor <span>Next</span> <small>${version}</small></a>
    <nav aria-label="Guide sections">
      <a href="#guide">Workflows</a>
      <a href="#checklist">Checklist <small>${rows.length}</small></a>
      ${original ? '<a href="#v1">Original Subfloor</a>' : ''}
    </nav>
    <div class="actions">
      <button id="find" aria-label="Search requirements" title="Search requirements (/)">${icon('search')}<span>Search</span><kbd>/</kbd></button>
      <button id="print" aria-label="Print entire guide" title="Print entire guide">${icon('print')}</button>
      <button id="theme" aria-label="Toggle light and dark themes" title="Toggle light and dark themes">${icon('moon')}${icon('sun')}</button>
    </div>
  </div></header>
  <main id="main">
    <div class="page" id="guide">
      ${contents('Workflows', workflows, counts)}
      <div>
        <div class="intro">
          <div>
            <h1>Feature guide</h1>
            <p>Try the Linux build on two small projects. Start with a quick change in chat, then run a planned sprint. Check the evidence and compare the results with original Subfloor.</p>
            <a class="browse" href="#checklist">Browse all ${rows.length} requirements ${icon('arrow')}</a>
          </div>
          <div class="examples">${Object.keys(examples).map(key => exampleLinks(key, true)).join('')}</div>
        </div>
        <details id="linux-checks">
          <summary>${escape(results.title)}</summary>
          ${referenceText({ ...results, id: 'linux-checks' })}
        </details>
        ${workflows.map(item => item.body).join('')}
      </div>
    </div>
    <div class="page" id="checklist">
      ${contents('Requirement groups', groups)}
      <div>
        <h1>Requirements checklist</h1>
        <p>Search by ID, feature or path. Follow a walkthrough to see the steps and screenshots. Some features need installed tools, provider access or a paired dev machine.</p>
        <div class="statuses">${totals.map(([status, count]) => `<a id="status-${status}" href="#status-${status}">${badge(status)} ${count}</a>`).join('')}</div>
        <p class="key">Partial covers unfinished work. Open items are outstanding, Later marks future options and Retired records decisions that were replaced.</p>
        <div class="filters" role="search">
          <label>${icon('search')}<input type="search" aria-label="Search requirements" placeholder="Search by ID, feature or path…" autocomplete="off"></label>
          <select aria-label="Status"><option value="">All statuses</option>
            ${statuses.map(s => `<option>${s}</option>`).join('')}
          </select>
          <button class="reset">Reset</button>
          <output aria-live="polite"></output>
        </div>
        <p class="empty" hidden>No requirements match. Try a different term or reset the filters.</p>
        ${checklist(groups, workflows)}
      </div>
    </div>
    ${original ? `<div class="page" id="v1">
      ${contents('Original Subfloor', topics)}
      <div>
        <h1>Original Subfloor</h1>
        <p>Compare the original workflows with Next ${version}. Status labels describe what Next supports. Follow a requirement ID to see the corresponding check.</p>
        <div class="filters" role="search">
          <label>${icon('search')}<input type="search" aria-label="Search original Subfloor" placeholder="Search workflows, commands or source files…" autocomplete="off"></label>
          <button class="reset">Reset</button>
          <output aria-live="polite"></output>
        </div>
        <p class="empty" hidden>No matches in original Subfloor. Try a different term.</p>
        ${renderText(original.split(/^## /m)[0].split('\n').slice(1), 'v1')}
        ${topics.map(topic => `<section id="${topic.id}">${heading(topic)}${referenceText(topic)}</section>`).join('')}
      </div>
    </div>` : ''}
  </main>
  <footer>Subfloor Next ${version}<a href="#guide">Back to workflows ${icon('arrow')}</a></footer>
  ${Object.keys(examples).map(key => `<template data-file="${key}">${read('docs/' + key + '.html').toString('base64')}</template>`).join('\n')}
  <dialog aria-labelledby="caption">
    <div><h2 id="caption"></h2><button id="zoom">Actual size</button>
      <button id="close" aria-label="Close preview">${icon('close')}</button></div>
    <div class="viewport"><img alt=""></div>
  </dialog>
  ${standalone ? `<script>${script}</script>` : '<script src="script.js"></script>'}
</body>
</html>
`
  return {html, script, files, previews}
}

if (resolve(process.argv[1] ?? '') === fileURLToPath(import.meta.url)) {
  const {html} = buildGuide({standalone: true})
  // An operator may open the standalone guide while it is being rebuilt.
  const temporary = new URL(`docs/.feature-guide-${process.pid}.tmp`, root)
  writeFileSync(temporary, html, {flag: 'wx'})
  renameSync(temporary, new URL('docs/feature-guide.html', root))
}
