# Crate: sisa-resilience

Status: **Draft** | Accepted | Implemented in <version> · Published: yes · Label: `area:facade` · Commit scope: `facade`

## Purpose

The one crate an application depends on. It re-exports what applications use from
`sisa-resilience-core`, and will turn on the adapter and classifier crates through features. It
holds no code of its own.

## Public contract

Every public item of `sisa-resilience-core`. No features yet; none will be on by default.

## Behaviour

Re-exports only.

## Guarantees and limits

Those of the crates it re-exports.

## Errors

Those of `sisa-resilience-core`.

## Formats

None.
