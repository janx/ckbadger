/**
 * Where a BTC+CKB object's parts are, in words: the tier's one source (polish lane D6, D6-2; board
 * 12, ask 2, ruled as recommended). Its record lives in a CKB cell, which names its image on Bitcoin:
 * what the page knows. It counts no inscription (one object's picture is one inscription, another's
 * is drawn by its decoder from two: the picture's plate says which) and does not say the picture is
 * in one, which the page cannot check against Bitcoin (a txid does not cover the witness the picture
 * is in). Three places say it, each in its form, and read it here: the object page's sentence beside
 * the picture (`COMPOSITION_SENTENCES`, one object), a collection's lede where every object is
 * BTC+CKB (one object: "every object is BTC+CKB: its record lives …"), and the composition set's
 * caption on an address's holdings (many objects; beside Pure CKB objects, whose images live in CKB
 * cells too). They said "its image in a Bitcoin inscription", "its picture in a Bitcoin
 * inscription" and "pictures in (CKB cells or) Bitcoin inscriptions". A tier whose image is in CKB
 * cells keeps its own words where it stands alone.
 */
export const BTC_CKB_WORDS = {
  /** One object. */
  one: 'its record lives in a CKB cell, which names its image on Bitcoin',
  /** Many objects, every one BTC+CKB. */
  many: 'records live in CKB cells, which name their images on Bitcoin',
  /** Many objects, BTC+CKB and Pure CKB both: the Pure CKB images live in CKB cells too. */
  besidePureCkb: 'records live in CKB cells; their images do too, or are named on Bitcoin',
} as const;
