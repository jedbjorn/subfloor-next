// Subfloor Next home page: the live mark, the theme button, the install copy button and the sample sprint.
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

  /* ---- One sprint, played on the Review screen's parts -------------------------------------------
   * The page is written at rest: all eight steps done, both rounds shown. With motion allowed the
   * sprint plays once when it scrolls into view, and can be paused or played again. A step on the
   * left jumps to it. With reduced motion nothing plays: the button steps through instead.
   * Each state: steps done, what is being said, which parts of the review exist yet, the step lit.
   */
  var reduced = SubfloorMotion.reduced
  var id = function (name) { return document.getElementById(name) }
  var rows = [].slice.call(id('run-steps').children)
  var bars = [].slice.call(id('run-bar').children)
  var beats = [].slice.call(document.querySelectorAll('.beat'))
  var parts = { r1: id('run-r1'), c1: id('run-c1'), v1: id('run-v1'), r2: id('run-r2'), c2: id('run-c2'), v2: id('run-v2'), end: id('run-end') }
  var took = rows.map(function (row) { return row.lastElementChild.textContent })
  var nowLine = id('run-now'), play = id('play')
  var check = 'The server is running your check'
  var states = [
    { who: 'PLN', say: 'is scoping the work', on: '', beat: 0, time: '<1s elapsed', hold: 1700 },
    { who: 'DEV', say: 'is building in its own worktree', on: '', beat: 1, time: '41s elapsed', hold: 2100 },
    { who: '', say: check, on: 'r1', beat: 2, time: '2m 45s elapsed', hold: 1300 },
    { who: 'REV', say: 'is reading the change', on: 'r1 c1', beat: 2, time: '3m 03s elapsed', hold: 2100 },
    { who: 'DEV', say: 'is repairing what REV sent back', on: 'r1 c1 v1', beat: 3, time: '3m 55s elapsed', hold: 2300 },
    { who: '', say: check, on: 'r1 c1 v1 r2', beat: 3, time: '5m 07s elapsed', hold: 1500 },
    { who: 'REV', say: 'is reading the repair', on: 'r1 c1 v1 r2 c2', beat: 3, time: '5m 26s elapsed', hold: 2000 },
    { who: 'PLN', say: 'is writing it up', on: 'r1 c1 v1 r2 c2 v2', beat: -1, time: '6m 13s elapsed', hold: 1700 },
    { who: '', say: 'Sprint concluded', on: 'r1 c1 v1 r2 c2 v2 end', beat: -1, time: id('run-time').textContent },
  ]
  var last = states.length - 1
  var at = last, timer = 0, playing = false

  function show(i, hop) {
    var s = states[i], on = ' ' + s.on + ' '
    at = i
    rows.forEach(function (row, n) {
      var state = n < i ? 'done' : n === i && i < last ? 'active' : 'pending'
      row.className = bars[n].className = state
      row.lastElementChild.textContent = state === 'done' ? took[n] : state === 'active' ? '' : 'Pending'
    })
    id('run-count').textContent = Math.min(i, rows.length) + ' of ' + rows.length + ' steps'
    id('run-time').textContent = s.time
    id('run-phase').textContent = ' · ' + (i < last ? rows[i].querySelector('b').textContent : rows.length + ' of ' + rows.length + ' steps')
    nowLine.classList.toggle('live', i < last)
    nowLine.querySelector('.code').textContent = s.who
    nowLine.querySelector('.say').textContent = s.say
    Object.keys(parts).forEach(function (key) {
      var part = parts[key], off = on.indexOf(' ' + key + ' ') < 0
      // The repair arrives the way the floor slab does: a little off, then square.
      if (key === 'r2') part.classList.toggle('sf-correct', !!hop && !off && part.classList.contains('is-off'))
      part.classList.toggle('is-off', off)
    })
    beats.forEach(function (beat, n) {
      if (n === s.beat) beat.setAttribute('aria-current', 'step')
      else beat.removeAttribute('aria-current')
    })
    label()
  }
  function label() {
    play.textContent = reduced ? (at === last ? 'Step through' : 'Next step') : playing ? 'Pause' : at === last ? 'Play again' : 'Play'
  }
  function stop() { clearTimeout(timer); playing = false; label() }
  function advance() {
    if (at >= last) return stop()
    show(at + 1, true)
    if (at < last) timer = setTimeout(advance, states[at].hold)
    else stop()
  }
  function start(from) {
    clearTimeout(timer)
    playing = true
    show(from, false)
    timer = setTimeout(advance, states[from].hold)
  }
  beats.forEach(function (beat) {
    beat.addEventListener('click', function () { stop(); show(+beat.dataset.go, false) })
  })
  play.hidden = false
  play.addEventListener('click', function () {
    if (reduced) return show(at === last ? 0 : at + 1, false)
    if (playing) return stop()
    start(at === last ? 0 : at)
  })
  label()

  if (!reduced && 'IntersectionObserver' in window) {
    // Once, the first time most of the sprint is on screen and nobody has touched it yet.
    var touched = false
    id('run').addEventListener('click', function () { touched = true })
    var seenRun = new IntersectionObserver(function (entries) {
      if (!entries[entries.length - 1].isIntersecting) return
      seenRun.disconnect()
      if (!touched) start(0)
    }, { threshold: 1, rootMargin: '0px 0px -35% 0px' })
    // The progress line, a third of the way up the screen: the sprint is then in view on any size.
    seenRun.observe(id('run-bar'))
    document.addEventListener('visibilitychange', function () { if (document.hidden && playing) stop() })

    // The three layers arrive as the mark does: two settle, the lit one lands a little off and squares up.
    var landing = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (!entry.isIntersecting) return
        entry.target.classList.add('landed')
        landing.unobserve(entry.target)
      })
    }, { threshold: 0.2 })
    ;[].forEach.call(document.querySelectorAll('.layer'), function (card) {
      if (card.getBoundingClientRect().top < innerHeight) return
      card.classList.add('will-land')
      landing.observe(card)
    })
  }
  // for the screenshot tool
  window.__run = { show: show, start: start, stop: stop, states: states.length }
})()
