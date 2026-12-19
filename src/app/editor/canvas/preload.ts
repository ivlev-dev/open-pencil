// Starts CanvasKit's Wasm download before the app bundle loads, so `getCanvasKit()` finds the
// binary already arriving when `boot()` asks for it. A fetch preload keeps the response in the
// browser for CanvasKit's own streaming fetch to consume and compile. Kept apart from
// `canvaskit.ts` so this early import pulls only the asset URL, not the runtime-assets setup that
// module performs.
import wasmURL from '@open-pencil/canvaskit/dist/canvaskit.wasm?url'

const link = document.createElement('link')
link.rel = 'preload'
link.as = 'fetch'
link.crossOrigin = 'anonymous'
link.href = wasmURL
document.head.append(link)
