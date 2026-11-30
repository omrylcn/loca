# Design (moved)

The binding architecture document is now [ARCHITECTURE.md](ARCHITECTURE.md):
the invariants the code keeps, why, where they live, and what checks them.
The vocabulary is in [docs/concepts.md](docs/concepts.md) and the wire
contract in [docs/protocol.md](docs/protocol.md). The product rules are in
[PRINCIPLES.md](PRINCIPLES.md).

This file used to hold a Turkish design summary. Code comments, tests and
ADR 0003 still cite its sections ("DESIGN §5g", "DESIGN \"Gruplar\"",
`DESIGN.md:<line>`); those citations refer to that text, which is in the
repository history at the release tag `v0.28.0`
(`git show v0.28.0:DESIGN.md`). Its rules that were
still true were carried into ARCHITECTURE.md, concepts and protocol; the
ones the code contradicted (the loca description "does not exist yet", the
notification senders, who reviews a Board task) were not.
