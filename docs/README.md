# sisa-resilience docs

sisa-resilience runs every call a Rust service makes to a dependency through one pipeline of
strategies. Build a pipeline per dependency when the service starts, clone it wherever that
dependency is called, and run each call through `execute`. Add the `sisa-resilience` crate.

## Layout

```text
docs/
├── README.md          this page: the index and the words used everywhere
├── architecture.md    how the crates fit: goals, crate map, strategy order, guarantees, failures, rules
├── observability.md   the metrics, spans and logs, and what is worth an alert
├── specs/             what each crate does: one page per crate
├── adr/               architecture decision records: why it is this way
└── templates/         the crate spec and the flow; the ADR template is in adr/
```

At the repository root: [ROADMAP.md](../ROADMAP.md) for what comes next,
[CHANGELOG.md](../CHANGELOG.md) for what shipped, [CONTRIBUTING.md](../CONTRIBUTING.md) for the
checks, code style and Git rules, [SECURITY.md](../SECURITY.md), and [AGENTS.md](../AGENTS.md) for
coding agents. What each type does for users is in its Rust docs, not here.

## Where to start

| You want to | Read |
| --- | --- |
| See how the parts fit, the order strategies run in and what each failure does | [architecture.md](architecture.md) |
| Watch pipelines in production: metrics, spans, logs | [observability.md](observability.md) |
| Change or use one crate | Its page in [specs/](specs/README.md) |
| Know why something was chosen, before proposing another way | [adr/](adr/README.md) |
| Know what's next | [ROADMAP.md](../ROADMAP.md) |
| Contribute, commit, release | [CONTRIBUTING.md](../CONTRIBUTING.md) |

## Words used everywhere

- **Dependency**: anything a service calls that can fail or be slow: an HTTP API, a database, a
  cache, a queue.
- **Pipeline**: a `Pipeline`, the named set of strategies that every call to one dependency goes
  through. Its name, such as `payments-api`, tells pipelines apart in metrics and traces.
- **Strategy**: one thing a pipeline does to a call: a timeout, a retry, a circuit breaker or a
  bulkhead.
- **Circuit**: a pipeline's circuit breaker. Closed, it lets attempts through; open, it rejects
  them; half-open, it lets one through as a probe.
- **Bulkhead**: a pipeline's cap on attempts in flight, with a bounded queue for the ones waiting.
- **Call** and **attempt**: a call is one `execute`; each time it runs the operation is an attempt.
- **Outcome**: what a result means, as a `Classify` decides it: `Success`, `Transient` (worth
  another attempt, perhaps after a wait the dependency asked for) or `Permanent`.
- **Retry budget**: the retries a pipeline may still make, shared by its clones: each call adds
  `budget_ratio` of a retry and each retry takes one, so retries add at most that share of load.
- **Settings**: a `PipelineSettings`, with every duration in milliseconds in a field ending `_ms`.

## How docs grow

Docs change in the same PR as the code they describe.

1. **A change to what a crate does:** update its page in [specs/](specs/README.md).
2. **A new crate:** copy [templates/crate-spec.md](templates/crate-spec.md) to
   `specs/<crate>.md`, and add it to the [specs index](specs/README.md) and the
   [crate map](architecture.md#crates).
3. **A choice that is hard to reverse, or that changes a rule or a dependency:** write an
   [ADR](adr/README.md). An accepted ADR is never rewritten; a new one supersedes it.

A spec's `Status` moves from Draft to Accepted to Implemented.
