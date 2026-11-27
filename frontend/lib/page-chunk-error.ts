/**
 * A page's code that did not arrive: its chunk failed to load (a deploy replaced it, the network
 * dropped it). The router keeps the failed load of that route for the session (React Router caches
 * a route's `lazy` promise, rejected too), so only a reload of the site asks for it again; the error
 * page says so and offers one (polish 2026-11-26, the independent reading A4).
 */
export class PageChunkError extends Error {
  /** What the browser said of the failed load. */
  readonly loadError: unknown;

  constructor(loadError: unknown) {
    super(
      `a part of this page did not load: ${loadError instanceof Error ? loadError.message : String(loadError)}`
    );
    this.name = 'PageChunkError';
    this.loadError = loadError;
  }
}

/** `load`, its failure said as a page chunk's. */
export function pageChunk<T>(load: () => Promise<T>): () => Promise<T> {
  return () =>
    load().catch((error: unknown) => {
      throw new PageChunkError(error);
    });
}
