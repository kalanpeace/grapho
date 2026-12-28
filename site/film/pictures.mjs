// Make the guide pictures from the panels: node film/pictures.mjs
import { spawn } from 'child_process'; import fs from 'fs'; import os from 'os'; import path from 'path'
const work = process.env.FILM_WORK, site = path.join(import.meta.dirname, '..'), out = path.join(site, '../docs/images')
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'pictures-')), port = 9500 + Math.floor(Math.random() * 300), sleep = ms => new Promise(r => setTimeout(r, ms))
const brave = spawn('/Applications/Brave Browser.app/Contents/MacOS/Brave Browser', ['--headless=new', '--allow-file-access-from-files', '--user-data-dir=' + home, '--no-first-run', '--remote-debugging-port=' + port, 'about:blank'], { stdio: 'ignore' })
let tab; for (let i = 0; !tab && i < 60; i++) { try { tab = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(x => x.type === 'page') } catch {} await sleep(100) }
const ws = new WebSocket(tab.webSocketDebuggerUrl), waiting = new Map(); let id = 0; await new Promise(r => ws.onopen = r)
ws.onmessage = m => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d.result ?? d) }
const cmd = (method, params = {}) => new Promise(r => { waiting.set(++id, r); ws.send(JSON.stringify({ id, method, params })) })
const css = `*{margin:0;box-sizing:border-box}body{font:600 15px -apple-system,BlinkMacSystemFont,sans-serif;background:transparent}
.win{position:absolute;overflow:hidden;border-radius:14px;box-shadow:0 0 0 1px #8885,0 8px 22px -6px #0005;background:#fff}.win img{display:block;width:100%}
.n{position:absolute;display:grid;place-items:center;border-radius:50%;background:#2068d6;color:#fff;box-shadow:0 0 0 3px #fff;width:28px;height:28px}`
async function make(name, w, h, html) {
  fs.writeFileSync(`${home}/t.html`, `<!doctype html><meta charset=utf8><style>${css}</style>${html}`)
  await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 2, mobile: false })
  await cmd('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } })
  await cmd('Page.navigate', { url: `file://${home}/t.html` }); await sleep(450)
  fs.writeFileSync(`${out}/${name}.png`, Buffer.from((await cmd('Page.captureScreenshot', { format: 'png' })).data, 'base64'))
}
const framed = (file, w, h) => [w + 60, h + 50, `<div class=win style="left:30px;top:14px;width:${w}px"><img src="file://${work}/panels/${file}.png"></div>`]
// The numbers sit where the landing page puts them.
const spots = [...fs.readFileSync(`${site}/index.html`, 'utf8').matchAll(/--x:([\d.]+)%;--y:([\d.]+)%/g)]
const [w, h, app] = framed('window', 1000, 650)
await make('app', w, h, app + spots.map(([, x, y], i) => `<div class=n style="left:${30 + x * 10 - 14}px;top:${14 + y * 6.5 - 14}px">${i + 1}</div>`).join(''))
await make('ink', ...framed('ink', 252, 260))
await make('shortcuts', ...framed('shortcuts', 795, 630))
fs.copyFileSync(`${work}/panels/screen.png`, `${out}/screen.png`)
brave.kill(); await sleep(300); fs.rmSync(home, { recursive: true, force: true }); process.exit(0)
