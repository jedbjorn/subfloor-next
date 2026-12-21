// Real viewer and downloaded bytes in sandboxed frames on integration.py's disposable host.
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, conversation, fonts, format, expired] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({executablePath, args:['--disable-dev-shm-usage','--disable-gpu']})
const issues = []
const page = await browser.newPage({viewport:{width:1366,height:850}})
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
page.on('dialog', async d => {issues.push('Unexpected dialog');await d.dismiss()})
const link = name => page.getByRole('link', {name, exact:true})
const button = name => page.getByRole('button', {name, exact:true})
async function capture(name) {
  if (process.env.SF_SCREENSHOTS && format === 'webm' && !expired && page.url().startsWith(url)) {
    await page.mouse.move(0,0)
    await page.screenshot({path:process.env.SF_SCREENSHOTS+'/media-'+name+'.png'})
  }
}

async function play(video) {
  const size = await video.evaluate(async el => {
    el.muted = true
    el.currentTime = 0.65
    await el.play()
    await new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(Error('Playback stalled')), 4000)
      el.ontimeupdate = () => {
        if (el.currentTime < 0.9) return
        clearTimeout(timeout)
        el.pause()
        resolve()
      }
    })
    return [el.videoWidth, el.videoHeight]
  })
  assert(size[0] > 0 && size[1] > 0)
}

async function present(frame) {
  const first = frame.locator('section').first()
  await first.waitFor()
  assert(await first.evaluate(el => {
    try { return !el.ownerDocument.defaultView.parent.document } catch { return true }
  }))
  const loaded = await first.evaluate(async el => {
    const faces = [...el.ownerDocument.fonts]
    await Promise.all(faces.map(font => font.load()))
    return faces.filter(font => font.status === 'loaded').length
  })
  assert.equal(loaded, Number(fonts))
  assert.equal(await frame.locator('#notes-toggle,.speaker-notes,a[href^="http"]').count(), 0)
  await capture('opening')
  await frame.getByRole('button', {name:'Next slide'}).click()
  const video = frame.locator('video')
  await video.waitFor()
  assert(await video.evaluate(el => el.poster.startsWith('data:image/') &&
    el.querySelector('source').src === el.querySelector('a').href))
  assert(await frame.locator('.print-poster').evaluate(img => img.naturalWidth > 0))
  await play(video)
  await capture('clip')
  await frame.getByRole('button', {name:'Previous slide'}).press('ArrowUp')
  await first.waitFor()
}

try {
  let retry = !expired
  await page.route('**/*', route => {
    const request = route.request()
    const target = new URL(request.url())
    if (target.origin !== url) {
      issues.push(target.origin)
      return route.abort()
    }
    if (retry && request.method() === 'HEAD' && target.pathname.startsWith('/api/outputs/')) {
      retry = false
      return route.fulfill({ status:503 })
    }
    return route.continue()
  })
  await page.goto(url + '/?project=' + project + '&conversation=' + conversation)
  await link('Watch demo').waitFor()
  await capture('chat')
  await link('Watch demo').click()
  if (expired) {
    await page.getByText('This output has expired.').waitFor()
  } else {
    await page.getByText('This output is unavailable or cannot be displayed.').waitFor()
    await button('Back to chat').click()
    await link('Watch demo').click()
    await play(page.locator('dialog video'))
    await capture('video')
  }
  await button('Close').click()
  const slides = link('Open slides')
  if (expired) await page.goto(new URL(await slides.getAttribute('href'), page.url()).href)
  else await slides.click()
  await page.locator('dialog iframe[sandbox="allow-scripts"]').waitFor()
  await present(page.frameLocator('dialog iframe'))
  if (!expired) {
    const saved = page.waitForEvent('download')
    await link('Download output').click()
    const download = await saved
    assert.equal(download.suggestedFilename(), 'slides.html')
    const html = readFileSync(await download.path(), 'utf8')
    await button('Close').click()
    await slides.waitFor()
    await page.goto('about:blank')
    await page.context().setOffline(true)
    await page.setContent('<iframe sandbox="allow-scripts" width="1150" height="700"></iframe>')
    await page.locator('iframe').evaluate((frame, html) => { frame.srcdoc = html }, html)
    await present(page.frameLocator('iframe'))
  }
  assert.deepEqual(issues, [])
  console.log('✓ Viewer navigation and ' + format + ' playback ' +
    (expired ? 'after video expiry via direct deck link' : 'after retry and in offline download'))
} finally {
  await browser.close()
}
