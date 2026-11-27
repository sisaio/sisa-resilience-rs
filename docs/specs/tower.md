# Crate: sisa-resilience-tower

Status: **Draft** | Accepted | Implemented in <version> · Published: yes · Label: `area:tower` · Commit scope: `tower`

## Purpose

Runs each request of a [tower](https://docs.rs/tower) service through a `Pipeline`, so a client
built from layers, such as hyper's or tonic's, gets the pipeline's strategies without wrapping
each call by hand. It holds no strategy of its own, and it is the only crate that depends on
tower, as [ADR-0001](../adr/0001-own-the-strategies.md) says.

## Public contract

| Item | For |
| --- | --- |
| `PipelineLayer<C>` | A `Layer` built with `new(pipeline)`; clone it, or the pipeline, to share the pipeline's state |
| `PipelineService<S, C>` | The `Service` it wraps `S` in, with `Response = S::Response` and `Error = ResilienceError<S::Error>` |

`PipelineService` needs `S: Service<Request> + Clone + Send + 'static` with a `Send` future,
response and error, `Request: Clone + Send + 'static`, and a classifier `C: Classify<S::Response,
S::Error>`. Its future is boxed.

## Behaviour

1. `poll_ready` is always ready: a request waits inside the pipeline, where the bulkhead, when it
   has one, caps it.
2. `call` runs the request through `Pipeline::execute`, on a clone of the pipeline.
3. Each attempt clones the inner service and the request, waits for the clone's `poll_ready`, and
   calls it. That wait is inside the attempt, so the attempt timeout bounds it and the bulkhead
   slot is held during it. An error from `poll_ready` is the attempt's result, as a `call` error
   would be.
4. The call returns the inner service's response, or a `ResilienceError` with its error, a
   timeout or a rejection, as [core](core.md#behaviour) says.

## Guarantees and limits

See [Guarantees and limits](../architecture.md#guarantees-and-limits). This crate adds none of its
own. A retry sends a clone of the request, so retry only requests whose clone is the same request,
and whose service is safe to call twice.

## Errors

| Type | Says |
| --- | --- |
| `ResilienceError<S::Error>` | Returned by the service's future: the inner service's error, a timeout or a rejection |

## Formats

None.
