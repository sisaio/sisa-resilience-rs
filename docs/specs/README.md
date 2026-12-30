# Specs

What each crate does, written so it can be built, reviewed and tested against. One page per
crate, all with the same sections: purpose, public contract, behaviour, guarantees and limits,
errors, and formats.

<!-- own: specs -->
| Crate | Spec | Holds |
| --- | --- | --- |
| `sisa-resilience` | [facade.md](facade.md) | The re-exports and the features |
| `sisa-resilience-core` | [core.md](core.md) | The pipeline, its settings, result classification and the strategies |
| `sisa-resilience-tower` | [tower.md](tower.md) | The tower layer and service over a pipeline |
| `sisa-resilience-testing` | [testing.md](testing.md) | The test helpers; not published |
<!-- end own -->

What spans the crates is one level up: how they fit in [Architecture](../architecture.md), and the
other pages the [docs index](../README.md) lists.

Changing what a crate does: update its page in the same PR. A new crate starts from
[templates/crate-spec.md](../templates/crate-spec.md). A choice that is hard to reverse gets an
[ADR](../adr/README.md). Planned work goes in the [roadmap](../../ROADMAP.md), not here: a spec
says what the code does, and marks what is still open as an open question.
