interface FontData {
  family: string
  fullName: string
  postscriptName: string
  style: string
  blob(): Promise<Blob>
}

interface Window {
  queryLocalFonts?(): Promise<FontData[]>
}

declare module '*?raw' {
  const content: string
  export default content
}

/** A file a Vite build serves and emits, as its URL (`runtime-assets/install.ts`). */
declare module '*?url' {
  const url: string
  export default url
}
