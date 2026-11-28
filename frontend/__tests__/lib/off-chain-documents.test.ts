import { readFileSync } from 'node:fs';
import { join } from 'node:path';

// Fix round (READ-M M12): the document says what a click tells the host, not only what the page
// withholds (no referrer, no credentials, no cache): the reader's network address, what it asks
// for, and, for an inscription's cross-origin read, this site's Origin.
describe('the object document on a click that reads a picture from another host', () => {
  const text = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'OBJECT_SYSTEM.md'), 'utf8');
  it('says what the host learns from the click', () => {
    const said = text.replace(/\s+/g, ' ');
    expect(said).toMatch(/What the host learns from a click: the reader's network address/);
    expect(said).toMatch(/this site's `Origin`/);
    expect(said).toMatch(/cookies/);
  });
});
