// What every page suite starts with: the browser, waiting, and a page that has come to rest.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

export const { chromium, firefox } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
export const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)

export const launch = (...args) => chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu', ...args] })

/** The first true answer of `check`, which may ask the server. */
export async function until(check, what, timeout = 15000) {
  const end = Date.now() + timeout
  for (;;) {
    const late = Date.now() >= end
    const found = await check()
    if (found) return found
    if (late) assert.fail(typeof what === 'function' ? await what() : 'Timed out waiting for ' + what)
    await new Promise(next => setTimeout(next, 100))
  }
}

/** Fades and slides are over. What moves for as long as it is shown does not count. */
export const settled = page => page.evaluate(async () => {
  const moving = () => document.getAnimations().filter(a => a.playState === 'running' && Number.isFinite(a.effect?.getComputedTiming().endTime))
  do {
    await new Promise(next => requestAnimationFrame(() => requestAnimationFrame(next)))
    await Promise.allSettled(moving().map(a => a.finished))
  } while (moving().length)
})
