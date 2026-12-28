# Observability

Pipelines trace through `tracing` and record metrics through the OpenTelemetry metrics API. They
don't export anything themselves: install an OpenTelemetry SDK, for example with an OTLP exporter,
and a `tracing` subscriber with the `tracing-opentelemetry` layer. A setup of your own must build on
the `opentelemetry` version the pipelines use, 0.33: a second version in the build has its own
global providers, and the pipelines would record into the ones you didn't install.

Install the meter provider before building the first pipeline. The first `Pipeline::new` creates
the instruments, from the provider installed at that time, so a provider installed later never
sees them.

## Metrics

All under the meter `sisa-resilience`, each with a `pipeline` attribute naming the pipeline. The
[`metrics` module docs](https://docs.rs/sisa-resilience-core/latest/sisa_resilience_core/metrics/)
list every metric with its attributes and what it counts.

| Metric | Type | Attributes |
| --- | --- | --- |
| `sisa.resilience.retries` | counter | `pipeline`, `reason`: `transient` or `timeout` |
| `sisa.resilience.retries.exhausted` | counter | `pipeline`, `cause`: `attempts`, `budget` or `deadline` |
| `sisa.resilience.timeouts` | counter | `pipeline`, `kind`: `total` or `attempt` |
| `sisa.resilience.rejections` | counter | `pipeline`, `strategy`: `breaker` or `bulkhead` |
| `sisa.resilience.breaker.state` | gauge | `pipeline`; 0 closed, 1 half-open, 2 open |
| `sisa.resilience.call.duration` | histogram, seconds | `pipeline`, `outcome`: `success`, `transient`, `permanent`, `timeout` or `rejected` |

`outcome` is what the classifier called the last attempt's result, `timeout` when a timeout
ended the call, or `rejected` when a strategy rejected it. Count calls with the histogram's count.
An attempt that times out and is retried counts once in `timeouts` and once in `retries`, with
`reason` `timeout`. The retry counts only when the operation starts again. A cancelled backoff
or a rejected retry adds nothing to that counter.

Each pipeline name keeps one set of series in the SDK for the life of the process. Keep names a
fixed set, one per dependency such as `payments-api`, and never put a tenant, a URL or other request
data in a name. There is no attempt-number attribute for the same reason.

Worth an alert ([Failures](architecture.md#failures) says what causes each):

- `timeouts` with `kind` `total` growing: callers wait the whole budget and get no answer.
- `retries.exhausted` above 0: calls failed with the dependency still failing; `cause` says
  whether the attempts, the budget or the deadline ran out.
- `retries` growing faster than calls: the dependency is degrading before it fails outright.
- `breaker.state` at 2: the circuit is open and callers get `CircuitOpen`; `rejections` says how
  many.
- `rejections` with `strategy` `bulkhead` above 0: the dependency is slower than the cap allows
  for, or the cap is too low.
- The `call.duration` p99 near `total_timeout_ms`: the timeout, not the dependency, sets latency.

## Spans

| Span | Level | Fields |
| --- | --- | --- |
| `pipeline execute` | info | `pipeline` |
| `pipeline attempt` | debug | `pipeline`, `attempt` (the number, from 1) |

`pipeline attempt` is a child of `pipeline execute`, and the operation's own spans are children of
its attempt. A call that returns an error, its own or a timeout, marks `pipeline execute` as an
error through `otel.status_code`. Inside an attempt, debug events say when a timeout elapsed and
what the classifier called the result.

Spans never carry what a call carried: no request, response, error message or URL. The info span
carries only the pipeline's name, so it is safe to keep in production. It makes one span per call,
so on a busy pipeline sample traces, with a `ParentBased(TraceIdRatioBased)` sampler for example,
so a call and the spans it causes are kept or dropped together.

## Logs

A timeout, a failed attempt or a rejection comes back to the caller as an error, so it is the
caller's to log, and the pipeline logs it at debug. A circuit opening or closing is one line at
info, `circuit opened` or `circuit closed`, with the pipeline's name; going half-open is debug. A
warning is kept for an error the library handles itself and the caller never sees.

Every target starts with `sisa_resilience`, so one filter covers all crates:

```sh
RUST_LOG=info,sisa_resilience=debug
```
