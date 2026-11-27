---
name: review-changes
description: Reviews a diff or pull request in sisa-resilience-rs, code and docs alike, against CI's checks, the design rules, the settled decisions and the docs conventions, and reports findings by severity. Use when asked to review, evaluate or check a change, a branch, a PR or a docs page, even if the word "review" isn't used.
---

# Review changes

Review what changed, not the whole crate, unless asked to review the whole repository (below).
Report findings; don't push fixes unless asked.

## Workflow

- [ ] Get the diff: the PR's diff, or `git diff main...HEAD` on a branch.
- [ ] Run the checks in [CONTRIBUTING.md](../../../CONTRIBUTING.md#build-and-check). Note each
      failure with its first error.
- [ ] Check the diff against the
      [rules](../../../docs/architecture.md#rules-that-hold-the-design-together), the
      [decisions](../../../docs/adr/README.md) and the
      [hard rules](../../../AGENTS.md#hard-rules) in AGENTS.md. The ones most often broken:
  - the strategy order lives in `Pipeline::execute` only, and settings never reorder it;
  - every timer runs on `tokio::time`; nothing reads the wall clock;
  - no new dependency in a library crate, and no resilience crate at all.
- [ ] Check what goes with the change: a test for each new behavior, doc comments on new public
      items, the crate's [spec](../../../docs/specs/README.md) when what it does changed, an
      [ADR](../../../docs/adr/README.md) for a choice that is hard to reverse, and `breaking` on
      the PR if the public API, a setting or the strategy order changed.
- [ ] Check the docs in the diff: doc comments are short and plain with an example where it
      helps, and never link a Markdown file; `docs/` pages use Mermaid for diagrams and tables
      over long lists; every relative link and `#anchor` resolves.
- [ ] Check each commit subject and the PR title against
      [Commit messages](../../../CONTRIBUTING.md#commit-messages): the type matches the change
      (`feat` only for something users can do now, `!` for a breaking change).
- [ ] Look for bugs: a lock held across `.await` or across a value's drop, duration arithmetic
      that can overflow, an error swallowed without a log, a wait that can outlive the total
      timeout, and the patterns below.
- [ ] Look for what only shows at scale or during an outage: a std lock or a long loop on an
      async thread, state that clones don't share when they should, a queue or buffer with no
      bound, and how many log lines and metric points each call makes while a dependency is
      failing.

## Bugs to look for

Shapes that pass CI in this kind of code. Look for the same shape anywhere in a change.

- A future dropped halfway (a timeout, a `select!`) that leaves shared state behind: a permit, a
  budget token, a half-open probe slot.
- A time read before waiting, then compared with what changed during the wait.
- A span or log line on a helper another path also calls, or an info line per failed call.
- A test that can't fail: a wait for a value the test never set, or a sleep standing in for proof
  that something happened. Break the code the test guards and watch it fail.

## Whole-repository review

- [ ] Start from `main`'s head and note its commit. Read
      [Guarantees and limits](../../../docs/architecture.md#guarantees-and-limits),
      [Failures](../../../docs/architecture.md#failures) and the rules first, then each crate.
- [ ] For each invariant below, check the test still guards it: break the code and see it fail.
      An invariant the docs promise with no test is a finding.
- [ ] Measure before calling something slow, in alternating rounds; for a change under 5%,
      compare callgrind instruction counts instead.
- [ ] Write the findings as one document: severity, evidence, and the fix grouped into proposed
      PRs, each needing its own issue.

| Invariant | Test |
| --- | --- |
| A slow attempt ends at the attempt timeout | `a_slow_attempt_fails_with_the_attempt_timeout` |
| A slow call ends at the total timeout | `a_slow_call_fails_with_the_total_timeout` |
| An attempt timeout not under the total is rejected | `an_attempt_timeout_not_under_the_total_is_rejected` |
| An unknown setting fails to deserialize | `an_unknown_setting_fails_to_deserialize` |
| A call can run on another task | `a_call_can_run_on_another_task` |

## Gotchas

- `execute` takes `FnMut(Attempt) -> Future`. An `async move` closure whose future borrows what it
  moved in is only `AsyncFnMut`, and doesn't fit: borrow instead (`async |attempt| ...`) and move
  the values into the task around the call.
- `cargo +1.89 check` can fail where stable passes. Read the exit code, not a piped tail.

## Report

```markdown
**Blocking**
- `crates/core/src/pipeline.rs:120`: what is wrong. Fix: what would fix it.

**Not blocking**
- `file:line`: what is wrong. Fix: what would fix it.

Checks: all passed, or the failing check and its first error.
```

If nothing blocks, say so in one line instead of the Blocking section.
