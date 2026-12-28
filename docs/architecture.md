# Architecture

A map of the code for contributors: the goals, the crate map, the order strategies run in, what
the library promises, what each failure does, and the rules that hold the design together. What
each crate does is in its [spec](specs/README.md), and the [decisions](adr/README.md) say why it is
this way. The words used everywhere are in the [docs index](README.md#words-used-everywhere). What
each type does for users is in its Rust docs.

## Goals

- **One pipeline per dependency.** Every call to `payments-api` goes through the same strategies,
  and clones share their state, so a circuit breaker sees every call.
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
    facade -.->|tower feature| tower[sisa-resilience-tower] --> core
    testing[sisa-resilience-testing] -.->|tests only| core
    examples[quickstart example] --> facade
```

| Crate and its spec | Published | Main types | What it holds |
| --- | --- | --- | --- |
| [`sisa-resilience`](specs/facade.md) | Yes | Everything below that an application uses | Re-exports only; the `tower` feature adds the tower adapter, and the classifier crates follow |
| [`sisa-resilience-core`](specs/core.md) | Yes | `Pipeline`, `PipelineSettings`, `CircuitBreakerSettings`, `BulkheadSettings`, `Classify`, `Outcome`, `Attempt`, `ResilienceError`, `SettingsError` | The pipeline, its settings and their limits, result classification, and the strategies |
| [`sisa-resilience-tower`](specs/tower.md) | Yes | `PipelineLayer`, `PipelineService` | A tower `Layer` and `Service` that run each request through a pipeline; the only crate that depends on tower |
| [`sisa-resilience-testing`](specs/testing.md) | No | `FakeDependency` | A dependency that answers from a script, for this workspace's tests |
| [`quickstart`](../examples/quickstart) | No | | Runnable examples: a pipeline calling a flaky dependency, and the same through `PipelineLayer` |

## Strategy order

A call runs through the strategies outermost first. Each one that a pipeline's settings leave off
is skipped; none can be moved.

```mermaid
flowchart LR
    call([execute]) --> total[Total timeout] --> retry[Retry] --> breaker[Circuit breaker] --> attempt[Attempt timeout] --> bulkhead[Bulkhead] --> operation([operation])
```

| # | Strategy | Setting | Default | Since |
| --- | --- | --- | --- | --- |
| 1 | Total timeout: the whole call, every attempt and wait included | `total_timeout_ms` | 30 s | 0.1.0 |
| 2 | Retry: another attempt after a transient failure or an attempt timeout, with jittered exponential backoff and a retry budget | `retry` | 3 attempts, 100 ms doubling to 5 s, full jitter, 10% budget | 0.1.0 |
| 3 | Circuit breaker: rejects attempts while too many recent ones failed | `circuit_breaker` | Off; when on, opens at 50% of at least 10 attempts in 30 s, for 30 s | 0.2.0 |
| 4 | Attempt timeout: one attempt | `attempt_timeout_ms` | 8 s | 0.1.0 |
| 5 | Bulkhead: caps attempts in flight, with a bounded queue | `bulkhead` | Off; when on, 100 at once and no queue | 0.2.0 |

Retry sits between the two timeouts, so each attempt gets its own timeout and every attempt and
wait counts against the total. The circuit breaker sits inside retry, so it counts every attempt,
and outside the attempt timeout, so an attempt that times out counts as a failure. The bulkhead
is innermost, so it caps attempts in flight, and a wait for a slot counts against the attempt
timeout.

### Retry

1. An attempt whose classifier says `Outcome::Transient`, or that runs past `attempt_timeout_ms`,
   may be retried; `Success` and `Permanent` end the call with that attempt's result.
2. The wait after attempt `n` is `base_delay_ms` × 2^(n − 1), at most `max_delay_ms`. Full jitter
   picks a random wait between 0 and that; `jitter = "none"` waits it exactly. A `retry_after` on
   the outcome, such as from `Retry-After`, raises the wait to at least that long.
3. The retry isn't made, and the call returns the last attempt's result, when `max_attempts`
   attempts are done, when the wait would reach the total timeout's deadline, or when the retry
   budget holds less than one retry; checked in that order, so only a retry that will happen
   spends budget.
4. The retry budget is a token bucket per pipeline, shared by its clones
   ([ADR-0005](adr/0005-one-retry-budget-per-pipeline.md)): each call adds `budget_ratio` of a
   retry rounded down to 15 decimal places. The budget starts full and holds at most 10 retries.
   A retry reserves one before backoff and spends it when the operation starts. Cancelling or
   rejecting it before then returns the reservation up to the cap.

### Circuit breaker

1. Closed: each attempt that ends counts in a window of the last `window_ms`, kept in 10 buckets.
   A transient outcome or an attempt timeout is a failure; `Success` and `Permanent` are not.
2. When an attempt fails and the window holds at least `min_attempts` attempts, `failure_ratio` of
   them failed, the circuit opens.
3. Open: every attempt is rejected with `ResilienceError::CircuitOpen` without running the
   operation, and the call ends with it, unretried, for `break_ms`.
4. Half-open: the first attempt after the break runs as the only probe. Its success closes the
   circuit with an empty window, its failure opens it again, and a probe dropped before it ends
   lets the next attempt probe instead
   ([ADR-0006](adr/0006-open-the-circuit-on-a-failure-ratio.md)).

```mermaid
stateDiagram-v2
    [*] --> Closed
    Closed --> Open: failure_ratio of at least min_attempts failed
    Open --> HalfOpen: break_ms passed, next attempt probes
    HalfOpen --> Closed: probe succeeded
    HalfOpen --> Open: probe failed
```

### Bulkhead

1. An attempt takes one of `max_concurrent` slots, shared by the pipeline's clones, and gives it
   back when it ends or is dropped.
2. With every slot taken, it waits for one in a queue of at most `max_queued` attempts, within its
   attempt timeout.
3. With the queue full too, it is rejected with `ResilienceError::BulkheadFull` without running
   the operation, and the call ends with it, unretried. The circuit breaker doesn't count a
   rejection: the dependency wasn't called.

## Guarantees and limits

| | |
| --- | --- |
| **Guaranteed** | A call returns within `total_timeout_ms` of `execute` starting, plus the time the operation's future takes to drop. |
| **Guaranteed** | An attempt is dropped within `attempt_timeout_ms` of starting, and its `ResilienceError::Timeout` names `Attempt`. |
| **Guaranteed** | Settings that `execute` uses passed `validate`: no zero duration, none over 365 days, at least one attempt, a base delay no longer than the max delay, a budget ratio over 0 and under 1, a failure ratio over 0 and at most 1, at least one breaker attempt, at least one bulkhead slot, and an attempt timeout under the total divided by `max_attempts`. |
| **Guaranteed** | A call makes at most `max_attempts` attempts, and retries never wait past the total timeout's deadline. |
| **Guaranteed** | Once a pipeline's saved retries are spent, its retries add at most `budget_ratio` extra calls per call, across all its clones. |
| **Guaranteed** | A retry after a transient outcome with a `retry_after` waits at least that long. |
| **Guaranteed** | While the circuit is open, the operation isn't run, and the call returns `ResilienceError::CircuitOpen` at once. At most one probe runs at a time. |
| **Guaranteed** | At most `max_concurrent` attempts of a pipeline and its clones run the operation at once, and at most `max_queued` wait for a slot. |
| **Not guaranteed** | A retry runs the operation again, so a write that reached the dependency before failing may be applied twice. Only retry idempotent operations, or classify their failures `Permanent`. |
| **Not guaranteed** | With no total timeout, a `retry_after` from the dependency is waited in full, however long. |
| **Not guaranteed** | A timeout drops the operation's future at its next `.await`. Work it started outside that future, or a request already sent, may still finish on the dependency. Only wrap operations whose cancellation is safe. |
| **Not guaranteed** | An operation that blocks its thread without an `.await` can't be timed out. |
| **Not guaranteed** | Each pipeline built with `with_settings` has its own breaker: two pipelines built for one dependency don't share a circuit. Build one and clone it. |

## Failures

| Failure | What the call returns | Where it shows |
| --- | --- | --- |
| The operation returns `Err` | `ResilienceError::Inner` with that error, from the last attempt | A debug event with the outcome its classifier gave |
| An attempt fails transiently or times out, and a retry is allowed | Nothing yet: the next attempt runs after the wait | A debug event `retrying` with the attempt and the wait |
| Retries stop: attempts done, the wait reaches the deadline, or the budget is spent | The last attempt's result | A debug event `retries stopped` with `cause` (`attempts`, `deadline` or `budget`) |
| The last attempt runs past `attempt_timeout_ms` | `ResilienceError::Timeout { kind: Attempt }` | A debug event `attempt timeout elapsed` |
| The circuit breaker is open, or half-open with a probe running | `ResilienceError::CircuitOpen`, with no retry | A debug event `circuit open; attempt rejected`; `sisa.resilience.rejections` with `strategy` `breaker` |
| The bulkhead's slots are taken and its queue full | `ResilienceError::BulkheadFull`, with no retry | A debug event `bulkhead full; attempt rejected`; `sisa.resilience.rejections` with `strategy` `bulkhead` |
| The circuit opens or closes | Nothing: the attempt's own result | An info event `circuit opened` or `circuit closed`; `sisa.resilience.breaker.state` |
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
- A pipeline holds no task and no global state; what clones share, such as the retry budget, the
  circuit breaker and the bulkhead, sits behind an `Arc` in the pipeline itself. The one global is the metric instruments, which
  OpenTelemetry's global meter provider makes process-wide anyway.
- Jitter's randomness comes from the standard library's `RandomState`, so retry needs no random
  number crate.
- Info spans and warnings carry the pipeline's name and the strategy, never what a call carried;
  debug events may carry the attempt number and the outcome.

## Decisions

Settled; reopen only with new evidence. Each one is an [ADR](adr/README.md), with its context and
the alternatives it was chosen over.
