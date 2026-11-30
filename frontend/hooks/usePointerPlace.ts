'use client';

import { useRef } from 'react';

/** A pointer's place on the page: an event's viewport coordinates. */
export interface PointerPlace {
  clientX: number;
  clientY: number;
}

/**
 * The place a figure reads "which mark is under the pointer" at, for a move and for a click (lane
 * E6b). A figure reads the mark at a place with ONE function, for its hover reading and for its
 * pin; this says which place. A browser gives a pointer's moves fractional coordinates and its
 * click whole pixels (Chrome at DPR 2: a move at x 843.25, then its click at 843), so a click read
 * at its own place pinned, next to a mark's edge, the NEIGHBOUR of the mark the hover read (the
 * hash-rate chart pinned 2024-02-17 under a reading of 2024-02-18).
 *
 * - A move reads at its own place, and that place is kept.
 * - A click within 1 px of the last move each way (less than 1 px across and less than 1 px down)
 *   stands where that move stood, and reads at the move's place: it pins the mark the hover read,
 *   even after Escape or a keyboard step cleared or moved the reading, since the pointer has not
 *   moved (the figure reads that place again at the click, so if the figure itself moved under a
 *   still pointer, a scroll or new data, it pins what is at that place now). A browser's click is that move's place made whole: Chrome cuts it (843.75 → 843), a
 *   browser that rounds makes it 844; either is less than 1 px from the move, so the rule holds
 *   whichever way the click is made whole, not only for the pixel a cut lands in.
 * - A click with no such move before it (a tap on a touch screen, which moves nothing before its
 *   click; a synthetic click; a pointer that reached this place without a move over the figure)
 *   reads at its own place: the only one there is.
 */
export function usePointerPlace(): {
  move: (event: PointerPlace) => PointerPlace;
  click: (event: PointerPlace) => PointerPlace;
} {
  const last = useRef<PointerPlace | null>(null);
  return {
    move: ({ clientX, clientY }) => {
      last.current = { clientX, clientY };
      return last.current;
    },
    click: ({ clientX, clientY }) => {
      const moved = last.current;
      return moved !== null &&
        Math.abs(clientX - moved.clientX) < 1 &&
        Math.abs(clientY - moved.clientY) < 1
        ? moved
        : { clientX, clientY };
    },
  };
}
