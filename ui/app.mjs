import { batteryChart, clock, stamp } from './chart.mjs'
import { getDict, liveTuningBadge, transportText } from './i18n.mjs'
import {
  DEFAULT_DEVICE_ID, chargeSessions, estimate,
  filterPointsByDevice, hasColor, hasSpeed, runtimeTrend, tone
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
const glassOrder = ['regular', 'clear', 'frosted', 'solid']

// Bluetooth per-keyboard slider steps (slow -> fast)
const REPEAT_STEPS = [117, 83, 50, 33, 25]
const DELAY_STEPS = [683, 500, 350, 225, 150]
const BT_DEFAULT = {
  mac: false, win_lock: false, swapped: false,
  caps_mode: 0, esc_tilde: false, bs_backslash: false,
  key_repeat_ms: 83, initial_repeat_ms: 500, caps_delay_ms: 0
}

// Tailored 1-click Bluetooth presets per keyboard profile
const PROFILE_PRESETS = {
  'v75x-bt': [
    { key: 'gaming', cfg: { mac: false, win_lock: true, swapped: false, caps_mode: 0, esc_tilde: false, bs_backslash: false, key_repeat_ms: 25, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'coding', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 1, esc_tilde: false, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'balanced', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 0, esc_tilde: false, bs_backslash: false, key_repeat_ms: 50, initial_repeat_ms: 350, caps_delay_ms: 0 } }
  ],
  'filco-minila': [
    { key: 'hhkb', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 1, esc_tilde: false, bs_backslash: true, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'vim', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 2, esc_tilde: true, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'classic60', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 0, esc_tilde: true, bs_backslash: false, key_repeat_ms: 50, initial_repeat_ms: 350, caps_delay_ms: 0 } }
  ],
  'logi-k380': [
    { key: 'coding', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 1, esc_tilde: false, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'office', cfg: { mac: false, win_lock: false, swapped: false, caps_mode: 0, esc_tilde: false, bs_backslash: false, key_repeat_ms: 50, initial_repeat_ms: 350, caps_delay_ms: 75 } },
    { key: 'vim', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 2, esc_tilde: true, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } }
  ],
  'ms-designer-compact': [
    { key: 'office', cfg: { mac: false, win_lock: false, swapped: false, caps_mode: 0, esc_tilde: false, bs_backslash: false, key_repeat_ms: 50, initial_repeat_ms: 350, caps_delay_ms: 75 } },
    { key: 'coding', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 1, esc_tilde: false, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'compactVim', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 2, esc_tilde: true, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } }
  ],
  'generic-bt': [
    { key: 'fast', cfg: { mac: false, win_lock: false, swapped: false, caps_mode: 0, esc_tilde: false, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } },
    { key: 'coding', cfg: { mac: true, win_lock: false, swapped: false, caps_mode: 1, esc_tilde: false, bs_backslash: false, key_repeat_ms: 33, initial_repeat_ms: 225, caps_delay_ms: 0 } }
  ]
}

// Visible right-card rows per Bluetooth keyboard profile (always 8 crisp rows, zero dead dashes)
const PROFILE_BT_ROWS = {
  'v75x-bt': ['firmware', 'rate', 'nkro', 'addr', 'caps_mode', 'caps_delay', 'win_lock', 'swapped'],
  'filco-minila': ['firmware', 'link', 'caps_mode', 'caps_delay', 'esc_tilde', 'bs_backslash', 'swapped', 'win_lock'],
  'logi-k380': ['firmware', 'fn_lock', 'host_channel', 'addr', 'caps_mode', 'caps_delay', 'win_lock', 'swapped'],
  'ms-designer-compact': ['firmware', 'addr', 'caps_mode', 'caps_delay', 'esc_tilde', 'bs_backslash', 'win_lock', 'swapped'],
  'generic-bt': ['firmware', 'addr', 'caps_mode', 'caps_delay', 'esc_tilde', 'bs_backslash', 'swapped', 'win_lock']
}

const state = {
  lang: readPref('neokey.lang', 'zh') === 'en' ? 'en' : 'zh',
  devices: [{ id: DEFAULT_DEVICE_ID, name: 'ATK V75X', transport: '未连接', connected: false }],
  selectedId: readPref('neokey.device'),
  device: null, draft: null, btDraft: null, allPoints: [], busy: false, updated: 0,
  error: '', noticeKey: '', range: 1,
  glass: readPref('neokey.glass', 'regular'),
  update: {
    current: '',
    info: null,
    checking: false,
    installing: false,
    progress: null,
    error: '',
    sheetOpen: false,
    dismissedTag: readPref('neokey.dismissedUpdate', '')
  }
}
let toastTimer, historyWarning = false, historyLoadedAt = 0

const isMacOS = /Macintosh/.test(navigator.userAgent)
const isWindows = /Windows NT/.test(navigator.userAgent)
const T = () => getDict(state.lang)
const activeId = () => state.device?.id || state.selectedId || DEFAULT_DEVICE_ID
const activePoints = () => filterPointsByDevice(state.allPoints, activeId())
const isBluetoothView = () => !!state.device && (state.device.transport === '蓝牙' || state.device.profile !== 'v75x-hid')
const caps = () => state.device?.capabilities || {}
const dirty = () => !!state.device?.light && !!state.draft && !same(state.device.light, state.draft)
const canWrite = key => !!caps()[key] && !state.busy

const hex = rgb => '#' + rgb.map(n => n.toString(16).padStart(2, '0')).join('')
const colorOf = light => light.rainbow ? 'rainbow' : hex(light.rgb)
const nearestIndex = (arr, value) => arr.reduce((best, v, i) => Math.abs(v - value) < Math.abs(arr[best] - value) ? i : best, 0)
const shortAddr = detail => {
  const m = detail?.match(/([0-9A-F]{2}:){5}[0-9A-F]{2}/i)
  if (!m) return detail || '—'
  const full = m[0]
  return `${full.slice(0, 5)}…${full.slice(-5)}`
}

function localizedSleep(seconds) {
  const t = T()
  if (seconds === 65535) return t.sleepNever
  return seconds % 60 ? t.sleepSec(seconds) : t.sleepMin(seconds / 60)
}

function localizedStatus(device, points) {
  const s = T().batteryStatus
  if (!device) return s.offline
  if (device.level == null) return s.unreported
  if (device.code === 2) return s.charging
  const low = device.level <= 20 ? s.lowPrefix : ''
  if (device.wireless) return low + s.onBattery
  if (device.level === 100) return s.full
  if (chargeSessions(points)[0]?.end === points.at(-1) && points.length) return s.inferredCharging
  return low + s.usbPower
}

function hwKeyboardOptions() {
  const t = T()
  const toggle = [[0, t.off], [1, t.on]]
  return {
    rate: [1000, 500, 250, 125].map(hz => [hz, `${hz} Hz`]),
    sleep: [60, 180, 300, 600, 900, 1800, 3600, 65535].map(s => [s, localizedSleep(s)]),
    nkro: [[1, t.nkroFull], [0, t.nkroSix]],
    low_latency: toggle,
    win_lock: toggle,
    swapped: toggle,
    logo_brightness: [0, 1, 2, 3, 4].map(level => [level, `${level}/4`])
  }
}

function btSelectOptions() {
  const t = T()
  const toggle = [[0, t.off], [1, t.on]]
  return {
    btCapsMode: [[0, t.capsOptions[0]], [1, t.capsOptions[1]], [2, t.capsOptions[2]], [3, t.capsOptions[3]]],
    btCapsDelay: [[0, t.capsDelayOptions[0]], [75, t.capsDelayOptions[75]], [150, t.capsDelayOptions[150]]],
    btEscTilde: toggle,
    btBsBackslash: toggle,
    btWinLock: toggle,
    btSwapped: toggle
  }
}

function populateSelect(select, options, withPlaceholder = true) {
  const prev = select.value
  select.replaceChildren()
  if (withPlaceholder) {
    const placeholder = new Option('—', '')
    placeholder.disabled = true
    select.add(placeholder)
  }
  for (const [value, label] of options) select.add(new Option(label, value))
  select.value = prev
}

function applyLocaleChrome() {
  const t = T()
  document.documentElement.lang = state.lang === 'en' ? 'en' : 'zh-CN'
  $('langLabel').textContent = t.langBtn
  $('langBtn').title = t.langToggleTitle
  $('deviceSelect').title = t.switchDevice
  $('deviceSelect').setAttribute('aria-label', t.switchDevice)
  $('refresh').setAttribute('aria-label', t.refresh)

  // Lighting labels & effects dropdown
  $('lightingTitleText').textContent = t.lighting
  $('brightnessLabel').textContent = t.brightness
  $('speedLabel').textContent = t.speed
  $('wells').setAttribute('aria-label', t.lightingColors)
  $('customSwatch').title = t.customColor
  $('picker').setAttribute('aria-label', t.customColor)
  $('undo').textContent = t.undo
  $('apply').textContent = t.apply
  $('apply').title = t.applyTitle
  const effectSelect = $('effect')
  const curEffect = effectSelect.value
  effectSelect.replaceChildren()
  const ph = new Option('—', '')
  ph.disabled = true
  ph.hidden = true
  effectSelect.add(ph)
  t.effects.forEach((name, code) => { if (name) effectSelect.add(new Option(name, code)) })
  effectSelect.value = curEffect
  document.querySelectorAll('button.swatch').forEach((btn, i) => {
    btn.title = t.swatchNames[i]
    btn.setAttribute('aria-label', t.swatchNames[i])
  })

  // Bluetooth tuning labels
  $('btRepeatLabel').textContent = t.btRepeat
  $('btRepeatLabel').title = t.btRepeatHint
  $('btDelayLabel').textContent = t.btDelay
  $('btDelayLabel').title = t.btDelayHint
  $('btReset').textContent = t.btReset
  $('btReset').title = t.btResetTitle

  // Keyboard labels & dropdown options
  $('keyboardTitle').textContent = t.keyboard
  $('modeGroup').setAttribute('aria-label', t.systemMode)
  $('modeNote').textContent = t.modeNote
  $('hwFirmwareLabel').textContent = t.firmware
  $('rateLabel').textContent = t.rate
  $('sleepLabel').textContent = t.sleep
  $('nkroLabel').textContent = t.nkro
  $('lowLatencyLabel').textContent = t.lowLatency
  $('winLockLabel').textContent = t.winLock
  $('swappedLabel').textContent = t.wasdSwap
  $('swappedLabel').title = t.wasdTitle
  $('logoBrightnessLabel').textContent = t.logoBrightness

  $('btFirmwareLabel').textContent = t.firmware
  $('btLinkLabel').textContent = t.link
  $('btRateLabel').textContent = t.rate
  $('btNkroLabel').textContent = t.nkro
  $('btFnLockLabel').textContent = t.fnLock
  $('btFnLockLabel').title = t.fnLockTitle
  $('btHostChannelLabel').textContent = t.hostChannel
  $('btHostChannelLabel').title = t.hostChannelTitle
  $('btAddrLabel').textContent = t.btAddr
  $('btCapsModeLabel').textContent = t.capsMode
  $('btCapsDelayLabel').textContent = t.capsDelay
  $('btEscTildeLabel').textContent = t.escTilde
  $('btEscTildeLabel').title = t.escTildeTitle
  $('btBsBackslashLabel').textContent = t.bsBackslash
  $('btBsBackslashLabel').title = t.bsBackslashTitle
  $('btWinLockLabel').textContent = t.winLock
  $('btSwappedLabel').textContent = t.wasdSwap
  $('btSwappedLabel').title = t.wasdTitle

  for (const [id, options] of Object.entries(hwKeyboardOptions())) populateSelect($(id), options, true)
  for (const [id, options] of Object.entries(btSelectOptions())) populateSelect($(id), options, false)
  populateSelect($('btFnLock'), [[1, t.fnLockOptions[1]], [0, t.fnLockOptions[0]]], true)

  // Battery & charging labels
  $('batteryTitle').textContent = t.battery
  $('period').setAttribute('aria-label', t.timeRange)
  const [p1, p7, p30] = $('period').children
  p1.textContent = t.range24h
  p7.textContent = t.range7d
  p30.textContent = t.range30d
  $('chargeTitle').textContent = t.chargingHistory
  $('chargeTitle').title = t.chargingHistoryTitle
  $('runtimeGroup').setAttribute('aria-label', t.runtimeLabel)
  $('runtimeFullLabel').textContent = t.runtimeFull
  $('runtimeFullTip').title = t.runtimeFullTitle
  $('runtimeSegmentsLabel').textContent = t.runtimeSegments
  $('runtimeSegmentsTip').title = t.runtimeSegmentsTitle
  $('runtimeChangeLabel').textContent = t.runtimeChange
  $('runtimeChangeTip').title = t.runtimeChangeTitle
}

function renderDevices() {
  const t = T()
  const select = $('deviceSelect')
  const list = state.devices.length
    ? state.devices
    : [{ id: DEFAULT_DEVICE_ID, name: 'ATK V75X', transport: '未连接', connected: false }]
  const signature = state.lang + '|' + list.map(d => `${d.id}:${d.name}:${d.connected}`).join('|')
  if (select.dataset.sig !== signature) {
    select.dataset.sig = signature
    select.replaceChildren(...list.map(d => {
      const label = d.connected || list.length === 1 ? d.name : `${d.name} (${t.offlineTag})`
      return new Option(label, d.id)
    }))
  }
  const current = activeId()
  if (list.some(d => d.id === current)) select.value = current
  else if (list[0]) select.value = list[0].id
  select.disabled = state.busy && list.length <= 1
}

function renderGlass() {
  const t = T()
  const modeId = glassOrder.includes(state.glass) ? state.glass : 'regular'
  state.glass = modeId
  const info = t.glassModes[modeId]
  document.documentElement.dataset.glass = modeId
  $('glassLabel').textContent = info.short
  $('glassBtn').title = t.glassTitle(info.name)
}

function renderStatus() {
  renderDevices()
  const t = T()
  const d = state.device
  const badge = $('connection')
  badge.dataset.state = d ? 'connected' : state.error ? 'offline' : 'connecting'
  const rawLink = d ? (d.transport || (d.wireless ? '2.4G' : 'USB')) : ''
  const link = d ? transportText(state.lang, rawLink) : ''
  badge.textContent = d
    ? link + (d.writable ? '' : ` · ${t.readOnly}`)
    : state.error || t.connecting
  badge.title = d
    ? [d.product, d.detail, d.writable ? '' : t.readOnlyMode].filter(Boolean).join(' · ')
    : (state.error || t.connectingTitle)
  $('refresh').title = d ? t.updatedAt(clock(state.updated)) : t.refresh
  $('refresh').disabled = state.busy
  const notice = state.error || (historyWarning ? t.historyReadFailed : state.noticeKey ? t[state.noticeKey] : '')
  $('notice').textContent = d ? notice : ''
  $('notice').hidden = !$('notice').textContent
}

function renderLighting() {
  const btMode = isBluetoothView()
  $('lightingCard').hidden = btMode
  if (btMode) return

  const t = T()
  const light = state.draft, on = light && light.effect !== 20
  const select = $('effect')
  const editable = !!caps().light
  select.disabled = !editable
  if (light) {
    if (!t.effects[light.effect] && !select.querySelector(`[value="${light.effect}"]`)) {
      const unknown = new Option(t.unknownEffect(light.effect), light.effect)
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
  $('apply').disabled = !canWrite('light') || !changed || !t.effects[light.effect]
}

function renderBluetoothTuning() {
  const btMode = isBluetoothView()
  $('tuningCard').hidden = !btMode
  if (!btMode) return

  const t = T()
  const d = state.device
  const profile = d.profile || 'generic-bt'
  const card = $('tuningCard')
  card.dataset.profile = profile
  $('tuningTitle').textContent = t.tuningTitle[profile] || t.tuningTitle['generic-bt']
  const badge = $('tuningBadge')
  badge.textContent = d.writable ? liveTuningBadge(state.lang, isMacOS, isWindows) : t.tuningBadge.readonly
  badge.dataset.readonly = String(!d.writable)

  const bt = state.btDraft || d.bt || BT_DEFAULT
  const repIdx = nearestIndex(REPEAT_STEPS, bt.key_repeat_ms)
  const delIdx = nearestIndex(DELAY_STEPS, bt.initial_repeat_ms)
  const enabled = !!d.bt && d.writable && !state.busy

  const repInput = $('btRepeat')
  repInput.disabled = !enabled
  repInput.value = repIdx
  repInput.parentElement.style.setProperty('--pct', repIdx / 4)
  $('btRepeatValue').value = `${bt.key_repeat_ms} ms`

  const delInput = $('btDelay')
  delInput.disabled = !enabled
  delInput.value = delIdx
  delInput.parentElement.style.setProperty('--pct', delIdx / 4)
  $('btDelayValue').value = `${bt.initial_repeat_ms} ms`

  // Render tailored per-keyboard preset chips
  const presets = PROFILE_PRESETS[profile] || PROFILE_PRESETS['generic-bt']
  const container = $('btPresets')
  container.replaceChildren(...presets.map(({ key, cfg }) => {
    const meta = t.presets[key]
    const btn = document.createElement('button')
    btn.type = 'button'
    btn.className = 'preset-chip'
    btn.textContent = meta.label
    btn.title = meta.title
    btn.disabled = !enabled
    btn.setAttribute('aria-pressed', String(!!d.bt && same(d.bt, cfg)))
    btn.onclick = () => {
      if (!enabled || !d.bt) return
      commitBluetooth(cfg, t.presetApplied(meta.label))
    }
    return btn
  }))

  $('btReset').disabled = !enabled || same(d.bt, BT_DEFAULT)
}

function renderKeyboard(pending) {
  const t = T()
  const d = state.device
  const btMode = isBluetoothView()
  const btRemap = btMode && !!caps().mode

  for (const mac of [false, true]) {
    const button = $(mac ? 'mac' : 'win')
    button.setAttribute('aria-pressed', d?.mac === mac)
    button.disabled = !canWrite('mode')
    button.title = t.modeTitle(mac, btRemap)
  }

  $('hwFacts').hidden = btMode
  $('btFacts').hidden = !btMode

  if (!btMode) {
    $('firmware').textContent = d?.firmware ?? '—'
    $('firmware').title = d?.detail || d?.firmware || ''
    for (const [field, options] of Object.entries(hwKeyboardOptions())) {
      const select = $(field)
      const current = pending?.field === field ? pending.value : d?.[field]
      const known = current != null && options.some(([value]) => value === Number(current))
      const placeholder = select.options[0]
      placeholder.hidden = known
      if (!known) {
        placeholder.text = current == null ? '—' : field === 'sleep' ? localizedSleep(current) : String(current)
      }
      const selected = known ? String(Number(current)) : ''
      if (select.value !== selected) select.value = selected
      const fieldWritable = canWrite(field)
      select.disabled = !fieldWritable || current == null || (!known && field !== 'sleep')
      select.title = fieldWritable ? t.selectWriteTitle : current != null ? t.selectReadOnlyTitle : t.selectUnsupportedTitle
    }
    return
  }

  // Tailored Bluetooth keyboard facts (8 live rows per profile)
  const profile = d.profile || 'generic-bt'
  const visibleRows = new Set(PROFILE_BT_ROWS[profile] || PROFILE_BT_ROWS['generic-bt'])
  for (const row of $('btFacts').children) {
    row.hidden = !visibleRows.has(row.dataset.btRow)
  }

  $('btFirmware').textContent = d.firmware || '—'
  $('btFirmware').title = d.detail || d.firmware || ''
  const linkPrefix = d.transport === '蓝牙' ? 'BT' : transportText(state.lang, d.transport || 'USB')
  $('btLink').textContent = d.rate ? `${linkPrefix} · ${d.rate} Hz` : linkPrefix
  $('btLink').title = d.detail || ''
  $('btRate').textContent = d.rate ? `${d.rate} Hz` : '—'
  $('btNkro').textContent = d.nkro == null ? '—' : d.nkro ? t.nkroFull : t.nkroSix
  $('btAddr').textContent = shortAddr(d.detail)
  $('btAddr').title = d.detail || ''

  // Hardware Logitech HID++ 2.0 rows (Fn-Lock & Easy-Switch host channel)
  const fnSelect = $('btFnLock')
  const hasFn = d.fn_lock != null
  fnSelect.options[0].hidden = hasFn
  fnSelect.value = hasFn ? String(Number(Boolean(d.fn_lock))) : ''
  fnSelect.disabled = !canWrite('fn_lock') || !hasFn
  fnSelect.title = hasFn ? t.fnLockTitle : t.selectReadOnlyTitle

  const hostSelect = $('btHostChannel')
  const hostCount = d.host_count || 3
  const hostSig = `${state.lang}:${hostCount}`
  if (hostSelect.dataset.sig !== hostSig) {
    hostSelect.dataset.sig = hostSig
    const hostOpts = Array.from({ length: hostCount }, (_, i) => [i + 1, t.hostChannelLabel(i + 1)])
    populateSelect(hostSelect, hostOpts, true)
  }
  const hasHost = d.host_channel != null
  hostSelect.options[0].hidden = hasHost
  hostSelect.value = hasHost ? String(d.host_channel) : ''
  hostSelect.disabled = !canWrite('host_switch') || !hasHost
  hostSelect.title = hasHost ? t.hostChannelTitle : t.selectReadOnlyTitle

  const bt = d.bt
  const enabled = !!bt && d.writable && !state.busy
  const bindings = [
    ['btCapsMode', bt?.caps_mode ?? 0],
    ['btCapsDelay', bt?.caps_delay_ms ?? 0],
    ['btEscTilde', Number(Boolean(bt?.esc_tilde))],
    ['btBsBackslash', Number(Boolean(bt?.bs_backslash))],
    ['btWinLock', Number(Boolean(bt?.win_lock))],
    ['btSwapped', Number(Boolean(bt?.swapped))]
  ]
  for (const [id, val] of bindings) {
    const select = $(id)
    const str = String(val)
    if (!Array.from(select.options).some(o => o.value === str)) {
      select.add(new Option(id === 'btCapsDelay' ? `${val} ms` : str, str))
    }
    select.value = str
    select.disabled = !enabled
    select.title = enabled ? t.selectBtWriteTitle(isMacOS) : t.selectReadOnlyTitle
  }
}

function renderSessions(points) {
  const t = T()
  $('sessions').innerHTML = chargeSessions(points).map(({ start, end, reported }) => {
    const ongoing = state.device && end === points.at(-1)
    const duration = t.durationMin(Math.round((end.t - start.t) / 60000))
    const until = ongoing ? t.untilNow : stamp(end.t, start.t)
    const inferred = reported ? '' : `<span class="inferred" title="${t.inferredTitle}">${t.inferred}</span>`
    return `<div class="session" title="${stamp(start.t)} – ${until} · ${duration}">
      <span>${stamp(start.t)}</span>
      <span>${inferred}${ongoing ? t.charging : duration}</span>
      <span class="gain">${start.level}% → ${end.level}%</span>
    </div>`
  }).join('') || `<p class="empty">${t.noRecords}</p>`
}

function renderBattery() {
  const t = T()
  const d = state.device
  const points = activePoints()
  const hasLevel = d?.level != null
  const left = hasLevel && estimate(points)?.remaining
  $('meter').dataset.tone = tone(d)
  $('meterFill').style.width = `${hasLevel ? d.level : 0}%`
  $('level').textContent = d ? (hasLevel ? `${d.level}%` : '—') : ''
  $('level').title = localizedStatus(d, points)
  $('powerState').textContent = !d
    ? ''
    : !hasLevel
      ? (d.profile === 'filco-minila'
        ? (d.wireless ? t.filcoBatteryUnreported : t.filcoUsbUnreported)
        : d.profile === 'logi-k380'
          ? t.k380BatteryUnreported
          : t.batteryUnreported)
      : left
        ? t.remainingHours(left.toFixed(1))
        : d.code === 2
          ? t.charging
          : ''

  const { segments, full, change } = runtimeTrend(points)
  $('runtimeFull').textContent = full === null ? '—' : t.fullHours(full.toFixed(1))
  $('runtimeSegments').textContent = t.segmentsCount(segments)
  $('runtimeChange').textContent = change === null ? '—' : `${change > 0 ? '+' : ''}${change.toFixed(1)}%`
  renderSessions(points)

  const emptyText = d && !hasLevel && !points.length
    ? (d.profile === 'filco-minila'
      ? (d.wireless ? t.filcoChartEmpty : t.filcoUsbChartEmpty)
      : d.profile === 'logi-k380'
        ? t.k380ChartEmpty
        : t.genericChartEmpty)
    : t.noData
  batteryChart($('chart'), points, state.range, {
    emptyText,
    waitingText: t.waitingNextSample,
    formatTransport: raw => transportText(state.lang, raw)
  })
}

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return ''
  const mb = bytes / (1024 * 1024)
  return mb >= 1 ? `${mb.toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1024))} KB`
}

function renderUpdate() {
  const u = T().update
  const up = state.update
  const info = up.info
  const current = info?.current_version || up.current || ''

  // Titlebar button
  const btn = $('updateBtn')
  const lbl = $('updateBtnLabel')
  if (info?.available) {
    btn.dataset.state = 'available'
    btn.title = u.availableTitle(info.latest_version)
    btn.setAttribute('aria-label', btn.title)
    lbl.textContent = u.availablePill(info.latest_version)
    lbl.hidden = false
  } else if (up.checking) {
    btn.dataset.state = 'checking'
    btn.title = u.checking
    btn.setAttribute('aria-label', u.checking)
    lbl.hidden = true
  } else {
    btn.dataset.state = 'idle'
    btn.title = current ? u.checkTitle(current) : u.recheck
    btn.setAttribute('aria-label', btn.title)
    lbl.hidden = true
  }

  // Inline update banner
  const showBanner = Boolean(info?.available && !up.sheetOpen && up.dismissedTag !== info.tag)
  $('updateBanner').hidden = !showBanner
  if (showBanner) {
    $('updateBannerText').textContent = u.bannerText(info.current_version, info.latest_version)
    $('updateBannerView').textContent = u.viewUpdate
    $('updateBannerDismiss').setAttribute('aria-label', u.dismiss)
    $('updateBannerDismiss').title = u.dismiss
  }

  // Modal confirmation sheet
  $('updateSheetBackdrop').hidden = !up.sheetOpen
  if (!up.sheetOpen) return

  const meta = $('updateSheetMeta')
  const notesBox = $('updateNotesBox')
  const msgEl = $('updateSheetMessage')
  const progressBox = $('updateProgressBox')
  const progressTrack = $('updateProgressTrack')
  const progressBar = $('updateProgressBar')
  const progressLabel = $('updateProgressLabel')
  const errBox = $('updateErrorBox')
  const secondary = $('updateSecondaryBtn')
  const primary = $('updatePrimaryBtn')

  meta.replaceChildren()
  const addPill = (text, accent = false) => {
    const span = document.createElement('span')
    span.className = accent ? 'sheet-meta-pill accent' : 'sheet-meta-pill'
    span.textContent = text
    meta.appendChild(span)
  }
  const addMetaText = text => {
    if (!text) return
    const span = document.createElement('span')
    span.textContent = text
    meta.appendChild(span)
  }

  if (up.checking && !info?.available) {
    $('updateSheetTitle').textContent = u.sheetCheckingTitle
    if (current) addPill(u.currentBadge(current))
    notesBox.hidden = true
    msgEl.hidden = true
    errBox.hidden = true
    progressBox.hidden = false
    progressTrack.classList.add('indeterminate')
    progressBar.style.width = ''
    progressLabel.textContent = u.checking
    secondary.textContent = u.later
    secondary.disabled = false
    primary.hidden = true
    return
  }

  if (info?.available) {
    $('updateSheetTitle').textContent = u.sheetNewTitle(info.latest_version)
    addPill(u.versionArrow(info.current_version, info.latest_version), true)
    const sizeText = formatBytes(info.asset_size)
    if (sizeText) addMetaText(sizeText)
    if (info.published_at) addMetaText(info.published_at)

    notesBox.hidden = false
    $('updateNotes').textContent = info.notes || u.notesEmpty
    $('updateGithubLinkText').textContent = u.viewOnGithub
    msgEl.hidden = true

    if (up.installing) {
      progressBox.hidden = false
      const stage = up.progress?.stage || 'downloading'
      const pct = up.progress?.percent
      if (stage === 'downloading' && pct != null) {
        progressTrack.classList.remove('indeterminate')
        progressBar.style.width = `${pct}%`
        progressLabel.textContent = u.stageDownloading(pct)
      } else if (stage === 'restarting') {
        progressTrack.classList.remove('indeterminate')
        progressBar.style.width = '100%'
        progressLabel.textContent = u.stageRestarting
      } else {
        progressTrack.classList.add('indeterminate')
        progressBar.style.width = ''
        progressLabel.textContent =
          stage === 'verifying' ? u.stageVerifying
            : stage === 'installing' ? u.stageInstalling
              : u.stageDownloading(null)
      }
    } else {
      progressBox.hidden = true
    }

    errBox.hidden = !up.error
    errBox.textContent = up.error

    secondary.textContent = u.later
    secondary.disabled = up.installing
    primary.hidden = false
    primary.disabled = up.installing
    primary.textContent = !info.can_install
      ? u.manualBtn
      : up.error
        ? u.retryInstall
        : u.installBtn
    return
  }

  if (up.error) {
    $('updateSheetTitle').textContent = u.sheetErrorTitle
    if (current) addPill(u.currentBadge(current))
    notesBox.hidden = true
    msgEl.hidden = true
    progressBox.hidden = true
    errBox.hidden = false
    errBox.textContent = up.error
    secondary.textContent = u.later
    secondary.disabled = false
    primary.hidden = false
    primary.disabled = false
    primary.textContent = u.recheck
    return
  }

  // Up to date
  $('updateSheetTitle').textContent = u.sheetCurrentTitle
  if (current) addPill(u.currentBadge(current))
  notesBox.hidden = true
  progressBox.hidden = true
  errBox.hidden = true
  msgEl.hidden = false
  msgEl.textContent = u.upToDateNote(current || info?.latest_version || '—')
  secondary.textContent = u.recheck
  secondary.disabled = false
  primary.hidden = false
  primary.disabled = false
  primary.textContent = u.done
}

async function runCheckUpdate(force = false, showFeedback = false) {
  const up = state.update
  if (up.checking || up.installing) return
  up.checking = true
  up.error = ''
  renderUpdate()
  try {
    const info = await invoke('check_update', { force })
    up.info = info
    if (!up.current && info.current_version) up.current = info.current_version
    writePref('neokey.updateCheckedAt', String(Date.now()))
    if (showFeedback && !info.available && !up.sheetOpen) {
      toast(T().update.upToDateToast(info.current_version))
    }
  } catch (err) {
    if (showFeedback || up.sheetOpen) up.error = String(err)
  } finally {
    up.checking = false
    renderUpdate()
  }
}

async function startInstallUpdate() {
  const up = state.update
  if (!up.info?.available || up.installing) return
  if (!up.info.can_install) {
    invoke('open_release_page', { url: up.info.release_url }).catch(() => {})
    return
  }
  up.installing = true
  up.error = ''
  up.progress = { stage: 'downloading', percent: 0, detail: null }
  renderUpdate()
  try {
    await invoke('install_update')
  } catch (err) {
    up.installing = false
    up.error = String(err)
    renderUpdate()
  }
}

function render(pending) {
  renderGlass()
  renderStatus()
  renderUpdate()
  renderLighting()
  renderBluetoothTuning()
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
  state.noticeKey = saved ? '' : 'historyWriteFailed'

  const sameDevice = previous?.id === device.id && previous?.product === device.product
  if (!device.light) state.draft = null
  else if (!keep || !sameDevice || !same(previous.light, device.light))
    state.draft = structuredClone(device.light)
  state.btDraft = device.bt ? structuredClone(device.bt) : null

  if (point) {
    const cutoff = point.t - 90 * day
    state.allPoints = state.allPoints.filter(p => p.t >= cutoff && !(p.t >= point.t && (p.device || DEFAULT_DEVICE_ID) === device.id))
    state.allPoints.push(point)
  }
}

async function fail(error, change) {
  const t = T()
  let message = String(error)
  try {
    const list = await invoke('list_devices')
    if (Array.isArray(list) && list.length) state.devices = list
  } catch {}
  if (!change) {
    state.device = state.draft = state.btDraft = null
    state.error = message
    return
  }
  try {
    const reading = await invoke('inspect', { deviceId: state.selectedId, request: null, refresh: false })
    accept(reading, change.kind !== 'light' && dirty())
    message += t.rereadSuffix
  } catch {
    state.device = state.draft = state.btDraft = null
    message += t.reconnectSuffix
  }
  state.error = message
}

async function sync(change = null, manual = false, targetId = state.selectedId, customToast = '') {
  if (state.busy) return
  state.busy = true
  render(change)
  try {
    const t = T()
    const request = change ? { product: state.device.product, firmware: state.device.firmware, change } : null
    const reading = await invoke('inspect', { deviceId: targetId, request, refresh: manual })
    accept(reading, change?.kind !== 'light' && dirty())
    if (customToast) toast(customToast)
    else if (change?.kind === 'mode') toast(t.switchedMode(reading.device.mac))
    else if (change?.kind === 'light') toast(t.lightApplied)
    else if (change?.kind === 'fnlock') toast(t.fnLockApplied(reading.device.fn_lock))
    else if (change?.kind === 'hostchannel') toast(t.hostChannelSwitched(reading.device.host_channel))
    else if (change?.kind === 'setting' || change?.kind === 'bluetooth') toast(t.settingUpdated)
    else if (manual) toast(t.refreshedDevice(reading.device.name))
  } catch (error) {
    await fail(error, change)
  } finally {
    state.busy = false
    render()
  }
}

function commitBluetooth(nextCfg, customToast = '') {
  const before = state.device?.bt
  if (!before || state.busy || same(before, nextCfg)) return
  state.btDraft = structuredClone(nextCfg)
  sync({ kind: 'bluetooth', config: nextCfg, before }, false, state.selectedId, customToast)
}

async function applyGlass(mode, announce = false) {
  state.glass = mode
  writePref('neokey.glass', mode)
  renderGlass()
  try {
    await invoke('set_glass', { mode })
    if (announce) toast(T().glassToast(T().glassModes[mode].name))
  } catch {}
}

function buildControls() {
  find('.swatch.custom').insertAdjacentHTML('beforebegin', palette.map(color =>
    `<button type="button" class="swatch" data-color="${color}" aria-pressed="false"` +
    `${color === 'rainbow' ? '' : ` style="--color:${color}"`}></button>`).join(''))

  applyLocaleChrome()

  $('langBtn').onclick = () => {
    state.lang = state.lang === 'zh' ? 'en' : 'zh'
    writePref('neokey.lang', state.lang)
    applyLocaleChrome()
    render()
    toast(T().langSwitched)
  }

  $('deviceSelect').onchange = e => {
    const nextId = e.target.value
    if (!nextId || state.busy) return
    state.selectedId = nextId
    state.draft = null
    state.btDraft = null
    writePref('neokey.device', nextId)
    sync(null, true, nextId)
  }

  $('glassBtn').onclick = () => {
    const idx = glassOrder.indexOf(state.glass)
    applyGlass(glassOrder[(idx + 1) % glassOrder.length], true)
  }

  // Lighting controls (USB / 2.4G)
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

  // Bluetooth tuning sliders & reset
  $('btRepeat').oninput = e => {
    if (!state.btDraft) return
    state.btDraft.key_repeat_ms = REPEAT_STEPS[+e.target.value]
    renderBluetoothTuning()
  }
  $('btRepeat').onchange = () => state.btDraft && commitBluetooth(state.btDraft)
  $('btDelay').oninput = e => {
    if (!state.btDraft) return
    state.btDraft.initial_repeat_ms = DELAY_STEPS[+e.target.value]
    renderBluetoothTuning()
  }
  $('btDelay').onchange = () => state.btDraft && commitBluetooth(state.btDraft)
  $('btReset').onclick = () => commitBluetooth(BT_DEFAULT, T().btResetDone)

  // Mode segmented control (works on both USB/2.4G and Bluetooth)
  for (const mac of [false, true]) $(mac ? 'mac' : 'win').onclick = () => {
    if (!canWrite('mode') || state.device.mac === mac) return
    if (state.device.bt) {
      commitBluetooth({ ...state.device.bt, mac }, T().switchedMode(mac))
    } else {
      sync({ kind: 'mode', mac, before: Boolean(state.device.mac) })
    }
  }

  // USB / 2.4G hardware dropdowns
  for (const field of Object.keys(hwKeyboardOptions())) {
    const control = $(field)
    control.onchange = () => {
      if (!canWrite(field) || control.disabled || control.value === '') return
      const before = Number(state.device[field])
      const value = Number(control.value)
      if (value !== before) sync({ kind: 'setting', field, before, value })
    }
  }

  // Bluetooth tailored dropdowns
  const btFieldMap = {
    btCapsMode: v => ({ caps_mode: Number(v) }),
    btCapsDelay: v => ({ caps_delay_ms: Number(v) }),
    btEscTilde: v => ({ esc_tilde: Number(v) !== 0 }),
    btBsBackslash: v => ({ bs_backslash: Number(v) !== 0 }),
    btWinLock: v => ({ win_lock: Number(v) !== 0 }),
    btSwapped: v => ({ swapped: Number(v) !== 0 })
  }
  for (const [id, patch] of Object.entries(btFieldMap)) {
    $(id).onchange = e => {
      if (!state.device?.bt || state.busy) return
      commitBluetooth({ ...state.device.bt, ...patch(e.target.value) })
    }
  }

  $('btFnLock').onchange = e => {
    const d = state.device
    if (!d || !canWrite('fn_lock') || d.fn_lock == null || e.target.value === '') return
    const enabled = Number(e.target.value) !== 0
    if (enabled !== Boolean(d.fn_lock)) {
      sync({ kind: 'fnlock', enabled, before: Boolean(d.fn_lock) })
    }
  }
  $('btHostChannel').onchange = e => {
    const d = state.device
    if (!d || !canWrite('host_switch') || d.host_channel == null || e.target.value === '') return
    const channel = Number(e.target.value)
    if (channel !== Number(d.host_channel)) {
      sync({ kind: 'hostchannel', channel, before: Number(d.host_channel) })
    }
  }

  $('period').onclick = e => {
    if (!e.target.dataset.days) return
    state.range = +e.target.dataset.days
    for (const button of $('period').children) button.setAttribute('aria-pressed', button === e.target)
    renderBattery()
  }
  $('refresh').onclick = () => sync(null, true)

  // Software update UI events
  $('updateBtn').onclick = () => {
    state.update.sheetOpen = true
    state.update.error = ''
    renderUpdate()
    if (!state.update.info?.available) runCheckUpdate(true, true)
  }
  $('updateBannerView').onclick = () => {
    state.update.sheetOpen = true
    state.update.error = ''
    renderUpdate()
  }
  $('updateBannerDismiss').onclick = () => {
    if (state.update.info?.tag) {
      state.update.dismissedTag = state.update.info.tag
      writePref('neokey.dismissedUpdate', state.update.dismissedTag)
    }
    renderUpdate()
  }
  $('updateGithubLink').onclick = () => {
    const url = state.update.info?.release_url
    if (url) invoke('open_release_page', { url }).catch(err => toast(String(err)))
  }
  $('updateSecondaryBtn').onclick = () => {
    const up = state.update
    if (up.installing) return
    if (up.info && !up.info.available && !up.error && !up.checking) {
      runCheckUpdate(true, true)
      return
    }
    up.sheetOpen = false
    up.error = ''
    renderUpdate()
  }
  $('updatePrimaryBtn').onclick = () => {
    const up = state.update
    if (up.installing) return
    if (up.info?.available) {
      startInstallUpdate()
    } else if (up.error) {
      runCheckUpdate(true, true)
    } else {
      up.sheetOpen = false
      renderUpdate()
    }
  }
  $('updateSheetBackdrop').onclick = e => {
    if (e.target === $('updateSheetBackdrop') && !state.update.installing) {
      state.update.sheetOpen = false
      state.update.error = ''
      renderUpdate()
    }
  }
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && state.update.sheetOpen && !state.update.installing) {
      state.update.sheetOpen = false
      state.update.error = ''
      renderUpdate()
    }
  })
}

async function refreshFromBackground() {
  if (state.busy) return
  try {
    const cached = await invoke('latest_reading')
    if (cached?.Ok) {
      accept(cached.Ok, dirty())
      render()
    }
  } catch {}
  if (Date.now() - historyLoadedAt > 60_000) {
    try {
      state.allPoints = await invoke('history')
      historyLoadedAt = Date.now()
      renderBattery()
    } catch {}
  }
  if (Date.now() - state.updated > 25_000) {
    await sync()
  }
}

async function start() {
  buildControls()
  installWindowChrome(invoke)
  renderGlass()
  if (state.glass !== 'regular') applyGlass(state.glass, false)
  try {
    state.allPoints = await invoke('history')
    historyLoadedAt = Date.now()
  } catch {
    historyWarning = true
  }
  await window.__TAURI__.event.listen('keyboard-sample', ({ payload }) => {
    if (document.hidden || state.busy) return
    if (payload.Ok) accept(payload.Ok, dirty())
    else fail(payload.Err)
    render()
  })
  await window.__TAURI__.event.listen('panel-shown', () => {
    refreshFromBackground()
  })
  await window.__TAURI__.event.listen('update-available', ({ payload }) => {
    if (payload) {
      state.update.info = payload
      renderUpdate()
    }
  })
  await window.__TAURI__.event.listen('update-progress', ({ payload }) => {
    if (!payload) return
    state.update.progress = payload
    if (payload.stage === 'error') {
      state.update.installing = false
      if (payload.detail) state.update.error = payload.detail
    }
    renderUpdate()
  })
  await window.__TAURI__.event.listen('open-update-sheet', async () => {
    try {
      const cached = await invoke('cached_update')
      if (cached) state.update.info = cached
    } catch {}
    state.update.sheetOpen = true
    state.update.error = ''
    renderUpdate()
    if (!state.update.info?.available) runCheckUpdate(true, true)
  })
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) refreshFromBackground()
  })
  // Avoid an unsolicited blue focus ring on the titlebar select when the panel opens.
  if (document.activeElement?.id === 'deviceSelect') document.activeElement.blur()
  try {
    state.update.current = await invoke('app_version')
    const cached = await invoke('cached_update')
    if (cached) state.update.info = cached
  } catch {}
  renderUpdate()
  await sync()
  const lastCheck = Number(readPref('neokey.updateCheckedAt', '0')) || 0
  if (!state.update.info && Date.now() - lastCheck > 6 * 3_600_000) {
    runCheckUpdate(false, false)
  }
}

start()
