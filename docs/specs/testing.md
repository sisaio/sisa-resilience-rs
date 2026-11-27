# Crate: sisa-resilience-testing

Status: **Draft** | Accepted | Implemented in <version> · Published: no · Label: `area:testing` · Commit scope: `testing`

## Purpose

Helpers for this workspace's own tests. Not published, and not for applications: a chaos strategy
for applications' tests will be a feature of the published crates.

## Public contract

| Item | For |
| --- | --- |
| `FakeDependency<T, E>` | A dependency that answers each call from a script, after each answer's delay, and counts the calls |

## Behaviour

`FakeDependency::new().then(delay, result)` adds an answer; `call` takes the next one, waits its
delay on `tokio::time` and returns its result. Clones share the script and the count. A call with
no answer left panics, so a test that calls more often than it planned fails.

## Guarantees and limits

The delays run on Tokio time: under `start_paused = true` they pass at once.

## Errors

None of its own.

## Formats

None.
