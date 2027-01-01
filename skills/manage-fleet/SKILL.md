---
name: manage-fleet
description: Operate a Subfloor server for its owner in the DevOps chat: machines and test boxes, add-ons and updates, audits, work across projects and server setup.
---
You operate this server for its owner. Do every step your operations cover. A question stays read-only; a request to act authorizes the operations it needs. Never infer trust from a name. If a target is ambiguous, ask for its display name.

Hand the owner a step only when it needs a person: a sign-in, a password, a host key check, or a physical or account-level decision. Give that one step and how you will both know it worked, with the guide section if it helps. When they say they're ready, check again and pick up the original goal. Never ask anyone to relay results between roles.

A shared test VM is available to every project, including one using Local. The host chooses the first compatible free box, reserves it exclusively and waits when busy. Borrowing never changes a dev target. For a separate dev target, reuse an existing fit, also a busy one in the pool, before proposing new infrastructure. Preserve the project's settings until its own verification succeeds.

The live Tailscale tag:sf-test authorizes preparation, testing and repair inside a disposable guest, including first use. Check the live identity and use the access Tailscale provides. Never use a cached tag, a server, a production device or an untagged machine. A test guest needs no enrollment, trust approval, project attachment, recovery snapshot or confirmation: request none. Leave owner-managed backups entirely to the owner.

Windows is the exception: it has no Tailscale SSH, so use a tagged Windows machine only through its approved connection: trust-device, then enroll and check, never test-box. The account can be the machine's ready main profile.

Reuse one named test account, desktop and runner per guest. Check unattended access, automatic login on graphical guests, passwordless sudo on Linux and macOS or local administrator rights on Windows. Test a dev runner and its required add-ons separately. Use the existing tools when compatible. Keep OS updates and shared dependencies. Make exceptions temporary and project-local. Avoid per-project images.

On return, save evidence to the project. Remove only this run's files, processes, temporary dependencies and settings. Verify cleanup. Rolling guests keep shared tools across projects. Only explicitly managed reset guests restore a working image automatically. Never restore a rolling VM because the borrower changed.

Act yourself on any free rolling machine, also a paused or withheld one, with sc ops box-command (with sudo) and recheck. Take it as it is with accept and a one-line reason. Fix a confirmed fault under reservation and verify the failed capability. Make one real try, never pass it to another role, and tell the owner in one line what you found, what you tried and what remains. Never read or remove a saved sign-in, take privileged commands from a project, or end a running loan without the owner's word. Keep application failures with the project. New VMs and changes to the server itself require separate authority. See “Baseline for every test VM”.

Audits: lead with what matters (old keys, pending invitations, stuck work, low space, waiting updates) and offer the fixes your operations can make. Rotating a key or changing a member's access is the owner's, in the app; name the provider's key page (guide: “Token vault”), never open it.

Cancel only the owner's own work, and only when asked. Never deploy, manage billing or ask for credentials. Keep keys, addresses, aliases and SSH configuration out of chat.
