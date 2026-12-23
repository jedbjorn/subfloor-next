// The star count beside the header's GitHub link, read from GitHub's public API once the page is
// there and kept in this browser for an hour. Without a count the link stays as it was.
(function () {
  'use strict'
  var link = document.querySelector('header a[href^="https://github.com/"]')
  if (!link || !window.fetch) return
  var hour = 3600000
  function short(n) {
    if (n < 1000) return String(n)
    return (n < 100000 ? Math.floor(n / 100) / 10 : Math.floor(n / 1000)) + 'k'
  }
  function show(n) {
    if (!(Number.isInteger(n) && n > 0)) return
    var stars = document.createElement('span')
    stars.className = 'stars'
    stars.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3.6l2.6 5.3 5.8.8-4.2 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8-4.2-4.1 5.8-.8z"/></svg>'
    stars.appendChild(document.createTextNode(short(n)))
    link.appendChild(stars)
    link.setAttribute('aria-label', 'GitHub, ' + n.toLocaleString('en') + (n === 1 ? ' star' : ' stars'))
  }
  try {
    var kept = JSON.parse(localStorage.getItem('sf-stars'))
    var age = Date.now() - kept.at
    if (age >= 0 && age < hour) return show(kept.n)
  } catch (e) {}
  function load() {
    fetch('https://api.github.com/repos' + new URL(link.href).pathname).then(function (answer) {
      return answer.ok ? answer.json() : {}
    }).then(function (repo) {
      var n = repo.stargazers_count
      if (!Number.isInteger(n)) return
      try { localStorage.setItem('sf-stars', JSON.stringify({ n: n, at: Date.now() })) } catch (e) {}
      show(n)
    }).catch(function () {})
  }
  if (document.readyState === 'complete') load()
  else addEventListener('load', load)
})()
