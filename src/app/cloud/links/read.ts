import { parseCloudLinkPath } from '@open-pencil/cloud/contract'

/** An invitation, `/invitations/:id#token`, or a document shared by link, `/share/:id#secret`. */
export type CloudLink = {
  kind: 'invitations' | 'share'
  id: string
  server: string
  secret: string
}

/** A document's member link, `/documents/:id`, on its server, with an optional version or comment. */
export type CloudDocumentLink = {
  documentId: string
  server: string
  versionId: string | null
  threadId?: string | null
}

/** A gallery document link, `/community/:id`, on its server. */
export type CloudCommunityLink = CloudDocumentLink

/** The Cloud link a web address carries, if it is one; its server is the address's own. */
export function readCloudLink(url: URL): CloudLink | null {
  const path = parseCloudLinkPath(url.pathname)
  const secret = url.hash.slice(1)
  if (!path || path.kind === 'documents' || path.kind === 'community' || !secret) return null
  return { kind: path.kind, id: path.id, server: url.origin, secret }
}

/** The document link a web address carries, if it is one; its server is the address's own. */
export function readCloudDocumentLink(url: URL): CloudDocumentLink | null {
  const path = parseCloudLinkPath(url.pathname)
  if (path?.kind !== 'documents') return null
  return {
    documentId: path.id,
    server: url.origin,
    versionId: url.searchParams.get('version'),
    threadId: url.searchParams.get('comment')
  }
}

/** The gallery link a web address carries, if it is one; its server is the address's own. */
export function readCloudCommunityLink(url: URL): CloudCommunityLink | null {
  const path = parseCloudLinkPath(url.pathname)
  if (path?.kind !== 'community') return null
  return { documentId: path.id, server: url.origin, versionId: url.searchParams.get('version') }
}
