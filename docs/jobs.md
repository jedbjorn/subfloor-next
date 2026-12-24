# Background jobs

Use background jobs for long-running local commands such as tests and static checks. The host supervises one background command at a time independently of its one-model-turn queue. Jobs can outlive a chat turn, browser tab or desktop client. The host must stay running.

## Start a job

In any chat or Team sprint, on Codex, Claude Code or OpenCode, ask the agent to run a long command using `sc job`. For example, ask it to start your Python tests as a background job and report the job ID. Subfloor provides the `sc` client in that turn's sandbox. A job starts from a snapshot of the conversation worktree, including non-ignored edits, excluding `.subfloor-outputs`.

```sh
sc job start --label 'Python tests' --timeout 1800 -- python3 -B -m unittest discover
sc job list
sc job status 1
sc job tail 1 --lines 60
sc job wait 1 --for 30
sc job kill 1
```

Substitute the returned numeric ID. These commands are scoped to the agent's chat. An agent can inspect its earlier jobs in that chat. For shell features such as pipelines, provide a shell explicitly after `--`.

As the local server operator, use the packaged CLI directly with the desired project UUID from `./scripts/subfloor cli projects`. The local operator client starts jobs on committed project HEAD.

```sh
./scripts/sc job start --project PROJECT_ID --label 'Python tests' --timeout 1800 -- python3 -B -m unittest discover
./scripts/sc job list --project PROJECT_ID
./scripts/sc job status 1
./scripts/sc job tail 1 --lines 60
./scripts/sc job wait 1 --for 30
./scripts/sc job kill 1
```

`./scripts/subfloor cli job` also routes to `sc job`. Use `--json` on any job subcommand for machine-readable status. The command timeout defaults to 3,600 seconds and accepts 1–86,400 seconds. Several jobs run at once when memory and processors allow, each in its own copy of the checkout. Up to 50 can be queued or running per server. `wait --for` waits up to 1–3,600 seconds (default 30) and returns exit code 0 on success, 1 on a terminal failure, or 124 if the job is still active at the wait deadline. If a submission response is lost, check `sc job list` before trying another start.

## Inspect jobs and request a continuation

In **Chats**, choose **Jobs** (Background jobs on small screens) to list your latest 100 jobs in the project. Open a job to view its live log and status. Agent-started jobs also appear below the originating chat response and can link back to its conversation. A sprint with a pending wake remains on the running board and offers **View jobs** when the original turn finishes.

Before submitting an Ask, an unreviewed Build or a sprint, on any harness, optionally select **Wake DEV when jobs finish** (the chat's own role is named). The server CLI equivalent is `./scripts/subfloor cli run PROJECT_ID build '...' --wake-on-jobs` (or `sprint` in Team mode, with a scope and acceptance criteria in the prompt). If that turn starts jobs and produces an answer, the server can queue one continuation after all those jobs and the originating turn settle. This authorizes another model turn. Independent review, planner handoffs and Live drive are mutually exclusive with job wake. The integrated delivery owns its own continuation and verification procedure. Jobs can also run without wake, in every unit and in repairs. The agent receives a host-generated instruction to inspect the job results, continue the original task if needed, verify and report blockers. The follow-up can resume a compatible native session. Jobs launched in that continuation have wake disabled.

The board tracks background waits and follow-up steps under the original assignment. Timings for an automatic continuation are separate from the initiating run and excluded from comparable-history estimates. The wake is skipped if the source was cancelled, access was revoked, a newer turn superseded it, jobs were cancelled or lost, or the dev settings have changed. A failed command or timeout can still wake DEV so it can diagnose the result. A reserve-blocked follow-up requires manual continuation. Watch the original chat's wake status and the new **Job follow-up** turn when queued.

| Job state | Meaning |
| --- | --- |
| Queued / Running | Waiting for the background worker or executing. |
| Passed | The snapshot command returned exit code 0. |
| Exit N / Failed | Nonzero exit code or setup/supervision failure. |
| Timed out | The host stopped execution at the job timeout. |
| Cancelled | A stop request or cancelled/revoked source stopped the job. |
| Interrupted | The server went down three times in a row while it ran. |

A job that ran when the server went down runs again from the start in its own copy of the files, and its state says **Restarted**. What a job did over the network, it does again. The turn waiting for it continues once, with the final result.

Use **Stop job** and confirm in the job panel or `sc job kill ID` to cancel queued or running work. A separate chat/sprint cancel applies to the lead and its associated active jobs.

## What uses a port or the memory

An agent's turn cannot see the computer's other programs. `sc programs` asks the server: the programs that use the most memory and the ports in use, by name. `sc programs --port 3000` names what uses one port, or says it is free. Agents get names only, never command lines, and nothing to stop those programs with. In your own terminal use `ss -ltnp` or a system monitor.

## Execution boundaries

Each job executes on a disposable local copy of its recorded Git tree in the same kind of isolated Bubblewrap sandbox used for local verification. It gets a private home, scratch storage, system tools and the server's network, so a job can download packages and call services. It has none of the server's credentials and no SSH. Build products and file edits in the copy are discarded. The host stores the tree ID, job status, exit code and the combined standard output and error. An agent gets a log of up to 15 KB whole. A longer one is shortened to its last lines, a summary marked as such and the path of the whole log, which `sc job tail` also refreshes while the job runs. Logs expire 24 hours after finish, leaving the status record.

Use jobs for standalone local checks that can run with installed tools and the snapshot's files. Remote dev runner checks and configured environment add-ons belong to the normal saved verification flow in [Admin](admin.md). A passing job can inform DEV's work, while Verified requires the assigned environment's actual saved check on the unchanged candidate.

Starting an independent job is available through the local server CLI. Agents can start jobs in every Ask, Build and sprint unit, on Codex, Claude Code and OpenCode. A job from an Ask runs on its copy like any other, so the project stays unchanged. The project UI lets each authorized member inspect or stop their own jobs. The agent-side `sc` client uses a turn-local mailbox with its project, chat and owner fixed by the host. Job output is data and the wake instruction comes from the host. The optional continuation belongs to the original agent-started turn.
