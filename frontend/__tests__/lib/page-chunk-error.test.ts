import { describe, expect, it } from 'vitest';
import { PageChunkError, pageChunk } from '@/lib/page-chunk-error';

describe('a page chunk that did not load (the independent reading A4)', () => {
  it('says the failed load as a part of the page that did not load, keeping what the browser said', async () => {
    const browser = new TypeError('Failed to fetch dynamically imported module: /assets/page-x.js');
    const load = pageChunk(() => Promise.reject(browser));
    const error = await load().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(PageChunkError);
    expect((error as PageChunkError).message).toBe(
      'a part of this page did not load: Failed to fetch dynamically imported module: /assets/page-x.js'
    );
    expect((error as PageChunkError).loadError).toBe(browser);
  });

  it('passes a load that arrived through untouched', async () => {
    const module = { default: () => null };
    await expect(pageChunk(() => Promise.resolve(module))()).resolves.toBe(module);
  });
});
