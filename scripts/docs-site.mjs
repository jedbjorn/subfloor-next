// Publish only operator-facing material. Never copy a checkout, research
// directory, runtime state or the application bundle into the Pages site.
import { readFileSync, readdirSync, mkdirSync, existsSync, writeFileSync, renameSync, rmSync, mkdtempSync } from 'node:fs'
import { dirname, join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildGuide } from './feature-guide.mjs'
import { buildPublishedHelp } from '../web/build-help.mjs'
import { landing, lockup } from './docs/landing.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const read = file => readFileSync(join(root, file))
const base = read('docs/site-url.txt').toString().trim()
const url = new URL(base)
const github = url.hostname === 'github.com' && /^\/[a-z0-9-]+\/[a-z0-9-]+\/blob\/main\/$/.test(url.pathname)
const pages = url.hostname.endsWith('.github.io') && /^\/[a-z0-9-]+\/$/.test(url.pathname)
if (url.protocol !== 'https:' || !(pages || github) || url.href !== base ||
    url.username || url.password || url.port || url.search || url.hash) {
  throw Error('Expected an HTTPS GitHub repository or Pages project root in docs/site-url.txt')
}
const { version } = JSON.parse(read('web/package.json'))
const { html, script, previews } = buildGuide()
const dist = join(root, 'dist')
const destination = join(dist, 'docs-site')
mkdirSync(dist, { recursive: true })
const staging = mkdtempSync(join(dist, '.docs-build-'))
function emit(name, content) {
  const path = resolve(staging, name)
  if (!path.startsWith(staging + sep)) throw Error('Invalid docs asset ' + name)
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, content, { flag: 'wx' })
}

try {
  emit('.nojekyll', '')
  const repo = 'https://github.com/jedbjorn/subfloor-next'
  const site = name => read('scripts/docs/' + name)
  emit('index.html', landing({ version, base, read }))
  emit('index.css', Buffer.concat([site('tokens.css'), site('home.css')]))
  for (const name of ['index.js', 'theme.js', 'mark3d.js', 'motion.js', 'stars.js', 'share.png']) emit(name, site(name))
  emit('favicon.svg', site('brand/favicon.svg'))
  for (const [family, name] of [['inter', 'Inter'], ['jetbrains-mono', 'JetBrainsMono']]) {
    emit('fonts/' + name + '.woff2', read('web/node_modules/@fontsource-variable/' + family + '/files/' + family + '-latin-wght-normal.woff2'))
    emit('fonts/' + name + '.txt', read('web/public/licenses/' + family + '.txt'))
  }
  // The app's own icon, linked from the desktop client's README.
  emit('mark.svg', read('web/public/mark.svg'))
  // The downloaded guide stays self-contained. The hosted edition links back to the product.
  emit('guide/index.html', html.replace('href="#guide" class="brand"', 'href="../index.html" class="brand"'))
  emit('guide/script.js', script)
  for (const file of ['sprint-sample.html', 'thinking.html']) emit('examples/' + file, read('docs/' + file))
  // Also serve screenshots referenced from the operator manuals and verification report.
  for (const entry of readdirSync(join(root, 'docs/preview'), { withFileTypes: true })) {
    if (entry.isFile() && /^[a-zA-Z0-9_-]+\.png$/.test(entry.name)) {
      const file = 'preview/' + entry.name
      if (!previews.has(file)) previews.set(file, read('docs/' + file))
    }
  }
  for (const [file, value] of previews) emit('guide/' + file, value)
  const style = Buffer.concat([site('tokens.css'), site('help.css')]).toString()
  for (const [file, value] of buildPublishedHelp(previews, html, { lockup: lockup(read), repo, style })) emit('help/' + file, value)
  if (existsSync(destination)) {
    if (!existsSync(join(destination, '.nojekyll'))) throw Error('Unexpected contents in dist/docs-site')
    rmSync(destination, { recursive: true })
  }
  renameSync(staging, destination)
  console.log('Built', base, 'in', destination)
} finally {
  rmSync(staging, { recursive: true, force: true })
}
