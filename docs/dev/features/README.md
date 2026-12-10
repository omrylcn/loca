# Feature pages

One page per user-facing feature, at most 70 lines; read it before you search.
Sections, in this order:

1. `## What it is` (three lines) and 2. `## Sub-features` (a list).
3. `## Where it lives`: source files (server, protocol, web JS, CSS), one phrase each.
4. `## Wire`: REST routes and socket frames by name, pointing to the protocol docs.
5. `## How a user reaches it`: clicks and screens, as the user sees them.
6. `## How to drive it in a test`: the spec files, the setup helpers they define, the command.
7. `## Invariants`: ARCHITECTURE.md ids and PRINCIPLES.md sections that bind it.
8. `## Traps`: lessons from fixes, not their history.

A file two features use is listed on the page of the feature it was written
for; the other has it only on a `- also uses: <file> (see <page>)` line under
"Where it lives" ("no page yet" when its feature has none). `change-insight.py`
names both pages. `scripts/check-feature-map.py` (in `make quick`) fails on a
missing section, a page over its limit, a path in backticks that does not
exist, a private file, or a file listed as its own by two pages.
