# Crate: sisa-resilience

Status: **Draft** | Accepted | Implemented in <version> · Published: yes · Label: `area:facade` · Commit scope: `facade`

## Purpose

The one crate an application depends on. It re-exports what applications use from
`sisa-resilience-core`, and turns on the adapter crates, and later the classifiers, through
features. It
holds no code of its own.

## Public contract

Every public item of `sisa-resilience-core`, and, with a feature, an adapter crate. No feature is
on by default.

| Feature | Adds |
| --- | --- |
| `tower` | `sisa_resilience::tower`, the [`sisa-resilience-tower`](tower.md) crate |

## Behaviour

Re-exports only.

## Guarantees and limits

Those of the crates it re-exports.

## Errors

Those of `sisa-resilience-core`.

## Formats

None.
