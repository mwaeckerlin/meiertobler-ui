import init from './pkg/frontend.js'

init({ module_or_path: new URL('./pkg/frontend_bg.wasm', import.meta.url) })
