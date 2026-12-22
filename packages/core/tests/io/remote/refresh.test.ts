import { describe, expect, test } from 'bun:test'

import { immediateRefresh } from '#core/io/remote/refresh'

const BASE = 'https://pages.example.test/'
const page = (content: string) =>
  `<!doctype html><html><head><meta http-equiv="Refresh" content="${content}"></head><body></body></html>`

describe('immediateRefresh', () => {
  test('reads where a page sends a browser at once, however the URL is written', async () => {
    expect(
      (await immediateRefresh(page('0; url=https://docs.example.test/pages'), BASE))?.href
    ).toBe('https://docs.example.test/pages')
    expect((await immediateRefresh(page("0;URL='/moved'"), BASE))?.href).toBe(
      'https://pages.example.test/moved'
    )
    expect((await immediateRefresh(page('0, next.html'), BASE))?.href).toBe(
      'https://pages.example.test/next.html'
    )
  })

  test('resolves the target against the page’s own base address', async () => {
    const html = `<head><base href="/docs/"><meta http-equiv="refresh" content="0;url=next.html"></head>`
    expect((await immediateRefresh(html, 'https://pages.example.test/start'))?.href).toBe(
      'https://pages.example.test/docs/next.html'
    )
  })

  test('leaves a page that refreshes later, reloads itself, or has no refresh', async () => {
    expect(await immediateRefresh(page('5; url=/later'), BASE)).toBeNull()
    expect(await immediateRefresh(page('0'), BASE)).toBeNull()
    expect(await immediateRefresh('<p>Plain page</p>', BASE)).toBeNull()
  })
})
