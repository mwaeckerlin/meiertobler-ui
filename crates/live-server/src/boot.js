const opening = document.getElementById('startup')
const status = document.getElementById('startup-status')
const retry = opening.querySelector('form')
const labels = JSON.parse(document.getElementById('startup-languages').textContent)
let savedLanguage
try {
  savedLanguage = localStorage.getItem(opening.dataset.languageKey)
} catch {
  // Browsers can block access to local storage.
}
const language = [savedLanguage, ...(navigator.languages || []), navigator.language]
  .filter(Boolean).map(code => code.toLowerCase().split(/[-_]/)[0])
  .find(code => Object.hasOwn(labels, code)) || 'de'
document.documentElement.lang = language
status.textContent = labels[language].loading
retry.querySelector('button').textContent = labels[language].retry
retry.addEventListener('submit', event => {
  event.preventDefault()
  location.reload()
})

try {
  const { default: init } = await import('./pkg/frontend.js')
  await init({ module_or_path: new URL('./pkg/frontend_bg.wasm', import.meta.url) })
} catch (error) {
  opening.dataset.state = 'failed'
  status.setAttribute('role', 'alert')
  status.textContent = labels[language].failed
  console.error(error)
}
