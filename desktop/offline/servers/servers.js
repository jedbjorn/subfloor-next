// Bundled in the desktop's local-only picker and the browser build. Never
// exchange bookmark lists, credentials or route parameters between origins.
const desktop = typeof window.__SUBFLOOR_ORIGIN__ === 'string'
const mac = desktop && navigator.userAgent.includes('Macintosh')
// The Mac app names none until one is chosen.
const current = desktop && !window.__SUBFLOOR_ORIGIN__ ? ''
  : new URL(desktop ? window.__SUBFLOOR_ORIGIN__ : location.origin).origin
const storage = 'subfloor.servers.v1'
const list = document.querySelector('ul')
const form = document.querySelector('form')
const add = document.querySelector('#add')
const error = document.querySelector('#error')
if (desktop && window.__TAILSCALE_LOGIN__) {
  const signin = document.querySelector('#sign-in')
  signin.hidden = false
  signin.onclick = () => {
    document.querySelector('#sign-in-note').textContent = mac
      ? 'Sign in with your invited login in the Tailscale app.'
      : 'Finish signing in to Tailscale in the local terminal.'
  }
}
const note = document.querySelector('#note')
if (desktop) note.textContent = 'Saved on this device.'
else {
  const docs = element('a', 'Server docs')
  docs.href = '__SUBFLOOR_DOCS_URL__'
  docs.target = '_blank'
  docs.rel = 'noopener noreferrer'
  note.append(' ', docs)
}

function address(value) {
  try {
    const url = new URL(value)
    const local = ['localhost','[::1]'].includes(url.hostname) || /^127\./.test(url.hostname) && /^\d+(\.\d+){3}$/.test(url.hostname)
    if (!url.hostname || ['tauri.localhost','ipc.localhost'].includes(url.hostname) ||
        (url.protocol !== 'https:' && !(url.protocol === 'http:' && local)) ||
        url.username || url.password || url.pathname !== '/' || url.href !== url.origin + '/') return
    return url.origin
  } catch { return }
}
function warn(msg) { error.hidden = !msg; error.textContent = msg }
const saved = new Map()
try {
  for (const [origin, name] of JSON.parse(localStorage.getItem(storage) || '[]')) {
    if (origin === address(origin) && typeof name === 'string') saved.set(origin, name.slice(0, 64))
  }
} catch { warn('Could not read saved servers on this device.') }
if (current && !saved.has(current)) saved.set(current, new URL(current).host)

function element(tag, text) {
  const item = document.createElement(tag)
  item.textContent = text
  return item
}
function render() {
  list.replaceChildren()
  try { localStorage.setItem(storage, JSON.stringify([...saved])) }
  catch { warn('Storage unavailable. Server changes will last for this visit only.') }
  for (const [origin, name] of saved) {
    const row = element('li', '')
    const title = element('div', '')
    title.append(element('strong', name), element('small', origin))
    row.append(title)
    if (origin === current) {
      row.append(element('span', 'Current server'))
    } else {
      const remove = element('button', 'Forget')
      remove.setAttribute('aria-label', 'Forget ' + name)
      remove.onclick = () => { saved.delete(origin); render() }
      const open = element('a', desktop ? 'Switch' : 'Open')
      open.setAttribute('aria-label', (desktop ? 'Switch to ' : 'Open ') + name)
      open.href = desktop ? '../connect?server=' + encodeURIComponent(origin) : origin + '/'
      if (!desktop) { open.target = '_blank'; open.rel = 'noopener noreferrer' }
      row.append(remove, open)
    }
    list.append(row)
  }
}
add.onclick = () => { form.hidden = false; form.elements.name.focus() }
document.querySelector('#cancel').onclick = () => { form.reset(); form.hidden = true; warn(''); add.focus() }
form.onsubmit = e => {
  e.preventDefault()
  const origin = address(form.elements.url.value.trim())
  const name = form.elements.name.value.trim()
  if (!name || !origin) return warn('Enter a server name and a valid server address.')
  saved.set(origin, name)
  form.reset()
  form.hidden = true
  warn('')
  render()
  add.focus()
}
render()
if (mac && !saved.size) {
  document.querySelector('#description').textContent = 'Add your Subfloor server by its https Tailscale address.'
  add.onclick()
}
