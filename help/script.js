const root = document.documentElement
const contents = document.querySelector('details')
const nav = document.querySelector('nav')
const search = nav.querySelector('input')
const topics = nav.querySelector('.topics')
const list = nav.querySelector('.sections')
const sections = nav.querySelectorAll('section')
const theme = document.querySelector('#theme')
const compact = matchMedia('(max-width: 800px)')

function filter() {
  const query = search.value.toLowerCase().trim()
  const words = query.split(/\s+/)
  topics.hidden = !!query
  for (const section of sections) {
    for (const link of section.querySelectorAll('a')) {
      const title = link.textContent.toLowerCase()
      const topic = link.className === 'h1' ? section.querySelector('h2').textContent.toLowerCase() : ''
      link.hidden = query ? !words.every(word => title.includes(word) || topic.includes(word)) : link.className === 'h1'
    }
    section.hidden = query ? !section.querySelector('a:not([hidden])') : !section.hasAttribute('data-current')
  }
  nav.querySelector('[role=status]').hidden = !!nav.querySelector('section:not([hidden])')
  nav.scrollTop = 0
  list.scrollTop = 0
}

function highlight() {
  for (const link of nav.querySelectorAll('[data-current] a')) {
    if (link.hash === location.hash) {
      link.setAttribute('aria-current', 'location')
      if (contents.open && list.scrollHeight > list.clientHeight) {
        list.scrollTop = link.offsetTop - list.clientHeight / 2
      }
    } else link.removeAttribute('aria-current')
  }
}

function refreshGeometry() {
  const currentTopic = topics.querySelector('[aria-current="page"]')
  if (currentTopic && topics.scrollHeight > topics.clientHeight) {
    const link = currentTopic.getBoundingClientRect()
    const viewport = topics.getBoundingClientRect()
    if (link.top < viewport.top || link.bottom > viewport.bottom) {
      topics.scrollTop += link.top - viewport.top
    }
  }
  for (const element of document.querySelectorAll('pre, .table')) {
    element.tabIndex = element.scrollWidth > element.clientWidth ? 0 : -1
  }
  highlight()
}

function layout() {
  contents.open = !compact.matches
  refreshGeometry()
}

search.hidden = false
const shortcut = nav.querySelector('kbd')
if (shortcut) shortcut.hidden = false
search.addEventListener('input', filter)
search.addEventListener('keydown', event => {
  if (event.key === 'Enter' && search.value.trim()) {
    nav.querySelector('section:not([hidden]) a:not([hidden])')?.click()
  }
})
nav.addEventListener('click', event => {
  if (!event.target.closest('a')) return
  search.value = ''
  filter()
  if (compact.matches) contents.open = false
})
document.addEventListener('keydown', event => {
  if (event.ctrlKey || event.metaKey || event.altKey) return
  if (event.key === '/' && event.target !== search) {
    event.preventDefault()
    contents.open = true
    search.focus()
    search.select()
  } else if (event.key === 'Escape') {
    if (search.value) {
      search.value = ''
      filter()
      search.focus()
    } else if (compact.matches && contents.open) {
      contents.open = false
      contents.querySelector('summary').focus()
    }
  }
})
window.addEventListener('hashchange', highlight)
compact.addEventListener('change', layout)
layout()
document.fonts?.ready.then(refreshGeometry)

// Keep a reader's explicit theme choice across chapters in this tab.
theme.hidden = false
try { root.dataset.theme = sessionStorage.getItem('help-theme') ?? '' } catch {}
const systemTheme = matchMedia('(prefers-color-scheme: dark)')
function darkTheme() {
  return root.dataset.theme ? root.dataset.theme === 'dark' : systemTheme.matches
}
function announceTheme() {
  theme.setAttribute('aria-pressed', String(darkTheme()))
}
systemTheme.addEventListener('change', announceTheme)
announceTheme()
theme.addEventListener('click', () => {
  root.dataset.theme = darkTheme() ? 'light' : 'dark'
  try { sessionStorage.setItem('help-theme', root.dataset.theme) } catch {}
  announceTheme()
})
