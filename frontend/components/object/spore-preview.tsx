'use client';

import { useCallback, useMemo, useRef, useState } from 'react';
import { type PreviewKind } from '@/lib/preview-utils';
import { apiBaseFor, resolveActiveNetwork } from '@/lib/active-network';
import { alpha, color, material } from '@/lib/palette';

/**
 * The preview's frame: a well deeper than the page, lit from inside the way glass is. The plate of
 * a picture that is not on CKB is the same well (components/asset/off-chain-picture.tsx).
 */
export const FRAME_STYLE = {
  background: color('well-bg'),
  boxShadow: material('preview-inset'),
} as const;

export type PreviewPhysicality = 'onchain' | 'onchain-btc' | 'default';

export interface SporePreviewProps {
  preview: PreviewKind;
  physicality?: PreviewPhysicality;
}

const MAX_TILT_DEG = 8;

const GLOW_COLORS: Record<PreviewPhysicality, string> = {
  onchain: alpha('tier-pure-ink-lit', 0.12),
  'onchain-btc': alpha('gold-dim', 0.1),
  default: 'transparent',
};

/**
 * Gallery-style artwork display for on-chain Spore content.
 *
 * For fully on-chain objects, the preview gains physicality:
 * - 3D tilt that follows the cursor (perspective + rotateX/Y)
 * - A light-reflection overlay that shifts with the tilt angle
 * - An ambient glow behind the artwork that breathes slowly
 * - Dynamic drop shadow that adjusts with tilt
 */
export function SporePreview({ preview, physicality = 'default' }: SporePreviewProps) {
  // the preview that did not draw, by what it draws: one handler for the three previews (fourth
  // fix round, READ-M4 M4-7; the third had the cell's SVG's alone)
  const [undrawn, setUndrawn] = useState<string | null>(null);
  if (!preview) return null;
  const key = previewKey(preview);
  if (undrawn === key) return <PreviewUndrawn sentence={undrawnSentence(preview)} />;
  const onError = () => setUndrawn(key);

  const hasPhysics = physicality !== 'default';

  if (hasPhysics) {
    return <PhysicalPreview preview={preview} physicality={physicality} onError={onError} />;
  }

  return <StaticPreview preview={preview} onError={onError} />;
}

/** What a preview draws, as one string: the key of the one that did not draw. */
function previewKey(preview: NonNullable<PreviewKind>): string {
  switch (preview.type) {
    case 'image':
      return `image:${preview.dataUrl}`;
    case 'media-url':
      return `media:${preview.url}`;
    case 'svg':
      return `svg:${preview.markup}`;
  }
}

/** Each preview's own sentence when the browser does not draw it (READ-M4 M4-7). */
function undrawnSentence(preview: NonNullable<PreviewKind>): string {
  switch (preview.type) {
    case 'image':
      // the type is one of the binary image types the preview draws (`detectPreview`)
      return `Its content is an ${preview.dataUrl.slice(5, preview.dataUrl.indexOf(';'))} file on CKB that a browser does not draw.`;
    case 'media-url':
      return preview.source === 'stored'
        ? 'The image its DOB’s decoder stored did not draw.'
        : 'This site’s render of its decoded DOB did not draw as an image.';
    case 'svg':
      return preview.within
        ? 'Its content holds an SVG on CKB that a browser does not draw as an image.'
        : 'Its content is an SVG on CKB that a browser does not draw as an image.';
  }
}

/**
 * The place of a preview that did not draw: the preview's own frame and size (its 320 px box in
 * the same padding), so the column does not move when the error comes, and the sentence in it; no
 * broken-image mark, no tilt or glow around nothing (READ-M3 M3-5, READ-M4 M4-7).
 */
function PreviewUndrawn({ sentence }: { sentence: string }) {
  return (
    <div className="flex items-center justify-center p-8" style={FRAME_STYLE}>
      <figure
        aria-label="No picture shown here"
        data-preview-undrawn=""
        className="m-0 flex h-80 w-80 max-w-full items-center justify-center p-4 text-center"
      >
        <p className="text-text text-small max-w-measure [overflow-wrap:anywhere]">{sentence}</p>
      </figure>
    </div>
  );
}

/* ---------- Static (non-onchain) ---------- */

function StaticPreview({
  preview,
  onError,
}: {
  preview: NonNullable<PreviewKind>;
  onError: () => void;
}) {
  return (
    <div className="flex items-center justify-center p-8" style={FRAME_STYLE}>
      <div
        className="relative"
        style={{ filter: `drop-shadow(0 4px 12px ${material('preview-cast')})` }}
      >
        <PreviewContent preview={preview} onError={onError} />
      </div>
    </div>
  );
}

/* ---------- Physical (fully on-chain) ---------- */

function PhysicalPreview({
  preview,
  physicality,
  onError,
}: {
  preview: NonNullable<PreviewKind>;
  physicality: PreviewPhysicality;
  onError: () => void;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [tilt, setTilt] = useState({ rx: 0, ry: 0, active: false });

  const handleMouseMove = useCallback((e: React.MouseEvent<HTMLDivElement>) => {
    const el = containerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    // Normalized -1 to 1 from center
    const nx = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
    const ny = ((e.clientY - rect.top) / rect.height - 0.5) * 2;
    setTilt({ rx: -ny * MAX_TILT_DEG, ry: nx * MAX_TILT_DEG, active: true });
  }, []);

  const handleMouseLeave = useCallback(() => {
    setTilt({ rx: 0, ry: 0, active: false });
  }, []);

  const glowColor = GLOW_COLORS[physicality];

  // Light reflection position follows tilt (opposite direction for realism)
  const lightX = 50 - tilt.ry * 3; // percentage
  const lightY = 50 - tilt.rx * 3;

  // Shadow shifts opposite to tilt direction
  const shadowX = tilt.ry * 0.8;
  const shadowY = -tilt.rx * 0.8;
  const shadowBlur = tilt.active ? 20 : 12;

  return (
    <div className="flex items-center justify-center p-8" style={FRAME_STYLE}>
      {/* Ambient glow — breathes behind the artwork */}
      <div
        className="preview-ambient-glow absolute"
        style={{
          width: '60%',
          height: '60%',
          background: `radial-gradient(ellipse at center, ${glowColor} 0%, transparent 70%)`,
          filter: 'blur(30px)',
          pointerEvents: 'none',
        }}
      />

      {/* 3D tilt container */}
      <div
        ref={containerRef}
        className="relative"
        style={{
          perspective: '800px',
          perspectiveOrigin: 'center center',
        }}
      >
        {/* Mouse tracking overlay: sits above the picture to take the pointer for the tilt */}
        <div
          className="absolute inset-0 z-20"
          onMouseMove={handleMouseMove}
          onMouseLeave={handleMouseLeave}
        />
        <div
          style={{
            transform: `rotateX(${tilt.rx}deg) rotateY(${tilt.ry}deg)`,
            transition: tilt.active ? 'transform 0.08s ease-out' : 'transform 0.5s ease-out',
            transformStyle: 'preserve-3d',
            filter: `drop-shadow(${shadowX}px ${shadowY + 4}px ${shadowBlur}px ${material('preview-cast')})`,
          }}
        >
          {/* Light reflection overlay */}
          <div
            className="pointer-events-none absolute inset-0 z-10"
            style={{
              background: `radial-gradient(ellipse at ${lightX}% ${lightY}%, ${material('preview-sheen')} 0%, transparent 60%)`,
              mixBlendMode: 'overlay',
            }}
          />
          <PreviewContent preview={preview} onError={onError} />
        </div>
      </div>
    </div>
  );
}

/* ---------- Shared content renderers ---------- */

function PreviewContent({
  preview,
  onError,
}: {
  preview: NonNullable<PreviewKind>;
  onError: () => void;
}) {
  if (preview.type === 'image') {
    return <ImagePreview dataUrl={preview.dataUrl} onError={onError} />;
  }
  if (preview.type === 'media-url') {
    return <MediaUrlPreview url={preview.url} mediaType={preview.mediaType} onError={onError} />;
  }
  return <SvgPreview markup={preview.markup} onError={onError} />;
}

function ImagePreview({ dataUrl, onError }: { dataUrl: string; onError: () => void }) {
  return (
    <img
      src={dataUrl}
      alt="Spore content preview"
      className="h-80 w-80 max-w-full object-contain"
      draggable={false}
      onError={onError}
    />
  );
}

function MediaUrlPreview({
  url,
  mediaType,
  onError,
}: {
  url: string;
  mediaType: string;
  onError: () => void;
}) {
  const apiBase = apiBaseFor(resolveActiveNetwork());
  const src = `${apiBase}${url}`;

  if (mediaType.startsWith('image/')) {
    return (
      <img
        src={src}
        alt="Spore decoded media preview"
        className="h-80 w-80 max-w-full object-contain"
        draggable={false}
        onError={onError}
      />
    );
  }

  return null;
}

/**
 * An on-chain SVG, drawn as an image of a `data:` address holding its bytes (second fix round,
 * READ-M2 M2-2). It was a sandboxed frame of an HTML document: the policy its document opened with
 * (READ-M M5) stopped what the SVG loaded, but not a click on an `<a href>` in it navigating the
 * frame to another site inside the explorer's page, nor a hint opening a connection. An image has
 * no links, runs no script and loads nothing; what an SVG draws from its own bytes (shapes, text,
 * an embedded `data:` image, its animations) it draws the same. One difference: an image's SVG is
 * read as XML, so a markup that is not well-formed, or names no SVG namespace, which the frame's
 * HTML parser drew, draws nothing (no live object's content is drawn here: 0 of the 6,512 live
 * text-like Spore contents holds an `<svg>`, 2026-11-28); its error, as each preview's, is the
 * one handler's (`SporePreview`), which says so in its place (third fix round, READ-M3 M3-5: a
 * broken-image mark stood in a tilting, glowing frame).
 */
function SvgPreview({ markup, onError }: { markup: string; onError: () => void }) {
  const src = useMemo(() => {
    const bytes = new TextEncoder().encode(markup);
    let binary = '';
    for (let at = 0; at < bytes.length; at += 0x8000)
      binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
    return `data:image/svg+xml;base64,${btoa(binary)}`;
  }, [markup]);
  return (
    <img
      src={src}
      alt="Spore SVG preview"
      className="h-80 w-80 max-w-full object-contain"
      draggable={false}
      onError={onError}
    />
  );
}
