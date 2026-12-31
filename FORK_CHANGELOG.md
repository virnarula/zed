# Vir’s Zed fork

`main` is the custom branch. `origin` is `https://github.com/virnarula/zed.git`;
`upstream` is `https://github.com/zed-industries/zed.git`. `upstream/main` is the
remote-tracking reference for stock Zed; do not develop on it.

## Feature record

### Changed Fork Thread worktree contents

The [original picker](https://github.com/virnarula/zed/commit/bbfcaa190c96e3b8aa69f9e860e47811a4f21d53) started a clean branch.
The [saved-file revision](https://github.com/virnarula/zed/compare/bbfcaa190c...local/fork-thread-worktree)
keeps **Same working tree** as the default. **New worktree** starts detached
at the same commit with a copy of saved changes and non-ignored untracked
files. Staging selections and unsaved edits stay in the source workspace.
See [Forking a Thread](docs/src/ai/agent-panel.md#fork-thread) for usage and limits.

### Added: Quote in Chat

- Implementation: `7b1953cc6b11de1019bae19ab07c5fe7f2908251`.
- Upstream base: `729ff577c89b4a54253cd8cde5fa253e7a0c6c88`.
- Status: active.
- Select text in an agent response, right-click, and choose **Quote in Chat**
  below **Copy as Markdown**. The selected Markdown is appended as a blockquote
  to the composer without sending. Existing draft text and attachments survive;
  the composer receives focus and the insertion has its own undo transaction.
- The action is hidden for unselected text, thinking blocks, user messages, and
  read-only composers. The clipboard is unchanged.
- Validation: all four `cargo test -p agent_ui quote_in_chat` tests passed;
  `test_message_context_menu_copies_selected_content` passed. These include
  context-menu interaction and sending the quoted follow-up to a stub native
  model. `rustfmt --check --edition 2024` and `git diff --check` passed.
  The locked release-fast Zed build passed after downloading missing cached
  dependencies. The exact local **Build Zed (release-fast)** script then passed
  offline; the resulting binary's `--help` worked and `ldd` found no missing
  libraries. This binary does not support `--version`. Its embedded commit hash
  is the feature worktree base (`729ff577c8`); the two feature source files were
  verified identical to main. No live model request or interactive desktop
  session was verified.
- The README review note and machine-specific `.zed/tasks.json` build task are
  intentionally outside this feature commit, preserved in the feature worktree.

## Maintenance

Start in `/home/vir/workspaces/zed` on `main` with a clean index and working tree.
Keep unrelated work in its existing worktree; do not stash or reset it implicitly.

1. Fetch stock Zed with `git fetch upstream` and review
   `git log --oneline main..upstream/main`.
2. Make a uniquely named local safety branch, for example
   `git branch backup/main-before-update-YYYYMMDD main`.
3. Run `git merge upstream/main` on `main`. Merge preserves feature commit IDs
   and the revert record. Resolve conflicts deliberately; `git merge --abort`
   returns to the pre-merge state if necessary.
4. Run the targeted feature and selection-menu tests, formatting checks, and a
   Zed build before using the updated binary. Record the new upstream base and
   any changed behavior here in a separate documentation commit.
5. To undo a feature, use `git revert <implementation-commit>` rather than
   deleting its history. Add an **Undone** entry with the original commit,
   revert commit, reason, replacement if any, and verification results. Change
   the original entry’s status to undone. To restore it, revert the revert and
   record the new commit as **Restored**.
6. For a modification, use a focused new commit and add a **Changed** entry
   linking the old and new commits and describing the behavior difference.

Local checks (use the machine’s build environment if required):

```sh
cargo test --locked --offline -p agent_ui quote_in_chat
cargo test --locked --offline -p agent_ui test_message_context_menu_copies_selected_content
```

On this Ubuntu machine, the existing build environment is
`~/.cache/zed-source-build/build-env.sh`; the feature worktree’s local Zed task
**Build Zed (release-fast)** invokes
`~/.cache/zed-source-build/build-quote-in-chat-release-fast.sh`.
That script builds the feature worktree, so ensure its source matches `main`
before treating its binary as verification of a later main update. These local
scripts and cached build dependencies are not part of the fork.

Keep pushes, GitHub settings changes, and PR creation as separate explicit actions.

## Proposed: Compact Tool Calls

Status: proposed for review, not merged. Original implementation: `7d063095e6fe873ef3fb9812b8e0c6169ec79a45`; integrated on fork main `2d49c472f4` in an isolated review branch.

Consecutive eligible tool calls form expandable groups by default (`agent.compact_tool_calls: true`). Group, input, and output disclosures preserve access to details; disabling the setting restores legacy cards. Pending permissions, sandbox warnings, and subagent/session references remain outside groups. Grouping consumes shared ACP entries rather than a Codex-specific agent path. Generic ACP simulation is evidence of adapter neutrality; live adapter sessions are separate validation.

Formatting and diff whitespace checks passed on the integrated branch. Targeted regression compilation is pending; the earlier feature-branch test/build and Mac demo do not substitute for integrated-branch validation. Record the review and merge outcome in a follow-up entry.

### Changed: Compact Tool Calls review corrections (proposed)

- Apply the existing cancellation visibility predicate before grouping as well as in legacy rendering. Canceled calls without visible content stay hidden; visible canceled calls have a muted Canceled status and are excluded from failure counts, including terminal exit failures.
- A terminal background event clears only that call's compact output disclosure, refreshes its row, and retains group and command disclosure alongside the existing legacy collapse.
- Seven focused compact-tool tests pass, including generic ACP v2 cancellation UI, legacy visibility, mixed-status summary, and the actual terminal background event handler. No Codex-specific condition was added.
- Full integrated agent_ui regression suite passed: 627 tests, zero failures. Optimized binary build and live external adapter/desktop smoke were not repeated for these corrections; deterministic GPUI interaction tests exercise the UI path. The isolated worktree has no optimized build cache, so a fresh optimized build was deferred to avoid concurrent clean-build resource use.
- Still proposed, not merged. The temporary README review marker was removed separately with Vir's explicit approval.
