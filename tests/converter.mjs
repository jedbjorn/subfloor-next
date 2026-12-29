import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { readdirSync, readFileSync } from 'node:fs'
import { setTimeout as delay } from 'node:timers/promises'

// tests/integration.py --converter-ui. Only the disposable daemon may receive requests.
export async function converter(page, url, data, shot) {
  const unexpected = []
  await page.route('**/*', route => {
    const target = new URL(route.request().url())
    if (target.origin === url && !target.pathname.includes('untrusted')) return route.continue()
    unexpected.push(target.href)
    return route.abort()
  })
  const button = name => page.getByRole('button', { name, exact: true })
  const select = name => page.getByRole('combobox', { name, exact: true })
  const frame = page.frameLocator('dialog iframe[title="MD Converter"]')
  const inside = name => frame.getByRole('button', { name, exact: true })
  const docView = page.frameLocator('.read iframe[title="MD Converter"]')
  const docInside = name => docView.getByRole('button', { name, exact: true })
  // In Docs MD Converter is the default view; these switch to Quick preview and back.
  const open = () => button('Open in MD Converter').click()
  const closeDoc = () => button('Quick preview').click()
  const documentUrl = url + '/?tab=docs&project=' + data.project + '&doc=' + data.doc
  const files = () => readdirSync(data.directory).filter(n => /^view-.*\.md$/.test(n))
  async function expectFiles(count) {
    for (let n = 0; n < 100; n++) {
      if (files().length === count) return
      await delay(25)
    }
    assert.equal(files().length, count)
  }
  async function capture(name) {
    if (!process.env.SF_SCREENSHOTS) return
    await page.mouse.move(0, 0)
    await delay(550)
    await shot('converter-' + name)
  }
  // A selected document reads in MD Converter in the Docs pane itself.
  await page.goto(documentUrl)
  await docView.locator('html[data-style="dossier"] .tab-panel.active .stats').waitFor()
  await controls(page)
  await expectFiles(1)
  assert.match(readFileSync(data.directory + '/' + files()[0], 'utf8'), /# Checkout study/)
  assert.equal(page.url().includes('Checkout'), false)
  assert.equal(await page.locator('.read iframe').getAttribute('sandbox'), 'allow-same-origin')
  assert.match(await docView.locator('meta[http-equiv="Content-Security-Policy"]').getAttribute('content'),
    /default-src 'none'; script-src 'none'/)
  await capture('doc')
  await select('Converter style').focus()
  await page.keyboard.press('Tab')
  assert(await docView.locator('.tab-nav button').first().evaluate(el => el.ownerDocument.activeElement === el))
  await page.keyboard.press('Shift+Tab')
  assert(await select('Converter style').evaluate(el => document.activeElement === el))
  const saved = page.waitForEvent('download')
  await page.locator('.details').getByRole('button', { name:'Download Markdown' }).click()
  assert.equal((await saved).suggestedFilename(), 'Checkout study.md')
  await docInside('Review the next steps').click()
  await docView.locator('.tab-panel.active .linear').waitFor()
  await docInside('Calculation').click()
  await docView.locator('.tab-panel.active code.language-mermaid').waitFor()
  await page.keyboard.press('ArrowUp')
  await docView.locator('.tab-panel.active .linear').waitFor()
  await button('Deck').click()
  await docView.locator('.slide.active .linear').waitFor()
  await docInside('Previous slide').click()
  await docView.locator('.slide.active .stats').waitFor()
  await select('Converter style').selectOption('riviera')
  await docView.locator('html[data-style="riviera"] .slide.active .stats').waitFor()
  await capture('deck')
  await docInside('Next slide').click()
  await page.keyboard.press('ArrowRight')
  await docView.locator('.slide.active code.language-mermaid').waitFor()
  // Quick preview stays reachable and releases the converter's file.
  await closeDoc()
  await page.locator('.read .reader').waitFor()
  await expectFiles(0)
  await open()
  // Reopened with the saved profile and style.
  await docView.locator('html[data-style="dossier"] .tab-panel.active .stats').waitFor()
  await expectFiles(1)

  // Opening from a frozen spec on the roadmap keeps the version and read-only state.
  await page.goto(url + '/?tab=roadmap&project=' + data.project + '&feature=' + data.feature)
  await page.getByText('Frozen specs · 1').click()
  await page.getByRole('button', { name: /Calculation rules/ }).click()
  await button('New draft').waitFor()
  await docView.locator('html[data-style="dossier"] .tab-panel.active').getByText('Round each amount once.').waitFor()
  await expectFiles(1)
  await closeDoc()
  await expectFiles(0)
  assert.equal(await button('Edit').count(), 0)

  const chat = url + '/?tab=chats&project=' + data.project + '&conversation=' + data.chat
  const notes = page.getByRole('link', {name: 'Read the notes', exact: true})
  // Chat Markdown opens straight in MD Converter: no choice stored, the old one stored as off.
  await page.goto(chat)
  await notes.click()
  await frame.locator('.tab-panel.active .stats').waitFor()
  assert.equal(await page.getByRole('dialog').locator('.reader').count(), 0)
  await expectFiles(1)
  await inside('Attachments').click()
  await frame.getByText('Pixel', {exact:false}).first().waitFor()
  assert.equal(await frame.locator('script, [href], [src], [srcset], svg, video, [onload]').count(), 0)
  assert.equal(await page.evaluate(() => window.bad), undefined)
  await inside('Inspect receipt').click()
  await page.waitForFunction(() => document.querySelector('dialog img')?.naturalWidth === 1)
  await expectFiles(0)

  await page.goto(url + '/?tab=settings&project=' + data.project)
  await select('Converter style').waitFor()
  assert.equal(await page.getByRole('checkbox', {name:/Open Markdown files/}).count(), 0)
  await capture('settings-dark')
  await select('App theme').selectOption('Light')
  await select('Preset profile').selectOption('deck')
  await select('Converter style').selectOption('riviera')
  await select('Profile').selectOption('Reading')
  await select('Style').selectOption('Sepia')
  await button('Save preferences').click()
  await page.getByText('Saved', {exact:true}).waitFor()
  await page.reload()
  await page.locator('html[data-theme="Light"]').waitFor()
  // The host theme is applied before the deferred Settings panel mounts.
  assert.equal(await select('Converter style').inputValue(), 'riviera')
  assert.equal(await select('Converter style').locator('option').count(), 14)
  assert.equal(await select('Preset profile').inputValue(), 'deck')
  await capture('settings')

  // Direct chat links obtain the file from the handoff only, with the original
  // source available for export, quick preview and Save to Docs.
  await page.goto(chat)
  const downloads = []
  page.on('request', request => {
    if (request.url() === url + '/api/outputs/' + data.output) downloads.push(request.method())
  })
  await notes.click()
  await frame.locator('html[data-style="riviera"] .slide.active .stats').waitFor()
  await expectFiles(1)
  assert.deepEqual(downloads, [])
  await capture('chat')
  await page.getByRole('dialog').getByRole('button', {name:'Save to Docs'}).click()
  const editor = page.getByRole('dialog', { name:'Save to Docs' })
  assert.match(await editor.getByLabel('Markdown', {exact:true}).inputValue(), /## Attachments/)
  await editor.getByRole('button', { name:'Close', exact:true }).click()
  await button('Quick preview').click()
  await page.locator('dialog .reader[data-profile="Reading"][data-style="Sepia"]').waitFor()
  await expectFiles(0)
  await button('Close').click()
  await notes.waitFor()
  await page.goto(url + '/?tab=docs&project=' + data.other + '&doc=' + data.second)
  await docView.locator('html[data-style="riviera"] .slide.active').getByText('Retain the introduction.').waitFor()
  await expectFiles(1)
  // Another document takes a new view and releases the previous one.
  await page.goto(documentUrl)
  await docView.locator('html[data-style="riviera"] .slide.active .stats').waitFor()
  await expectFiles(1)
  assert.match(readFileSync(data.directory + '/' + files()[0], 'utf8'), /# Checkout study/)

  await page.setViewportSize({ width:360, height:780 })
  await docView.locator('html[data-style="riviera"] .slide.active .stats').waitFor()
  await capture('phone-deck')
  await docInside('Go to slide 2: Next steps').click()
  await docView.locator('.slide.active .linear').waitFor()
  await button('Document').click()
  await docView.locator('.tab-panel.active .linear').waitFor()
  await capture('phone-doc')
  await docInside('Calculation').click()
  await docView.locator('.tab-panel.active code.language-mermaid').waitFor()
  for (const style of await select('Converter style').locator('option').evaluateAll(nodes => nodes.map(n => n.value))) {
    await select('Converter style').selectOption(style)
    const html = docView.locator('html[data-style="' + style + '"]')
    await html.waitFor({state:'attached'})
    assert(await html.evaluate(el => el.scrollWidth <= el.clientWidth + 1), style)
  }
  assert(await page.locator('.read').evaluate(el => el.scrollWidth <= el.clientWidth + 1))
  await closeDoc()
  await expectFiles(0)
  // Hold a real server response until after the viewer has been closed.
  // Closing must still consume the response and release its exact lease.
  const views = '**/api/markdown/views'
  const gate = Promise.withResolvers()
  await page.route(views, async route => {
    const response = await route.fetch()
    await gate.promise
    await route.fulfill({ response })
  }, { times: 1 })
  await open()
  await expectFiles(1)
  await closeDoc()
  gate.resolve()
  await expectFiles(0)

  // Simulate a malformed document payload after a successful handoff.
  await page.route(views, async route => {
    const response = await route.fetch()
    await route.fulfill({ response, json: { ...await response.json(), text:null } })
  }, { times: 1 })
  await open()
  await page.getByRole('alert').getByText(/couldn’t open/).waitFor()
  await expectFiles(0)
  await button('Back to preview').click()
  await open()
  await docView.locator('.slide.active .stats').waitFor()
  await expectFiles(1)
  await closeDoc()
  await expectFiles(0)
  assert.deepEqual(unexpected, [])
  await appearance(page, url, data, capture, docView, docInside, select, button, expectFiles, files)
  console.log('✓ MD Converter, navigation, source isolation, files and preferences')
  await marked(page, url, data, capture, frame, button)
}

// The document follows the app's appearance, whichever palette the style was designed
// in, and an open document changes in place.
async function appearance(page, url, data, capture, view, inside, select, button, expectFiles, files) {
  const themes = new URL('../web/src/vendor/md-converter/themes/', import.meta.url)
  const tokens = id => JSON.parse(readFileSync(new URL(id + '/tokens.json', themes), 'utf8'))
  const html = view.locator('html')
  const prefer = async theme => assert((await page.request.post(url + '/api/preferences', { data: { theme } })).ok())
  async function shows(style, mode) {
    await view.locator(`html[data-style="${style}"][data-mode="${mode}"]`).waitFor({ state: 'attached' })
    const palette = tokens(style).palettes[mode]
    assert.deepEqual(await html.evaluate(el => {
      const css = getComputedStyle(el)
      return [css.getPropertyValue('--bg').trim(), css.getPropertyValue('--text').trim(), css.colorScheme]
    }), [palette.bg, palette.text, mode], style + ' ' + mode)
  }
  await page.setViewportSize({ width:1280, height:800 })
  assert.equal(tokens('riviera').mode, 'light')
  assert.equal(tokens('terminal').mode, 'dark')
  // Following the device: the emulated setting stands in for it.
  await page.emulateMedia({ colorScheme: 'light' })
  await prefer('System')
  await page.goto(url + '/?tab=docs&project=' + data.project + '&doc=' + data.long_spec)
  await html.locator('.tab-panel.active, .slide.active').first().waitFor()
  for (const profile of ['Document', 'Deck']) {
    await button(profile).click()
    const shown = profile === 'Deck' ? '.slide.active' : '.tab-panel.active'
    await inside(profile === 'Deck' ? 'Go to slide 4: Appendix' : 'Appendix').click()
    await view.locator(shown).getByText('Line items stay in order.').first().waitFor()
    for (const style of ['riviera', 'terminal']) {
      await select('Converter style').selectOption(style)
      await shows(style, 'light')
      // Whichever element of this layout scrolls, move it down and keep hold of it.
      const before = await html.evaluate(async el => {
        const doc = el.ownerDocument
        // Changing styles can animate the navigation above the text. Let
        // scroll anchoring settle before measuring the palette change.
        await Promise.all(doc.getAnimations().filter(a => a instanceof CSSTransition).map(a => a.finished))
        // The blank frame is in quirks mode, where the page scrolls as its body.
        const box = [doc.scrollingElement, ...doc.querySelectorAll('body *')].find(node => node.scrollHeight > node.clientHeight + 200
          && (node === doc.scrollingElement || /auto|scroll/.test(getComputedStyle(node).overflowY)))
        if (!box) return 0
        box.scrollTop = 200
        doc.defaultView.kept = box
        return box.scrollTop
      })
      assert(before > 0, profile + ' ' + style + ' has something to scroll')
      const view_file = files()
      for (const mode of ['dark', 'light', 'dark']) {
        await page.emulateMedia({ colorScheme: mode })
        await shows(style, mode)
        assert.equal(await html.evaluate(el => el.ownerDocument.defaultView.kept?.isConnected
          && el.ownerDocument.defaultView.kept.scrollTop), before, profile + ' ' + style + ' kept its place')
        await view.locator(shown).getByText('Line items stay in order.').first().waitFor()
        await capture(`follow-${profile.toLowerCase()}-${style}-${mode}`)
      }
      assert.deepEqual(files(), view_file)
      await page.emulateMedia({ colorScheme: 'light' })
      await shows(style, 'light')
    }
  }
  // The app's own choice wins over the device, also while the document is open.
  await prefer('Dark')
  await shows('terminal', 'dark')
  await prefer('Light')
  await shows('terminal', 'light')
  // Opening under an explicit appearance starts in it.
  await page.emulateMedia({ colorScheme: 'light' })
  await prefer('Dark')
  await page.reload()
  await shows('riviera', 'dark')
  await button('Quick preview').click()
  await expectFiles(0)
}

// Markdown MD Converter refuses or converts differently is marked with one line and
// still opens. Boot documents and skills read as plain text, never in the converter.
async function marked(page, url, data, capture, frame, button) {
  const chat = url + '/?tab=chats&project=' + data.project + '&conversation=' + data.marked + '&output='
  const dialog = page.getByRole('dialog')
  await page.setViewportSize({ width:1280, height:800 })
  for (const theme of ['Light', 'Dark']) {
    assert((await page.request.post(url + '/api/preferences', { data: { theme } })).ok())
    const suffix = '-' + theme.toLowerCase()
    await page.goto(chat + data.broken)
    await dialog.getByRole('alert').getByText('MD Converter needs UTF-8 text without NUL bytes.').waitFor()
    await capture('refused' + suffix)
    await button('Back to preview').click()
    await dialog.locator('.reader').waitFor()
    await button('Close').click()

    await page.goto(chat + data.fence)
    await dialog.getByRole('note').getByText('A code fence never closes, so everything after it shows as code.').waitFor()
    await frame.locator('.slide.active code.language-js').waitFor()
    await capture('marked' + suffix)
    await button('Close').click()

    await page.goto(chat + data.agents)
    await dialog.locator('pre.instruction-text').getByText('# Agent rules', { exact: false }).waitFor()
    assert.equal(await dialog.locator('iframe').count(), 0)
    assert.equal(await button('Open in MD Converter').count(), 0)
    await capture('instructions' + suffix)
    await button('Close').click()

    await page.goto(url + '/?tab=settings&settings=skills&project=' + data.project)
    await page.getByText('$review-change', { exact: true }).click()
    await page.locator('article').filter({ hasText: '$review-change' }).locator('pre.instruction-text').waitFor()
    await capture('skill' + suffix)

    // A long spec with front matter reads in MD Converter in the Docs pane.
    await page.goto(url + '/?tab=docs&project=' + data.project + '&doc=' + data.long_spec)
    const pane = page.frameLocator('.read iframe[title="MD Converter"]')
    await pane.locator('.tab-panel.active .stats, .slide.active .stats').first().waitFor()
    await capture('docs-spec' + suffix)
    if (theme === 'Dark') {
      await page.setViewportSize({ width:390, height:844 })
      await pane.locator('.tab-panel.active .stats, .slide.active .stats').first().waitFor()
      await capture('docs-spec-phone')
      await page.setViewportSize({ width:1280, height:800 })
    }
  }
  console.log('✓ Refused and differently converted Markdown is marked and still opens; boot documents and skills read plain')
}
