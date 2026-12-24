// Battery level over time: one series, so there is no legend. The crosshair is the hover layer.
import { isGap, pointTransport } from './model.mjs'

const minute = 60_000
const day = 1440 * minute
const pad = n => String(n).padStart(2, '0')

export const clock = t => {
  const d = new Date(t)
  return pad(d.getHours()) + ':' + pad(d.getMinutes())
}

const date = t => {
  const d = new Date(t)
  return `${pad(d.getMonth() + 1)}/${pad(d.getDate())}`
}

// "14:02", or "12/22 14:02" when the day differs from `other`.
export function stamp(t, other) {
  const d = new Date(t), o = other && new Date(other)
  const sameDay = o && d.getMonth() === o.getMonth() && d.getDate() === o.getDate()
  return (sameDay ? '' : `${date(t)} `) + clock(t)
}

const steps = [5, 10, 15, 30, 60, 120, 180, 360, 720, 1440, 2880, 10080, 20160]

// About one label per 96px, snapped to round times. Steps are in minutes.
export function ticks(start, end, width) {
  const step = steps.find(m => end - start <= Math.max(2, width / 96) * m * minute)
  if (!step) return []
  const first = new Date(start)
  if (step < 60) first.setMinutes(Math.ceil(first.getMinutes() / step) * step, 0, 0)
  else if (step < 1440) first.setHours(Math.ceil(first.getHours() / (step / 60)) * (step / 60), 0, 0, 0)
  else first.setHours(0, 0, 0, 0)
  const found = []
  let t = +first
  while (t < start) t += step * minute
  for (; t <= end; t += step * minute) found.push({ t, date: step >= 1440 })
  return found
}

const views = new WeakMap()

export function batteryChart(figure, points, days, options = {}) {
  if (!views.has(figure)) views.set(figure, create(figure))
  const opts = typeof options === 'string' ? { emptyText: options } : options
  views.get(figure).draw(points, days, opts)
}

function create(figure) {
  const svg = figure.querySelector('svg'), plot = figure.querySelector('.plot')
  const cursor = figure.querySelector('.cursor'), ring = figure.querySelector('.cursor-dot')
  const tip = figure.querySelector('.tip'), live = figure.querySelector('output')
  // Room for the "100%" labels on the right and the time labels below.
  const edge = { left: 5, right: 42, top: 12, bottom: 28 }
  let points = [], days = 1, opts = {}, visible = [], from = 0, span = 1, active = -1

  const X = t => edge.left + ((t - from) / span) * (svg.clientWidth - edge.left - edge.right)
  const Y = level => svg.clientHeight - edge.bottom - (level / 100) * (svg.clientHeight - edge.top - edge.bottom)
  const dot = (p, r) => `<circle class="dot" cx="${X(p.t)}" cy="${Y(p.level)}" r="${r}"/>`

  function draw(next, range, nextOpts = {}) {
    points = next
    days = range
    opts = nextOpts
    const { width: w, height: h } = svg.getBoundingClientRect()
    if (!w) return
    svg.setAttribute('viewBox', `0 0 ${w} ${h}`)
    const x1 = w - edge.right, y1 = h - edge.bottom, now = Date.now()
    cursor.setAttribute('y1', edge.top)
    cursor.setAttribute('y2', y1)
    // Show the selected range, or less when the history is shorter than that.
    const covered = points.length ? Math.max(15 * minute, now - points[0].t) : 15 * minute
    span = Math.min(days * day, covered)
    from = now - span
    visible = points.filter(p => p.t >= from)

    let html = ''
    for (const level of [100, 50, 0])
      html += `<line class="grid" x1="${edge.left}" x2="${x1}" y1="${Y(level)}" y2="${Y(level)}"/>` +
        `<text x="${x1 + 8}" y="${Y(level) + 4}">${level}%</text>`
    for (const tick of ticks(from, now, x1 - edge.left)) {
      const x = X(tick.t)
      if (x < edge.left + 16 || x > x1 - 4) continue
      html += `<text x="${x}" y="${h - 7}" text-anchor="middle">${tick.date ? date(tick.t) : clock(tick.t)}</text>`
    }
    // Samples are only joined while the keyboard stayed connected.
    const parts = []
    for (const p of visible) {
      if (isGap(parts.at(-1)?.at(-1), p)) parts.push([])
      parts.at(-1).push(p)
    }
    const sparse = visible.length <= 8
    for (const list of parts) {
      if (list.length > 1) {
        const line = 'M' + list.map(p => `${X(p.t)},${Y(p.level)}`).join(' L')
        html += `<path class="area" d="${line} V${y1} H${X(list[0].t)} Z"/><path class="line" d="${line}"/>`
      }
      // Keep isolated readings visible even when the rest of the plot is dense.
      for (const p of sparse || list.length === 1 ? list : [list.at(-1)]) html += dot(p, p === visible.at(-1) ? 4.5 : 3)
    }
    // A single sample has no trend to show yet.
    const hint = message => `<text class="empty" x="${w / 2}" y="${(edge.top + y1) / 2}" text-anchor="middle">${message}</text>`
    if (!visible.length) html = hint(opts.emptyText || '暂无数据')
    else if (visible.length === 1) html += hint(opts.waitingText || '等待下次采样')
    plot.innerHTML = html

    const levels = visible.map(p => p.level)
    svg.setAttribute('aria-label', visible.length
      ? `最近${days === 1 ? ' 24 小时' : ` ${days} 天`}的电量：最低 ${Math.min(...levels)}%，最高 ${Math.max(...levels)}%，共 ${visible.length} 次采样。按左右方向键逐次查看。`
      : '所选时间内没有电量记录。')
    activate(active)
  }

  function activate(index) {
    active = index
    const p = visible[index]
    figure.classList.toggle('active', !!p)
    tip.hidden = !p
    if (!p) {
      live.value = ''
      return
    }
    const x = X(p.t), y = Y(p.level)
    cursor.setAttribute('x1', x)
    cursor.setAttribute('x2', x)
    ring.setAttribute('cx', x)
    ring.setAttribute('cy', y)
    const rawLink = pointTransport(p)
    const link = opts.formatTransport ? opts.formatTransport(rawLink) : rawLink
    tip.replaceChildren(
      Object.assign(document.createElement('b'), { textContent: `${p.level}%` }),
      Object.assign(document.createElement('span'), { textContent: `${stamp(p.t)} · ${link}` })
    )
    const bounds = figure.getBoundingClientRect()
    const plotBounds = svg.getBoundingClientRect()
    const offsetX = plotBounds.left - bounds.left - figure.clientLeft
    const offsetY = plotBounds.top - bounds.top - figure.clientTop
    tip.style.left = `${offsetX + Math.max(0, Math.min(svg.clientWidth - tip.offsetWidth, x - tip.offsetWidth / 2))}px`
    // Above the sample, or below it when it sits too close to the top of the plot.
    const above = y - tip.offsetHeight - 16
    tip.style.top = `${offsetY + (above < 0 ? y + 16 : above)}px`
    live.value = `${stamp(p.t)}，电量 ${p.level}%，${link}`
  }

  function nearest(clientX) {
    const x = clientX - svg.getBoundingClientRect().left
    return visible.reduce((best, p, i) => Math.abs(X(p.t) - x) < Math.abs(X(visible[best].t) - x) ? i : best, 0)
  }

  svg.onpointermove = e => visible.length && activate(nearest(e.clientX))
  svg.onpointerleave = () => activate(-1)
  figure.onblur = () => activate(-1)
  figure.onkeydown = e => {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key]
    if (step) activate(Math.min(visible.length - 1, Math.max(0, active + step)))
    else if (e.key === 'Home') activate(0)
    else if (e.key === 'End') activate(visible.length - 1)
    else if (e.key === 'Escape') activate(-1)
    else return
    e.preventDefault()
  }
  new ResizeObserver(() => draw(points, days, opts)).observe(figure)

  return { draw }
}
