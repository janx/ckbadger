# Scripts, Code Cells, and References

This document records the script model ckbadger now uses when reasoning about script detail
pages, families, versions, code cells, and references.

## Why This Exists

Several different concepts have been mixed together in past code:

- runtime script references
- script bytecode versions
- concrete code cells on chain
- human-readable labels
- lock/type usage statistics

They are related, but they are not the same thing. The explorer should model them separately.

## Core Concepts

### Script Code

- The RISC-V binary stored in a code cell's data
- This is the actual bytecode executed by CKB-VM

### Script Version

- Identity: `H(script_code)`
- In practice this is the code cell's `data_hash`
- One script version means one exact byte-for-byte script code
- Different code means different version
- Same code in multiple cells is still the same version

Important:

- `version` is not a cell outpoint
- `version` is not a script label
- `version` is not the full script hash of `(code_hash, hash_type, args)`

### Code Cell Instance

- Identity: outpoint
- One concrete cell that stores a script version on chain
- A single version can have many code cell instances
- For a data-hash reference, any live code cell instance of the same version can supply the code.
- For a type-hash reference, the live dep cell must also carry the exact referenced type script
  hash. Equal binary bytes under a different type script do not satisfy that reference.

### Runtime Script Reference

- Identity: `(reference_hash, hash_type)`
- This is how a lock script or type script locates code at verification time

Important:

- `hash_type=type` means "match dep cells by type script hash"
- it does **not** mean the code cell is automatically protected by Type ID
- Type ID is one possible type script pattern, not the definition of type reference

There are two reference families:

1. Data-hash family
   - `reference_hash = data_hash = H(script_code)`
   - `hash_type` is one of `data`, `data1`, `data2`
   - These all reference the code by its data hash
   - The different `hash_type` values also encode VM-version semantics

2. Type-hash family
   - `reference_hash = type_hash_of_code_cell`
   - `hash_type = type`
   - This references code via the code cell's type script hash

So for one concrete code cell:

- it always has a data-hash reference family
- it has a type-hash reference family only if the code cell itself has a type script

### Script Family

- First-class human-readable grouping defined by metadata
- One metadata file defines one script family
- A family may cover one or many script versions
- A version belongs to zero or one family in ckbadger's current product model

Families are product metadata, not chain truth, but they are now persisted as first-class store
entities rather than inferred ad hoc at read time.

## Two Different Axes That Must Not Be Mixed

### `hash_type`

- Meaning: how the VM locates code
- Values: `data`, `type`, `data1`, `data2`

### script role / usage kind

- Meaning: whether the script appears as a cell's `lock` or `type`
- Values: `lock`, `type`

These are independent.

Examples:

- A script may be used as a lock script while still referencing code by `type`
- A script may be used as a type script while referencing code by `data1`

Therefore:

- `hash_type` is correctness-critical for code resolution
- `lock/type` is a usage-view dimension
- UI `kind` is not a substitute for `hash_type`

## Multiplicity Rules

### Version to Code Cells

- One version can have many code cell instances
- All those code cell instances have the same script bytecode
- Therefore all those code cell instances share the same `version = H(script_code)`

### Reference to Version

For data-hash references:

- this is direct, because `reference_hash = version_hash`

For type-hash references:

- a reference may match multiple code cells
- this is because type reference matches by type script hash, not by Type ID specifically
- this is only safe if all matched code cells have identical code
- therefore the explorer should resolve the type reference to one version if all matched cells
  share the same `data_hash`
- if matched code cells have different `data_hash` values, the reference is ambiguous and should
  be treated as invalid/broken for correctness purposes

This is the general CKB rule for `type` reference. Multiple matches are possible in principle.

### Type ID and Uniqueness

Type ID is a special case, not the general rule.

- A Type ID type script guarantees there is only one **live** cell with that specific type script
  hash at a time
- `cell_deps` must be live cells
- therefore if a code cell's type script is backed by Type ID, a `type` reference will normally
  have at most one distinct live code cell match at the current chain state

However, this still does **not** make a type reference version-stable over time.

- the old code cell can be consumed
- a new live code cell can be created with the same Type ID type hash
- the new cell may contain different code
- the same `type` reference then resolves to a new current version

So:

- `data` / `data1` / `data2` references are version-stable
- `type` references are chain-state-dependent
- `Type ID` gives current live uniqueness, not eternal version immutability

This aligns with CKB's multiple-match semantics for identical code.

### Resolution Matrix

This is the shortest way to reason about reference behavior:

| Reference form                         | Current-state live matches                                                         | Version stability          | Explorer interpretation                                                 |
| -------------------------------------- | ---------------------------------------------------------------------------------- | -------------------------- | ----------------------------------------------------------------------- |
| `data` / `data1` / `data2`             | may match multiple dep cells, but they all represent the same code by construction | stable                     | treat as one `version`, then list its code cell instances               |
| `type` on a generic type script        | may match multiple live code cells                                                 | not stable                 | valid only if all matched live code cells resolve to the same `version` |
| `type` on a Type ID-backed type script | usually one live code cell at a time                                               | not stable across upgrades | treat as a unique current live match, but not as an eternal version id  |

Two important consequences:

- "currently unique" is not the same thing as "historically immutable"
- when analyzing historical script execution, the canonical answer comes from that transaction's
  actual `cell_deps`, not from today's live-state lookup

### Historical Attribution

For explorer correctness, current-state resolution and historical attribution must stay separate.

- current-state resolution answers: "what does this bare reference resolve to now?"
- historical attribution answers: "what exact script code did this transaction execute then?"

For `data` / `data1` / `data2`, those answers line up naturally.

For `type`, they do not.

- a `type` reference may resolve to a different version after an upgrade
- therefore version-level historical execution must be attributed from each transaction's actual
  `cell_deps`
- it must not be recomputed later from today's live cells

This matters for indexing:

- reference-level stats can be aggregated by `(reference_hash, hash_type)`
- version-level stats must be aggregated by the exact `version = H(script_code)` resolved at the
  time the transaction is indexed

Created output locks are a separate case.

- creating an output does not execute its lock script
- therefore an output lock with `hash_type=type` does not get an exact version from the creating
  transaction's `cell_deps`
- the referenced code cell may even be absent from chain state entirely; this dead-ref output is
  still protocol-valid
- indexer state should still record the reference `(reference_hash, hash_type)` for that cell, but
  version-level attribution may be absent until a later spending transaction actually executes the
  lock with concrete deps

### Family to Versions

- One script family may point to many versions
- One version belongs to zero or one script family in ckbadger's current product model

The family relation comes from imported metadata. It must not be inferred from chain data.

### Family Provenance After Code Retirement

A registered family's Type ID reference keeps its family provenance when its code cell is
replaced with non-ELF data or burned. Imported metadata defines the registered references;
observed deployments on those references establish the versions in that registered lineage.
An arbitrary Type ID can copy a known binary and later switch to a different program. Such a
deployment is chain evidence, but does not register the reference as a permanent family member.

- The reference-to-version mapping answers only which executable is current. Retirement removes
  that mapping, while preserving observed deployments and version metadata.
- Family usage aggregates each member reference form once, including references whose current
  executable is absent. Cells can still use such references, and their earlier capacity deltas
  remain part of the family's history.
- Current version usage and executable lookup do not assign those cells to the last historical
  binary. Family totals can therefore include reference usage with no current version attribution.
- Reactivation restores the current executable binding without adding a second copy of the
  reference to family totals. Reorg handling restores both lineage and binding before rebuilding
  the same aggregates.
- Registration preserves every explicitly imported reference, including multiple references for
  one binary. Observing another deployment must not replace those registered anchors.
- An unregistered reference can have a current family through its active binary. Its deployment
  history alone does not establish a permanent family after retirement.
- A registered reference resolving outside its observed family is an invariant violation, not a
  reason to guess a different family or binary.

This family provenance does not identify the exact binary executed by a historical transaction;
that still requires the transaction's actual dependencies as described above.

## Recommended Explorer Model

Use these four entities:

1. `version`
   - identity: `version_hash = H(script_code)`

2. `reference`
   - identity: `(reference_hash, hash_type)`
   - data-hash references identify one version directly
   - type-hash references resolve to a version relative to the current chain state or the
     transaction's actual `cell_deps`

3. `code cell instance`
   - identity: outpoint
   - belongs to one `version`

4. `script family`
   - metadata-defined grouping over versions

Relationship summary:

```text
script family (optional)
        |
        v
    version = H(script_code)
      /   |    \
     /    |     \
reference reference code cell instance(s)
```

More precisely:

- `script family -> many versions`
- `version -> many code cell instances`
- `version <- many references`
- `type` reference resolution depends on which live code cells exist, unless uniqueness is
  guaranteed by the referenced type script pattern such as Type ID

## Route Semantics

### `/scripts`

Treat this as a script-family inventory route.

Backend behavior is:

1. enumerate persisted script families
2. sort/filter at the family level
3. surface family-level totals, not raw reference rows

This route must not enumerate `ScriptInfo`/reference-like rows and then try to merge them later.

### `/script/{hash}`

Treat `{hash}` as a reference-hash input, not automatically as a version id.

Backend behavior should be:

1. find all references whose `reference_hash == {hash}`
2. if the caller specified `hashType`, narrow to that exact reference
3. resolve the reference to a `version`
4. list code cell instances for that version

This route should not require frontend-provided `hashType` for correctness.
Query params may still be used as optional selectors or view hints.

For `type` references, this route is a "current chain state" view:

- if the referenced type script is Type ID-backed, the current live resolution is usually unique
- if not, multiple live code cell matches are possible
- if those matches disagree on code, the backend should surface ambiguity instead of guessing

Historical transactions are a separate problem. For a historical tx, the exact code cell resolution
must ultimately come from that transaction's actual `cell_deps`, not from today's live-state lookup.

### `/scripts/{name}`

Treat this as a script-family route.

Backend behavior should be:

1. load the persisted family by name
2. load all versions that belong to that family
3. for each version, return:
   - version-level totals
   - observed references
   - real code-cell deployments
4. render versions separately

This route is family-driven, not reference-driven.

Important:

- `versions[].deployments[]` are only real code-cell rows
- a version may have zero deployments and still remain a valid family member
- `versions[].references[]` are observed runtime references, not fake deployment rows
- `First Deployed At` means the earliest known deployment timestamp for that version, not the
  latest surviving code cell

## What The Explorer Should Show

For a script family detail page:

- family identity and metadata
- family-level usage totals
- one row per version

For each script version row:

- version identity (`version_hash`)
- observed references
- real code cell deployments
- total known code cell instances if useful
- optional family/version metadata
- usage stats split by lock/type role

For a version with zero deployments:

- the version row should still exist
- the deployment table should show an empty state
- the UI must not synthesize fake deployment rows just to preserve old shapes

It should not assume:

- one version has only one code cell instance
- one reference maps to only one code cell instance
- one family implies one version

## Naming Guidance

Avoid using `deployment` as a catch-all term.

Prefer:

- `version` for logical script bytecode identity
- `code cell instance` for one concrete outpoint
- `reference` for `(reference_hash, hash_type)`
- `script family` for metadata-defined human-readable grouping

If `deployment` is still used in some code or UI, it should mean a publication of a version on
chain, not the version itself.

## Common Modeling Mistakes

### Mistake 1: treating bare `code_hash` as the universal script identity

Wrong because:

- for `data` / `data1` / `data2`, `code_hash` is the version hash
- for `type`, `code_hash` is a reference hash, not the version hash
- for `type` with Type ID, it may uniquely identify the current live code cell, but it still does
  not become the immutable version identity

### Mistake 2: storing only one `hash_type` per `code_hash`

Wrong because:

- `hash_type` belongs to the reference identity
- the canonical key is `(reference_hash, hash_type)`

### Mistake 3: treating one code cell outpoint as the version

Wrong because:

- the same version may be deployed in multiple interchangeable code cells

### Mistake 4: relying on metadata labels for code resolution correctness

Wrong because:

- family metadata is optional from the chain's point of view
- unlabeled versions must still be fully queryable and resolvable from chain-derived indexes

## Script Resolution Implementation

Current resolution is split into two layers:

1. persisted `reference -> version -> family` state written by the indexer
2. code-cell lookup at API query time, from the indexer's code-cell indexes (below)

Persisted script-family CFs now include:

- `script_families`
- `script_versions_by_family`
- `script_reference_info`
- `script_reference_to_version`
- `script_family_by_name`

That means:

- raw reference usage is indexed and stored by `(reference_hash, hash_type)`
- current `reference -> version` mappings are materialized by the indexer
- family rollups are materialized by the indexer from reference/version state
- the API reads family/version/reference state directly instead of rebuilding families from
  `ScriptInfo`

Code-cell lookup uses the two code-cell indexes the indexer keeps (lane "scripts list"):

- `cell_by_data_hash` — one row per code cell ever created, live or consumed, with the creating
  transaction's index in its block and the block's time: whether a code cell carries a binary
  (one prefix seek), a version's first deployment (the rows of its first block), and the code
  cells listed for a version or a data-hash reference
- `live_code_cells_by_type` — one row per live code cell with a type script, Type ID included,
  with its binary, its lock and whether its type script is Type ID: a type-hash reference's
  current live matches and its custody, read from these rows alone (no cell is read)

So the explorer now follows this chain:

`reference -> version -> family`

with code-cell-instance lookup attached to the resolved version when needed.

## Practical Implications For ckbadger

The backend should own correctness with this chain:

`reference -> version -> family`

Then, separately:

`version -> code cell instances`

With these clarifications:

- for data-hash references, `reference -> version` is direct and immutable
- for type-hash references, `reference -> current live version` is a resolution step that depends
  on current live code cells unless the actual transaction `cell_deps` are known
- code-cell deployments are presentation of concrete outpoints, not substitutes for observed
  references
- family pages must not collapse observed references into fake deployment rows

The frontend should only own presentation state such as:

- which family/version/reference variant the user selected
- whether the user is viewing lock or type usage
- which real code cell deployment row is expanded

In particular:

- `hashType` is a backend correctness input, not a frontend guess
- `kind` is a usage-view hint only
- version/family grouping is a backend data-model concern, not a frontend merge heuristic

## Related References

Upstream sources (the `rfcs` and `docs.nervos.org` git submodules were removed;
nothing under `docs/` mirrors them):

- [RFC-0022 Transaction Structure](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0022-transaction-structure/0022-transaction-structure.md)
- [RFC-0029 Allow Script Multiple Matches on Identical Code](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0029-allow-script-multiple-matches-on-identical-code/0029-allow-script-multiple-matches-on-identical-code.md)
- [RFC-0032 CKB-VM Version Selection](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0032-ckb-vm-version-selection/0032-ckb-vm-version-selection.md)
- [RFC-0051 CKB2023](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0051-ckb2023/0051-ckb2023.md)
- [Nervos Docs — Type ID](https://docs.nervos.org/docs/script/type-id)
- [Nervos Docs — Data vs Type hash type](https://docs.nervos.org/docs/tech-explanation/data-type-diff)
