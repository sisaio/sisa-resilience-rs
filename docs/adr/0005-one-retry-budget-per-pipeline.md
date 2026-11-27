# ADR-0005: One retry budget per pipeline

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

When a dependency fails, every caller retrying multiplies its load and slows its recovery. A retry
budget caps retries at a share of calls. It can be kept per pipeline or for the whole process.

## Decision

Each pipeline keeps its own budget, shared by its clones: a token bucket that each call fills by
`budget_ratio` (0.1 by default) and each retry empties by one. A retry with no token left doesn't
happen, and the call returns its last result.

## Consequences

- Retries to one dependency add at most about 10% load, whatever the other dependencies do.
- Bounded memory and no global state.

## Alternatives considered

- One budget for the process: a failing dependency spends the retries every other one needs.
- No budget, only `max_attempts`: three attempts triple the load during an outage.
