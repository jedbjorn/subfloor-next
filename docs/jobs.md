# Background jobs

Use background jobs for long-running local commands such as tests and static checks. The host supervises them independently of the model-turn queue. Jobs can outlive a chat turn, browser tab or desktop client. The host must stay running.

## Start a job

In any chat or Team sprint, on Codex, Claude Code or OpenCode, the agent runs a long command using `sc job` and ends its turn. Subfloor watches the job and brings the agent the result. A command of a minute or two just runs in the turn. Subfloor provides the `sc` client in that turn's sandbox. A job starts from a snapshot of the conversation worktree, including non-ignored edits, excluding `.subfloor-outputs`.

```sh
sc job start --label 'Python tests' --timeout 1800 -- python3 -B -m unittest discover
sc job list
sc job status 1
sc job tail 1 --lines 60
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

`./scripts/subfloor cli job` also routes to `sc job`. Use `--json` on any job subcommand for machine-readable status. The command timeout defaults to 3,600 seconds and accepts 1–86,400 seconds. Several jobs run at once when memory and processors allow, each in its own copy of the checkout. Up to 50 can be queued or running per server. `wait --for`, for a person or a script, waits up to 1–3,600 seconds (default 30) and returns exit code 0 on success, 1 on a terminal failure, or 124 if the job is still active at the wait deadline. If a submission response is lost, check `sc job list` before trying another start.

## Inspect jobs and continue automatically

In **Chats**, choose **Jobs** (Background jobs on small screens) to list your latest 100 jobs in the project. Open a job to view its live log and status. Agent-started jobs also appear below the originating chat response and can link back to its conversation. A sprint with a pending follow-up remains on the running board and offers **View jobs** when the original turn finishes.

Every result reaches the chat once: with its next turn, or with a turn it starts by itself. When an ordinary Ask, Direct Build or unreviewed Team sprint answers while a job is queued or running, or before it was given the result of one that ended, Subfloor queues a **Job follow-up** in the same chat once no turn of it runs and all jobs of that turn have ended, or when every job still running [stands still](#when-a-job-stands-still). The follow-up gets every result the chat was not told yet, with the end of each log and the path of the whole one, and can resume a compatible native session. A job that a follow-up starts brings its result back the same way. Jobs whose end the agent already saw with `sc job list`, `status`, `tail` or `wait` do not trigger another turn.

In reviewed work, a DEV step (a build, a unit or a repair) that leaves a job behind stays open. It shows **Waiting for background jobs**, holds no seat and uses no model. When all its jobs have ended it goes on with the results together. A job that fails, times out, is lost or stands still brings it back at once, while the others run on. It goes on with its own developer when that one is free, else with any free developer, in the same worktree. A cancelled job counts as ended. The wait survives a server restart, and cancelling the work ends the wait and its jobs. PLN and REV steps have no `sc job`.

The step goes on in its own session while the provider still has that in its cache (25 minutes for Codex, 50 for Claude Code) and it is under 125,000 tokens. Otherwise it goes on in a new session with the request, the changed files, what DEV said, the results and the end of each log, with the path of the whole log. A repair after a review or a failed check follows the same rule.

Jobs of setup-authorized ADM turns and of turns another role or an answer woke do not start a turn. Their results come with the chat's next one.

The board tracks background waits and follow-up steps under the original assignment. Timings for an automatic continuation are separate from the initiating run and excluded from comparable-history estimates. No follow-up starts if the chat's last turn was cancelled or waits for an answer, access was revoked, the dev settings changed, or the only results are of jobs you stopped. The results then come with your next message. A failed, lost or timed-out job starts the follow-up so the agent can diagnose it. A follow-up that fails is not started again by itself. After 20 follow-ups in an hour without a message of yours the chat stops waking, Check in says so, and the results come with the next turn. A reserve-blocked follow-up requires manual continuation.

### One inbox per chat

Your answers, job results, a release of the chat that stopped or needs a person, and requests of other roles reach a chat the same way. While a turn runs they wait, except an answer to a turn that takes input, which goes right in. Once the chat is free, one turn starts for all of them. It is started for your answer first, then for job results, a release and a role's request, and it may do what that first one allows; the rest it reads. A Build leaves requests of other roles for the chat's next Ask, and a request from another person's chat gets a turn of its own, because its answer goes back there. ADM and DevOps read requests only in a turn that a role's message started, never in yours, because yours may change more. If you write first, your turn reads what waits. News that asks nothing of the agent, such as a published release, starts no turn and comes with the next one. What a turn got is not told again, and a turn that fails or is cancelled before its agent starts passes it on to the next one, which a request then starts. The 20 follow-ups in an hour count job results and releases together.

| Job state | Meaning |
| --- | --- |
| Queued / Running | Waiting for the background worker or executing. |
| Passed | The snapshot command returned exit code 0. |
| Exit N / Failed | Nonzero exit code or setup/supervision failure. |
| Timed out | The host stopped execution at the job timeout. |
| Cancelled | A stop request or cancelled/revoked source stopped the job. |
| Interrupted | The server went down three times in a row while it ran. |

A job that ran when the server went down runs again from the start in its own copy of the files, and its state says **Restarted**. What a job did over the network, it does again. An eligible follow-up receives the final result.

Use **Stop job** and confirm in the job panel or `sc job kill ID` to cancel queued or running work. For an agent `sc job kill` answers with the job's end. An end that takes longer comes by itself. A separate chat/sprint cancel applies to the lead and its associated active jobs.

## When a job stands still

A running job that prints nothing and uses no processor for five minutes stands still. Subfloor tells its agent and lets the job run on: the agent looks, waits for more or stops it. A quiet command that still works is left alone. When it goes on after all, the next stall takes twice as long. The job's own timeout is the only clock that ends it.

A line of output that starts with `FAILED ` says that a part of the job failed. In reviewed work Subfloor brings the first one to the agent while the rest runs. `scripts/release/test-all` prints one the moment a suite fails, with the end of its log.

## What uses a port or the memory

An agent's turn cannot see the computer's other programs. `sc programs` asks the server: the programs that use the most memory and the ports in use, by name. `sc programs --port 3000` names what uses one port, or says it is free. Agents get names only, never command lines, and nothing to stop those programs with. In your own terminal use `ss -ltnp` or a system monitor.

## Execution boundaries

Each job executes on its own local copy of its recorded Git tree in the same kind of isolated Bubblewrap sandbox used for local verification. It gets a private home, scratch storage, system tools and the server's network, so a job can download packages and call services. It has none of the server's credentials and no SSH. File edits and results in the copy are discarded; [compiled code can stay](#compiled-code-that-stays). The host stores the tree ID, job status, exit code and the combined standard output and error. An agent gets a log of up to 15 KB whole. A longer one is shortened to its last lines, a summary marked as such and the path of the whole log, which `sc job tail` also refreshes while the job runs. Logs expire 24 hours after finish, leaving the status record.

Tests can start their own Linux namespaces and Bubblewrap sandboxes inside a job. They see only what the job sees, not the live server's state or other projects. Each job gets private, disk-backed `/tmp` and `/var/tmp` directories. Build and test in the same job if the tests need the build products: the next job may get another folder. The snapshot has no Git history, so tests that read older commits need a checkout with that history.

Use jobs for standalone local checks that can run with installed tools and the snapshot's files. Remote dev runner checks and configured environment add-ons belong to the normal saved verification flow in [Admin](admin.md). A passing job can inform DEV's work, while Verified requires the assigned environment's actual saved check on the unchanged candidate.

Starting an independent job is available through the local server CLI and does not trigger a follow-up. Agents can start jobs in every Ask, Build and sprint unit, on Codex, Claude Code and OpenCode. A job from an Ask runs on its copy like any other, so the project stays unchanged. The project UI lets each authorized member inspect or stop their own jobs. The agent-side `sc` client uses a turn-local mailbox with its project, chat and owner fixed by the host. Job output is data and the follow-up instruction comes from the host.

### Compiled code that stays

Local jobs and Local verification of a project share up to four folders on the server, one for each that runs at the same time. A further one gets a fresh copy. A folder is never shared between projects, and a Dependabot pull request always gets a fresh copy.

Before each run the host compares the folder's files with the tree under test by content, writes only those that differ and removes everything else, ignored files too. One thing stays: ignored folders whose tool marked them with a [`CACHEDIR.TAG`](https://bford.info/cachedir/), as Cargo marks `target`. So a compiler builds again only what changed. A folder that cannot be brought up to date starts over from a fresh copy. Tools that put no tag on their output, and those that keep their cache in the home folder, start cold each time.

If your build reads a whole folder, declare the folder as an input so new files trigger a rebuild: for example, this project's `build.rs` prints `cargo:rerun-if-changed=migrations` for `sqlx::migrate!()`.

All kept folders together take up to 20 GB. Over that, the longest unused goes first and never one in use. [After a release](delivery.md#make-a-release) the project's folders go.
