import type {
  CollabAction,
  CollabActionReceiver,
  CollabMediaTransport,
  CollabRoomTransport,
  JoinCollabRoom
} from '@open-pencil/collab'

import { appRuntimeConfig } from '@/app/runtime/config'

import { joinTestCollabRoom } from './test'

const TRYSTERO_DISCOVERY_MS = 12_000

/** Loads the peer-to-peer transport only when a room opens, not with every editor screen. */
function lazyTrysteroTransport(roomId: string): CollabRoomTransport {
  let real: CollabRoomTransport | null = null
  let disposed = false
  const pendingSends: { namespace: string; data: Uint8Array; peerId?: string }[] = []
  const pendingHandlers = new Map<string, CollabActionReceiver>()
  const realSenders = new Map<string, (data: Uint8Array, peerId?: string) => void>()
  const joinHandlers = new Set<(peerId: string) => void>()
  const leaveHandlers = new Set<(peerId: string) => void>()
  const pendingMedia: (() => void)[] = []
  let peerTrackHandler: ((track: MediaStreamTrack, peerId: string) => void) | null = null

  const media: CollabMediaTransport = {
    addTrack(track, stream, peerId) {
      if (real?.media) real.media.addTrack(track, stream, peerId)
      else pendingMedia.push(() => real?.media?.addTrack(track, stream, peerId))
    },
    removeTrack(track, peerId) {
      if (real?.media) real.media.removeTrack(track, peerId)
      else pendingMedia.push(() => real?.media?.removeTrack(track, peerId))
    },
    replaceTrack(previous, next, peerId) {
      if (real?.media) real.media.replaceTrack(previous, next, peerId)
      else pendingMedia.push(() => real?.media?.replaceTrack(previous, next, peerId))
    },
    onPeerTrack(handler) {
      peerTrackHandler = handler
    },
    connection(peerId) {
      return real?.media?.connection(peerId)
    }
  }

  function makeAction(namespace: string): CollabAction {
    if (real) return real.makeAction(namespace)
    return [
      (data, peerId) => {
        const sender = realSenders.get(namespace)
        if (sender) sender(data, peerId)
        else pendingSends.push({ namespace, data: data.slice(), peerId })
      },
      (handler) => {
        if (pendingHandlers.has(namespace)) {
          throw new Error(`Collaboration action ${namespace} is already registered`)
        }
        pendingHandlers.set(namespace, handler)
      }
    ]
  }

  void import('./trystero')
    .then(({ joinTrysteroCollabRoom }) => {
      if (disposed) return undefined
      const transport = joinTrysteroCollabRoom(roomId)
      real = transport
      transport.onPeerJoin((peerId) => {
        for (const handler of joinHandlers) handler(peerId)
      })
      transport.onPeerLeave((peerId) => {
        for (const handler of leaveHandlers) handler(peerId)
      })
      if (transport.media) {
        transport.media.onPeerTrack((track, peerId) => peerTrackHandler?.(track, peerId))
      }
      for (const queued of pendingMedia.splice(0)) queued()
      for (const [namespace, handler] of pendingHandlers) {
        const [send, receive] = transport.makeAction(namespace)
        realSenders.set(namespace, send)
        receive(handler)
      }
      for (const { namespace, data, peerId } of pendingSends.splice(0)) {
        realSenders.get(namespace)?.(data, peerId)
      }
      return undefined
    })
    .catch((error: unknown) => {
      console.error('[Collab] Could not load the peer-to-peer transport', error)
    })

  return {
    makeAction,
    onPeerJoin(handler) {
      joinHandlers.add(handler)
    },
    onPeerLeave(handler) {
      leaveHandlers.add(handler)
    },
    signalingConnected: () => real?.signalingConnected() ?? false,
    discoveryMs: TRYSTERO_DISCOVERY_MS,
    media,
    leave() {
      disposed = true
      return real ? real.leave() : Promise.resolve()
    }
  }
}

function usesTestTransport(): boolean {
  return import.meta.env.DEV && appRuntimeConfig.collaborationTransport === 'test'
}

export const joinCollabRoom: JoinCollabRoom = (roomId) =>
  usesTestTransport() ? joinTestCollabRoom(roomId) : lazyTrysteroTransport(roomId)
