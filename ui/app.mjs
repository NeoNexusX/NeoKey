import { batteryChart, clock, stamp } from './chart.mjs'
import {
  DEFAULT_DEVICE_ID, chargeSessions, durationLabel, effects, estimate,
  filterPointsByDevice, hasColor, hasSpeed, runtimeTrend, sleepLabel, status, tone
} from './model.mjs'
import { installWindowChrome } from './window.mjs'

const $ = id => document.getElementById(id)
const find = selector => document.querySelector(selector)
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const invoke = (command, args) => window.__TAURI__.core.invoke(command, args)
const readPref = (key, fallback = null) => { try { return localStorage.getItem(key) ?? fallback } catch { return fallback } }
const writePref = (key, value) => { try { localStorage.setItem(key, value) } catch {} }
const day = 86400000

const palette = ['rainbow', '#f4f7fa', '#ff615b', '#f8a546', '#65cd78', '#16cac2', '#528bff', '#ad79fb', '#f47dbe']
const names = ['彩虹', '白色', '珊瑚红', '琥珀橙', '草绿色', '青绿色', '海蓝色', '薰衣草', '粉红色']

const glassModes = [
  { id: 'regular', short: '液态', name: '液态玻璃' },
  { id: 'clear', short: '极透', name: '极透玻璃' },
  { id: 'frosted', short: '磨砂', name: '经典磨砂' },
  { id: 'solid', short: '纯色', name: '纯色不透明' }
]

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
  devices: [{ id: DEFAULT_DEVICE_ID, name: 'ATK V75X', transport: '未连接', connected: false }],
  selectedId: readPref('neokey.device'),
  device: null, draft: null, allPoints: [], busy: false, updated: 0,
  error: '', notice: '', range: 1,
  glass: readPref('neokey.glass', 'regular')
}
let toastTimer, historyWarning = ''

const activeId = () => state.device?.id || state.selectedId || DEFAULT_DEVICE_ID
const activePoints = () => filterPointsByDevice(state.allPoints, activeId())
const caps = () => state.device?.capabilities || {}
const dirty = () => !!state.device?.light && !!state.draft && !same(state.device.light, state.draft)
const lightEditable = () => !!caps().light
const canWrite = key => !!caps()[key] && !state.busy

const hex = rgb => '#' + rgb.map(n => n.toString(16).padStart(2, '0')).join('')
const colorOf = light => light.rainbow ? 'rainbow' : hex(light.rgb)

function renderDevices() {
  const select = $('deviceSelect')
  const list = state.devices.length
    ? state.devices
    : [{ id: 'atk-v75x', name: 'ATK V75X', transport: '未连接', connected: false }]
  const signature = list.map(d => `${d.id}:${d.name}:${d.transport}:${d.connected}`).join('|')
  if (select.dataset.sig !== signature) {
    select.dataset.sig = signature
    select.replaceChildren(...list.map(d => {
      const label = d.connected || list.length === 1 ? d.name : `${d.name}（未连接）`
      return new Option(label, d.id)
    }))
  }
  const current = activeId()
  if (list.some(d => d.id === current)) select.value = current
  else if (list[0]) select.value = list[0].id
  select.disabled = state.busy && list.length <= 1
}

function renderGlass() {
  const mode = glassModes.find(m => m.id === state.glass) || glassModes[0]
  state.glass = mode.id
  document.documentElement.dataset.glass = mode.id
  $('glassLabel').textContent = mode.short
  $('glassBtn').title = `玻璃效果：${mode.name}（点击切换）`
}

function renderStatus() {
  renderDevices()
  const d = state.device
  const badge = $('connection')
  badge.dataset.state = d ? 'connected' : state.error ? 'offline' : 'connecting'
  const link = d ? (d.transport || (d.wireless ? '2.4G' : 'USB')) : ''
  badge.textContent = d
    ? link + (d.writable ? '' : ' · 只读')
    : state.error || '连接中…'
  badge.title = d
    ? [d.product, d.detail, d.writable ? '' : '只读模式'].filter(Boolean).join(' · ')
    : (state.error || '正在连接键盘')
  $('refresh').title = d ? `刷新 · 更新于 ${clock(state.updated)}` : '刷新'
  $('refresh').disabled = state.busy
  $('notice').textContent = d ? state.error || state.notice : ''
  $('notice').hidden = !$('notice').textContent
}

function renderLighting() {
  const d = state.device
  const light = state.draft, on = light && light.effect !== 20
  const select = $('effect')
  const editable = lightEditable()
  select.disabled = !editable

  const placeholder = select.options[0]
  if (!light && d) {
    placeholder.text = d.id === 'filco-minila-r' ? '无背光' : d.transport === '蓝牙' ? '蓝牙暂不支持' : '—'
  } else {
    placeholder.text = '—'
  }
  if (light) {
    if (!effects[light.effect] && !select.querySelector(`[value="${light.effect}"]`)) {
      const unknown = new Option(`未知灯效 ${light.effect}`, light.effect)
      unknown.disabled = true
      select.add(unknown)
    }
  }
  select.value = light?.effect ?? ''
  for (const id of ['brightness', 'speed']) {
    const input = $(id), level = light ? light[id] : 0
    const usable = on && (id === 'brightness' || hasSpeed(light.effect))
    input.disabled = !editable || !usable
    input.value = level
    input.parentElement.style.setProperty('--pct', level / 4)
    $(`${id}Value`).value = usable ? level : ''
  }
  const colored = on && hasColor(light.effect), value = light ? colorOf(light) : ''
  const custom = find('.swatch.custom'), own = colored && !palette.includes(value)
  for (const swatch of document.querySelectorAll('button.swatch')) {
    swatch.disabled = !editable || !colored
    swatch.setAttribute('aria-pressed', colored && swatch.dataset.color === value)
  }
  custom.classList.toggle('selected', own)
  custom.style.setProperty('--color', own ? value : '')
  $('picker').disabled = !editable || !colored
  $('picker').value = hex(light?.rgb ?? [255, 255, 255])

  const changed = dirty()
  $('undo').disabled = !changed
  $('apply').disabled = !canWrite('light') || !changed || !effects[light.effect]
}

function renderKeyboard(pending) {
  const d = state.device
  const btRemap = d?.transport === '蓝牙' && caps().mode
  for (const mac of [false, true]) {
    const button = $(mac ? 'mac' : 'win')
    button.setAttribute('aria-pressed', d?.mac === mac)
    button.disabled = !canWrite('mode')
    button.title = btRemap
      ? `切换到 ${mac ? 'macOS（互换 Option/Command）' : 'Windows（标准键位）'}，仅作用于当前蓝牙键盘`
      : `切换到 ${mac ? 'macOS' : 'Windows'} 模式，立即生效`
  }
  $('firmware').textContent = d?.firmware ?? '—'
  $('firmware').title = d?.detail || d?.firmware || ''
  for (const [field, options] of Object.entries(keyboardOptions)) {
    const select = $(field)
    const current = pending?.field === field ? pending.value : d?.[field]
    const known = current != null && options.some(([value]) => value === Number(current))
    const placeholder = select.options[0]
    placeholder.hidden = known
    if (!known) {
      placeholder.text = current == null ? '—' : field === 'sleep' ? sleepLabel(current) : String(current)
    }
    const selected = known ? String(Number(current)) : ''
    if (select.value !== selected) select.value = selected
    const fieldWritable = canWrite(field)
    select.disabled = !fieldWritable || current == null || (!known && field !== 'sleep')
    select.title = fieldWritable
      ? (d?.transport === '蓝牙' ? '通过 macOS 系统键位映射实时生效（仅作用于当前键盘）' : '选择后立即写入键盘')
      : (current != null ? '当前连接方式下为只读状态' : '当前设备或连接方式不支持此项')
  }
}

function renderSessions(points) {
  $('sessions').innerHTML = chargeSessions(points).map(({ start, end, reported }) => {
    const ongoing = state.device && end === points.at(-1)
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
  const points = activePoints()
  const hasLevel = d?.level != null
  const left = hasLevel && estimate(points)?.remaining
  $('meter').dataset.tone = tone(d)
  $('meterFill').style.width = `${hasLevel ? d.level : 0}%`
  $('level').textContent = d ? (hasLevel ? `${d.level}%` : '—') : ''
  $('level').title = status(d, points)
  $('powerState').textContent = !d
    ? ''
    : !hasLevel
      ? '设备未上报电量'
      : left
        ? `约剩 ${left.toFixed(1)} 小时`
        : d.code === 2
          ? '充电中'
          : ''

  const { segments, full, change } = runtimeTrend(points)
  $('runtimeFull').textContent = full === null ? '—' : `约 ${full.toFixed(1)} 小时`
  $('runtimeSegments').textContent = `${segments} 段`
  $('runtimeChange').textContent = change === null ? '—' : `${change > 0 ? '+' : ''}${change.toFixed(1)}%`
  renderSessions(points)
  const emptyChartText = d && !hasLevel && !points.length ? '此设备未上报电量' : '暂无数据'
  batteryChart($('chart'), points, state.range, emptyChartText)
}

function render(pending) {
  renderGlass()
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

function accept({ devices, device, point, timestamp, saved }, keep) {
  const previous = state.device
  if (Array.isArray(devices) && devices.length) state.devices = devices
  state.device = device
  state.selectedId = device.id
  writePref('neokey.device', device.id)
  state.error = ''
  state.updated = timestamp || point?.t || Date.now()
  state.notice = historyWarning || (saved ? '' : '记录文件写入失败，本次数据仅在窗口内显示。')

  const sameDevice = previous?.id === device.id && previous?.product === device.product
  if (!device.light) state.draft = null
  else if (!keep || !sameDevice || !same(previous.light, device.light))
    state.draft = structuredClone(device.light)

  if (point) {
    const cutoff = point.t - 90 * day
    state.allPoints = state.allPoints.filter(p => p.t >= cutoff && !(p.t >= point.t && (p.device || DEFAULT_DEVICE_ID) === device.id))
    state.allPoints.push(point)
  }
}

async function fail(error, change) {
  let message = String(error)
  try {
    const list = await invoke('list_devices')
    if (Array.isArray(list) && list.length) state.devices = list
  } catch {}
  if (!change) {
    state.device = state.draft = null
    state.error = message
    return
  }
  try {
    const reading = await invoke('inspect', { deviceId: state.selectedId, request: null })
    accept(reading, change.kind !== 'light' && dirty())
    message += ' 已重新读取当前设置。'
  } catch {
    state.device = state.draft = null
    message += ' 请重新连接后检查键盘。'
  }
  state.error = message
}

async function sync(change = null, manual = false, targetId = state.selectedId) {
  if (state.busy) return
  state.busy = true
  render(change)
  try {
    const request = change ? { product: state.device.product, firmware: state.device.firmware, change } : null
    const reading = await invoke('inspect', { deviceId: targetId, request, refresh: manual })
    accept(reading, change?.kind !== 'light' && dirty())
    if (change?.kind === 'mode') toast(`已切换到 ${reading.device.mac ? 'macOS' : 'Windows'}`)
    else if (change?.kind === 'light') toast('灯效已应用')
    else if (change?.kind === 'setting') toast('键盘设置已更新')
    else if (manual) toast(`已刷新 ${reading.device.name}`)
  } catch (error) {
    await fail(error, change)
  } finally {
    state.busy = false
    render()
  }
}

async function applyGlass(mode, announce = false) {
  state.glass = mode
  writePref('neokey.glass', mode)
  renderGlass()
  try {
    await invoke('set_glass', { mode })
    if (announce) {
      const info = glassModes.find(m => m.id === mode)
      if (info) toast(`玻璃效果：${info.name}`)
    }
  } catch {}
}

function buildControls() {
  const select = $('effect')
  effects.forEach((name, code) => { if (name) select.add(new Option(name, code)) })
  find('.swatch.custom').insertAdjacentHTML('beforebegin', palette.map((color, i) =>
    `<button type="button" class="swatch" data-color="${color}" aria-label="${names[i]}" title="${names[i]}" aria-pressed="false"` +
    `${color === 'rainbow' ? '' : ` style="--color:${color}"`}></button>`).join(''))

  $('deviceSelect').onchange = e => {
    const nextId = e.target.value
    if (!nextId || state.busy) return
    state.selectedId = nextId
    state.draft = null
    writePref('neokey.device', nextId)
    sync(null, true, nextId)
  }

  $('glassBtn').onclick = () => {
    const idx = glassModes.findIndex(m => m.id === state.glass)
    const next = glassModes[(idx + 1) % glassModes.length]
    applyGlass(next.id, true)
  }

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
    if (canWrite('light') && dirty()) sync({ kind: 'light', light: state.draft, before: state.device.light })
  }
  for (const mac of [false, true]) $(mac ? 'mac' : 'win').onclick = () => {
    if (canWrite('mode') && state.device.mac !== mac) sync({ kind: 'mode', mac, before: Boolean(state.device.mac) })
  }
  for (const [field, options] of Object.entries(keyboardOptions)) {
    const control = $(field)
    const placeholder = new Option('—', '')
    placeholder.disabled = true
    control.add(placeholder)
    for (const [value, label] of options) control.add(new Option(label, value))
    control.title = '选择后立即写入键盘'
    control.onchange = () => {
      if (!canWrite(field) || control.disabled || control.value === '') return
      const before = Number(state.device[field])
      const value = Number(control.value)
      if (value !== before) sync({ kind: 'setting', field, before, value })
    }
  }
  $('period').onclick = e => {
    if (!e.target.dataset.days) return
    state.range = +e.target.dataset.days
    for (const button of $('period').children) button.setAttribute('aria-pressed', button === e.target)
    renderBattery()
  }
  $('refresh').onclick = () => sync(null, true)
}

async function start() {
  buildControls()
  installWindowChrome(invoke)
  renderGlass()
  if (state.glass !== 'regular') applyGlass(state.glass, false)
  try {
    state.allPoints = await invoke('history')
  } catch {
    historyWarning = '读取历史记录失败。'
  }
  await window.__TAURI__.event.listen('keyboard-sample', ({ payload }) => {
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
