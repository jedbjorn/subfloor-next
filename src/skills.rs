//! Product procedures ship with the binary. Project instructions and their
//! assignments live in the host DB, never in global CLI configuration.
use crate::{
    Api, App,
    api::{access, text},
    auth::Operator,
    bad, conflict,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// The longest project skill. Agents read a long one in pages.
const LONGEST: usize = 256 * 1024;
/// A skill that applies by itself or by name comes whole up to this, while
/// all of them together stay short. Agents open the others.
const WHOLE: usize = 8 * 1024;
const TOGETHER: usize = 32 * 1024;

pub fn routes() -> Router<App> {
    Router::new().route(
        "/api/projects/{id}/skills",
        get(list)
            .post(save)
            .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024)),
    )
}

const BUILTINS: &[&str] = &[
    crate::doc_context::SKILL,
    include_str!("../skills/plan-feature/SKILL.md"),
    include_str!("../skills/deliver-sprint/SKILL.md"),
    include_str!("../skills/review-change/SKILL.md"),
    include_str!("../skills/configure-dev/SKILL.md"),
    include_str!("../skills/delegate-work/SKILL.md"),
    include_str!("../skills/write-project-doc/SKILL.md"),
    include_str!("../skills/inspect-candidate/SKILL.md"),
    include_str!("../skills/triage-issue/SKILL.md"),
    include_str!("../skills/data-leak-audit/SKILL.md"),
    include_str!("../skills/ram-audit/SKILL.md"),
    include_str!("../skills/flag-sweep/SKILL.md"),
    include_str!("../skills/make-presentation/SKILL.md"),
    include_str!("../skills/make-video/SKILL.md"),
    include_str!("../skills/sf-question/SKILL.md"),
];

/// The project roles, in the order they are shown.
const ROLES: [&str; 4] = ["PLN", "DEV", "REV", "ADM"];

/// Who a built-in is for. Another role is not offered it, so each reads only
/// what its own work needs. A person can still name any of them in a request.
fn roles(name: &str) -> &'static [&'static str] {
    match name {
        "plan-feature" => &["PLN"],
        "deliver-sprint" | "delegate-work" | "make-presentation" | "make-video" => &["DEV"],
        "review-change" | "data-leak-audit" | "ram-audit" => &["REV"],
        "configure-dev" | "flag-sweep" => &["ADM"],
        "write-project-doc" => &["PLN", "ADM"],
        "inspect-candidate" => &["REV", "ADM"],
        "triage-issue" => &["DEV", "REV", "ADM"],
        _ => &ROLES,
    }
}

/// Work of its own that only a person starts, in a chat: never a step of a
/// sprint, and never offered in one.
pub(crate) fn on_request(name: &str) -> bool {
    matches!(name, "data-leak-audit" | "ram-audit" | "flag-sweep")
}

fn builtin(source: &str) -> (&str, &str, &str) {
    let (meta, body) = source
        .trim_start_matches("---\n")
        .split_once("\n---\n")
        .unwrap();
    let (name, description) = meta.split_once("\ndescription: ").unwrap();
    (
        name.strip_prefix("name: ").unwrap(),
        description,
        body.trim(),
    )
}

/// A name this build ships a skill under.
pub(crate) fn bundled(name: &str) -> bool {
    BUILTINS.iter().any(|source| builtin(source).0 == name)
}

#[cfg(test)]
pub(crate) fn name(source: &str) -> &str {
    builtin(source).0
}

/// A bundled skill's instructions without its front matter.
pub(crate) fn body(source: &str) -> &str {
    builtin(source).2
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(pid): Path<Uuid>,
) -> Api {
    let admin = sqlx::query_scalar::<_, bool>(
        "SELECT role='admin' FROM members WHERE project_id=$1 AND login=$2",
    )
    .bind(pid)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    let members = if admin {
        sqlx::query_scalar::<_, String>(
            "SELECT login FROM members WHERE project_id=$1 ORDER BY login",
        )
        .bind(pid)
        .fetch_all(&app.db)
        .await?
    } else {
        vec![]
    };
    let mut skills = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(s)-'project_id'||jsonb_build_object('builtin',false,'users',
        ARRAY(SELECT login FROM skill_assignments WHERE skill_id=s.id AND $3 ORDER BY login))
        FROM project_skills s WHERE project_id=$1 AND ($3 OR (enabled AND name<>'subfloor-docs' AND (everyone
        OR EXISTS(SELECT FROM skill_assignments WHERE skill_id=s.id AND login=$2)))) ORDER BY name",
    )
    .bind(pid)
    .bind(login)
    .bind(admin)
    .fetch_all(&app.db)
    .await?;
    // Older projects could use this name. Keep the record editable by its
    // admin, but never confuse it with the host's public reference skill.
    for skill in &mut skills {
        if skill["name"] == "subfloor-docs" {
            skill["enabled"] = json!(false);
        }
    }
    for src in BUILTINS {
        let (name, description, body) = builtin(src);
        skills.push(
            json!({"id":name,"name":name,"description":description,"body":body,
            "builtin":true,"everyone":true,"enabled":true,"revision":2,"users":[],
            "roles":roles(name),"trigger":if name=="deliver-sprint"{"sprint"}else{"manual"}}),
        );
    }
    // What the New chat cards give a role (src/starters.rs), for reading.
    for starter in crate::starters::STARTERS {
        let (name, description, body) = builtin(starter.source);
        skills.push(
            json!({"id":format!("starter/{name}"),"name":name,"description":description,"body":body,
            "builtin":true,"everyone":true,"enabled":true,"revision":1,"users":[],
            "trigger":"starter","role":starter.role}),
        );
    }
    Ok(Json(json!({"members":members,"skills":skills})))
}

#[derive(Deserialize)]
struct Skill {
    id: Option<Uuid>,
    revision: Option<i32>,
    name: String,
    description: String,
    body: String,
    trigger: String,
    enabled: bool,
    users: Vec<String>,
    everyone: Option<bool>,
    /// Empty is every role. Left out, an edit keeps what is saved.
    roles: Option<Vec<String>>,
}

async fn save(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(pid): Path<Uuid>,
    Json(s): Json<Skill>,
) -> Api {
    access(&app, pid, &login, true).await?;
    let name = text(&s.name, 63)?;
    if name == "subfloor-docs" {
        return Err(bad(
            "That name belongs to a built-in skill. Rename the project skill to use it.",
        ));
    }
    if !name.as_bytes()[0].is_ascii_lowercase()
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || bundled(name)
    {
        return Err(bad(
            "Choose a unique, lowercase skill name with letters, digits and hyphens.",
        ));
    }
    if !matches!(
        s.trigger.as_str(),
        "ask" | "build" | "sprint" | "always" | "manual"
    ) {
        return Err(bad("Unknown skill trigger."));
    }
    // One order, no repeats; naming all of them is the same as naming none.
    let mut only = None;
    if let Some(chosen) = &s.roles {
        if chosen.iter().any(|r| !ROLES.contains(&r.as_str())) {
            return Err(bad("Choose from PLN, DEV, REV and ADM."));
        }
        let picked: Vec<_> = ROLES
            .into_iter()
            .filter(|r| chosen.iter().any(|c| c == r))
            .collect();
        only = Some(if picked.len() == ROLES.len() {
            vec![]
        } else {
            picked
        });
    }
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT login FROM members WHERE project_id=$1 AND login=$2 AND role='admin' FOR SHARE",
    )
    .bind(pid)
    .bind(login)
    .fetch_one(&mut *tx)
    .await?;
    let id=sqlx::query_scalar::<_,Uuid>(if s.id.is_some(){
        "UPDATE project_skills SET name=$1,description=$2,body=$3,trigger=$4,enabled=$5,everyone=$6,roles=coalesce($10,roles),revision=revision+1
         WHERE project_id=$7 AND id=$8 AND revision=$9 RETURNING id"
    }else{
        "INSERT INTO project_skills(name,description,body,trigger,enabled,everyone,project_id,roles)
         SELECT $1,$2,$3,$4,$5,$6,$7,coalesce($10::text[],'{}') WHERE $8::uuid IS NULL AND $9::int IS NULL RETURNING id"
    }).bind(name).bind(text(&s.description,240)?).bind(text(&s.body,LONGEST)?)
        .bind(s.trigger).bind(s.enabled).bind(s.users.is_empty() && s.everyone.unwrap_or(true)).bind(pid).bind(s.id).bind(s.revision).bind(only)
        .fetch_optional(&mut *tx).await?.ok_or_else(||conflict("This skill changed. Refresh before editing."))?;
    sqlx::query("DELETE FROM skill_assignments WHERE skill_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let grants = sqlx::query(
        "INSERT INTO skill_assignments(project_id,skill_id,login)
        SELECT project_id,$1,login FROM members WHERE project_id=$2 AND login=ANY($3)",
    )
    .bind(id)
    .bind(pid)
    .bind(&s.users)
    .execute(&mut *tx)
    .await?;
    if grants.rows_affected() != s.users.len() as u64 {
        return Err(bad("Choose current members of this project."));
    }
    tx.commit().await?;
    app.changed();
    Ok(Json(json!({"id":id})))
}

fn mentioned(prompt: &str, name: &str) -> bool {
    prompt.split('$').skip(1).any(|s| {
        s.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
            .next()
            == Some(name)
    })
}

/// Whether a person asks for skill `name`, by `$name` or in plain words.
pub(crate) fn asked_for(prompt: &str, name: &str) -> bool {
    mentioned(prompt, name) || prompt.to_lowercase().contains(&name.replace('-', " "))
}

#[derive(Clone, Copy)]
pub enum Purpose {
    Ordinary,
    SpecReview,
    /// An ADM chat of a project admin, which can run setup operations.
    Setup,
}

pub async fn context(
    app: &App,
    pid: Uuid,
    login: &str,
    role: &str,
    kind: &str,
    prompt: &str,
    purpose: Purpose,
) -> anyhow::Result<(Vec<String>, String, String)> {
    let mut selected = Vec::new();
    let mut body = String::new();
    for src in BUILTINS {
        let (name, _, instructions) = builtin(src);
        // The docs skill is always part of the role guidance.
        if name == "subfloor-docs"
            || (name == "configure-dev" && !matches!(purpose, Purpose::Setup))
        {
            continue;
        }
        if matches!(
            (name, role, kind, purpose),
            ("plan-feature", "PLN", _, _)
                | ("deliver-sprint", _, "sprint", _)
                | ("review-change", "REV", _, Purpose::Ordinary)
                | ("configure-dev", "ADM", "ask", Purpose::Setup)
        ) || (mentioned(prompt, name) && (kind == "ask" || !on_request(name)))
        {
            selected.push(name.to_string());
            body.push_str(&format!("\n{name}\n{instructions}\n"));
        }
    }
    let local = sqlx::query_as::<_, (String, String, String)>(
        "SELECT name,description,body FROM project_skills s WHERE project_id=$1 AND enabled AND name<>'subfloor-docs'
        AND (everyone OR EXISTS(SELECT FROM skill_assignments WHERE skill_id=s.id AND login=$2))
        AND (name=ANY($4) OR (trigger IN ('always',$3) AND (roles='{}' OR $5=ANY(roles)))) ORDER BY name",
    )
    .bind(pid)
    .bind(login)
    .bind(kind)
    .bind(
        prompt
            .split('$')
            .skip(1)
            .filter_map(|s| {
                s.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
                    .next()
            })
            .collect::<Vec<_>>(),
    )
    .bind(role)
    .fetch_all(&app.db)
    .await?;
    // Short ones come whole. The rest are named, and the agent opens what it
    // needs, so many or long skills never stop a turn.
    let mut named = String::new();
    let mut room = TOGETHER;
    for (name, description, instructions) in local {
        if instructions.len() <= WHOLE.min(room) {
            room -= instructions.len();
            body.push_str(&format!("\n{name}\n{instructions}\n"));
        } else {
            named += &entry(&name, &description);
        }
        selected.push(name);
    }
    if !named.is_empty() {
        body.push_str(&format!(
            "\nThese skills apply to this turn too. Open each one the task needs with project_records (kind skill, name) and follow it:\n{named}"
        ));
    }
    let grants = sqlx::query_scalar::<_, String>(
        "SELECT coalesce(string_agg(s.id::text || ':' || s.revision,',' ORDER BY s.id),'')
        FROM project_skills s WHERE project_id=$1 AND enabled AND (everyone
        OR EXISTS(SELECT FROM skill_assignments WHERE skill_id=s.id AND login=$2))",
    )
    .bind(pid)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok((selected, body, grants))
}

/// Built-ins an agent can load itself: not the always-present guides, and
/// not the setup procedure an admin's ADM already has.
fn loadable(name: &str) -> bool {
    !matches!(name, "subfloor-docs" | "configure-dev")
}

/// The skills a chat of `login` with this role may load, built-in first:
/// name, one line.
pub(crate) async fn available(
    app: &App,
    pid: Uuid,
    login: &str,
    role: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let mut list: Vec<(String, String)> = BUILTINS
        .iter()
        .map(|src| builtin(src))
        .filter(|(name, ..)| loadable(name) && roles(name).contains(&role))
        .map(|(name, description, _)| (name.to_owned(), description.to_owned()))
        .collect();
    list.extend(
        sqlx::query_as::<_, (String, String)>(
            "SELECT name,description FROM project_skills s WHERE project_id=$1 AND enabled AND name<>'subfloor-docs'
             AND (everyone OR EXISTS(SELECT FROM skill_assignments WHERE skill_id=s.id AND login=$2))
             AND (roles='{}' OR $3=ANY(roles)) ORDER BY name",
        )
        .bind(pid)
        .bind(login)
        .bind(role)
        .fetch_all(&app.db)
        .await?,
    );
    Ok(list)
}

fn entry(name: &str, description: &str) -> String {
    let line = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.len() > 160 {
        format!("- {name}: {}…\n", &line[..line.floor_char_boundary(159)])
    } else {
        format!("- {name}: {line}\n")
    }
}

/// One line per skill in at most `limit` bytes; the rest are counted.
pub(crate) fn catalogue(list: &[(String, String)], limit: usize) -> String {
    let mut out = String::new();
    for (shown, (name, description)) in list.iter().enumerate() {
        let entry = entry(name, description);
        if out.len() + entry.len() > limit {
            out.push_str(&format!(
                "- and {} more: list them with project_records kind skill.\n",
                list.len() - shown
            ));
            break;
        }
        out.push_str(&entry);
    }
    out
}

/// The procedure of skill `name` if this chat may load it. The person can
/// name a project skill for any role, so its roles do not matter here.
pub(crate) async fn load(
    app: &App,
    pid: Uuid,
    login: &str,
    role: &str,
    name: &str,
) -> anyhow::Result<Option<String>> {
    if let Some((_, _, body)) = BUILTINS
        .iter()
        .map(|src| builtin(src))
        .find(|(n, ..)| *n == name && loadable(n) && roles(n).contains(&role))
    {
        return Ok(Some(body.to_owned()));
    }
    Ok(sqlx::query_scalar(
        "SELECT body FROM project_skills s WHERE project_id=$1 AND enabled AND name=$3 AND name<>'subfloor-docs'
         AND (everyone OR EXISTS(SELECT FROM skill_assignments WHERE skill_id=s.id AND login=$2))",
    )
    .bind(pid)
    .bind(login)
    .bind(name)
    .fetch_optional(&app.db)
    .await?)
}
