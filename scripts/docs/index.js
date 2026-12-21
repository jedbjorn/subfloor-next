// Subfloor Next home page: the live mark, the theme button and the install copy button.
(function () {
  'use strict'
  var root = document.documentElement
  var system = matchMedia('(prefers-color-scheme: dark)')
  function dark() { return root.dataset.theme ? root.dataset.theme === 'dark' : system.matches }

  // The slabs arrive once per visit; after that, and with reduced motion, the mark starts at rest.
  var seen = false
  try { seen = sessionStorage.getItem('sf-arrived') === '1'; sessionStorage.setItem('sf-arrived', '1') } catch (e) {}
  var host = document.getElementById('mark')
  host.dataset.intro = seen || SubfloorMotion.reduced ? 'skipped' : 'played'
  var mark = SubfloorMotion.turntable(host, {
    idle: 'sway',
    intro: !seen,
    palette: function () { return dark() ? 'dark' : 'light' },
  })
  // for the screenshot tool
  window.__mark = mark

  var theme = document.getElementById('theme')
  function announce() {
    theme.setAttribute('aria-label', dark() ? 'Light theme' : 'Dark theme')
    theme.setAttribute('aria-pressed', String(!dark()))
    mark.repaint()
  }
  theme.hidden = false
  theme.addEventListener('click', function () {
    root.dataset.theme = dark() ? 'light' : 'dark'
    try { sessionStorage.setItem('help-theme', root.dataset.theme) } catch (e) {}
    announce()
  })
  system.addEventListener('change', announce)
  announce()

  var copy = document.getElementById('copy')
  var cmd = document.getElementById('cmd')
  copy.addEventListener('click', function () {
    function done() {
      copy.textContent = 'Copied'
      setTimeout(function () { copy.textContent = 'Copy' }, 1400)
    }
    function fallback() {
      var range = document.createRange()
      range.selectNodeContents(cmd)
      var selection = getSelection()
      selection.removeAllRanges()
      selection.addRange(range)
      try { if (document.execCommand('copy')) done() } catch (e) {}
      selection.removeAllRanges()
    }
    if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(cmd.textContent).then(done, fallback)
    else fallback()
  })
})()
