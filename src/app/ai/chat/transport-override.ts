import type { ChatTransport, UIMessage } from 'ai'

type ChatTransportFactory = () => ChatTransport<UIMessage>

let override: ChatTransportFactory | null = null
const listeners = new Set<(factory: ChatTransportFactory | null) => void>()

/** The transport tests or a host make every document chat use, or null for the real ones. */
export function chatTransportOverride(): ChatTransportFactory | null {
  return override
}

/** Has every document's chat, open now or later, use `factory`'s transport; null restores them. */
export function setChatTransportOverride(factory: ChatTransportFactory | null): void {
  override = factory
  for (const listener of listeners) listener(factory)
}

/** Follows transport overrides, so open chats switch to the new factory at once. */
export function watchChatTransportOverride(
  listener: (factory: ChatTransportFactory | null) => void
): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
