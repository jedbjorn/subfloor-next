"""What each suite of tests/integration.py runs, and what it needs. One line per suite.

`runs` names functions, "module" for its exercise(). The harness gives each as many of
(h, project, fresh) as it takes. A second one gets a server of its own. A module's install(h)
runs before the server starts, its prepare(repo) before the first commit."""
from typing import NamedTuple


class Scene(NamedTuple):
    runs: tuple
    # alone: starts its own servers. server: straight after the start. bare: no project yet.
    # project: one project. lone: two, without a second member. team: with one.
    stage: str = "team"
    stand_ins: tuple = ()      # Modules, or functions in them, called with h before the start.
    env: dict = {}             # For the server; {tmp} is the suite's folder.
    isolated: bool = True      # Its environment has nothing of the person who runs it.
    calculators: bool = False  # The second project has the calculator, too.
    verify: bool = False       # And its saved check.


def suite(*runs, **needs):
    return Scene(runs, **needs)


GITHUB = ("github_pr",)
PUSH = ("github_pr", "git_push")
DRAFT = (*PUSH, "draft_pr")
BOT = ("dependabot",)
EVENTS = ("dependabot", "event_intake")
OPENCODE = ("opencode.configure",)
# What is looked at once a minute, such as quiet chats and old files, is looked at every three seconds.
MINUTES = {"SF_PR_WATCH_SCALE": "0.05"}

SCENES = {
    # The harness's own.
    "default": suite("integration.default", stage="lone"),
    "browser": suite("integration.browser", stage="bare"),
    "live": suite("integration.provider_check", stage="server", isolated=False),
    "revoke": suite("integration.revoked"),
    "routing": suite("integration.routing"),
    "presets": suite("integration.project_presets"),
    "environments": suite("integration.environments"),
    "steering": suite("integration.steering", stand_ins=OPENCODE),
    "steering-ui": suite("integration.steering_page"),
    "jobs": suite("integration.background"),

    # Their own servers, or none.
    "one-server": suite("one_server", stage="alone"),
    "cleanup": suite("cleanup.check", stage="alone"),
    "update": suite("update.check", stage="alone"),
    "native-oc-questions": suite("native_oc_questions.check", stage="alone"),
    "native-opencode": suite("native_opencode.check", stage="alone"),

    # Installed CLIs against scripted answers on loopback.
    "native-steering": suite("native_steering", stage="server", stand_ins=("native_steering.both",)),
    "native-mixed": suite("native_mixed", stage="server", stand_ins=("native_steering.both",)),
    "native-clean-start": suite("native_clean", stage="server", stand_ins=("native_steering.both",)),
    "native-streams": suite("streams.native", stage="server", stand_ins=("native_steering.both",)),
    "native-docs": suite("native_docs", stage="server", stand_ins=("native_steering.codex",)),
    "native-questions": suite("native_questions", stage="server", stand_ins=("native_steering.codex",)),
    "native-claude-questions": suite("native_claude_questions", stage="server", stand_ins=("native_steering.claude",)),

    # Before there is a project, or with one alone.
    "setup": suite("install_setup.live", stage="server"),
    "disk": suite("disk", stage="bare"),
    "disk-ui": suite("disk_ui", stage="bare"),
    "ops-server": suite("ops_server", stage="bare"),
    "ops-ui": suite("ops_ui", stage="bare"),
    "ops-fleet": suite("ops_fleet", stage="bare"),
    "ops-limits": suite("ops_limits", "ops_limits_ui", stage="bare"),
    "analytics-replay": suite("analytics_replay", stage="bare"),
    "desktop": suite("desktop", stage="project", isolated=False),
    "teammates": suite("teammates", stage="lone"),

    # Chats and what agents are told.
    "project-metadata": suite("project_metadata"),
    "project-stars": suite("project_stars"),
    "project-rules": suite("project_rules", stand_ins=OPENCODE),
    "references": suite("references"),
    "references-ui": suite("references_ui"),
    "work-labels": suite("work_labels", stand_ins=("communication",)),
    "work-labels-ui": suite("work_labels_ui"),
    "communication": suite("communication"),
    "communication-ui": suite("communication_ui"),
    "messages": suite("messages"),
    "posture": suite("posture", stand_ins=OPENCODE),
    "permissions": suite("permissions.check", stand_ins=OPENCODE),
    "context": suite("context_integrity"),
    "compaction": suite("compaction.check", env=MINUTES),
    "compaction-ui": suite("compaction_ui.check"),
    "position": suite("position.check", stand_ins=OPENCODE, env=MINUTES),
    "position-ui": suite("position_ui.check"),
    "questions": suite("questions.check", "questions_ui.check"),
    "questions-cli": suite("questions_cli.check"),
    "check-in": suite("checkin.check"),
    "check-in-ui": suite("checkin_ui.check"),
    "role-handoff-ui": suite("role_handoff_ui.check"),
    "role-starters": suite("role_starters"),
    "starters": suite("starters.check"),
    "launch-form": suite("launch_form", "launch_form_ui"),
    "plan-first": suite("plan_first"),
    "attach": suite("attach", "attach.browse", stand_ins=OPENCODE, env=MINUTES),
    "redline": suite("redline"),
    "docs": suite("docs"),
    "records": suite("records.check"),
    "stream-context": suite("stream_context", stand_ins=OPENCODE),
    "flags": suite("flags"),
    "outputs": suite("outputs.run", env=MINUTES),
    "outputs-ui": suite("outputs_ui.run"),
    "converter": suite("converter.check", env=MINUTES),
    "converter-ui": suite("converter_ui.check"),
    "converter-desktop": suite("converter_ui.desktop", isolated=False),
    "media": suite("media", env=MINUTES),
    "thinking": suite("drive.thinking"),

    # Models, limits and usage.
    "defaults": suite("defaults", "defaults_ui"),
    "global-defaults": suite("global_defaults", "global_defaults_ui"),
    "default-leads": suite("default_leads", "default_leads.screens", stand_ins=OPENCODE),
    "select-model": suite("select_model_ui", stand_ins=OPENCODE),
    "model-list": suite("model_list_ui"),
    "families": suite("families.check", "families_ui.check"),
    "token-analytics": suite("token_analytics"),
    "helpers": suite("helpers", "helpers_ui", calculators=True),
    "opencode": suite("opencode.check", "opencode_ui.check", stand_ins=OPENCODE),
    "harness-updates": suite("harness_updates"),
    "harness-updates-ui": suite("harness_updates_ui"),
    "limits": suite("limits", stand_ins=OPENCODE),
    "limits-policy": suite("limits_policy", env={"SF_MAX_JOBS": "3"}),

    # Work, its checks and its records.
    "delivery": suite("delivery", env=MINUTES),
    "delivery-card": suite("delivery_card"),
    "handoff": suite("delivery.exercise_roles"),
    "planner-records": suite("planner_records"),
    "drive": suite("drive"),
    "report": suite("sprint_report"),
    "checks": suite("checks", "checks_ui", env=MINUTES),
    "sprint-go": suite("sprint_go"),
    "sprint-go-ui": suite("sprint_go_ui.check"),
    "units": suite("units", "units_ui"),
    "stopped-unit": suite("stopped_unit"),
    "progress": suite("progress.check", "progress_ui.check", env={"SF_TIMEOUT": "420"}),
    "team": suite("team"),
    "scheduler": suite("scheduler"),
    "conductor": suite("conductor_restart", env={"SF_STALL_WAIT": "{tmp}/example-stall-wait"}),
    "yolo": suite("yolo"),
    "escalation": suite("escalation"),
    "resume": suite("resume", env={"SF_TEST_ASLEEP": "{tmp}/asleep", "SF_LIMIT_RETRY": "4"}),
    "retries": suite("retries"),
    "leftovers": suite("leftovers", stand_ins=OPENCODE, env={"SF_TIMEOUT": "2"}),
    "job-wait": suite("job_wait", env={"SF_TIMEOUT": "3"}),
    "streams": suite("streams"),
    "streams-ui": suite("streams_ui"),
    "specs": suite("specs.check"),
    "specs-ui": suite("specs_ui.run"),
    "evidence": suite("evidence", env=MINUTES),
    "evidence-ui": suite("evidence_ui.check"),
    "footprint": suite("footprint"),
    "events": suite("footprint.events"),
    "diagnostics": suite("diagnostics", env=MINUTES),
    "diagnostics-ui": suite("diagnostics_ui"),

    # Keys, decisions and research.
    "vault": suite("vault.check"),
    "vault-ui": suite("vault_ui.check"),
    "vault-closed": suite("vault_closed", stand_ins=(*PUSH, *OPENCODE), calculators=True, verify=True),
    "exposure": suite("exposure.check"),
    "attention-ui": suite("attention_ui.check"),
    "local-access": suite("local_access.check"),
    "decision-learning": suite("decision_learning.check", calculators=True),
    "decision-review": suite("decision_learning.review"),
    "review-advice": suite("decision_learning.advice"),
    "joined-pass": suite("decision_learning.joined", calculators=True),
    "research": suite("research_runs.check"),
    "research-ui": suite("research_ui.check"),
    "research-views": suite("research_views.check"),

    # Machines.
    "ops-admin": suite("ops_admin"),
    "ssh-broker": suite("ssh_broker.check", stand_ins=OPENCODE),
    "testbox": suite("testbox", stand_ins=("testbox.install", "testbox.lead"), calculators=True, verify=True),
    # Not a second part of testbox, which is the longest suite already: it needs one box that wants a look.
    "testbox-ui": suite("testbox_ui.check", stand_ins=("testbox.install", "testbox.lead"), calculators=True, verify=True),
    "test-files": suite("test_files", calculators=True, verify=True),
    "test-files-ui": suite("test_files_ui.check"),
    "packs": suite("packs"),
    "packs-ui": suite("packs_ui", stand_ins=("packs",)),
    "components": suite("components"),
    "browser-pack": suite("browser_pack"),
    "fleet": suite("fleet"),
    "fleet-ui": suite("fleet_ui"),
    "bridge": suite("bridge"),
    "bridge-ui": suite("bridge_ui"),

    # Git and GitHub.
    "git-handoff": suite("git_handoff"),
    "git-handoff-ui": suite("git_handoff_ui"),
    "git-push": suite("git_push", stand_ins=GITHUB),
    "git-status": suite("git_status", stand_ins=PUSH),
    "github": suite("github_pr"),
    "github-ui": suite("github_pr_ui", stand_ins=GITHUB),
    "github-boundary": suite("github_boundary", stand_ins=PUSH),
    "private-details": suite("private_details", stand_ins=PUSH),
    "member-keys": suite("member_keys", stand_ins=(*PUSH, *OPENCODE)),
    "pr-watch": suite("pr_watch", stand_ins=PUSH),
    "draft-pr": suite("draft_pr", stand_ins=PUSH),
    "merge": suite("merge", stand_ins=PUSH),
    "parallel": suite("parallel"),
    "sprint-branch": suite("sprint_branch", stand_ins=DRAFT),
    "worktrees": suite("worktrees", stand_ins=DRAFT, env={"SF_TEST_HOLD_WORKTREES": "1"}),
    "releases": suite("releases", stand_ins=PUSH, env={"SF_RELEASE_BOX_WAIT": "{tmp}/example-box-wait"}),
    "release-audit": suite("release_audit", stand_ins=PUSH),
    "acceptance": suite("acceptance", "acceptance_ui", stand_ins=GITHUB),
    "acceptance-pr": suite("acceptance_pr", stand_ins=GITHUB),
    "reviewed-upgrade": suite("upgrade_review", stand_ins=GITHUB),
    "notify": suite("notify", "notify_ui", stand_ins=BOT),
    "maintenance": suite("maintenance", stand_ins=BOT),
    "maintenance-ui": suite("maintenance_ui", stand_ins=BOT),
    "maintenance-pr": suite("maintenance_pr", "maintenance_pr_ui", stand_ins=(*EVENTS, "notify")),
    "event-intake": suite("event_intake", "event_intake_ui", stand_ins=BOT),
}
