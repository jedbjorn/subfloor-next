import { controls } from './controls.mjs'
import http from 'node:http'
import { dirname, join } from 'node:path'
import { strict as assert } from 'node:assert'
import { helpShot, openHelp, settingsHelp, githubMarkdown } from './help.mjs'
import { proxyPort } from './serve.mjs'

const invited = 'collaborator@example.test'
const host = 'subfloor.example.ts.net'

// Route only this disposable Chromium context over the host's private socket.
// The fixture simulates Serve adding identity after removing any client headers.
export async function collaborator(browser, path, login = invited) {
  const guest = await browser.newPage({ viewport: {width:390,height:844}, serviceWorkers:'block' })
  guest.setDefaultTimeout(7500)
  await guest.routeWebSocket(/\/api\/events(?:\?|$)/, () => {})
  await guest.route('**/*', async route => {
    const original = route.request()
    const url = new URL(original.url())
    if (url.hostname !== host) return route.abort()
    const headers = { ...original.headers(), host, 'tailscale-user-login': login, 'x-forwarded-for': '100.64.0.50' }
    delete headers['content-length']
    delete headers['accept-encoding']
    const response = await new Promise((resolve,reject) => {
      const req = http.request({
        path:url.pathname + url.search, method:original.method(), headers,
        host:'127.0.0.1', port:proxyPort(join(dirname(path),'state','proxy-port')),
      },res => {
        const chunks = []
        res.on('data', chunk => chunks.push(chunk))
        res.on('end', () => {
          const headers = {...res.headers}
          delete headers['transfer-encoding']
          delete headers.connection
          resolve({ status:res.statusCode, headers, body:Buffer.concat(chunks) })
        })
      })
      req.on('error', reject)
      req.end(original.postDataBuffer())
    })
    await route.fulfill(response)
  })
  return guest
}

// Make the request as the collaborator even if revalidation already removed the form.
export async function collaboratorStatus(page, path, body) {
  return page.evaluate(async ({ path, body }) => {
    const response = await fetch('/api/' + path, body === undefined ? undefined : {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
    })
    return response.status
  }, { path, body })
}

export async function sharing(page, browser, path, shot) {
  const button = name => page.getByRole('button',{name,exact:true})
  const previous = page.viewportSize()
  await page.setViewportSize({width:1366,height:850})
  await page.getByRole('button',{name:/^Switch project, current project /}).click()
  const [picker] = await Promise.all([
    page.context().waitForEvent('page'), page.getByRole('link',{name:'Switch server'}).click(),
  ])
  picker.setDefaultTimeout(5000)
  await picker.getByText('Current server').waitFor()
  await picker.setViewportSize({width:430,height:680})
  await picker.getByRole('button',{name:/Add server/}).click()
  await picker.getByLabel('Name',{exact:true}).fill('Test org')
  const address = picker.getByLabel('Server address')
  for (const bad of ['http://example.test','https://user:test@org.example.test','https://org.example.test/path','https://org.example.test/?token=bad']) {
    await address.fill(bad)
    await picker.getByText('Save server').click()
    await picker.getByRole('alert').waitFor()
    assert.equal(await picker.locator('li').count(),1)
  }
  await address.fill('https://org.example.test')
  const servers = await openHelp(picker, picker.getByRole('link',{name:'Server docs'}),
    'tailscale.html#switch-between-shared-servers')
  await servers.close()
  assert.equal(await address.inputValue(),'https://org.example.test')
  await picker.getByText('Save server').click()
  await picker.reload()
  const link = picker.getByRole('link',{name:'Open Test org'})
  assert.equal(await link.getAttribute('href'), 'https://org.example.test/')
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer')
  if (process.env.SF_SCREENSHOTS) await picker.screenshot({path:process.env.SF_SCREENSHOTS+'/servers.png'})
  await picker.getByRole('button',{name:'Forget Test org'}).click()
  assert.equal(await picker.locator('li').count(),1)
  await picker.close()

  await button('Settings').click()
  await settingsHelp(page)
  await button('Connections').click()
  await page.getByText('Configured by host').waitFor()
  await controls(page)
  await shot('connections')
  const guide = await openHelp(page, page.getByRole('link',{name:'How remote access works'}),
    'tailscale.html#pair-the-host-and-use-official-sign-in')
  await guide.getByRole('heading', { name: 'Connect devices to Subfloor Next' }).waitFor()
  assert.equal(new URL(page.url()).searchParams.get('guide'), null)
  assert.equal(await guide.getByRole('link',{name:/^Machines/}).getAttribute('href'),'https://login.tailscale.com/admin/machines')
  await guide.setViewportSize({width:390,height:844})
  if (!githubMarkdown) {
    await guide.locator('summary').click()
    await guide.getByRole('link',{name:/Set up access in Tailscale/}).click()
  }
  await helpShot(guide, 'phone-guide')
  await guide.close()
  await page.setViewportSize({width:390,height:844})
  await button('Members').click()
  await controls(page)
  await button('Invite member').click()
  await page.getByLabel('Tailscale login').fill(invited)
  await controls(page)
  await button('Create invitation').click()
  await page.locator('.person').getByLabel('Invited',{exact:true}).waitFor()
  await shot('phone-members')
  assert(await page.locator('.page-body').evaluate(el => el.scrollWidth <= el.clientWidth))

  const guest = await collaborator(browser,path)
  try {
    await guest.goto('https://'+host)
    await guest.getByText('Project invitations').waitFor()
    assert.equal(await guest.getByRole('navigation').count(),0)
    await guest.getByRole('button',{name:'Join project'}).click()
    await guest.getByRole('navigation').waitFor()
    assert.equal(await guest.locator('.threads .item').count(),0)
    await guest.locator('#workspace-home').click()
    const navigation = guest.getByRole('dialog', { name: 'Navigation' })
    await navigation.getByRole('button', { name: 'Global settings', exact: true }).waitFor()
    await navigation.getByRole('link', { name: 'Switch server' }).waitFor()
    for (const name of ['Add project', 'Server machines', 'DevOps']) {
      assert.equal(await navigation.getByRole('button', { name, exact: true }).count(), 0)
    }
    await guest.keyboard.press('Escape')
    await navigation.waitFor({ state: 'hidden' })
    await guest.getByRole('button',{name:'More pages'}).click()
    assert.equal(await guest.getByRole('button',{name:'Admin',exact:true}).count(),0)
    await guest.getByRole('button',{name:'Settings',exact:true}).click()
    await guest.getByRole('button',{name:'Connections'}).click()
    await guest.getByText('Tailscale · '+invited).waitFor()
    assert.equal(await guest.getByRole('button',{name:/Sign in to/}).count(),0)
  } finally { await guest.close() }
  await page.setViewportSize({width:1366,height:850})
  await button('Refresh members').click()
  await page.getByText(/Shared project/).waitFor()
  await page.locator('.person').getByLabel('Invited',{exact:true}).waitFor({state:'hidden'})
  await shot('members')
  await button('Manage '+invited).click()
  await page.locator('dialog select').selectOption('admin')
  await controls(page)
  await button('Save role').click()
  await page.getByText('Project admin',{exact:true}).waitFor()
  await button('Manage '+invited).click()
  await button('Remove member').click()
  await button('Remove member').click()
  await page.getByText(/Personal project/).waitFor()
  const removed = await collaborator(browser, path)
  try {
    const response = await removed.goto('https://' + host)
    assert.equal(response.status(), 403)
    await removed.getByRole('heading', { name:'Project access needed' }).waitFor()
    assert.equal(await removed.getByRole('navigation').count(), 0)
  } finally { await removed.close() }
  await page.setViewportSize(previous)
  console.log('✓ Server picker, hosted guide and connections, two-person opt-in, private chat, mobile membership and removal')
}
