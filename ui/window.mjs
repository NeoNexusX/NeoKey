// Windows draws its own buttons. Both Windows and macOS use the header as a drag region.
// Whether the window is frontmost is reported by the Rust side (see main.rs), not by DOM focus.
const CLICKABLE = new Set(['A', 'BUTTON', 'INPUT', 'SELECT', 'TEXTAREA', 'LABEL', 'SUMMARY'])
const ROLES = new Set(['button', 'link', 'menuitem', 'tab', 'checkbox', 'radio', 'switch', 'option'])

// Elements marked data-drag move the window when pressed directly; data-drag="deep"
// also covers everything inside them, as long as it is not itself a control.
function draggable(target) {
  for (let el = target; el; el = el.parentElement) {
    const mode = el.getAttribute('data-drag')
    if (mode === 'false') return false
    if (mode === 'deep') return true
    if (mode !== null) return el === target
    if (CLICKABLE.has(el.tagName) || ROLES.has(el.getAttribute('role'))) return false
  }
  return false
}

export function installWindowChrome(invoke) {
  const frameless = /Windows NT/.test(navigator.userAgent)
  const macOS = /Macintosh/.test(navigator.userAgent)
  document.documentElement.classList.toggle('macos', macOS)
  document.documentElement.classList.toggle('frameless', frameless)
  if (frameless) {
    for (const button of document.querySelectorAll('[data-window]'))
      button.onclick = () => invoke('window_action', { action: button.dataset.window })
    invoke('window_is_focused').then(focused => document.documentElement.classList.toggle('inactive', !focused))
  } else if (!macOS) return

  document.addEventListener('mousedown', event => {
    // The second press of a double-click zooms instead of dragging.
    if (event.button !== 0 || (event.detail !== 1 && event.detail !== 2) || !draggable(event.target)) return
    event.preventDefault()
    invoke('window_action', { action: event.detail === 2 ? 'zoom' : 'drag' })
  })
}
