# Architecture decision records

Short records of significant decisions: why, not only what. The rules:

1. Copy [0000-template.md](0000-template.md) to the next number, such as `0042-short-title.md`.
2. Open it as **Proposed** in the PR that needs it. It becomes **Accepted** when the PR merges.
3. Never rewrite an accepted ADR. Write a new one and mark the old one **Superseded by
   ADR-XXXX**.
4. Write an ADR when a choice is hard to reverse, changes a rule, a data format or a dependency,
   or someone will ask "why did we do this?" in six months.

Don't re-propose an accepted decision without new evidence.

<!-- own: records -->
| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-own-the-strategies.md) | The strategies are our own code; `tower` only in an adapter crate | Proposed |
| [0002](0002-one-settings-struct-with-a-fixed-order.md) | A pipeline is configured by one settings struct, and the library fixes the strategy order | Proposed |
| [0003](0003-share-a-pipeline-by-cloning.md) | A pipeline is shared by cloning; there is no registry of named pipelines | Proposed |
| [0004](0004-classify-results-through-a-trait.md) | Results are classified through a `Classify` trait, and a transient outcome carries the wait asked for | Proposed |
| [0005](0005-one-retry-budget-per-pipeline.md) | Each pipeline has its own retry budget, 10% of its calls by default | Proposed |
| [0006](0006-open-the-circuit-on-a-failure-ratio.md) | The circuit opens on a failure ratio over a rolling window, and a rejection ends the call | Proposed |
<!-- end own -->
