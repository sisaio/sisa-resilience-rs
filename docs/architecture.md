# Architecture

A map of the code for contributors: the goals, the crate map, the order strategies run in, what
the library promises, what each failure does, and the rules that hold the design together. What
each crate does is in its [spec](specs/README.md), and the [decisions](adr/README.md) say why it is
this way. The words used everywhere are in the [docs index](README.md#words-used-everywhere). What
each type does for users is in its Rust docs.

## Goals

- **One pipeline per dependency.** Every call to `payments-api` goes through the same strategies,
  and clones share their state, so later strategies such as a circuit breaker see every call.
- **Results, not only errors.** A `Classify` says what each result means, so an HTTP 503 that
  arrives as `Ok` can be retried and a 400 that arrives as `Err` is not.
- **A fixed, documented order.** The library orders the strategies; settings only turn them on
  and tune them, so no pipeline has its attempt timeout outside its retries by mistake.
- **Settings in config.** A pipeline's settings are a serde struct that a config file fills in,
  checked once when the pipeline is built.
- **Small and explicit.** Building a pipeline is all the setup: no registry, no global state, no
  background task.

## Crates

```mermaid
flowchart TD
    facade[sisa-resilience] --> core[sisa-resilience-core]
    testing[sisa-resilience-testing] -.->|tests only| core
```

| Crate and its spec | Published | Main types | What it holds |
| --- | --- | --- | --- |
| [`sisa-resilience`](specs/facade.md) | Yes | Everything below that an application uses | Re-exports only; features add the adapter and classifier crates as they arrive |
| [`sisa-resilience-core`](specs/core.md) | Yes | `Pipeline`, `PipelineSettings`, `Classify`, `Outcome`, `Attempt`, `ResilienceError`, `SettingsError` | The pipeline, its settings and their limits, result classification, and the strategies |
| [`sisa-resilience-testing`](specs/testing.md) | No | `FakeDependency` | A dependency that answers from a script, for this workspace's tests |

## Strategy order

A call runs through the strategies outermost first. Each one that a pipeline's settings leave off
is skipped; none can be moved.

```mermaid
flowchart LR
    call([execute]) --> total[Total timeout] --> attempt[Attempt timeout] --> operation([operation])
```

| # | Strategy | Setting | Default | Since |
| --- | --- | --- | --- | --- |
| 1 | Total timeout: the whole call, every attempt and wait included | `total_timeout_ms` | 30 s | 0.1.0 |
| 2 | Attempt timeout: one attempt | `attempt_timeout_ms` | 8 s | 0.1.0 |

The strategies planned next take their place in this order, as the
[roadmap](../ROADMAP.md) says: retry between the two timeouts, then the circuit breaker, then the
bulkhead innermost, so the breaker counts every attempt and the bulkhead caps attempts in flight.

## Guarantees and limits

| | |
| --- | --- |
| **Guaranteed** | A call returns within `total_timeout_ms` of `execute` starting, plus the time the operation's future takes to drop. |
| **Guaranteed** | An attempt is dropped within `attempt_timeout_ms` of starting, and its `ResilienceError::Timeout` names `Attempt`. |
| **Guaranteed** | Settings that `execute` uses passed `validate`: no zero duration, none over 365 days, and an attempt timeout under the total. |
| **Not guaranteed** | A timeout drops the operation's future at its next `.await`. Work it started outside that future, or a request already sent, may still finish on the dependency. Only wrap operations whose cancellation is safe. |
| **Not guaranteed** | An operation that blocks its thread without an `.await` can't be timed out. |

## Failures

| Failure | What the call returns | Where it shows |
| --- | --- | --- |
| The operation returns `Err` | `ResilienceError::Inner` with that error | A debug event with the outcome its classifier gave |
| An attempt runs past `attempt_timeout_ms` | `ResilienceError::Timeout { kind: Attempt }` | A debug event `attempt timeout elapsed` |
| The call runs past `total_timeout_ms` | `ResilienceError::Timeout { kind: Total }` | A debug event `total timeout elapsed` |
| Settings out of range | `SettingsError` from `with_settings`, naming the field | The returned error |

## Rules that hold the design together

- The strategy order lives in `Pipeline::execute` and nowhere else; each strategy is one step in
  it, and a setting can only turn a strategy off or tune it.
- Durations in settings are `u64` milliseconds in fields that end `_ms`. A setting that can be off
  is an `Option`, off with `None`, and `validate` rejects `0` and a duration over 365 days, naming
  the field. Settings reject unknown fields, so a misspelled one can't keep its default silently.
- Every timer runs on `tokio::time`, so paused test time moves it. Nothing reads the wall clock;
  `clippy.toml` bans `SystemTime::now`, `Instant::now` and `thread::sleep`.
- A pipeline holds no task and no global state; what clones share sits behind an `Arc` in the
  pipeline itself. The one global is the metric instruments, which OpenTelemetry's global meter
  provider makes process-wide anyway.
- Info spans and warnings carry the pipeline's name and the strategy, never what a call carried;
  debug events may carry the attempt number and the outcome.

## Decisions

Settled; reopen only with new evidence. Each one is an [ADR](adr/README.md), with its context and
the alternatives it was chosen over.
