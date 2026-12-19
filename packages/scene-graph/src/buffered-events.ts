import { createNanoEvents, type Emitter } from 'nanoevents'

import type { SceneGraphEvents } from './types'

export class CommittedGraphEventError extends AggregateError {
  readonly committed = true

  constructor(errors: readonly unknown[]) {
    super(errors, 'Committed graph event delivery failed')
    this.name = 'CommittedGraphEventError'
  }
}

/** Stable emitter identity with synchronous, nestable event buffering. */
export class BufferedSceneEmitter implements Emitter<SceneGraphEvents> {
  private readonly delegate = createNanoEvents<SceneGraphEvents>()
  private readonly buffers: Array<Array<() => void>> = []

  get events(): Emitter<SceneGraphEvents>['events'] {
    return this.delegate.events
  }

  set events(events: Emitter<SceneGraphEvents>['events']) {
    this.delegate.events = events
  }

  on<K extends keyof SceneGraphEvents>(event: K, listener: SceneGraphEvents[K]) {
    return this.delegate.on(event, listener)
  }

  private hasListeners(event: keyof SceneGraphEvents): boolean {
    const events = this.delegate.events as Partial<Record<keyof SceneGraphEvents, unknown[]>>
    return (events[event]?.length ?? 0) > 0
  }

  emit<K extends keyof SceneGraphEvents>(event: K, ...args: Parameters<SceneGraphEvents[K]>): void {
    // Most page loads run with no event listeners, such as a CLI or worker opening a file: an
    // event nobody hears queues no closure for every layer the load creates.
    if (!this.hasListeners(event)) return
    const length = this.buffers.length
    if (length > 0) this.buffers[length - 1]?.push(() => this.delegate.emit(event, ...args))
    else this.delegate.emit(event, ...args)
  }

  /** Buffers events, not mutations. Callers own rollback if the action throws. */
  batch<T>(action: () => T): T {
    const pending: Array<() => void> = []
    this.buffers.push(pending)
    let result: T
    try {
      result = action()
    } catch (error) {
      this.buffers.pop()
      throw error
    }
    this.buffers.pop()
    const outer = this.buffers.at(-1)
    // One edit can publish more events than an engine takes arguments.
    if (outer) for (const publish of pending) outer.push(publish)
    else {
      const errors: unknown[] = []
      for (const publish of pending) {
        try {
          publish()
        } catch (error) {
          errors.push(error)
        }
      }
      if (errors.length) throw new CommittedGraphEventError(errors)
    }
    return result
  }
}
