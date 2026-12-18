# Frontend

Instructions for AI agents working under `frontend/` (Vite + React SPA). This file loads only when working in this directory; project-wide rules are in the root `CLAUDE.md`. Paths below are repo-relative.

## TypeScript/React Style

**Imports**: Always `@/` path alias (not relative). **Components**: `'use client'` for interactivity, named exports, Props interface. **Data Fetching**: TanStack Query v5.

**Colour / themes**: two themes (night = rubbing (dark warm ink), the default; day = Song print (the same inks on paper)) from one palette, `frontend/lib/palette.ts`, emitted as CSS variables by `tailwind.config.ts` and switched by `data-theme` on `<html>` (`lib/theme.ts`, header `ThemeSwitcher`). Page code writes no hex: Tailwind classes, `lib/design-tokens.ts` constants, or `color()` / `alpha()` / `glowAlpha()` / `material()` / `fade()` from the palette; a canvas or shader reads concrete values through `useThemePalette()`. A glow is a `--m-glow`-scaled alpha so it goes out by day. The scan: by day the ruled paper lies over the page (`scanline-ink`); by night no layer lies over the text, and the scan is a property of a fill — `.scan-fill` on an HTML fill, `useScanFill()` on a chart's SVG areas and bars — never of a word (`__tests__/lib/scan-fill-gate.test.ts`). A new colour goes into both themes; `__tests__/lib/palette.test.ts` pins contrast (≥ 4.5:1 text-grade; ≥ 3:1 for the cinnabar `mark`, a shape colour — text in cinnabar is `rouge`; by night the text grade is perceptual, APCA Lc by `apcaLc` on the ground: the reading ink ≥ 75, every other word ink ≥ 60, marks under 60, with 4.5:1 the second floor) and `__tests__/lib/theme-tokens-gate.test.ts` refuses hex outside the palette. See `frontend/docs/ui-color-guidelines.md`.

## Key Files

- **Formats**: `frontend/lib/shorten.ts` (an id shortened at one of three sizes, the one ellipsis), `frontend/lib/format-unit.ts` (a number with its unit, the one percentage)
- **Link looks**: `frontend/components/ui/link.tsx` (`LINK_LOOKS`: a link's `look` by job — key, inline, onward, block, nav; `Link` and `ExternalLink` draw it; its gate `__tests__/lib/link-look-gate.test.ts`)
- **Type**: `frontend/lib/type-scale.ts` (the eight steps; meta 12, small 13, body 14 px), `lib/type-metrics.ts` (a glyph's 0.6 em, a run, a step's line, the row line, column budgets), `lib/chart-type.ts` (SVG text by role, no role under 12 px; its gate)
- **Theme / palette**: `frontend/lib/palette.ts` (both themes, one source), `frontend/lib/theme.ts` (preference store), `frontend/components/layout/theme-switcher.tsx`
- **Shell pieces**: `frontend/components/layout/wordmark.tsx` (the text logo), `status-line.tsx` (the 26 px terminal status line), `prompt-end.tsx` (the page's last prompt), `header.tsx`
- **Prompt headings**: `frontend/components/ui/prompt-heading.tsx` (`■ command args · note`; `DetailSection`, `SectionHeading` wrap it), `components/ui/comment.tsx` (the `#` voice lines)
- **Seals**: `frontend/lib/seal/` (the seals by kind — block, transaction, cell, script — drawn from an id: `drawSeal`, glyphs, rods, the round core, windows, stones)
- **Seal components**: `frontend/components/ui/seal.tsx`, `page-seal.tsx`, `row-seal.tsx`, `owner-seal.tsx`; the id builders `frontend/lib/cell-seal.ts`, `lib/address-cell-seal.ts`
- **Pages**: `frontend/app/` (a dynamic route's page is `client-page.tsx`, which the router loads directly or through a `page.tsx` wrapper)
