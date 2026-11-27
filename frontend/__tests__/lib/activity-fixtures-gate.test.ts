import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

/**
 * Every activity row a test serves goes through the checker (the third read's T SHOULD-1): 45
 * fixtures said `itemTypes: []` on rows that move an item or take a Nervos DAO step, so the feeds'
 * folds ran on keys the API cannot send. So a row is checked as it is made: `activityRead`
 * (__tests__/utils/activity-read.ts) refuses a row whose recognised codes the route and the
 * indexer would not state (C7, restated at the merge into resync/type-codes: `recognizedTypes`
 * replaced `itemTypes` and `itemTypesUnread`), as `pagedRead` refuses a page.
 *
 * The reader: an object literal in `__tests__/**` is an activity row where it states
 * `recognizedTypes` beside `participants` (the field only the API's activity rows carry); and a
 * row's override, where it writes over a spread a field the checker's rules read: the parties
 * (`participants`, whose items a row moves and whose tags mark a script call), its
 * `protocolActions` (a DAO step) or its `recognizedTypes` (the home fixture's DAO deposit was a
 * .bit oracle's row with its actions written over, so it kept the oracle's `[]`). It passes where
 * it is written inside the argument of a call of `activityRead(…)`, through the expressions it may
 * sit in (parentheses, `as`, `satisfies`, a `?:` branch, a spread into the row), or where it is
 * handed to a row builder of its own file: a function whose body makes its row through
 * `activityRead(…)`, so the overrides are checked in the row it makes
 * (`makeActivity({ recognizedTypes: [DAO], protocolActions: [deposit], … })`). And the checker's
 * own output: a row `activityRead` returns from its own body in its own module
 * (`CHECKER_MODULE`), the row it checked as the route states it (lane feed, the lead's F4), not one
 * a function nested in it returns. The fold rule's subjects (`RunSubject`: a `title` and
 * `parties`) and an item's context rows (an `itemId` and its own `protocolActions`) are not the
 * route's activity rows, and the reader leaves them.
 *
 * Its limits, what it cannot see: a row over a spread that writes only other fields, a row with no
 * literal of its own (built from a variable, or its keys computed), a row in a JSON fixture
 * (`*.json` is not read: the live feeds' fixture is a capture of the route's answer of
 * 2026-11-19, said in it, read through a translation, `__tests__/utils/live-activities.ts`), and a
 * row a helper outside `__tests__/` builds.
 *
 * A stand-in, until the live capture is redone after the re-sync: the capture predates the senders
 * bit, so its rows carry no `sent`. The folding tests mark as senders the parties whose CKB fell
 * (`components/activity-runs.test.tsx`), and the sender counts they pin ("31 senders", the twelve
 * runs) are counts of that stand-in, not of the route's `sent`. Re-capture the feeds over the
 * re-synced store (which states `sent`), read `sent` from the rows, and re-pin those counts.
 *
 * EXEMPT: the checker's own tests, whose rows are its inputs on purpose, to see them refused; and
 * the flow rule's (lib/tx-flows.ts), whose inputs are its pick of a row (the parties and the
 * actions), not a row the route sends.
 *
 * UNSENT: a row the route cannot send, written on purpose to see a page refuse it, goes through
 * `unsentRow(…)` instead, which checks nothing; its uses are pinned by file, each with its reason.
 */
const EXEMPT: Readonly<Record<string, string>> = {
  '__tests__/utils/activity-read.test.ts':
    'the checker’s own tests: rows the route cannot send are its inputs, to see them refused',
  '__tests__/lib/tx-flows.test.ts':
    'the flow rule’s own tests: its inputs are its pick of a row (the parties and the actions), not a row the route sends',
};

const UNSENT: Readonly<Record<string, { count: number; reason: string }>> = {
  '__tests__/components/activity-runs.test.tsx': {
    count: 1,
    reason:
      'runSubject refuses a row whose recognised codes are no list (null), by name (T MUST-2, carried to C7)',
  },
  '__tests__/components/asset-feed.test.tsx': {
    count: 1,
    reason:
      'a token feed row refuses, in its place, a row that draws every party and none holding the token its items say it moved (polish lane F, follow-up B)',
  },
};

const ROOT = join(__dirname, '..', '..');

/**
 * The checker's own module: the one file whose `activityRead` gives back the rows it checks, as the
 * route states them (a row it returns from its own body is its output, not a fixture's row).
 */
const CHECKER_MODULE = '__tests__/utils/activity-read.ts';

/** The function a statement belongs to: its nearest enclosing function of any kind, if a declaration. */
function functionOf(statement: ts.Node): ts.FunctionDeclaration | null {
  let node = statement.parent;
  while (node) {
    if (ts.isFunctionDeclaration(node)) return node;
    if (ts.isFunctionLike(node)) return null;
    node = node.parent;
  }
  return null;
}

/** Every TypeScript source under `__tests__`. */
function testSources(): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.tsx?$/.test(name)) out.push(path);
    }
  };
  walk(join(ROOT, '__tests__'));
  return out;
}

/** The activity rows of a source that no `activityRead(…)` holds, as `line: first key`. */
export function uncheckedRows(code: string, fileName = 'x.tsx'): string[] {
  return rowsOf(code, fileName).unchecked;
}

/** A source's activity rows: those no checker holds, and the count `unsentRow(…)` holds. */
function rowsOf(code: string, fileName: string): { unchecked: string[]; unsent: number } {
  const source = ts.createSourceFile(
    fileName,
    code,
    ts.ScriptTarget.Latest,
    true,
    fileName.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  );
  const out: string[] = [];
  let unsent = 0;
  const keyOf = (p: ts.ObjectLiteralElementLike) =>
    p.name && (ts.isIdentifier(p.name) || ts.isStringLiteral(p.name)) ? p.name.text : null;
  // the file's row builders: a function, declared or held by a const, whose body calls the checker
  const builders = new Set<string>();
  const callsChecker = (body: ts.Node): boolean => {
    let found = false;
    const walk = (n: ts.Node) => {
      if (
        ts.isCallExpression(n) &&
        ts.isIdentifier(n.expression) &&
        n.expression.text === 'activityRead'
      )
        found = true;
      if (!found) ts.forEachChild(n, walk);
    };
    walk(body);
    return found;
  };
  const findBuilders = (n: ts.Node) => {
    if (ts.isFunctionDeclaration(n) && n.name && n.body && callsChecker(n.body))
      builders.add(n.name.text);
    if (
      ts.isVariableDeclaration(n) &&
      ts.isIdentifier(n.name) &&
      n.initializer &&
      (ts.isArrowFunction(n.initializer) || ts.isFunctionExpression(n.initializer)) &&
      callsChecker(n.initializer.body)
    )
      builders.add(n.name.text);
    ts.forEachChild(n, findBuilders);
  };
  findBuilders(source);
  const checked = (literal: ts.Node): 'held' | 'unsent' | false => {
    let node: ts.Node = literal;
    while (node.parent) {
      const parent = node.parent;
      if (
        ts.isCallExpression(parent) &&
        ts.isIdentifier(parent.expression) &&
        (parent.expression.text === 'activityRead' || parent.expression.text === 'unsentRow')
      )
        return parent.arguments[0] === node
          ? parent.expression.text === 'activityRead'
            ? 'held'
            : 'unsent'
          : false;
      if (
        ts.isCallExpression(parent) &&
        ts.isIdentifier(parent.expression) &&
        builders.has(parent.expression.text)
      )
        return parent.arguments.some((a) => a === node) ? 'held' : false;
      // the checker's output: a row returned from activityRead's own body in its own module, the
      // row it checked as the route states it (lane feed); not one in a function nested in it
      if (ts.isReturnStatement(parent))
        return fileName === CHECKER_MODULE && functionOf(parent)?.name?.text === 'activityRead'
          ? 'held'
          : false;
      const passes =
        ts.isParenthesizedExpression(parent) ||
        ts.isAsExpression(parent) ||
        ts.isSatisfiesExpression(parent) ||
        ts.isConditionalExpression(parent) ||
        ts.isSpreadAssignment(parent) ||
        (ts.isObjectLiteralExpression(parent) && ts.isSpreadAssignment(node));
      if (!passes) return false;
      node = parent;
    }
    return false;
  };
  const visit = (node: ts.Node) => {
    if (ts.isObjectLiteralExpression(node)) {
      const keys = node.properties.map(keyOf);
      const spread = node.properties.some(ts.isSpreadAssignment);
      // the fold rule's subjects and an item's context rows are not the route's activity rows
      const other = ['title', 'parties', 'itemId'].some((k) => keys.includes(k));
      const row =
        !other &&
        ((keys.includes('recognizedTypes') && keys.includes('participants')) ||
          (spread &&
            ['participants', 'protocolActions', 'recognizedTypes'].some((k) => keys.includes(k))));
      const by = row && checked(node);
      if (by === 'unsent') unsent += 1;
      if (row && !by) {
        const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
        out.push(`${line + 1}: ${keys.filter(Boolean)[0]}`);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return { unchecked: out, unsent };
}

describe('the activity-row reader finds a row no checker holds, and passes one it holds', () => {
  it('finds a bare row, a row in a mock, a row over a spread; passes activityRead’s and the rule’s subjects', () => {
    expect(
      uncheckedRows(`
        const bare = { txHash: h, recognizedTypes: [], participants: [] };
        vi.mocked(api.getGlobalActivities).mockResolvedValue({ data: [{ recognizedTypes: [], participants: [] }] });
        const pool = { ...committed, blockNumber: null, recognizedTypes: [SUDT] };
        const held = activityRead({ txHash: h, recognizedTypes: [], participants: [] });
        const over = activityRead({ ...committed, recognizedTypes: [SUDT] } as Activity);
        const branch = activityRead(dao ? { ...base, recognizedTypes: [DAO] } : base);
        const subject = { title: 'Script call', recognizedTypes: [], parties: [] };
      `)
    ).toEqual(['2: txHash', '3: recognizedTypes', '4: blockNumber']);
  });

  it('leaves an override handed to a row builder of the file, which the builder checks as its row', () => {
    expect(
      uncheckedRows(`
        function makeActivity(o) { return activityRead({ txHash: h, recognizedTypes: [], participants: [], ...o }); }
        const row = (ps, over) => activityRead({ ...base, participants: ps, ...over });
        const deposit = makeActivity({ recognizedTypes: [DAO], protocolActions: [dao], participants: [p] });
        const moved = row([party('a')], { ...over, recognizedTypes: [SUDT] });
        const elsewhere = build({ txHash: h, recognizedTypes: [], participants: [] });
      `)
    ).toEqual(['6: txHash']);
  });

  // the home fixture's DAO deposit was a .bit oracle's row with its actions written over, so it kept
  // the oracle's codes []: an override of a field the rules read is a row of its own
  it('finds a row’s parties, actions or recognised codes written over a spread; leaves the rule’s subjects and an item’s context', () => {
    expect(
      uncheckedRows(`
        const deposit = { ...base, typeCalls: [], protocolActions: [dao] };
        const moved = { ...latest[2], participants: [{ ...p, itemDeltas: [token] }] };
        const typed = { ...row, recognizedTypes: [SUDT] };
        const held = activityRead({ ...base, protocolActions: [dao], recognizedTypes: [DAO] });
        const subject = { ...over, title: 'DAO Deposit', protocolActions: [dao] };
        const context = { ...context, itemId: '0x41', protocolActions: [] };
        const age = { ...feedSamples.tokenTransfer, blockNumber: 7 };
      `)
    ).toEqual(['2: typeCalls', '3: participants', '4: recognizedTypes']);
  });

  it('counts a row unsentRow holds apart, as no checker’s', () => {
    const code = `
      const refused = unsentRow({ ...moved(1), recognizedTypes: null });
      const held = activityRead({ ...moved(1), recognizedTypes: [SUDT] });
    `;
    expect(rowsOf(code, 'x.tsx')).toEqual({ unchecked: [], unsent: 1 });
  });

  // The lead's F4 on lane feed: the checker gives back the row it checked as the route states it,
  // `{ ...checked, participants, partyIds, … }`; that literal, returned from activityRead's own
  // body in the checker's own module, is the checker's output, not a fixture's row. There and only
  // there: the same literal elsewhere in that module, returned by a function of another name, or
  // returned by an activityRead of another file, is still found.
  it('passes the row activityRead returns from its own body in the checker’s module, and no other', () => {
    const code = `
      export function activityRead(checked) {
        const kept = { ...checked, participants: drawn };
        const inner = () => { return { ...checked, participants: drawn }; };
        return { ...checked, participants: drawn, partyIds: ids } as Stated;
      }
      function stateParties(checked) { return { ...checked, participants: drawn }; }
      const loose = { ...checked, participants: drawn };
    `;
    expect(uncheckedRows(code, '__tests__/utils/activity-read.ts')).toEqual([
      '3: participants',
      '4: participants',
      '7: participants',
      '8: participants',
    ]);
    expect(uncheckedRows(code, '__tests__/components/x.test.tsx')).toEqual([
      '3: participants',
      '4: participants',
      '5: participants',
      '7: participants',
      '8: participants',
    ]);
  });

  it('does not take a row handed to another call inside activityRead as held', () => {
    expect(
      uncheckedRows(`activityRead(build({ recognizedTypes: [], participants: [] }));`)
    ).toEqual(['1: recognizedTypes']);
  });
});

describe('every activity row of the suite goes through activityRead (the third read’s T SHOULD-1)', () => {
  const found: Record<string, string[]> = {};
  const unsent: Record<string, number> = {};
  for (const file of testSources()) {
    const path = relative(ROOT, file).split(sep).join('/');
    if (path in EXEMPT) continue;
    const rows = rowsOf(readFileSync(file, 'utf8'), path);
    if (rows.unchecked.length) found[path] = rows.unchecked;
    if (rows.unsent) unsent[path] = rows.unsent;
  }

  it('finds no activity row outside the checker', () => {
    expect(found).toEqual({});
  });

  it('writes a row the route cannot send only where the pinned list says, each with its reason', () => {
    expect(unsent).toEqual(
      Object.fromEntries(Object.entries(UNSENT).map(([path, { count }]) => [path, count]))
    );
    for (const { reason } of Object.values(UNSENT)) expect(reason.length).toBeGreaterThan(20);
  });

  it('exempts only the checker’s and the flow rule’s own tests, each with its reason', () => {
    expect(Object.keys(EXEMPT).sort()).toEqual([
      '__tests__/lib/tx-flows.test.ts',
      '__tests__/utils/activity-read.test.ts',
    ]);
    for (const reason of Object.values(EXEMPT)) expect(reason.length).toBeGreaterThan(20);
  });
});
