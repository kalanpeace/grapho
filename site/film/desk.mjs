// Film the scenes in desk.html frame by frame, with the README's strip on top.
// Usage: node desk.mjs PICTURES_FOLDER            every scene, as SCENE.mp4 in that folder
//        node desk.mjs PICTURES_FOLDER alone@3.5  one still per name, as SCENE@SECONDS.png
import { createRequire } from 'node:module'; import { spawn } from 'node:child_process'; import { writeFileSync, readFileSync } from 'node:fs'; import { join, resolve } from 'node:path'; import { pathToFileURL } from 'node:url'
const { chromium } = createRequire(import.meta.url)('playwright'), [dir, ...stills] = process.argv.slice(2), FPS = 30
const here = import.meta.dirname, link = p => pathToFileURL(join(here, p)).href, paper = readFileSync(join(dir, 'paper.txt'), 'utf8')
writeFileSync(join(dir, 'desk.html'), readFileSync(join(here, 'desk.html'), 'utf8').replaceAll('../../media', link('../media')).replace('../logo.svg', link('../logo.svg')).replace('</style>', `.page{background:${paper}}</style>`))
const browser = await chromium.launch()
// Each scene gets its own page, so they film at the same time.
async function open() {
  const page = await browser.newPage({ viewport: { width: 1280, height: 920 }, deviceScaleFactor: 1.25 })
  page.on('pageerror', e => { console.error(e); process.exitCode = 1 })
  await page.goto(pathToFileURL(resolve(dir, 'desk.html')).href)
  const times = await page.evaluate(() => { document.body.className = 'strip'; return ready() })
  return { times, shot: async (scene, t, type = { type: 'jpeg', quality: 95 }) => { await page.evaluate(([s, t]) => draw(s, t), [scene, t]); return page.screenshot(type) } }
}
const { times, shot } = await open()
writeFileSync(join(dir, 'times.json'), JSON.stringify(times))  // join.py puts the page's steps at these times.
for (const s of stills) writeFileSync(join(dir, s + '.png'), await shot(s.split('@')[0], +s.split('@')[1], { type: 'png' }))
if (!stills.length) await Promise.all(Object.entries(times).map(async ([scene, { end }]) => {
  const { shot } = await open()
  const ff = spawn('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'image2pipe', '-c:v', 'mjpeg', '-framerate', FPS, '-i', '-', '-c:v', 'libx264', '-crf', '12', '-pix_fmt', 'yuv420p', join(dir, scene + '.mp4')], { stdio: ['pipe', 'inherit', 'inherit'] })
  for (let i = 0; i < Math.round(end * FPS); i++) if (!ff.stdin.write(await shot(scene, i / FPS))) await new Promise(r => ff.stdin.once('drain', r))
  ff.stdin.end(); await new Promise(r => ff.on('close', r))
}))
await browser.close()
