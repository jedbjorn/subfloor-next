import { readFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import pkg from './package.json' with { type: 'json' }
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { buildGuide } from '../scripts/feature-guide.mjs'
import { buildHelp, helpSections } from './build-help.mjs'
import { documentationUrl } from './src/documentation-url.ts'

const helpTargets = 'virtual:help-targets'
const docsSite = new URL('../docs/site-url.txt', import.meta.url)

// Serve both development and production builds from the daemon's origin.
// A build must not replace the UI under an older, still-running daemon.
export default defineConfig({
  plugins: [svelte(), {
    name: 'subfloor-static-pages',
    resolveId(id) {
      if (id === helpTargets) return '\0' + id
    },
    load(id) {
      if (id !== '\0' + helpTargets) return
      const links = Object.entries(helpSections()).flatMap(([page, headings]) => {
        this.addWatchFile(new URL('../docs/' + page + '.md', import.meta.url).pathname)
        return Object.keys(headings).map(slug => '/help/' + page + '.html#' + slug)
      })
      return 'export default new Set(' + JSON.stringify(links) + ')'
    },
    buildStart() {
      this.addWatchFile(docsSite.pathname)
      const docsUrl = documentationUrl(readFileSync(docsSite, 'utf8').trim(), 'help/tailscale.html#switch-between-shared-servers')
      for (const name of ['index.html', 'style.css', 'servers.js']) {
        const fileName = 'servers/' + name
        const file = new URL('../desktop/offline/' + fileName, import.meta.url)
        this.addWatchFile(file.pathname)
        const source = readFileSync(file, 'utf8').replace('__SUBFLOOR_DOCS_URL__', docsUrl)
        this.emitFile({ type: 'asset', fileName, source })
      }
      const { html, script, files, previews } = buildGuide()
      for (const path of files) this.addWatchFile(path)
      this.emitFile({ type: 'asset', fileName: 'guide/index.html', source: html })
      this.emitFile({ type: 'asset', fileName: 'guide/script.js', source: script })
      for (const [path, source] of previews) {
        this.emitFile({ type: 'asset', fileName: 'guide/' + path, source })
      }
      const help = buildHelp(previews)
      for (const path of help.files) this.addWatchFile(path)
      for (const [path, source] of help.assets) {
        this.emitFile({ type: 'asset', fileName: 'help/' + path, source })
      }
    },
  }],
  build: { outDir: 'dist/' + pkg.version },
})
