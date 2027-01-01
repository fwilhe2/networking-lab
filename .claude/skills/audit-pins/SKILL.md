---
name: audit-pins
description: Audit every pinned or held-back dependency (exact versions and ignore rules, tool versions in workflows, the Rust version, Debian's release in the images) and the Dependabot configuration itself, so nothing stays on an old version by inertia. Lifts each pin whose reason no longer holds when the checks pass, and reports the rest with what each waits for. Use when the user asks about pinned, outdated, stuck or held-back dependencies, or about Dependabot's configuration.
---

# Audit the pins

Dependabot moves what it is allowed to move: crates, actions and the Rust version. A pin is outside its reach. Each
was right when it was made, and nobody is told when its reason is gone. This skill finds them, lifts what can be
lifted, and reports the rest.

Lift what the checks prove safe without asking. Ask when it changes what someone who runs a lab would see, needs a
migration, or brings new terms (`CLAUDE.md`).

## 0. Find every pin

```sh
grep -rnE '"(=|<)|version = "(=|<)' --include=Cargo.toml --exclude-dir=target .
grep -n 'ignore' .github/dependabot.yml deny.toml
grep -rnE 'tool: |cargo install|ubuntu-[0-9]|runs-on: [a-z]+-[0-9]' .github/workflows
cat rust-toolchain.toml
grep -rn '^FROM\|trixie' engine/images core/src/plan.rs .github/workflows/images.yml
cargo update --workspace --dry-run --verbose 2>&1 | grep -i available     # held in Cargo.lock
```

## 1. For each pin: reason, condition, upstream

1. **Reason.** The comment beside it, and `git log -S'<the line>'`. A pin without a written reason is a finding: write
   the reason down, or lift the pin.
2. **Condition.** What has to happen for the pin to go.
3. **Upstream now.** `cargo info <crate>` for crates and for tools from crates.io, `gh release list -R <owner>/<repo>
   --limit 3` for others.

Then it is **liftable**, **still held** (say beside the pin what it waits for, and when that was last checked), or held
for a **stale reason** (correct the comment or lift it).

Held on purpose, and not findings:

- **Debian's codename** in the images. They follow a tag and not a digest, because they are built anew every week
  (`doc/third-party.md`). A new Debian stable is a decision for the user (`doc/design.md`, OQ-13).
- **The oldest Ubuntu in `packages.yml`.** It decides the oldest glibc the packages run on. Moving it drops systems.

## 2. Lift what can be lifted

One pin at a time, or one group that must move together:

1. Bump it, run `cargo update -p <crate>`, and read what else moved in `Cargo.lock`.
2. Run `scripts/check.sh` and `cargo deny --locked check advisories bans sources`. What touches `engine` or the images
   also needs `NETWORKING_LAB_TEST_ENGINE=podman cargo test --test engine -- --test-threads=2`, and the same with docker.
   `cargo-deb` and `cargo-generate-rpm` are proved by `scripts/package.sh` and `scripts/try-packages.sh`.
3. `core/tests/third_party.rs` rewrites the licence list and fails once. Read the diff, and commit it with the bump.
4. Green: commit, saying why it was held and what cleared it. Small mechanical changes go into the same commit. For
   anything larger, report the errors and leave the pin.

## 3. Audit the Dependabot configuration

- **Coverage.** Every manifest has an entry: `cargo`, `github-actions`, `rust-toolchain`. Tool versions in `tool:` and
  `cargo install` are outside Dependabot, and step 1 covers them.
- **Ignore rules,** there and in `deny.toml`, each have a reason and the condition that lifts them.
- **Stuck pull requests.** `gh pr list --author app/dependabot --json number,title,createdAt,statusCheckRollup`. One older
  than two weeks or with red checks is a finding. If only the third-party list is stale, see `scripts/third-party.sh`;
  if its workflow could not push, `PUSH_TOKEN` may have expired, and only the user can renew it. Merging is the user's.

## 4. Commit and report

One commit per pin, paths staged explicitly, and pushed. Then one table:

| Pin | Held at | Newest | Waits for | Done |
|---|---|---|---|---|

Below it the findings about Dependabot, and the questions for the user, asked with `AskUserQuestion` in one batch.
