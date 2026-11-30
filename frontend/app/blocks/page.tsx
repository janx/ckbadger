'use client';

import { TopicCharts } from '@/components/charts/topic-charts';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { api, type Block } from '@/lib/api';
import { DetailLayout } from '@/components/ui/detail-layout';
import {
  CELL_GAP_PX,
  ListTable,
  type ListColumn,
  type ListTableForm,
} from '@/components/ui/list-table';
import { Dotted } from '@/components/ui/phone-row';
import { SlotRow } from '@/components/ui/slot-row';
import { Hash } from '@/components/ui/hash';
import { ROW_SEAL, RowSeal } from '@/components/ui/row-seal';
import type { SealId } from '@/lib/seal/stones';
import { Address } from '@/components/ui/address';
import { MinerLink } from '@/components/forks/miner-link';
import { CkbAmount } from '@/components/ui/ckb-amount';
import {
  BlockContents,
  BlocksLimitsNote,
  CONTENTS_GLYPH,
  ResourceBar,
  ScaleHeader,
  resourceScale,
} from '@/components/blocks/block-visual';
import { CLASS_COLORS, DATA_COLOR } from '@/lib/design-tokens';
import { Pager } from '@/components/ui/pager';
import { useCursorPagination } from '@/hooks/useCursorPagination';
import { DEFAULT_PAGE_SIZE, timePageAt } from '@/lib/pagination';
import { usePageSize } from '@/hooks/usePageSize';
import { parseShannons } from '@/lib/ckb-decimal';
import { Utc8Age } from '@/components/ui/utc8-date';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { useState } from 'react';
import { FRESH_ROW_CLASS, useLiveHead } from '@/hooks/useLiveHead';
import { NewRowsOver, NewRowsTop } from '@/components/ui/new-rows-line';
import { Facts, Separator } from '@/components/ui/units';
import { rewardPayment } from '@/lib/block-reward';
import { PayingBlock, RewardInBlocks } from '@/components/blocks/reward-payment';
import {
  PHONE_PART_GAP_PX,
  charPx,
  columnPx,
  fontPx,
  phoneHead,
  slotLine,
  textPx,
} from '@/lib/type-metrics';
import { BAR_FIGURE_GAP, COUNT_TRACK_PX } from '@/components/ui/aligned-bar';
import { SHORT_FORMS, type ShortSize } from '@/lib/shorten';
import {
  GENESIS_BLOCK_BYTES,
  MAX_BLOCK_CYCLES,
  WIDEST_AGE,
  WIDEST_BLOCK_FEES,
  WIDEST_BLOCK_NUMBER,
  WIDEST_BLOCK_REWARD,
  WIDEST_COUNT,
  WIDEST_COUNT_DIGITS,
  MAX_BLOCK_PROPOSALS,
  WIDEST_PROPOSALS,
  shortChars,
} from '@/lib/list-bounds';

/**
 * The widest scale each bar column's figure writes (readability F3-e): genesis's 1,236,271 bytes,
 * the one block over the 597,000-byte limit, on a 1,500,000 scale; the 3,500,000,000-cycle limit
 * on a 4,000,000,000 one. Their heads write the scale in the tick form ("0 … 1.5M", "0 … 4B"), so
 * each bar's track is COUNT_TRACK_PX, 48 px (the coordinator's ruling: the rule at `trackPx`).
 */
const SIZE_SCALE = resourceScale([GENESIS_BLOCK_BYTES]).toLocaleString('en-US');
const CYCLES_SCALE = resourceScale([MAX_BLOCK_CYCLES]).toLocaleString('en-US');
const SIZE_TRACK = COUNT_TRACK_PX;
const CYCLES_TRACK = COUNT_TRACK_PX;

/**
 * The bar columns of the wide table. Size: the 48 px track (its head's ticks in the tick form, "0 …
 * 1.5M"), the bar's 10 px gap, the scale's figure ("1,500,000": genesis's 1,236,271 bytes; 9
 * characters at 13 px, 70.2) and the gap: 144.2. It was 182 on a 120 px track and held a scale of
 * four characters. Cycles: the 48 px track (its head's ticks, "0 … 4B": the 3,500,000,000-cycle
 * limit), the 10 px gap and the scale's figure ("4,000,000,000", 13 characters at 13 px, 101.4);
 * the last column, no gap after it: 159.4. It was 196 on a 120 px track and held a scale of six
 * characters.
 */
const SIZE_COLUMN = columnPx(
  SIZE_TRACK + BAR_FIGURE_GAP + textPx(SIZE_SCALE.length, fontPx('small')) + CELL_GAP_PX
);
const CYCLES_COLUMN = columnPx(
  CYCLES_TRACK + BAR_FIGURE_GAP + textPx(CYCLES_SCALE.length, fontPx('small'))
);
/**
 * A bar's figure box: the digits of the page's own scale at the cell's 13 px, so the figure stands
 * by its bar (lane T's fix round, READ-T T1: the box was the column's whole room after the track,
 * and a Size figure stood 58 px from its own bar and 16 px from the Cycles bar beside it). The
 * head takes the same width, so its name ends over the figures.
 */
const scaleFigurePx = (scale: number) =>
  textPx(scale.toLocaleString('en-US').length, fontPx('small'));

/** A block row's key: its hash (a block a reorg replaced at its height is another row). */
const blockKey = (block: Block) => block.hash;

export default function BlocksPage() {
  const limit = usePageSize(DEFAULT_PAGE_SIZE);
  // a change of page size at md starts the walk again (lane c2-finish, 1d)
  const walk = useCursorPagination(limit);
  const { cursor } = walk;
  // PA-02: the legend explains the wide table's Contents glyphs and size bar, which the 608 px
  // table and the phone rows write in figures; it is drawn with the form the list chose.
  const [form, setForm] = useState<ListTableForm | null>(null);
  // the page as the walk asks for it (lane cd-fixes-controls, item 1), typed before the query
  const askBlocks = walk.ask((cursor) => api.getBlocks({ cursor, limit }));
  const read = useQuery({
    queryKey: ['blocks', cursor, limit],
    queryFn: askBlocks,
    staleTime: 30_000,
    placeholderData: keepPreviousData,
    refetchInterval: (query) =>
      query.state.data?.data.some((block) => block.cyclesStatus === 'pending') ? 3000 : false,
  });
  const { data, error } = read;
  // The one clock (polish M2): the first page, newest first, is the chain's head. It is read again
  // when the tip the page already knows moves (the status line's vitals; no read of its own), and
  // a new block enters at the top, highlighted; down the page one line counts them and the rows in
  // view stay. A later page, or the page before kept while the first loads, does not move.
  const live = useLiveHead({
    rows: data?.data,
    rowKey: blockKey,
    list: String(limit),
    follow: walk.page === 1 && data !== undefined && !read.isPlaceholderData,
    readOnTip: read.refetch,
  });
  const blocks = live.rows;
  // where the list stands in time (lib/pagination.ts): its page and the pages its served total
  // makes at the served page size; nothing for a list on one page, an empty one too
  const blocksAt = data ? timePageAt('blocks', data, walk) : null;
  // the scales of the rows drawn: a block that enters may change one, and its head says the new
  // scale with the bars (one truth), not animated
  const sizeScale = resourceScale(blocks.map((block) => block.size));
  const cyclesScale = resourceScale(
    blocks.flatMap((block) => (block.cycles === null ? [] : [Number(block.cycles)]))
  );
  const columns: ListColumn<Block>[] = [
    {
      key: 'block',
      label: 'Block',
      // The block's stone and its gap (ROW_SEAL.block.footprint, 24), the widest height,
      // "#99,999,999" at the key's 14 px (92.4), a space at 13 px (7.8) and the hash at its tight
      // size, "0xd161…8fef" at the cell's 13 px (85.8: the hash is the key cell's second token,
      // beside the number, an id in the reading ink), and the gap: 226. It was 219.4 with the hash
      // at 12 px (BRIEF-ink-size-roles item 2). Its 13 px spare went (readability F3-e): it stood
      // for no content, and a glyph advances exactly 0.6 em.
      minWidth: columnPx(
        ROW_SEAL.block.footprint +
          textPx(WIDEST_BLOCK_NUMBER.length, fontPx('body')) +
          charPx('small') +
          textPx(shortChars(SHORT_FORMS.tight.hash), fontPx('small')) +
          CELL_GAP_PX
      ),
      render: (block) => <BlockIdentity block={block} />,
    },
    {
      key: 'age',
      label: 'Age',
      // The widest age, "10y 364d ago" (12 characters at 13 px, 93.6), and the gap: it was 70,
      // which held "59m ago" and not an older page's "6y 363d ago".
      minWidth: columnPx(textPx(WIDEST_AGE.length, fontPx('small')) + CELL_GAP_PX),
      // the age reads the page's one clock (the review's item H), the date-time its hover; an age
      // is one unit (Utc8Age), "this device's clock is behind" words that break in the column
      render: (block) => <Utc8Age timestamp={block.timestamp} className="text-text" />,
    },
    {
      key: 'contents',
      label: 'Contents',
      // The glyph (112 px), its 8 px gap and the widest count, "9,999 tx" at 12 px (57.6), and the
      // gap: 193.6. It was 170, which held a count of two digits. A block with more than seven
      // user transactions or more proposals than dots says so on a second line.
      minWidth: columnPx(
        CONTENTS_GLYPH.width +
          CONTENTS_GLYPH.gap +
          textPx(`${WIDEST_COUNT} tx`.length, fontPx('meta')) +
          CELL_GAP_PX
      ),
      // T2: a flex box, so the glyph's 18 px inline box does not sit on the text baseline and
      // stretch the line to 23 px (a 48 px row); the row stays one 18 px line.
      render: (block) => (
        <div className="flex">
          <BlockContents
            transactionSizes={block.transactionSizes}
            proposalsCount={block.proposalsCount}
            unclesCount={block.unclesCount}
          />
        </div>
      ),
    },
    {
      key: 'miner',
      label: 'Miner',
      // The table's flexible column: an unnamed miner whole at the row size, "ckb1…4s93hhsj" (13
      // characters at 13 px, 101.4), and the gap; it takes what the container gives beyond the sum.
      // A pool name, as long as pools.toml writes it, ends in the one ellipsis there; the link's
      // title is the miner's address. It was 160 and named no content.
      minWidth: columnPx(
        textPx(shortChars(SHORT_FORMS.row.address), fontPx('small')) + CELL_GAP_PX
      ),
      width: 'auto',
      className: 'whitespace-nowrap truncate',
      render: (block) => miner(block, 'row'),
    },
    {
      key: 'reward',
      label: 'Reward, CKB',
      // A reward of four whole digits, "9,999.99999999" (14 characters at 13 px, 109.2: the first
      // epochs paid 1,917 CKB), and the gap. Its 1 px spare went (F3-e).
      minWidth: columnPx(textPx(WIDEST_BLOCK_REWARD.length, fontPx('small')) + CELL_GAP_PX),
      numeric: true,
      // A reward in the block page's words, from its one reading (`rewardPayment`; polish lane H2):
      // its amount once paid; while its paying block is above the tip, the blocks still to come
      // ("in 9 blocks", the strip's note), no link; once that block is mined and its reward not
      // served yet, the block, a link. The cell holds 14 glyphs: the strip's whole sentence is the
      // phone row's and the block page's.
      render: (block) => {
        const payment = rewardPayment(block);
        switch (payment.kind) {
          case 'none':
            return <span className="text-text">Genesis</span>;
          case 'paid':
            return (
              <CkbAmount
                form="column"
                shannons={payment.reward}
                signed={false}
                tone="plain"
                unit={false}
              />
            );
          case 'pending':
            // the cell's value at the cell's 13 px (BRIEF-ink-size-roles item 2: it was 12 px); a
            // row the list has no more says its paying block, no count, no link (READ-H H5)
            return (
              <span className="text-text">
                {live.stale.has(blockKey(block)) ? (
                  <>in {formatBlockNumber(payment.at)}</>
                ) : (
                  <RewardInBlocks payment={payment} />
                )}
              </span>
            );
          case 'due':
            return (
              <span className="text-text">
                in <PayingBlock payment={payment} />
              </span>
            );
        }
      },
    },
    {
      key: 'fees',
      label: 'Fees, CKB',
      // Fees under 1,000 CKB, "999.99999999" (12 characters at 13 px, 93.6), and the gap. Every
      // amount has its eight decimals, so no fee is 13 characters. Its 2 px spare went (F3-e).
      minWidth: columnPx(textPx(WIDEST_BLOCK_FEES.length, fontPx('small')) + CELL_GAP_PX),
      numeric: true,
      render: (block) => (
        <CkbAmount
          form="column"
          shannons={parseShannons(block.totalFees, `block ${block.number} fees`)}
          signed={false}
          tone="plain"
          unit={false}
        />
      ),
    },
    {
      key: 'size',
      label: 'Size, bytes',
      header: (
        <ScaleHeader
          label="Size, bytes"
          scale={sizeScale}
          trackWidth={SIZE_TRACK}
          figureWidth={scaleFigurePx(sizeScale)}
        />
      ),
      // SIZE_COLUMN: the track, its gap, the widest scale's figure and the gap
      minWidth: SIZE_COLUMN,
      className: 'whitespace-nowrap',
      render: (block) => (
        <ResourceBar
          label="Size, bytes"
          value={block.size}
          overhead={block.overheadSize}
          scale={sizeScale}
          trackWidth={SIZE_TRACK}
          figureWidth={scaleFigurePx(sizeScale)}
        />
      ),
    },
    {
      key: 'cycles',
      label: 'Cycles',
      header: (
        <ScaleHeader
          label="Cycles"
          scale={cyclesScale}
          trackWidth={CYCLES_TRACK}
          figureWidth={scaleFigurePx(cyclesScale)}
          grow
        />
      ),
      // CYCLES_COLUMN: the track, its gap and the widest scale's figure; the last column, no gap.
      // Its figure ends on the frame's edge, and what the page's scale leaves of the widest
      // scale's figure goes to the track, so the figure stands by its bar (principle 6; it ended
      // 24 px short of the edge, x 1310 of 1336, the closing review's A8)
      minWidth: CYCLES_COLUMN,
      className: 'whitespace-nowrap',
      render: (block) =>
        block.cycles === null ? (
          // a cell's content, the reading ink (BRIEF-ink-size-roles item 1)
          <span className="whitespace-normal">
            {block.cyclesStatus === 'failed' ? 'Replay failed' : 'Not yet run'}
          </span>
        ) : (
          <ResourceBar
            label="Cycles"
            value={Number(block.cycles)}
            scale={cyclesScale}
            trackWidth={CYCLES_TRACK}
            figureWidth={scaleFigurePx(cyclesScale)}
            grow
          />
        ),
    },
  ];
  return (
    <div className="min-h-screen">
      {/* where the line takes the reader: the top of the page */}
      <NewRowsTop ref={live.topRef} />
      <main className="container mx-auto min-w-0 py-8">
        <DetailLayout
          title="Blocks"
          kind="index"
          actions={form === 'table' ? <BlocksLegend /> : undefined}
        >
          {isAwaited(read) && (
            <p role="status" className="text-text">
              Loading blocks…
            </p>
          )}
          {error && (
            <p role="alert" className="text-text max-w-measure">
              Unable to read blocks: {error.message}
            </p>
          )}
          {data && (
            <>
              {/* B5: the limits that give the Size and Cycles bars their meaning, above them. */}
              <BlocksLimitsNote blocks={blocks} />
              {/* the list with its line: the blocks that came while the reader was down the
                  page, the column heads stuck right under it */}
              <NewRowsOver
                count={live.waiting}
                more={live.more}
                noun={['block', 'blocks']}
                onShow={live.show}
                rowsTop={live.rowsTop}
              >
                <ListTable
                  label="Latest blocks"
                  columns={columns}
                  rows={blocks}
                  rowKey={blockKey}
                  rowClassName={(block) => (live.fresh.has(block.hash) ? FRESH_ROW_CLASS : '')}
                  empty="No blocks indexed."
                  narrowColumns={NARROW_COLUMNS}
                  mobileRow={(block) => (
                    <BlockPhoneRow block={block} stale={live.stale.has(blockKey(block))} />
                  )}
                  onForm={setForm}
                />
              </NewRowsOver>
              {/* The controls board's cursor in time: newest first, the page of the pages the
                  served total makes at the served page size. A list with no row has no page to
                  be on, and draws none. */}
              {blocksAt && <Pager mode="time" label="blocks" order="newest first" {...blocksAt} />}
            </>
          )}
        </DetailLayout>
        <TopicCharts topic="/blocks" />
      </main>
    </div>
  );
}

/** The Blocks v3 legend: the glyph grammar and the two-part size bar. */
function BlocksLegend() {
  return (
    <div
      aria-label="Legend"
      className="text-text-dim text-small flex flex-wrap items-center gap-x-[18px] gap-y-1.5"
    >
      <span className="flex items-center gap-1.5">
        <svg aria-hidden="true" width="10" height="10" viewBox="0 0 10 10">
          <path d="M5 .5 9.5 5 5 9.5.5 5z" fill={DATA_COLOR} />
        </svg>
        cellbase
      </span>
      <span className="flex items-center gap-1.5">
        <svg aria-hidden="true" width="10" height="10" viewBox="0 0 10 10">
          <rect x="1" y="1" width="8" height="8" fill={DATA_COLOR} fillOpacity="0.8" />
        </svg>
        transaction, area ∝ bytes
      </span>
      <span className="flex items-center gap-1.5">
        <svg aria-hidden="true" width="10" height="10" viewBox="0 0 10 10">
          <circle cx="5" cy="5" r="2.4" fill={CLASS_COLORS.dao} />
        </svg>
        proposal
      </span>
      <span className="flex items-center gap-1.5">
        <span aria-hidden="true" className="flex h-2 w-[18px] overflow-hidden">
          <span className="w-2" style={{ backgroundColor: CLASS_COLORS.ckb }} />
          <span className="flex-1" style={{ backgroundColor: DATA_COLOR }} />
        </span>
        {/* the words and their dot one run, one flex item (READ-C6 S2: as three loose flex items
            the gap stood on both sides of the dot) */}
        <Facts>
          block overhead
          <Separator /> user transactions
        </Facts>
      </span>
    </div>
  );
}

/**
 * A block's seal (seals by kind, §0): the stone of its hash, carrying how many transactions it
 * holds — `transactionsCount` as the API serves it on the list and the block page. Nothing is
 * filled in: a count that is missing or not a whole number is refused by the seal, naming the
 * block's hash.
 */
function blockSeal(block: Block): SealId {
  return { kind: 'block', hash: block.hash, txs: block.transactionsCount };
}

/**
 * The row seal, then "#20,879,198 0xd161…8fef" on one line; a hardfork activation below it. The
 * number is the row's one bright thing at body (table-rows T5), on the 20 px row line, and the
 * 16 px stone stands centred on that line, 2 px clear above and below (RowSeal), so the row keeps
 * its height.
 */
function BlockIdentity({ block }: { block: Block }) {
  return (
    <div className="flex items-start">
      <RowSeal id={blockSeal(block)} />
      <div className="min-w-0 space-y-1">
        <div className="whitespace-nowrap">
          <Link href={`/blocks/${block.number}`} look="key" className={KEY}>
            {formatBlockNumber(block.number)}
          </Link>{' '}
          {/* an id in a cell, the reading ink at the cell's 13 px (BRIEF-ink-size-roles items 1, 2) */}
          <Hash hash={block.hash} size="tight" className="text-small" />
        </div>
        {block.hardforkActivation && (
          // a link is never the meta size (BRIEF-ink-size-roles item 2)
          <Link href="/hardforks" look="inline" className="block">
            <Facts>
              HF
              <Separator /> {block.hardforkActivation.shortName.toUpperCase()}
            </Facts>
          </Link>
        )}
      </div>
    </div>
  );
}

/** The key cell of a block row (table-rows T5): 13 px, bright, on the row's 18 px line. */
/** The block number, the row's key: the key look's bright ink, at the body step on the row line. */
const KEY = 'text-body leading-row';

/**
 * Who mined the block, linked to its address (the full address its title): the pool `pools.toml`
 * names, else the address at the form's size (U-09): `ckb1…4s93hhsj` in the tables (row),
 * `ckb1…93hhsj` in the phone row (tight). Genesis is mined by no one.
 */
function miner(block: Block, size: ShortSize) {
  // a cell's content, the reading ink (BRIEF-ink-size-roles item 1: it was quiet)
  if (!block.minerAddress) return <span>Genesis</span>;
  return (
    <MinerLink
      address={block.minerAddress}
      pool={block.minerPool}
      // T5: the block number is the row's one bright thing; a named pool reads in body ink, a link
      // inside the cell's line
      look="inline"
      size={size}
      unnamed={
        <Address address={block.minerAddress} look="inline" size={size} className="text-small" />
      }
    />
  );
}

/** A block's fees: a column in the table, a summary on the phone row with its unit (R5). */
function fees(block: Block, unit: boolean) {
  return (
    <CkbAmount
      form={unit ? 'summary' : 'column'}
      shannons={parseShannons(block.totalFees, `block ${block.number} fees`)}
      signed={false}
      tone="plain"
      unit={unit}
    />
  );
}

function cyclesText(block: Block): string {
  if (block.cycles === null)
    return block.cyclesStatus === 'failed' ? 'cycles replay failed' : 'cycles not yet run';
  return `${BigInt(block.cycles).toLocaleString('en-US')} cycles`;
}

/** "3,344 B, 640 B overhead": the size bar's two parts in figures. */
function sizeText(block: Block): string {
  return `${block.size.toLocaleString('en-US')} B, ${block.overheadSize.toLocaleString('en-US')} B overhead`;
}

/**
 * The reward's line of a phone row, in the table cell's words with the column's name, from its
 * one reading (`rewardPayment`): "reward 684.32 CKB"; "reward in 11 blocks" while the paying block
 * is above the tip (no link); "reward in #N+11", a link, once it is mined and the reward not served
 * yet. One line in every state, held to its budget (READ-H H4: the block page's 56-glyph sentence
 * took two lines on the newest eleven rows, and each new block moved every row under it).
 */
function reward(block: Block, stale: boolean) {
  const payment = rewardPayment(block);
  switch (payment.kind) {
    case 'none':
      return 'Genesis';
    case 'paid':
      return (
        <span className="whitespace-nowrap">
          reward <CkbAmount form="summary" shannons={payment.reward} signed={false} tone="plain" />
        </span>
      );
    case 'pending':
      // a row the list has no more says its paying block, no count, no link (READ-H H5)
      return (
        <span className="whitespace-nowrap">
          reward{' '}
          {stale ? <>in {formatBlockNumber(payment.at)}</> : <RewardInBlocks payment={payment} />}
        </span>
      );
    case 'due':
      return (
        <span className="whitespace-nowrap">
          reward in <PayingBlock payment={payment} />
        </span>
      );
  }
}

/**
 * Line 1 of a block's phone row, the model the other lists follow (the phone-rows board's head():
 * 238 of 328 px there, for "#21,009,134" and "1 tx · 20s ago"), at its widest: the block's stone
 * and its gap (ROW_SEAL.block.footprint, 24), the widest height, "#99,999,999" at the key's 14 px
 * (92.4), the 12 px between the parts and the widest right part at 13 px, "9,999 txs · 10y 364d
 * ago" (WIDEST_COUNT transactions and the oldest age a live list writes, 24 characters, 187.2):
 * 315.6 of a 360 px phone's 328 px line, 12.4 to spare (42.4 at 390).
 */
const BLOCK_PHONE_HEAD_PX = phoneHead(
  'blocks',
  ROW_SEAL.block.footprint +
    textPx(WIDEST_BLOCK_NUMBER.length, fontPx('body')) +
    PHONE_PART_GAP_PX +
    textPx(
      `${formatCount(Number(WIDEST_COUNT_DIGITS), 'tx', 'txs')} · ${WIDEST_AGE}`.length,
      fontPx('small')
    )
);

/*
 * A block's held lines on a phone at their widest (I2, READ-E E4; `slotLine`), beside the block's
 * stone (ROW_SEAL.block.footprint, 24): who mined it, "miner" and an address at its tight size (17
 * characters at 13 px, 132.6; a pool's name breaks between its words), the 12 px and the widest
 * fees under 1,000 CKB in the summary form, "fees 0.12345678" (117) and " CKB" at 12 px (28.8):
 * 314.4 px; its hash at the tight size (85.8), the 12 px and "3,500,000,000 cycles" (156): 277.8 px;
 * "1,500 proposals" (117), the 12 px and "2 uncles" (62.4): 215.4 px.
 */
const BLOCK_MINER_PX = slotLine(
  'blocks',
  'miner',
  ROW_SEAL.block.footprint +
    textPx('miner '.length + shortChars(SHORT_FORMS.tight.address), fontPx('small')) +
    PHONE_PART_GAP_PX +
    textPx('fees 0.12345678'.length, fontPx('small')) +
    textPx(' CKB'.length, fontPx('meta'))
);
const BLOCK_HASH_PX = slotLine(
  'blocks',
  'hash',
  ROW_SEAL.block.footprint +
    textPx(shortChars(SHORT_FORMS.tight.hash), fontPx('small')) +
    PHONE_PART_GAP_PX +
    textPx(`${MAX_BLOCK_CYCLES.toLocaleString('en-US')} cycles`.length, fontPx('small'))
);
/*
 * The reward's line at its widest (READ-H H4): "reward " and the widest paid reward in the summary
 * form, "9,999.99999999" (WIDEST_BLOCK_REWARD, the first epochs paid 1,917 CKB; 21 characters at
 * 13 px, 163.8), and " CKB" at 12 px (28.8), beside the stone (24): 216.6 px. "reward in
 * #99,999,999" (21 characters, 163.8) and "reward in 11 blocks" (19) are narrower.
 */
const BLOCK_REWARD_PX = slotLine(
  'blocks',
  'reward',
  ROW_SEAL.block.footprint +
    textPx(`reward ${WIDEST_BLOCK_REWARD}`.length, fontPx('small')) +
    textPx(' CKB'.length, fontPx('meta'))
);
const BLOCK_COUNTS_PX = slotLine(
  'blocks',
  'counts',
  ROW_SEAL.block.footprint +
    textPx(formatCount(MAX_BLOCK_PROPOSALS, 'proposal').length, fontPx('small')) +
    PHONE_PART_GAP_PX +
    // a block's uncles, two at most (consensus: `max_uncles_num`)
    textPx(formatCount(2, 'uncle').length, fontPx('small'))
);

/**
 * A block on a phone (board L1), the lists' one slot row (I2, READ-E E7): its seal leading the
 * row, the height with its transactions and age; who mined it | the fees; then, quiet, each figure
 * in its place on every row: the hash | the cycles; the size; the proposals | the uncles, where it
 * has any; when the reward is paid; a hardfork's activation on its one block. What every reader
 * comes for leads; the consensus detail (the two-step commit's proposals, the orphan rate's uncles)
 * stands with the developer figures. They were one separated list that broke where its strings ran
 * out ("hash · 3 proposals · 3,344 B, 640 B overhead · 1,744,520 cycles · reward …").
 *
 * The head line never wraps (BLOCK_PHONE_HEAD_PX, the board's head(): 315.6 of a 360 px phone's
 * 328 px line at the widest). Only an age that is not an age, "this device's clock is behind" (29
 * characters), drops it under the height, whole.
 */
function BlockPhoneRow({ block, stale }: { block: Block; stale: boolean }) {
  return (
    <SlotRow
      testId="block-row-mobile"
      head={BLOCK_PHONE_HEAD_PX}
      mark={<RowSeal id={blockSeal(block)} />}
      keys={{ name: 'identity', bar: 'bar' }}
      name={
        <Link href={`/blocks/${block.number}`} look="key" className="font-medium">
          {formatBlockNumber(block.number)}
        </Link>
      }
      figure={
        <Facts>
          {formatCount(block.transactionSizes.length, 'tx', 'txs')}
          <Separator /> <Utc8Age timestamp={block.timestamp} />
        </Facts>
      }
      figureVoice="line"
      facts={[
        {
          key: 'miner',
          tone: 'body',
          start: (
            <>
              <span className="text-text-dim">miner </span>
              {miner(block, 'tight')}
            </>
          ),
          end: <span className="whitespace-nowrap">fees {fees(block, true)}</span>,
          budget: BLOCK_MINER_PX,
        },
        {
          key: 'hash',
          tone: 'quiet',
          // the quiet line's 13 px, said on the hash: Hash sets its own size (the body step by
          // default), so the line's size cannot reach it
          start: <Hash hash={block.hash} size="tight" className="text-small" />,
          end: <span className="whitespace-nowrap">{cyclesText(block)}</span>,
          budget: BLOCK_HASH_PX,
        },
        {
          key: 'size',
          tone: 'quiet',
          start: <span className="whitespace-nowrap">{sizeText(block)}</span>,
        },
        {
          key: 'counts',
          tone: 'quiet',
          start: block.proposalsCount > 0 && (
            <span className="whitespace-nowrap">
              {formatCount(block.proposalsCount, 'proposal')}
            </span>
          ),
          end: block.unclesCount > 0 && (
            <span className="whitespace-nowrap">{formatCount(block.unclesCount, 'uncle')}</span>
          ),
          budget: BLOCK_COUNTS_PX,
        },
        { key: 'reward', tone: 'quiet', start: reward(block, stale), budget: BLOCK_REWARD_PX },
        {
          key: 'hardfork',
          tone: 'quiet',
          start: block.hardforkActivation && (
            <Link href="/hardforks" look="inline">
              <Facts>
                HF
                <Separator /> {block.hardforkActivation.shortName.toUpperCase()}
              </Facts>
            </Link>
          ),
        },
      ]}
    />
  );
}

/**
 * Board L1's 640 table, five columns in 608 px (readability F3-e, the coordinator's ruling): every
 * column at its honest budget, and the transaction count is the age's second line, as the hash is
 * the height's and the cycles the size's, so each row stays two lines. The reward is not a column
 * (it is paid eleven blocks later). 585 px: a table from a 585 px container, rows below.
 */
export const NARROW_COLUMNS: ListColumn<Block>[] = [
  {
    key: 'height',
    label: 'Height',
    // The block's stone and its gap (ROW_SEAL.block.footprint, 24) beside its two lines, the
    // widest height, "#99,999,999" at the key's 14 px (92.4), over the tight hash at 12 px (79.2),
    // and the gap: 132.4. Its 2 px spare went: a glyph advances exactly 0.6 em. A hardfork
    // activation is a third line, on its one block. The stone stands centred on the height's line
    // (RowSeal).
    minWidth: columnPx(
      ROW_SEAL.block.footprint +
        Math.max(
          textPx(WIDEST_BLOCK_NUMBER.length, fontPx('body')),
          // the hash under the number at the cell's 13 px (85.8), narrower than the number
          textPx(shortChars(SHORT_FORMS.tight.hash), fontPx('small'))
        ) +
        CELL_GAP_PX
    ),
    render: (block) => (
      <div className="flex items-start">
        <RowSeal id={blockSeal(block)} />
        <div className="min-w-0">
          {/* a block number is one figure: no table cell breaks inside it (ListTable) */}
          <Link href={`/blocks/${block.number}`} look="key" className={KEY}>
            {formatBlockNumber(block.number)}
          </Link>
          {/* an id in a cell, the reading ink at the cell's 13 px (BRIEF-ink-size-roles items 1, 2) */}
          <Hash hash={block.hash} size="tight" className="text-small block whitespace-nowrap" />
          {block.hardforkActivation && (
            // a link is never the meta size (BRIEF-ink-size-roles item 2)
            <Link href="/hardforks" look="inline" className="block">
              <Facts>
                HF
                <Separator /> {block.hardforkActivation.shortName.toUpperCase()}
              </Facts>
            </Link>
          )}
        </div>
      </div>
    ),
  },
  {
    key: 'age',
    label: 'Age · txs',
    // Two data of one cell on two lines: the age, "10y 364d ago" (12 characters at 13 px, 93.6),
    // over the transaction count and the proposals, "9,999 · 1,500p" (the count and the separator
    // at 13 px, 62.4; the proposals, up to the 1,500 a block may carry, a figure at the cell's 13
    // px, 46.8): 109.2, the wider, and the gap: 125.2 (it was 121.6 with the proposals at 12 px,
    // BRIEF-ink-size-roles item 2). A block's uncles ("· 1u") join that line, and stand under it only where
    // the count and the proposals already fill it. Age was 76 (it held "59m ago") and Txs 48.
    minWidth: columnPx(
      Math.max(
        textPx(WIDEST_AGE.length, fontPx('small')),
        textPx(`${WIDEST_COUNT} · `.length, fontPx('small')) +
          textPx(`${WIDEST_PROPOSALS}p`.length, fontPx('small'))
      ) + CELL_GAP_PX
    ),
    render: (block) => (
      <span className="block">
        <span className="block">
          {/* a time in a cell, the reading ink (BRIEF-ink-size-roles item 1) */}
          <Utc8Age timestamp={block.timestamp} className="text-text" />
        </span>
        <span className="block">
          <Dotted
            parts={[
              block.transactionSizes.length.toLocaleString('en-US'),
              block.proposalsCount > 0 && (
                // figures of the cell, the reading ink at its 13 px (BRIEF-ink-size-roles items 1, 2)
                <span key="p">{block.proposalsCount.toLocaleString('en-US')}p</span>
              ),
              block.unclesCount > 0 && <span key="u">{block.unclesCount}u</span>,
            ]}
          />
        </span>
      </span>
    ),
  },
  {
    key: 'miner',
    label: 'Miner',
    // The table's flexible column: an unnamed miner whole at the row size, "ckb1…4s93hhsj" (13
    // characters at 13 px, 101.4), and the gap; it takes what the container gives beyond the sum
    // (Size · cycles did), and a pool name longer than that ends in the one ellipsis.
    minWidth: columnPx(textPx(shortChars(SHORT_FORMS.row.address), fontPx('small')) + CELL_GAP_PX),
    width: 'auto',
    className: 'whitespace-nowrap truncate',
    render: (block) => miner(block, 'row'),
  },
  {
    key: 'fees',
    label: 'Fees, CKB',
    // Fees under 1,000 CKB, "999.99999999" (12 characters at 13 px, 93.6), and the gap, as the
    // wide table's. It was 96, which held fees under 10 CKB.
    minWidth: columnPx(textPx(WIDEST_BLOCK_FEES.length, fontPx('small')) + CELL_GAP_PX),
    numeric: true,
    render: (block) => fees(block, false),
  },
  {
    key: 'resources',
    label: 'Size · cycles',
    // The size over the cycles: the most cycles a block may take, "3,500,000,000" (13 characters
    // at 13 px, 101.4; "replay failed" is as long, genesis's "1,236,271 B" narrower), and no gap
    // (the last column). Its 2 px spare went.
    minWidth: columnPx(
      textPx(
        Math.max(
          MAX_BLOCK_CYCLES.toLocaleString('en-US').length,
          `${GENESIS_BLOCK_BYTES.toLocaleString('en-US')} B`.length
        ),
        fontPx('small')
      )
    ),
    numeric: true,
    className: '!whitespace-normal text-text',
    render: (block) => (
      <>
        <span className="block whitespace-nowrap">{block.size.toLocaleString('en-US')} B</span>
        {/* the cycles, a value; not run yet or a failed replay, the cell's content: the reading ink
            (BRIEF-ink-size-roles item 1: it was quiet) */}
        <span className="block whitespace-nowrap">
          {block.cycles === null
            ? block.cyclesStatus === 'failed'
              ? 'replay failed'
              : 'not yet run'
            : BigInt(block.cycles).toLocaleString('en-US')}
        </span>
      </>
    ),
  },
];
