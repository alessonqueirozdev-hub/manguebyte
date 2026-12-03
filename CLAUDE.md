# Notes for Claude

## Rule zero: keep this computer's disk free

This rule comes before every other one, for people and for every agent and
sub-session.

- **Clean up after every build or test run you finish.** Run `cargo clean`
  (or delete `target/`) in each folder or worktree you built in, as
  long as no other session or build is using that `target/` at that
  moment. If one may be, leave it to whoever is building there and say so. A worktree's
  `target/` here reaches 20 GB.
- **Build lean while you work:**
  `export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only`.
- **When a piece of work ends** (committed, pushed, pull request open), clean
  its `target/`. Remove its worktree once you have checked that nothing
  uncommitted would be lost.
- **Builds that must be kept live on GitHub** (CI artifacts, releases), never
  on the local disk.
- **Check `df -h /` before large builds or parallel sessions.** With less than
  30 GB free, clean first and say so.

## Everything else

Read [AGENTS.md](AGENTS.md) for what matters when checking a change,
[CONTRIBUTING.md](CONTRIBUTING.md) for the rules for everyone, and
[docs/handoff/HANDOFF.md](docs/handoff/HANDOFF.md) for where the work stands.
