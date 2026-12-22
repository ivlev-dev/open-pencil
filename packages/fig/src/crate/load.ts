import { DEADLINE_MS } from '@open-pencil/std/timing'

/**
 * Where the crate's module (`fig.wasm`) loads from. By default it is read beside this package,
 * as Node and Bun resolve it; a host that serves it elsewhere, such as a bundled app or worker,
 * points here instead.
 */
export type FigCrateLocator = () => string

/** Whether the crate may run; `off` always leaves the TypeScript reader to do the work. */
export type FigCrateMode = 'auto' | 'off'

/** The raw exports of `packages/fig/crate/src/wasm.rs`. */
export interface FigCrateExports {
  memory: WebAssembly.Memory
  alloc(length: number): number
  open_manifest(pointer: number, length: number): number
  error(): number
  error_length(): number
  manifest_rows(): number
  manifest_strings(): number
  manifest_strings_length(): number
  close(): void
}

let locator: FigCrateLocator = () => import.meta.resolve('@open-pencil/fig/wasm/fig.wasm')

let mode: FigCrateMode = 'auto'
let compiling: Promise<WebAssembly.Module> | null = null

/**
 * How long a remote module may take to arrive, so a request that never settles cannot hold every
 * later load waiting on it; a failed load is retried by the next caller.
 */
const MODULE_LOAD_TIMEOUT_MS = DEADLINE_MS.transfer

/** Points the crate at the host's copy of its module. Call before the first read. */
export function setFigCrateLocator(locate: FigCrateLocator): void {
  locator = locate
  compiling = null
}

/** The URL the crate's module is read from on this thread, when this host can resolve one. */
export function figCrateLocator(): string | undefined {
  try {
    return locator()
  } catch {
    // A host without package resolution, such as a bundled worker, receives its locator from the
    // main thread instead.
    return undefined
  }
}

/** Enables or turns off the crate for this thread; a failed load still falls back either way. */
export function setFigCrateMode(next: FigCrateMode): void {
  mode = next
}

export function figCrateMode(): FigCrateMode {
  return mode
}

async function readModule(url: string): Promise<ArrayBuffer> {
  if (!url.startsWith('file:')) {
    const response = await fetch(url, { signal: AbortSignal.timeout(MODULE_LOAD_TIMEOUT_MS) })
    if (!response.ok) throw new Error(`fig.wasm failed to load from ${url}: ${response.status}`)
    return response.arrayBuffer()
  }
  const { readFile } = await import(/* @vite-ignore */ 'node:fs/promises')
  const file = await readFile(new URL(url)).catch((error: unknown) => {
    throw new Error(
      `fig.wasm is missing at ${url}; build it with bun run build:wasm in packages/fig`,
      { cause: error }
    )
  })
  return file.buffer.slice(file.byteOffset, file.byteOffset + file.byteLength)
}

/** The crate's module, read and compiled once per thread; a failed load is retried next call. */
export function loadFigCrateModule(): Promise<WebAssembly.Module> {
  if (compiling) return compiling
  const compile = readModule(locator()).then((bytes) => WebAssembly.compile(bytes))
  compiling = compile
  compile.catch(() => {
    if (compiling === compile) compiling = null
  })
  return compile
}

function isFigCrateExports(
  value: WebAssembly.Exports
): value is WebAssembly.Exports & FigCrateExports {
  return (
    value.memory instanceof WebAssembly.Memory &&
    typeof value.alloc === 'function' &&
    typeof value.open_manifest === 'function' &&
    typeof value.close === 'function'
  )
}

/** One instance of the cached module, for a single read of its own. */
export async function instantiateFigCrate(): Promise<FigCrateExports> {
  const instance = await WebAssembly.instantiate(await loadFigCrateModule(), {})
  if (!isFigCrateExports(instance.exports))
    throw new Error('fig.wasm does not export the .fig crate')
  return instance.exports
}
