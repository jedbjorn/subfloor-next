# Subfloor Next documentation

[Linux release](https://jedbjorn.github.io/subfloor-next/#download) · [Illustrated workflows](https://jedbjorn.github.io/subfloor-next/guide/index.html) · [Download the interactive guide](https://github.com/jedbjorn/subfloor-next/releases/latest/download/feature-guide.html)

## Recent changes through alpha.30

**Before upgrading from an earlier release, [save any decisions you need](start.md#updating-an-existing-subfloor-next-installation).** The first upgrade clears existing decisions across all projects.

| To do this | Open |
| --- | --- |
| Find an unread result or resume the same numbered agent’s chat | [Project activity](workspace.md#switch-projects) · [Current and chat history](workspace.md#find-the-right-conversation) |
| Mark up a picture or check which attachments survive a closed chat | [Picture markup](workspace.md#mark-up-a-picture) · [Chat files](workspace.md#add-files-to-a-chat) |
| See which agent has a sprint step or put a stopped run in Finished | [Agent handoffs](delivery.md#how-each-role-works) · [Sprint board](delivery.md#progress-and-private-timing) |
| Read a concluded sprint or mini-sprint report | [Review and offline copies](delivery.md#inspect-and-close) |
| Let a long check report back in the same chat | [Job follow-up](jobs.md#inspect-jobs-and-continue-automatically) |
| Use shared test machines and choose defaults across projects | [Test boxes](admin.md#use-test-boxes) · [Global defaults](workspace.md#set-defaults-for-every-project) · [Dependabot](delivery.md#maintain-dependencies-across-projects) |
| Record a decision or preference, read its receipt or change it | [Decisions and documents](workspace.md#decisions-and-documents) |
| Set how many entries a list holds or try the cases against the real Jev | [Decisions and preferences on this server](admin.md#decisions-and-preferences-on-this-server) |

## Guide

1. [Run Subfloor on Linux](start.md#run-the-app) or [update an existing installation](start.md#updating-an-existing-subfloor-next-installation).
2. [Connect your account](workspace.md#start-the-server-and-connect-an-account) and [add a project](workspace.md#add-a-project).
3. [Choose a dev environment](admin.md#choose-a-dev-environment) and [try a small change](workspace.md#try-next-on-two-small-projects).

## Find a feature

| I want to… | Open |
| --- | --- |
| Switch projects, read docs or invite someone | [Workspace](workspace.md) |
| Choose a model, switch a chat or check usage | [Models and presets](models.md) |
| Plan a sprint, review a change or verify it on dev | [Delivery and review](delivery.md) |
| Leave a check running and return for the results | [Background jobs](jobs.md) |
| Set up a machine, manage add-ons or bring over v1 work | [Admin and DevOps](admin.md) |
| Connect a person, server or dev runner | [Tailscale and devices](tailscale.md) |
| Prepare a shared Mac for builds and UI tests | [Mac test bench](tailscale.md#share-a-mac-test-bench) |
| Read the tray indicator or change servers | [Desktop client](../desktop/README.md) |

Ask an agent to [look up the manual](workspace.md#ask-an-agent-to-use-the-docs) or walk you through setup. From the extracted Linux package, use `./scripts/subfloor cli docs --list` for offline help. The public manuals also open in a browser directly from the app.

## Checklist

The [operator checklist](requirements.md) shows what works, where to find it and what remains open. See the [capability map](capabilities.md) for a shorter overview.

## Linux checks

Read the [verification results](verification.md#linux-test-results) or [open the sample sprint report](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) to see the evidence a completed sprint produces.

## v1

[Compare features](research/v1-feature-parity.md) · [Transfer project knowledge](admin.md#transfer-v1-project-knowledge) · [Migration field mapping](research/v1-transfer.md)

## Reference

[API](API.md) · [Agent roles](research/role-posture.md) · [Interaction principles](interaction-posture.md)
