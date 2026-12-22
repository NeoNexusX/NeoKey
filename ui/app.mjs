import { batteryChart, clock, stamp } from './chart.mjs'
import { chargeSessions, durationLabel, effects, estimate, hasColor, hasSpeed, runtimeTrend, sleepLabel, status, tone } from './model.mjs'
import { installWindowChrome } from './window.mjs'

const $ = id => document.getElementById(id)
const find = selector => document.querySelector(selector)
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const invoke = (command, args) => window.__TAURI__.core.invoke(command, args)
const day = 86400000

const palette = ['rainbow', '#f4f7fa', '#ff615b', '#f8a546', '#65cd78', '#16cac2', '#528bff', '#ad79fb', '#f47dbe']
const names = ['彩虹', '白色', '珊瑚红', '琥珀橙', '草绿色', '青绿色', '海蓝色', '薰衣草', '粉红色']

const toggle = [[0, '关'], [1, '开']]
const keyboardOptions = {
  rate: [1000, 500, 250, 125].map(hz => [hz, `${hz} Hz`]),
  sleep: [60, 180, 300, 600, 900, 1800, 3600, 65535].map(seconds => [seconds, sleepLabel(seconds)]),
  nkro: [[1, '全键'], [0, '六键']],
  low_latency: toggle,
  win_lock: toggle,
  swapped: toggle,
  logo_brightness: [0, 1, 2, 3, 4].map(level => [level, `${level}/4`])
}

// `draft` holds lighting edits that are not written yet.
const state = {
  device: null, draft: null, points: [], busy: false, updated: 0,
  error: '', notice: '', range: 1
}
let toastTimer, historyWarning = ''

const dirty = () => !!state.device && !!state.draft && !same(state.device.light, state.draft)
const editable = () => !!state.device?.writable
// Block overlapping writes while the last change is being verified.
const writable = () => editable() && !state.busy

const hex = rgb => '#' + rgb.map(n => n.toString(16).padStart(2, '0')).join('')
const colorOf = light => light.rainbow ? 'rainbow' : hex(light.rgb)

function renderStatus() {
  const d = state.device
  $('connection').dataset.state = d ? 'connected' : state.error ? 'offline' : 'connecting'
  const connection = d?.wireless ? '2.4G' : 'USB'
  $('connection').textContent = d
    ? connection + (d.writable ? '' : ' · 只读')
    : state.error || '连接中…'
  $('refresh').title = d ? `刷新 · 更新于 ${clock(state.updated)}` : '刷新'
  $('refresh').disabled = state.busy
  $('notice').textContent = d ? state.error || state.notice : ''
  $('notice').hidden = !$('notice').textContent
}

function renderLighting() {
  const light = state.draft, on = light && light.effect !== 20
  const select = $('effect')
  select.disabled = !editable()
  if (light) {
    // A firmware may offer an effect this app does not know. Show it rather than fail.
    if (!effects[light.effect] && !select.querySelector(`[value="${light.effect}"]`)) {
      const unknown = new Option(`未知灯效 ${light.effect}`, light.effect)
      unknown.disabled = true
      select.add(unknown)
    }
  }
  select.value = light?.effect ?? ''
  for (const id of ['brightness', 'speed']) {
    const input = $(id), level = light ? light[id] : 0
    // The keyboard ignores speed for some effects, and everything once the backlight is off.
    const usable = on && (id === 'brightness' || hasSpeed(light.effect))
    input.disabled = !editable() || !usable
    input.value = level
    input.parentElement.style.setProperty('--pct', level / 4)
    $(`${id}Value`).value = usable ? level : ''
  }
  const colored = on && hasColor(light.effect), value = light ? colorOf(light) : ''
  const custom = find('.swatch.custom'), own = colored && !palette.includes(value)
  for (const swatch of document.querySelectorAll('button.swatch')) {
    swatch.disabled = !editable() || !colored
    swatch.setAttribute('aria-pressed', colored && swatch.dataset.color === value)
  }
  // The last well is the color picker. It shows the picked color only while that color is in use.
  custom.classList.toggle('selected', own)
  custom.style.setProperty('--color', own ? value : '')
  $('picker').disabled = !editable() || !colored
  $('picker').value = hex(light?.rgb ?? [255, 255, 255])

  const changed = dirty()
  $('undo').disabled = !changed
  $('apply').disabled = !writable() || !changed || !effects[light.effect]
}

function renderKeyboard(pending) {
  const d = state.device
  for (const mac of [false, true]) {
    const button = $(mac ? 'mac' : 'win')
    button.setAttribute('aria-pressed', d?.mac === mac)
    button.disabled = !writable()
  }
  $('firmware').textContent = d?.firmware ?? '—'
  for (const [field, options] of Object.entries(keyboardOptions)) {
    const select = $(field)
    const current = pending?.field === field ? pending.value : d?.[field]
    const known = current != null && options.some(([value]) => value === Number(current))
    // A non-preset sleep interval can be read and replaced without rounding it.
    const placeholder = select.options[0]
    placeholder.hidden = known
    if (!known) {
      placeholder.text = current == null ? '—' : field === 'sleep' ? sleepLabel(current) : String(current)
    }
    const selected = known ? String(Number(current)) : ''
    if (select.value !== selected) select.value = selected
    select.disabled = !writable() || current == null || (!known && field !== 'sleep')
  }
}

function renderSessions() {
  $('sessions').innerHTML = chargeSessions(state.points).map(({ start, end, reported }) => {
    const ongoing = state.device && end === state.points.at(-1)
    const duration = durationLabel(Math.round((end.t - start.t) / 60000))
    const until = ongoing ? '至今' : stamp(end.t, start.t)
    const inferred = reported ? '' : '<span class="inferred" title="根据电量上升推测充电">推测</span>'
    return `<div class="session" title="${stamp(start.t)} – ${until} · ${duration}">
      <span>${stamp(start.t)}</span>
      <span>${inferred}${ongoing ? '充电中' : duration}</span>
      <span class="gain">${start.level}% → ${end.level}%</span>
    </div>`
  }).join('') || '<p class="empty">暂无记录</p>'
}

function renderBattery() {
  const d = state.device
  const left = d && estimate(state.points)?.remaining
  $('meter').dataset.tone = tone(d)
  $('meterFill').style.width = `${d?.level ?? 0}%`
  $('level').textContent = d ? `${d.level}%` : ''
  $('level').title = status(d, state.points)
  $('powerState').textContent = left ? `约剩 ${left.toFixed(1)} 小时` : d?.code === 2 ? '充电中' : ''

  const { segments, full, change } = runtimeTrend(state.points)
  $('runtimeFull').textContent = full === null ? '—' : `约 ${full.toFixed(1)} 小时`
  $('runtimeSegments').textContent = `${segments} 段`
  $('runtimeChange').textContent = change === null ? '—' : `${change > 0 ? '+' : ''}${change.toFixed(1)}%`
  renderSessions()
  batteryChart($('chart'), state.points, state.range)
}

function render(pending) {
  renderStatus()
  renderLighting()
  renderKeyboard(pending)
  renderBattery()
}

function toast(message) {
  clearTimeout(toastTimer)
  $('toast').textContent = message
  $('toast').hidden = false
  toastTimer = setTimeout(() => $('toast').hidden = true, 3200)
}

function accept({ device, point, saved }, keep) {
  const previous = state.device
  state.device = device
  state.error = ''
  state.updated = point.t
  state.notice = historyWarning || (saved ? '' : '记录文件写入失败，本次数据仅在窗口内显示。')
  // Keep the edits in progress unless the keyboard changed underneath them.
  if (!keep || previous.product !== device.product || !same(previous.light, device.light))
    state.draft = structuredClone(device.light)
  const cutoff = point.t - 90 * day
  state.points = state.points.filter(p => p.t >= cutoff && p.t < point.t)
  state.points.push(point)
}

async function fail(error, change) {
  let message = String(error)
  if (!change) {
    state.device = state.draft = null
    state.error = message
    return
  }
  // A failed write may still have reached the keyboard: read back what it holds now.
  try {
    const reading = await invoke('inspect', { request: null })
    accept(reading, change.kind !== 'light' && dirty())
    message += ' 已重新读取当前设置。'
  } catch {
    state.device = state.draft = null
    message += ' 请重新连接后检查键盘。'
  }
  state.error = message
}

async function sync(change = null, manual = false) {
  if (state.busy) return
  state.busy = true
  render(change)
  try {
    const request = change ? { product: state.device.product, firmware: state.device.firmware, change } : null
    const reading = await invoke('inspect', { request })
    accept(reading, change?.kind !== 'light' && dirty())
    if (change?.kind === 'mode') toast(`已切换到 ${reading.device.mac ? 'macOS' : 'Windows'}`)
    else if (change?.kind === 'light') toast('灯效已应用')
    else if (change?.kind === 'setting') toast('键盘设置已更新')
    else if (manual) toast('已重新读取键盘')
  } catch (error) {
    await fail(error, change)
  } finally {
    state.busy = false
    render()
  }
}

function buildControls() {
  const select = $('effect')
  effects.forEach((name, code) => { if (name) select.add(new Option(name, code)) })
  find('.swatch.custom').insertAdjacentHTML('beforebegin', palette.map((color, i) =>
    `<button type="button" class="swatch" data-color="${color}" aria-label="${names[i]}" title="${names[i]}" aria-pressed="false"` +
    `${color === 'rainbow' ? '' : ` style="--color:${color}"`}></button>`).join(''))

  const pick = value => {
    if (!state.draft) return
    state.draft.rainbow = value === 'rainbow'
    if (!state.draft.rainbow) state.draft.rgb = value.slice(1).match(/../g).map(n => parseInt(n, 16))
    renderLighting()
  }
  for (const button of document.querySelectorAll('button.swatch')) button.onclick = () => pick(button.dataset.color)
  $('picker').onchange = e => pick(e.target.value)
  for (const id of ['effect', 'brightness', 'speed']) $(id).oninput = e => {
    if (!state.draft) return
    state.draft[id] = +e.target.value
    renderLighting()
  }

  $('undo').onclick = () => { state.draft = structuredClone(state.device.light); renderLighting() }
  $('apply').onclick = () => {
    if (writable() && dirty()) sync({ kind: 'light', light: state.draft, before: state.device.light })
  }
  for (const mac of [false, true]) $(mac ? 'mac' : 'win').onclick = () => {
    if (writable() && state.device.mac !== mac) sync({ kind: 'mode', mac, before: state.device.mac })
  }
  for (const [field, options] of Object.entries(keyboardOptions)) {
    const control = $(field)
    const placeholder = new Option('—', '')
    placeholder.disabled = true
    control.add(placeholder)
    for (const [value, label] of options) control.add(new Option(label, value))
    control.title = '选择后立即写入键盘'
    control.onchange = () => {
      if (!writable() || control.disabled || control.value === '') return
      const before = Number(state.device[field])
      const value = Number(control.value)
      if (value !== before) sync({ kind: 'setting', field, before, value })
    }
  }
  $('period').onclick = e => {
    if (!e.target.dataset.days) return
    state.range = +e.target.dataset.days
    for (const button of $('period').children) button.setAttribute('aria-pressed', button === e.target)
    batteryChart($('chart'), state.points, state.range)
  }
  $('refresh').onclick = () => sync(null, true)
}

async function start() {
  buildControls()
  installWindowChrome(invoke)
  try {
    state.points = await invoke('history')
  } catch {
    historyWarning = '读取历史记录失败。'
  }
  await window.__TAURI__.event.listen('keyboard-sample', ({ payload }) => {
    // A queued manual request always returns a more recent snapshot.
    if (state.busy) return
    if (payload.Ok) accept(payload.Ok, dirty())
    else fail(payload.Err)
    render()
  })
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && Date.now() - state.updated > 15_000) sync()
  })
  await sync()
}

start()
