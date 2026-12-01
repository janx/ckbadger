import { describe, expect, it } from 'vitest';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

/**
 * Board 18, ask 6 (the owner's word of 2026-12-01): the repository root's `pnpm build`, `pnpm lint`
 * and `pnpm dev` ran `pnpm --filter frontend …`; the frontend's package is named
 * `ckbadger-frontend`, so the filter matched no package and the command succeeded having done
 * nothing. CLAUDE.md and README.md tell readers to run them at the root. A filter names a package
 * by its name, so a rename on either side must break this test, not the build silently.
 */

const ROOT = join(__dirname, '..', '..', '..');
const json = (path: string) => JSON.parse(readFileSync(path, 'utf8'));

/** The workspace's packages, by name: each directory `pnpm-workspace.yaml` lists that has one. */
function workspacePackages(): Map<string, { scripts?: Record<string, string> }> {
  const yaml = readFileSync(join(ROOT, 'pnpm-workspace.yaml'), 'utf8');
  const dirs = [...yaml.matchAll(/^\s*-\s*['"]?([^'"\s]+)['"]?\s*$/gm)].map((m) => m[1]);
  if (dirs.length === 0) throw new Error('pnpm-workspace.yaml lists no packages');
  const packages = new Map<string, { scripts?: Record<string, string> }>();
  for (const dir of dirs) {
    if (/[*?{[]/.test(dir)) throw new Error(`pnpm-workspace.yaml: ${dir} is a pattern; read it`);
    const file = join(ROOT, dir, 'package.json');
    if (!existsSync(file)) continue;
    const pkg = json(file);
    packages.set(pkg.name, pkg);
  }
  return packages;
}

describe('the root’s pnpm scripts reach the packages they filter', () => {
  it('names a workspace package in every `pnpm --filter`, and runs a script that package has', () => {
    const scripts: Record<string, string> = json(join(ROOT, 'package.json')).scripts;
    const packages = workspacePackages();
    expect([...packages.keys()]).toContain(json(join(ROOT, 'frontend', 'package.json')).name);
    const filters = Object.entries(scripts).flatMap(([script, command]) =>
      [...command.matchAll(/\bpnpm\s+(?:--filter[=\s]|-F\s)\s*(\S+)\s+(?:run\s+)?(\S+)/g)].map(
        (m) => ({ script, name: m[1], run: m[2] })
      )
    );
    // the root's build, lint and dev each go through a filter: the test is not passed by none
    expect(filters.map((f) => f.script).sort()).toEqual(
      expect.arrayContaining(['build', 'dev', 'lint'])
    );
    for (const { script, name, run } of filters) {
      expect(packages.has(name), `root script "${script}" filters "${name}"`).toBe(true);
      expect(
        Object.keys(packages.get(name)!.scripts ?? {}),
        `root script "${script}" runs "${run}" in ${name}`
      ).toContain(run);
    }
  });
});
