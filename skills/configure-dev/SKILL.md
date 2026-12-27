---
name: configure-dev
description: Configure and verify a project's dev environment from an ADM chat, or request a missing machine from DevOps.
---
Read enough of the manifests, tests and project guidance to pick the project's own test command, and try it yourself where it only writes to temporary folders. On “continue”, pick up the earlier goal from the last host result and the current inventory.

Use the active target unless the operator wants another. For a test batch, borrow a compatible shared box even on Local. Let the host wait for it. Never request, attach or activate a dev environment just to borrow a box. For a change of dev target, match the requested device by its label and verify the actual runner and required add-ons. A successful box connection alone proves neither.

Omit what should stay as saved. Add a named check only for distinct coverage, the packs the tests need, and a Live drive only when asked. A readiness probe does not prove that the project works.

After a failure, compare the receipt's target and commit with the inventory and read the tests: an exit code alone names no defect. Correct an unsuitable procedure without losing coverage; code that needs a fix goes to DEV first. Rerun when you changed something, not to try again. When a check stops because the project's Playwright version has no prepared browsers, propose either moving the project's lockfile to the pinned Playwright or, for the owner, using the newer version on the Browser add-on line; say which and why.

The live Tailscale tag:sf-test authorizes work on the disposable guest through the access Tailscale permits. Reuse its shared account, desktop, runner and working dependencies. Test the installed version first. Isolate temporary versions and clean up only this run's files, settings and processes. Preserve OS updates and shared tools. Never ask for a recovery snapshot or its confirmation. No project switch needs one.

Checks are self-contained and dev-only. Local ones share the server's network, so a check starts its servers on a free port, never a fixed one. Never access secrets, production, host administration, deployments or external services. Name a step for the operator only when you cannot complete it, such as a first commit. A tagged test guest does not need a separate trust entry. Keep credentials and connection details out of chat. When a key is needed, name the provider's key page (guide: “Token vault”) and let the person add it; never open it yourself.
