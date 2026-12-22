/** The most pages one search returns. */
export const MAX_WEB_SEARCH_RESULTS = 10
/** The longest query a search takes, in characters. */
export const MAX_WEB_SEARCH_QUERY_LENGTH = 1_000

/** One page a search found, with the part of its text that answers the query. */
export interface WebSearchResult {
  url: string
  title: string
  publishedAt: string | null
  author: string | null
  text: string
}

/** Where searches go: the person's own key, or the Cloud plan that pays for the model. */
export interface WebSearchProvider {
  search(request: { query: string; numResults: number }): Promise<{ results: WebSearchResult[] }>
}

/** A search the provider refused for a reason the model should pass on to the person. */
export class WebSearchRefusedError extends Error {
  override readonly name = 'WebSearchRefusedError'
}
