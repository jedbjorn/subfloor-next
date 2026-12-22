// Loaded into every page suite by integration.py (NODE_OPTIONS=--import):
// signs the browser and Node's own requests in on the disposable server's
// loopback address, the way the desktop client enters it.
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { SF_TEST_PORT: port, SF_TEST_TOKEN: file } = process.env
if (port && file) {
  const origins = ['http://127.0.0.1:' + port, 'http://localhost:' + port]
  const request = globalThis.fetch
  const owner = () => ({ authorization: 'Bearer ' + readFileSync(file, 'utf8').trim() })
  globalThis.fetch = (url, options = {}) => origins.some(o => String(url).startsWith(o + '/'))
    ? request(url, { ...options, headers: { ...owner(), ...options.headers } }) : request(url, options)

  let cookie
  async function signIn(context) {
    cookie ??= (async () => {
      const link = await (await request(origins[0] + '/api/local/link', { method: 'POST',
        headers: { ...owner(), 'content-type': 'application/json' }, body: '{"desktop":true}' })).json()
      const opened = await request(link.url, { redirect: 'manual' })
      return /^subfloor=([0-9a-f]+)/.exec(opened.headers.get('set-cookie'))[1]
    })()
    await context.addCookies([{ name: 'subfloor', value: await cookie, domain: '127.0.0.1', path: '/',
      httpOnly: true, sameSite: 'Lax' }])
    return context
  }
  const playwright = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
  for (const kind of [playwright.chromium, playwright.firefox]) {
    const launch = kind.launch.bind(kind)
    kind.launch = async options => {
      const browser = await launch(options)
      const context = browser.newContext.bind(browser)
      const page = browser.newPage.bind(browser)
      browser.newContext = async options => signIn(await context(options))
      browser.newPage = async options => {
        const opened = await page(options)
        await signIn(opened.context())
        return opened
      }
      return browser
    }
  }
}
