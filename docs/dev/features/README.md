# Feature pages

One page per user-facing feature, at most 70 lines; read it before you search, and after
`scripts/area-status.py <page>`: `Verified: X.Y.Z` under its title is the version it was last compared with.
Sections, in this order:

1. `## What it is` (three lines) and 2. `## Sub-features` (a list).
3. `## Where it lives`: files, directories or globs; a phrase only where `docs/code-map.md` does not say it.
4. `## Wire`: REST routes and socket frames by name, pointing to the protocol docs.
5. `## How a user reaches it`: clicks and screens, as the user sees them.
6. `## How to drive it in a test`: the test files (browser spec, kit or Rust test), their helpers, the command.
7. `## Invariants`: ARCHITECTURE.md ids and PRINCIPLES.md sections that bind it. 8. `## Traps`: lessons from fixes.
9. `## Decisions`, required on a verified page: at most six that change what the next agent does, each with
   why, its evidence (a file, test, ADR, PRINCIPLES heading or commit) and what it replaced; a rule with a home is named, not copied.

A file is listed as its own by the page of the feature it was written for; another page lists it on
`- also uses: <file> (see <page>)` ("no page" when its feature has none). A file one page names is not
another's whose glob covers it. `change-insight.py` names both pages; `area-status.py` counts a page's own
files. `scripts/check-feature-map.py` (in `make quick`) fails on a missing section, a page over its limit, a
path in backticks that does not exist, a private file, or a file two pages list as their own.
