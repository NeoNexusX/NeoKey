import { getDict, liveTuningBadge, transportText } from './i18n.mjs'
import { DEFAULT_DEVICE_ID, estimate, filterPointsByDevice, tone } from './model.mjs'

const isMacOS = /Macintosh/.test(navigator.userAgent)
const isWindows = /Windows NT/.test(navigator.userAgent)

const $ = id => document.getElementById(id)
const invoke = (command, args) => window.__TAURI__.core.invoke(command, args)
const readPref = (key, fallback = null) => { try { return localStorage.getItem(key) ?? fallback } catch { return fallback } }
const writePref = (key, value) => { try { localStorage.setItem(key, value) } catch {} }

const DAY_MS = 86_400_000
const REPEAT_STEPS = [117, 83, 50, 33, 25]
const nearestIndex = (arr, value) =>
  arr.reduce((best, v, i) => (Math.abs(v - value) < Math.abs(arr[best] - value) ? i : best), 0)

const state = {
  lang: readPref('neokey.lang', 'zh') === 'en' ? 'en' : 'zh',
  glass: readPref('neokey.glass', 'regular'),
  devices: [],
  selectedId: readPref('neokey.device'),
  device: null,
  allPoints: [],
  lightDraft: null,
  btRepeatDraft: null,
  busy: false,
  updated: 0,
  historyLoadedAt: 0,
  sparkSig: '',
  updateInfo: null,
  error: '',
  flash: ''
}

let flashTimer = 0
const T = () => getDict(state.lang)
const P = () => T().popover
const caps = () => state.device?.capabilities || {}

function syncPrefs() {
  state.lang = readPref('neokey.lang', 'zh') === 'en' ? 'en' : 'zh'
  state.glass = readPref('neokey.glass', 'regular')
  const storedDev = readPref('neokey.device')
  if (storedDev) state.selectedId = storedDev
  document.documentElement.lang = state.lang === 'en' ? 'en' : 'zh-CN'
  document.documentElement.dataset.glass = state.glass
}

function flashStatus(message) {
  clearTimeout(flashTimer)
  state.flash = message
  renderHeader()
  flashTimer = setTimeout(() => {
    state.flash = ''
    renderHeader()
  }, 1700)
}

function nextDeviceChoice() {
  const connected = state.devices.filter(d => d.connected)
  const pool = connected.length > 1 ? connected : state.devices
  if (pool.length <= 1) return null
  const curId = state.device?.id || state.selectedId || DEFAULT_DEVICE_ID
  const idx = pool.findIndex(d => d.id === curId)
  return pool[(idx + 1 + pool.length) % pool.length]
}

function renderHeader() {
  const t = T()
  const p = P()
  const d = state.device
  const next = nextDeviceChoice()

  $('deviceName').textContent = d?.name || 'NeoKey'
  $('switchIcon').toggleAttribute('hidden', !next)
  const devBtn = $('deviceBtn')
  devBtn.disabled = !next || state.busy
  devBtn.title = next ? p.switchHint(next.name) : ''

  const sub = $('statusSub')
  const text = $('statusText')
  if (state.flash) {
    sub.dataset.state = 'flash'
    text.textContent = state.flash
  } else if (d) {
    sub.dataset.state = 'connected'
    const link = transportText(state.lang, d.transport || (d.wireless ? '2.4G' : 'USB'))
    const parts = [link]
    if (d.code === 2) parts.push(t.charging)
    else if (d.bt && d.writable) parts.push(liveTuningBadge(state.lang, isMacOS, isWindows))
    else if (!d.writable) parts.push(t.readOnly)
    else if (d.firmware) parts.push(`FW ${d.firmware}`)
    text.textContent = parts.join(' · ')
  } else if (state.error) {
    sub.dataset.state = 'offline'
    text.textContent = t.offlineTag
  } else {
    sub.dataset.state = 'connecting'
    text.textContent = t.connecting
  }

  const batteryBox = $('batteryBox')
  batteryBox.hidden = !d
  if (d) {
    const hasLevel = d.level != null
    $('meter').dataset.tone = tone(d)
    $('meterFill').style.width = `${hasLevel ? d.level : 0}%`
    $('level').textContent = hasLevel ? `${d.level}%` : '—'
    batteryBox.title = hasLevel
      ? (d.code === 2 ? `${d.level}% · ${t.charging}` : `${d.level}%`)
      : (d.profile === 'filco-minila'
        ? (d.wireless ? t.filcoBatteryUnreported : t.filcoUsbUnreported)
        : d.profile === 'logi-k380'
          ? t.k380BatteryUnreported
          : t.batteryUnreported)
  }
}

function renderControls() {
  const t = T()
  const p = P()
  const d = state.device

  $('modeLabel').textContent = p.mode
  $('modeGroup').setAttribute('aria-label', p.mode)
  $('rateLabel').textContent = p.rate
  $('rateGroup').setAttribute('aria-label', p.rate)
  $('brightnessLabel').textContent = p.brightness
  $('repeatLabel').textContent = p.repeat
  $('readonlyText').textContent = p.readOnlySub
  $('offlineTitle').textContent = p.offlineTitle
  $('offlineSub').textContent = state.error || p.offlineSub
  $('retryBtn').textContent = p.retry
  $('retryBtn').disabled = state.busy
  $('openMainLabel').textContent = p.openMain
  $('quitBtn').textContent = p.quit
  const chip = $('popUpdateChip')
  if (state.updateInfo?.available) {
    chip.textContent = t.update.popoverBadge(state.updateInfo.latest_version)
    chip.hidden = false
  } else {
    chip.hidden = true
  }

  const online = !!d
  $('connectedCard').hidden = !online
  $('sparkCard').hidden = !online
  $('offlineCard').hidden = online
  if (!online) return

  const canMode = !!caps().mode && !state.busy
  $('winBtn').setAttribute('aria-pressed', String(d.mac === false))
  $('macBtn').setAttribute('aria-pressed', String(d.mac === true))
  $('winBtn').disabled = !canMode
  $('macBtn').disabled = !canMode

  // Polling rate: interactive 4-step segmented control on USB/2.4G, clean badge on Bluetooth
  const canRate = !!caps().rate
  $('rateGroup').hidden = !canRate
  $('rateBadge').hidden = canRate
  if (canRate) {
    for (const btn of $('rateGroup').children) {
      const hz = Number(btn.dataset.rate)
      btn.setAttribute('aria-pressed', String(d.rate === hz))
      btn.disabled = state.busy || d.rate == null
    }
  } else {
    const link = transportText(state.lang, d.transport || 'USB')
    $('rateBadge').textContent = d.rate
      ? (d.transport === '蓝牙' ? p.rateBtBadge(d.rate) : p.rateFixedBadge(d.rate, link))
      : '—'
  }

  const hasLight = !!caps().light && !!d.light
  const hasBt = !hasLight && !!d.bt && d.writable
  $('lightControl').hidden = !hasLight
  $('btControl').hidden = !hasBt
  $('readonlyNote').hidden = hasLight || hasBt

  if (hasLight) {
    const light = state.lightDraft || d.light
    const on = light.effect !== 20
    const level = on ? light.brightness : 0
    const slider = $('brightnessSlider')
    slider.disabled = state.busy
    slider.value = String(level)
    slider.parentElement.style.setProperty('--pct', String(level / 4))
    $('brightnessValue').value = on ? p.levelOf(level) : p.lightOff

    const effName = on ? (t.effects[light.effect] || '') : ''
    $('effectTag').textContent = effName ? `· ${effName}` : ''

    const powerBtn = $('lightPowerBtn')
    powerBtn.disabled = state.busy
    powerBtn.setAttribute('aria-pressed', String(on))
    powerBtn.title = on ? p.backlightOn : p.backlightOff
    powerBtn.setAttribute('aria-label', powerBtn.title)
  }

  if (hasBt) {
    const bt = d.bt
    const ms = state.btRepeatDraft ?? bt.key_repeat_ms
    const idx = nearestIndex(REPEAT_STEPS, ms)
    const slider = $('repeatSlider')
    slider.disabled = state.busy
    slider.value = String(idx)
    slider.parentElement.style.setProperty('--pct', String(idx / 4))
    $('repeatValue').value = `${ms} ms`

    const toggle = $('btQuickToggle')
    toggle.disabled = state.busy
    const profile = d.profile || 'generic-bt'
    if (profile === 'filco-minila') {
      toggle.textContent = t.escTilde
      toggle.title = t.escTildeTitle
      toggle.setAttribute('aria-pressed', String(Boolean(bt.esc_tilde)))
    } else if (profile === 'v75x-bt') {
      toggle.textContent = t.winLock
      toggle.title = t.winLock
      toggle.setAttribute('aria-pressed', String(Boolean(bt.win_lock)))
    } else if (profile === 'logi-k380' && caps().fn_lock && d.fn_lock != null) {
      toggle.textContent = p.fnLockPill
      toggle.title = t.fnLockTitle
      toggle.setAttribute('aria-pressed', String(Boolean(d.fn_lock)))
    } else {
      toggle.textContent = p.capsCtrl
      toggle.title = t.capsMode
      toggle.setAttribute('aria-pressed', String(bt.caps_mode === 1))
    }
  }
}

function renderSparkline() {
  const d = state.device
  if (!d) return
  const t = T()
  const p = P()
  const all = filterPointsByDevice(state.allPoints, d.id || DEFAULT_DEVICE_ID)
  const lastPoint = all.at(-1)
  const sig = `${state.lang}|${d.id}|${d.profile}|${d.level}|${d.code}|${all.length}|${lastPoint?.t ?? 0}|${lastPoint?.level ?? -1}`
  if (state.sparkSig === sig) return
  state.sparkSig = sig

  const now = Math.max(Date.now(), lastPoint?.t ?? 0)
  const recent24h = all.filter(pt => pt.t >= now - DAY_MS)
  const use7d = recent24h.length < 2 && all.length >= 2
  const series = use7d ? all.filter(pt => pt.t >= now - 7 * DAY_MS) : recent24h
  const rangeLabel = use7d ? t.range7d : t.range24h

  $('sparkTitle').textContent = p.batteryTrend(rangeLabel)
  const svg = $('sparkSvg')
  const plot = $('sparkPlot')
  const empty = $('sparkEmpty')
  const meta = $('sparkMeta')
  const deviceTone = tone(d)
  svg.dataset.tone = deviceTone

  if (d.level == null && series.length < 2) {
    plot.replaceChildren()
    empty.hidden = false
    empty.textContent = d.profile === 'filco-minila'
      ? (d.wireless ? p.filcoTrendEmpty : p.filcoUsbTrendEmpty)
      : d.profile === 'logi-k380'
        ? t.k380BatteryUnreported
        : t.batteryUnreported
    meta.textContent = ''
    meta.dataset.tone = 'muted'
    return
  }

  if (series.length < 2) {
    plot.replaceChildren()
    empty.hidden = false
    empty.textContent = p.waitingTrend
    meta.textContent = d.code === 2 ? t.charging : ''
    meta.dataset.tone = 'muted'
    return
  }

  empty.hidden = true
  const leftHours = d.level != null ? estimate(all)?.remaining : null
  if (d.code === 2) {
    meta.textContent = t.charging
    meta.dataset.tone = ''
  } else if (leftHours) {
    meta.textContent = t.remainingHours(leftHours.toFixed(1))
    meta.dataset.tone = deviceTone === 'low' ? 'low' : ''
  } else {
    meta.textContent = `${series[0].level}% → ${series.at(-1).level}%`
    meta.dataset.tone = deviceTone === 'low' ? 'low' : 'muted'
  }

  // Group nearby samples into smooth curve segments; bridge multi-hour sleep gaps with a faint dashed line.
  const SPARK_GAP_MS = 2 * 3_600_000
  const segments = []
  let cur = []
  for (const pt of series) {
    if (cur.length && pt.t - cur.at(-1).t > SPARK_GAP_MS) {
      segments.push(cur)
      cur = []
    }
    cur.push(pt)
  }
  if (cur.length) segments.push(cur)

  const minT = series[0].t
  const spanT = Math.max(1, series.at(-1).t - minT)
  let minL = 100
  let maxL = 0
  for (const pt of series) {
    if (pt.level < minL) minL = pt.level
    if (pt.level > maxL) maxL = pt.level
  }
  let lo = Math.max(0, Math.floor((minL - 6) / 10) * 10)
  let hi = Math.min(100, Math.ceil((maxL + 6) / 10) * 10)
  if (hi - lo < 20) {
    lo = Math.max(0, Math.min(lo, hi - 20))
    hi = Math.min(100, lo + 20)
  }

  const xOf = ts => +(4 + ((ts - minT) / spanT) * 252).toFixed(1)
  const yOf = lvl => +(30 - ((lvl - lo) / (hi - lo)) * 25).toFixed(1)

  const parts = ['<line class="ref" x1="4" y1="17.5" x2="256" y2="17.5"/>']
  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i]
    if (i > 0) {
      const a = segments[i - 1].at(-1)
      const b = seg[0]
      parts.push(`<line class="bridge" x1="${xOf(a.t)}" y1="${yOf(a.level)}" x2="${xOf(b.t)}" y2="${yOf(b.level)}"/>`)
    }
    if (seg.length === 1) {
      parts.push(`<circle class="dot" cx="${xOf(seg[0].t)}" cy="${yOf(seg[0].level)}" r="2.6"/>`)
      continue
    }
    const coords = seg.map(pt => `${xOf(pt.t)},${yOf(pt.level)}`)
    const lineD = `M${coords.join(' L')}`
    const areaD = `${lineD} L${xOf(seg.at(-1).t)},33 L${xOf(seg[0].t)},33 Z`
    parts.push(`<path class="area" d="${areaD}"/>`)
    parts.push(`<path class="line" d="${lineD}"/>`)
  }
  const last = series.at(-1)
  parts.push(`<circle class="dot" cx="${xOf(last.t)}" cy="${yOf(last.level)}" r="2.8"/>`)
  plot.innerHTML = parts.join('')
}

function render() {
  renderHeader()
  renderControls()
  renderSparkline()
}

function accept(reading) {
  if (!reading?.device) return
  if (Array.isArray(reading.devices) && reading.devices.length) state.devices = reading.devices
  state.device = reading.device
  state.selectedId = reading.device.id
  writePref('neokey.device', reading.device.id)
  if (reading.device.light && reading.device.light.effect !== 20) {
    writePref('neokey.lastEffect', String(reading.device.light.effect))
  }
  if (reading.point) {
    const cutoff = reading.point.t - 90 * DAY_MS
    state.allPoints = state.allPoints.filter(
      pt => pt.t >= cutoff && !(pt.t >= reading.point.t && (pt.device || DEFAULT_DEVICE_ID) === reading.device.id)
    )
    state.allPoints.push(reading.point)
  }
  state.lightDraft = null
  state.btRepeatDraft = null
  state.error = ''
  state.updated = reading.timestamp || Date.now()
}

async function ensureHistory(force = false) {
  if (!force && state.historyLoadedAt && Date.now() - state.historyLoadedAt < 300_000) return
  try {
    state.allPoints = await invoke('history')
    state.historyLoadedAt = Date.now()
  } catch {}
}

async function sync(change = null, refresh = false, targetId = state.selectedId, flashMsg = '') {
  if (state.busy) return
  state.busy = true
  render()
  try {
    const request = change
      ? { product: state.device.product, firmware: state.device.firmware, change }
      : null
    const reading = await invoke('inspect', { deviceId: targetId, request, refresh })
    accept(reading)
    if (flashMsg) flashStatus(flashMsg)
  } catch (err) {
    state.lightDraft = null
    state.btRepeatDraft = null
    if (!change) {
      state.device = null
      state.error = String(err)
    } else {
      flashStatus(String(err))
    }
  } finally {
    state.busy = false
    render()
  }
}

function commitLight(nextLight, msg) {
  const before = state.device?.light
  if (!before || state.busy) return
  state.lightDraft = structuredClone(nextLight)
  sync({ kind: 'light', light: nextLight, before }, false, state.selectedId, msg)
}

function commitBluetooth(nextCfg, msg) {
  const before = state.device?.bt
  if (!before || state.busy) return
  sync({ kind: 'bluetooth', config: nextCfg, before }, false, state.selectedId, msg)
}

async function hydrate(force = false) {
  syncPrefs()
  await ensureHistory(force)
  try {
    const cachedUpd = await invoke('cached_update')
    if (cachedUpd) state.updateInfo = cachedUpd
  } catch {}
  if (!force) {
    try {
      const cached = await invoke('latest_reading')
      if (cached?.Ok) {
        accept(cached.Ok)
      } else if (cached?.Err && !state.device) {
        state.error = String(cached.Err)
      }
    } catch {}
  }
  render()
  if (force || !state.device || Date.now() - state.updated > 15_000) {
    await sync(null, force)
  }
}

function bindEvents() {
  $('deviceBtn').onclick = () => {
    const next = nextDeviceChoice()
    if (!next || state.busy) return
    state.selectedId = next.id
    writePref('neokey.device', next.id)
    sync(null, true, next.id)
  }

  for (const mac of [false, true]) {
    $(mac ? 'macBtn' : 'winBtn').onclick = () => {
      const d = state.device
      if (!d || state.busy || !caps().mode || d.mac === mac) return
      const msg = T().switchedMode(mac)
      if (d.bt) commitBluetooth({ ...d.bt, mac }, msg)
      else sync({ kind: 'mode', mac, before: Boolean(d.mac) }, false, state.selectedId, msg)
    }
  }

  $('rateGroup').onclick = e => {
    const btn = e.target.closest('button[data-rate]')
    const d = state.device
    if (!btn || !d || state.busy || !caps().rate || d.rate == null) return
    const nextRate = Number(btn.dataset.rate)
    if (nextRate === d.rate) return
    sync({ kind: 'setting', field: 'rate', before: Number(d.rate), value: nextRate }, false, state.selectedId, P().rateSet(nextRate))
  }

  $('brightnessSlider').oninput = e => {
    const base = state.device?.light
    if (!base) return
    const level = +e.target.value
    const effect = base.effect === 20 && level > 0
      ? (Number(readPref('neokey.lastEffect', '1')) || 1)
      : base.effect
    state.lightDraft = { ...base, effect, brightness: level }
    renderControls()
  }
  $('brightnessSlider').onchange = () => {
    const d = state.device
    if (!d?.light || !state.lightDraft) return
    commitLight(state.lightDraft, P().brightnessSet(state.lightDraft.brightness))
  }

  $('lightPowerBtn').onclick = () => {
    const base = state.device?.light
    if (!base || state.busy) return
    const turningOn = base.effect === 20
    const nextLight = turningOn
      ? {
          ...base,
          effect: Number(readPref('neokey.lastEffect', '1')) || 1,
          brightness: base.brightness === 0 ? 2 : base.brightness
        }
      : { ...base, effect: 20 }
    commitLight(nextLight, P().backlightToggled(turningOn))
  }

  $('repeatSlider').oninput = e => {
    if (!state.device?.bt) return
    state.btRepeatDraft = REPEAT_STEPS[+e.target.value]
    renderControls()
  }
  $('repeatSlider').onchange = () => {
    const bt = state.device?.bt
    if (!bt || state.btRepeatDraft == null || state.btRepeatDraft === bt.key_repeat_ms) return
    const ms = state.btRepeatDraft
    commitBluetooth({ ...bt, key_repeat_ms: ms }, P().repeatSet(ms))
  }

  $('btQuickToggle').onclick = () => {
    const d = state.device
    if (!d?.bt || state.busy) return
    const bt = d.bt
    const t = T()
    const p = P()
    const profile = d.profile || 'generic-bt'
    if (profile === 'filco-minila') {
      const next = !bt.esc_tilde
      commitBluetooth({ ...bt, esc_tilde: next }, p.toggleUpdated(t.escTilde, next))
    } else if (profile === 'v75x-bt') {
      const next = !bt.win_lock
      commitBluetooth({ ...bt, win_lock: next }, p.toggleUpdated(t.winLock, next))
    } else if (profile === 'logi-k380' && caps().fn_lock && d.fn_lock != null) {
      const next = !d.fn_lock
      sync({ kind: 'fnlock', enabled: next, before: Boolean(d.fn_lock) }, false, state.selectedId, p.fnLockToggled(next))
    } else {
      const next = bt.caps_mode === 1 ? 0 : 1
      commitBluetooth({ ...bt, caps_mode: next }, p.toggleUpdated(p.capsCtrl, next === 1))
    }
  }

  $('retryBtn').onclick = () => sync(null, true)
  $('openMainBtn').onclick = () => invoke(state.updateInfo?.available ? 'open_main_update' : 'open_main')
  $('quitBtn').onclick = () => invoke('exit_app')

  document.addEventListener('keydown', e => {
    if (e.key === 'Escape') {
      e.preventDefault()
      invoke('hide_popover')
    }
  })
}

async function start() {
  document.documentElement.classList.toggle('macos', isMacOS)
  syncPrefs()
  bindEvents()
  render()

  await window.__TAURI__.event.listen('keyboard-sample', ({ payload }) => {
    if (document.hidden || state.busy) return
    if (payload?.Ok) accept(payload.Ok)
    else if (payload?.Err) {
      state.device = null
      state.error = String(payload.Err)
    }
    render()
  })

  await window.__TAURI__.event.listen('popover-shown', () => {
    hydrate(false)
  })

  await window.__TAURI__.event.listen('glass-changed', ({ payload }) => {
    if (typeof payload === 'string') {
      state.glass = payload
      document.documentElement.dataset.glass = payload
    }
  })

  await window.__TAURI__.event.listen('update-available', ({ payload }) => {
    if (payload) {
      state.updateInfo = payload
      renderControls()
    }
  })

  await hydrate(false)
}

start()
