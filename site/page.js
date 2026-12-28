const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
const $ = (s, from = document) => from.querySelector(s)

// The drawing at the top. You draw and type, then the agent draws. It loops while it is on screen.
{
  const show = $('.show'), typed = $('#typed'), words = 'what comes next?', LONG = 11.5
  const parts = [...show.querySelectorAll('[data-at]')].map(part => ({ part, at: +part.dataset.at, time: +part.dataset.for || 0 }))
  let start, frame
  const draw = t => {
    const fade = Math.max(0, Math.min(1, (LONG - t) / .4))
    for (const { part, at, time } of parts) {
      const done = Math.max(0, Math.min(1, (t - at) / (time || .2)))
      part.style.opacity = done ? (time ? 1 : done) * fade : 0
      if (time) part.style.strokeDashoffset = 1 - done * (2 - done)
    }
    const n = Math.max(0, Math.min(words.length, Math.floor((t - 3.3) * 11)))
    typed.textContent = n && fade === 1 ? words.slice(0, n) + (t < 5.2 && t % .8 < .5 ? '|' : '') : 'Type to your agent'
    typed.classList.toggle('idle', !n || fade < 1)
  }
  const tick = now => { start ??= now; const t = (now - start) / 1000; if (t > LONG) start = now; draw(Math.min(t, LONG)); frame = requestAnimationFrame(tick) }
  if (calm) draw(9)
  else new IntersectionObserver(([e]) => { cancelAnimationFrame(frame); start = undefined; if (e.isIntersecting) frame = requestAnimationFrame(tick) }).observe(show)
}

// Films. The steps explain each demo and jump to that moment.
for (const figure of document.querySelectorAll('[data-film]')) {
  const video = $('video', figure), list = $('ol', figure), film = DEMOS[figure.closest('section').id]
  const spoken = figure.querySelectorAll('.lines span')
  let paused = calm
  // A browser can only skip inside a film if the host sends it in parts, and ours doesn't. So fetch each short film whole.
  let whole
  const load = () => whole ??= location.protocol === 'file:' ? Promise.resolve() : fetch(video.src)
    .then(r => r.ok ? r.blob() : Promise.reject()).then(film => { video.src = URL.createObjectURL(film) }).catch(() => {})
  let seen = false
  const play = () => load().then(() => { if (seen) return video.play() }).catch(() => {})
  const skip = i => { paused = false; load().then(() => { video.currentTime = film.steps[i].at + .01; return video.play() }).catch(() => {}) }
  // A link such as #watch-3 opens the page at that step.
  const linked = () => {
    const [id, n] = location.hash.slice(1).split('-')
    if (id !== figure.closest('section').id || !film.steps[n - 1]) return
    figure.closest('section').scrollIntoView(); skip(n - 1)
  }
  addEventListener('hashchange', linked)
  const buttons = film.steps.map(({ name, note }, i) => {
    const item = document.createElement('li'), button = document.createElement('button')
    const label = document.createElement('span'); label.textContent = name
    button.type = 'button'; button.append(label)
    if (note) { const small = document.createElement('small'); small.textContent = note; button.append(small) }
    button.onclick = () => skip(i)
    item.append(button); list.append(item)
    return button
  })
  const show = () => {
    const t = video.currentTime
    film.steps.forEach((step, i) => {
      const end = film.steps[i + 1]?.at ?? video.duration
      buttons[i].style.setProperty('--done', Math.max(0, Math.min(1, (t - step.at) / (end - step.at))) || 0)
      buttons[i].toggleAttribute('aria-current', t >= step.at && t < end)
    })
    // The words in the film, typed in time with it.
    spoken.forEach((line, i) => {
      const { text, at, for: time } = LINES[figure.closest('section').id][i], n = t < at && !line.closest('.small') ? 0 : t < at ? text.length : time ? Math.ceil((t - at) / time * text.length) : text.length
      const now = text.slice(0, n)
      if (line.textContent !== now) line.textContent = now
      line.parentElement.toggleAttribute('data-on', t >= at)
    })
    if (!video.paused) requestAnimationFrame(show)
  }
  video.onplay = () => { figure.classList.add('playing'); show() }
  video.onpause = () => { if (!video.ended) figure.classList.remove('playing') }
  video.onseeked = show
  video.onended = () => setTimeout(() => { if (!paused && video.ended) { video.currentTime = 0; play() } }, 1800)
  const toggle = () => { if (video.paused) { paused = false; play() } else { paused = true; video.pause() } }
  video.onclick = toggle; $('.play', figure).onclick = toggle
  new IntersectionObserver(([e], near) => { if (e.isIntersecting) { near.disconnect(); load() } }, { rootMargin: '600px' }).observe(video)
  new IntersectionObserver(([e]) => {
    seen = e.isIntersecting
    if (seen && !paused) play(); else if (!e.isIntersecting && !video.paused) video.pause()
  }, { threshold: .55 }).observe(video)
  linked()
}

// Number each control on the picture of the app. Point at one to find it in the list, or the other way round.
document.querySelectorAll('.ui li').forEach((item, i) => {
  const dot = document.createElement('i')
  dot.textContent = i + 1; dot.style.cssText = item.style.cssText; dot.ariaHidden = 'true'
  $('.window').append(dot)
  for (const part of [item, dot]) {
    part.onpointerenter = () => { item.classList.add('on'); dot.classList.add('on') }
    part.onpointerleave = () => { item.classList.remove('on'); dot.classList.remove('on') }
  }
})

for (const [seen, got] of FACTS) {
  const row = document.createElement('div'), dt = document.createElement('dt'), dd = document.createElement('dd')
  dt.textContent = seen; dd.textContent = got; row.append(dt, dd); $('#facts').append(row)
}
$('#truth').textContent = TRUTH

// Copy the install command. If the browser refuses, select it instead.
if ($('#copy')) {
  const button = $('#copy'), code = $('code', button), label = $('span', button)
  button.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(code.textContent); label.textContent = 'Copied' }
    catch { getSelection().selectAllChildren(code); label.textContent = 'Press ⌘C' }
    setTimeout(() => { label.textContent = 'Copy' }, 1800)
  })
}
