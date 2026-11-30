import { BTC_CKB_WORDS } from '@/lib/composition-words';
import { COMPOSITION_SENTENCES } from '@/components/asset/object-hero';

// Polish lane D6, D6-2 (board 12, ask 2, ruled as recommended): the BTC+CKB tier is said in one set
// of words, from one source: the record lives in a CKB cell, which names its image on Bitcoin. The
// object page's sentence, a collection's lede and an address's holdings caption each said it their
// own way ("its image in a Bitcoin inscription", "its picture in a Bitcoin inscription", "pictures in
// Bitcoin inscriptions"): a picture in one inscription, which the page cannot check against Bitcoin,
// and untrue where a decoder draws the picture from two.
describe('the BTC+CKB tier’s words, one source', () => {
  it('says the record lives in a CKB cell, which names its image on Bitcoin: one object, many', () => {
    expect(BTC_CKB_WORDS.one).toBe(
      'its record lives in a CKB cell, which names its image on Bitcoin'
    );
    expect(BTC_CKB_WORDS.many).toBe(
      'records live in CKB cells, which name their images on Bitcoin'
    );
    // a set that holds Pure CKB objects too: their images live in CKB cells, the rest are named
    // on Bitcoin
    expect(BTC_CKB_WORDS.besidePureCkb).toBe(
      'records live in CKB cells; their images do too, or are named on Bitcoin'
    );
  });

  it('counts no inscription and says no picture is in one', () => {
    for (const words of Object.values(BTC_CKB_WORDS))
      expect(words).not.toMatch(/inscription|picture|on-chain|verifiable|\d/i);
  });

  it('is the object page’s sentence, as one sentence', () => {
    expect(COMPOSITION_SENTENCES.btc_ckb).toBe(
      'Its record lives in a CKB cell, which names its image on Bitcoin.'
    );
    expect(COMPOSITION_SENTENCES.btc_ckb.toLowerCase()).toBe(`${BTC_CKB_WORDS.one}.`.toLowerCase());
  });
});
