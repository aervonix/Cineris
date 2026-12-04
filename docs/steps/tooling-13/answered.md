# Answered in the thirteenth tooling step, on 2026-12-04

This step is not a numbered step of the build plan. CI verification sets the pace of every pull request, and the step builds the tools that cut that time, in the maintainers' order of priority, as small pull requests. Each pull request has a record of its own in [parts/](parts/).

## The maintainers' answers

- **The order.** A `mutate` run shared out among runners first; then a start-up A/B on one runner; then reading runs without a local machine; then `try`'s checks of what it is sent; then scratch tests on runners. Each is a pull request of its own, merged as it is ready.
- **What may change.** `try.yml` and the nightly may change; `ci.yml`'s required jobs, the tier budgets and what the blocking jobs run do not. `try` stays `workflow_dispatch` only, and the rule that a pull request's workflow may not download another run's artifacts stays.
- **`try`'s inputs in use.** Other sessions use `try` while this step builds it: every input and command form they use keeps working, and a new input is told to the maintainers before it is added.
