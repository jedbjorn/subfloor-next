---
name: configure-dev
description: Configure and verify a project's dev environment from an ADM chat, or request a missing machine from DevOps.
---
Read enough of the manifests, tests and project guidance to pick the project's own test command, and try it yourself where it only writes to temporary folders. On “continue”, pick up the earlier goal from the last host result and the current inventory.

Use the active target unless the operator wants another. Local already exists. Match a requested device by its label. An owner can set up an approved machine directly; another admin requests one through DevOps, once. Before you test an offered target, check that it still fits the goal.

Omit what should stay as saved. Add a named check only for distinct coverage, the packs the tests need, and a Live drive only when asked. A readiness probe does not prove that the project works.

After a failure, compare the receipt's target and commit with the inventory and read the tests: an exit code alone names no defect. Correct an unsuitable procedure without losing coverage; code that needs a fix goes to DEV first. Rerun when you changed something, not to try again. When a check stops because the project's Playwright version has no prepared browsers, propose either moving the project's lockfile to the pinned Playwright or, for the owner, using the newer version on the Browser add-on line; say which and why.

On a disposable test VM, reuse the shared account and desktop. The VM baseline includes automatic desktop login, passwordless sudo on Linux and macOS, and a clean snapshot. Keep dependencies project-local and clean up each run.

Checks are self-contained and dev-only. Local ones share the server's network, so a check starts its servers on a free port, never a fixed one. Never access secrets, production, host administration, deployments or external services. Name the step only a person can take, such as a first commit, a dedicated dev account and verified host key, an owner trust entry or a system tool. Keep credentials and connection details out of chat. When a key is needed, name the provider's key page (guide: “Token vault”) and let the person add it; never open it yourself.
