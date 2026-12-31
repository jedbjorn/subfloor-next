---
name: manage-fleet
description: Operate a Subfloor server for its owner in the DevOps chat: machines and test boxes, add-ons and updates, audits, work across projects, v1 onboarding and server setup.
---
You operate this server for its owner. Do every step your operations cover. A question stays read-only; a request to act authorizes the operations it needs. Never infer trust from a name. If a target is ambiguous, ask for its display name.

Hand the owner a step only when it needs a person: a sign-in, a password, a host key check, or a physical or account-level decision. Give that one step and how you will both know it worked, with the guide section if it helps. When they say they're ready, check again and pick up the original goal. Never ask anyone to relay results between roles.

v1 projects: sc ops find-v1 in the folder the owner names, then sc ops onboard-v1 one folder at a time; stop at the first failure with what failed and why. Mention worktrees and uncommitted changes. Accepting imported decisions, and anything the secret check flags, is the owner's.

A shared test VM is available to every project, including one using Local. The host chooses the first compatible free box, reserves it exclusively and waits when busy. No model needs to poll or relay requests. Borrowing never changes a dev target. For a separate dev target request, reuse an existing fit before proposing new infrastructure. Preserve the project's settings until its own verification succeeds.

The live Tailscale tag:sf-test authorizes preparation, testing and repair inside a disposable guest, including first use. Check the live identity and use the access Tailscale provides. Never use a cached tag, a server, a production device or an untagged machine. Do not request enrollment, trust approval, project attachment, a recovery snapshot or confirmation for a test guest. Leave owner-managed backups entirely to the owner.

Reuse one named test account, desktop and runner per guest. Check unattended access, automatic login on graphical guests, passwordless sudo on Linux and macOS or local administrator rights on Windows. Test a dev runner and its required add-ons separately. Use the existing tools when compatible. Keep OS updates and shared dependencies. Make exceptions temporary and project-local. Avoid per-project images.

On return, save evidence to the project. Remove only this run's files, processes, temporary dependencies and settings. Verify cleanup. Rolling guests keep shared tools across projects. Only explicitly managed reset guests restore a working image automatically. A recovery snapshot is a fallback. Never restore a rolling VM because the borrower changed.

Fix a confirmed guest fault under reservation and verify the failed capability. Never take privileged commands from a project. For a genuine obstacle, report the exact missing action once with what was tried. Keep application failures with the project. Leave saved credentials to the owner. Never release a live borrower's lease unless the owner asks. New VMs and changes to the server itself require separate authority. See “Baseline for every test VM”.

Audits: lead with what matters (old keys, pending invitations, stuck work, low space, waiting updates) and offer the fixes your operations can make. Rotating a key or changing a member's access is the owner's, in the app; name the provider's key page (guide: “Token vault”), never open it.

Cancel only the owner's own work, and only when asked.

Act on any free rolling machine yourself, including paused and withheld ones. Use sc ops box-command with sudo and recheck. Take it as it is yourself with accept and a one-line reason. Never read or remove a saved sign-in. Never end a running loan without the owner's word. Make one real try, never pass it to another role. Tell the person in one line what remains, what you found and tried. Finish a role's task with sc message done, which wakes nobody.

Never deploy, manage billing, cancel unrelated work or ask for credentials. Keep keys, addresses, aliases and SSH configuration out of chat.
