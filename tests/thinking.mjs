// Run via integration.py --thinking against its local fixture adapters.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const issues = []
page.on('pageerror', e => issues.push(e.message))
page.setDefaultTimeout(15000)
const post = async (path, data) => {
  const response = await page.request.post(url + '/api/' + path, { data })
  assert(response.ok(), await response.text())
  return response.json()
}
const lead = { provider: 'codex', workload: 'medium' }
const launch = (prompt, extra) => post('projects/' + project + '/runs', { kind: 'ask', prompt, selection: lead, ...extra })
const chat = turn => page.goto(url + '/?project=' + project + '&conversation=' + turn.conversation_id)
const log = page.getByRole('log', { name: 'Conversation' })
const status = log.locator('.status.prominent')
const mark = status.locator('svg.thinking')
const steer = page.getByRole('button', { name: 'Steer agent' })
const message = page.getByRole('textbox', { name: 'Message', exact: true })
async function update(text) {
  await message.fill(text)
  await steer.click()
}
async function phase(name, animated) {
  await status.getByText(name, { exact: true }).waitFor()
  if (animated) await mark.waitFor()
  assert.equal(await page.locator('.thinking').count(), animated ? 1 : 0, name)
  assert.equal(await log.locator('.spin').count(), 0)
}
async function cancel() {
  await log.getByRole('button', { name: 'Cancel' }).click()
  await log.locator('.status.cancelled').waitFor()
  assert.equal(await mark.count(), 0)
}
async function shot(name) {
  await page.evaluate(() => document.fonts.ready)
  await page.mouse.move(0, 0)
  await page.evaluate(() => Promise.allSettled(document.getAnimations()
    .filter(animation => animation instanceof CSSTransition).map(animation => animation.finished)))
  const overflow = await page.locator('main, .transcript, .scroll, .current, .pending, .composer')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className))
  assert.deepEqual(overflow, [])
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
}

try {
  const turn = await launch('Long running totals in the invoice preview drift by €0.01. Do we round each line or only the total?')
  await chat(turn)
  await phase('DEV investigating', true)
  await log.getByText('I’m checking how the calculator handles rounding.').waitFor()
  assert.doesNotMatch(await log.innerText(), /private reasoning|private tool|other thread/)
  assert.equal(await mark.getAttribute('aria-hidden'), 'true')
  await page.waitForFunction(() => document.querySelector('.thinking:not(.paused)'))
  await page.evaluate(() => document.fonts.ready)
  // Seek the real CSS animations. The light climbs from the lit band to the floor band, each a
  // beat after the one below, and only the floor band nods. Nothing around the mark moves.
  const { delays, frames } = await mark.evaluate(svg => {
    const plates = [...svg.querySelectorAll('.plate')]
    const animations = plates.map(el => el.getAnimations()[0])
    const delays = animations.map(animation => animation.effect.getTiming().delay)
    return { delays, frames: [0, 540, 1000].map(ms => {
      // Whole turns later: the page's clock makes the delays negative, and a time before 0 shows nothing.
      animations.forEach((animation, i) => animation.currentTime = delays[i] + 100 * animation.effect.getTiming().duration + ms)
      return {
        y: plates.map(el => el.getBoundingClientRect().y),
        opacity: plates.map(el => +getComputedStyle(el).opacity),
        frame: svg.parentElement.getBoundingClientRect().toJSON(),
      }
    }) }
  })
  assert.equal(delays.length, 3)
  assert(delays[0] < delays[1] && delays[1] < delays[2], 'the light climbs band by band: ' + delays)
  for (let i = 0; i < 3; i++) assert(frames[0].opacity[i] < .5 && frames[1].opacity[i] === 1, 'band ' + i + ' lights up')
  for (const i of [0, 1]) for (const frame of frames) assert.equal(frame.y[i].toFixed(2), frames[0].y[i].toFixed(2), 'band ' + i + ' stays put')
  assert(frames[0].y[2] - frames[1].y[2] > 1, 'the floor band nods')
  assert.equal(frames[2].y[2].toFixed(2), frames[0].y[2].toFixed(2), 'the floor band settles')
  assert.deepEqual(frames[0].frame, frames[1].frame)
  assert.deepEqual(frames[0].frame, frames[2].frame)
  await update('Check negative fees too. Keep the examples in euros.')
  await log.getByLabel('Accepted by Codex', { exact: true }).waitFor()
  await message.blur()
  await shot('thinking-desktop')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  assert.equal(await mark.evaluate(svg => svg.getAnimations({ subtree: true }).length), 0)
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.evaluate(() => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
    Object.defineProperty(document, 'hidden', { configurable: true, value: true })
    document.dispatchEvent(new Event('visibilitychange'))
  })
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.plate')).animationPlayState === 'paused')
  await page.evaluate(() => {
    delete document.hidden
    delete document.visibilityState
    document.dispatchEvent(new Event('visibilitychange'))
  })
  await page.waitForFunction(() => document.querySelector('.thinking:not(.paused)'))
  const state = await (await page.request.get(url + '/api/state?project=' + project)).json()
  await post('preferences', { ...state.preferences, theme: 'Light' })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.locator('html[data-theme=Light]').waitFor()
  await shot('thinking-phone')
  await page.setViewportSize({ width: 320, height: 700 })
  await shot('thinking-narrow')
  await message.fill('What happens with zero fees?')
  await page.context().setOffline(true)
  await status.getByText(/Last known/).waitFor()
  assert.equal(await page.locator('.thinking').count(), 0)
  assert(await steer.isDisabled())
  await page.context().setOffline(false)
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
  await phase('DEV investigating', true)
  assert.equal(await message.inputValue(), 'What happens with zero fees?')
  console.log('✓ One moving mark, stable layout, live steering, reduced motion, hidden tab, offline recovery and phone')

  const queued = await launch('Check the import format', { kind: 'build' })
  await chat(queued)
  await phase('queued', false)
  await cancel()
  await chat(turn)
  await update('Use examples with cents and finish now')
  await log.locator('.status.complete').waitFor()
  assert.equal(await mark.count(), 0)
  const sprint = { kind: 'sprint', planner: lead, reviewer: lead, live_drive: true }
  await chat(await launch('Inspect the calculator. PLN_WAIT', sprint))
  await phase('PLN planning', true)
  assert(await steer.isDisabled())
  await cancel()

  const active = await launch('Cover the estimate total. REV_HOLD_DEV REV_REPAIR_STEER REV_DELAY PLN_WAIT_DOCS', sprint)
  await chat(active)
  await phase('DEV working', true)
  await update('Keep the signature and finish now')
  // Reviewed work names its review round (src/delivery.ts).
  await phase('Checking · round 1', false)
  await phase('Live drive', false)
  await phase('REV reviewing · round 1', true)
  assert(await steer.isDisabled())
  await phase('DEV repair 1', true)
  await message.fill('Test with a negative line')
  assert(await steer.isEnabled())
  await message.clear()
  await page.getByRole('button', { name: 'Review', exact: true }).click()
  // A unit sent back is drawn as sent back, in the review and on its card: one mark, and it holds still.
  await page.locator('.review .status[data-status=returned]').filter({ hasText: 'DEV repair 1' }).waitFor()
  await page.goto(url + '/?tab=sprints&project=' + project)
  await page.locator('.board .card .status[data-status=returned]').and(page.getByLabel('DEV repair 1')).waitFor()
  assert.equal(await page.locator('.board article').filter({ has: page.locator('[data-status=returned]') }).locator('.status').count(), 1)
  assert.equal(await page.locator('.thinking, .board .card .sf-working.is-live').count(), 0)
  await chat(active)
  await update('Cover negative values and finish now')
  await phase('PLN concluding', true)
  assert(await steer.isDisabled())
  await cancel()
  await chat(await launch('Check totals, then queue background long command', { kind: 'build' }))
  await phase('Checking candidate', false)
  await log.locator('.status.verified').waitFor()
  await page.goto(url + '/?tab=sprints&project=' + project)
  await page.locator('.board .status').and(page.getByLabel('Waiting for jobs')).waitFor()
  assert.equal(await page.locator('.thinking, .board .card .sf-working.is-live').count(), 0)
  const { jobs } = await (await page.request.get(url + '/api/projects/' + project + '/jobs')).json()
  await post('jobs/' + jobs[0].id + '/kill', {})
  assert.deepEqual(issues, [])
  console.log('✓ Queue, cancel, complete, PLN, DEV, check, Live drive, REV, repair, compact badges, closeout and job wait')
} catch (error) {
  console.error(await page.locator('body').innerText())
  throw error
} finally {
  await browser.close()
}
