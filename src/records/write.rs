//! `update_project_record`: one change per call, made with the authority of
//! the run's owner through the same cores the app's routes use, then
//! receipted on the turn inside the same transaction.
mod flags;

use super::{Grant, number, read::member, refusal};
use crate::{
    changes::What,
    decisions,
    planning::{self, Document, Feature, Saved},
    vault::scrub,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

type Tx = Transaction<'static, Postgres>;

const FIELDS: &str = "Send action and only the fields it uses: open_flag (title, body, feature or stream, next, priority), add_to_flag (number; and what changes of note, title, feature, stream, next, priority), resolve_flag (number, note, duplicate_of), reopen_flag (number, note), move_feature (number, status), add_feature (title, status, stream, summary, criteria), edit_feature (number; and what changes of title, summary, criteria, stream, blockers), save_document (title, body, document_kind, feature; or number, revision, body), record_decision (body: what the person settled, in one line; project true when it is about the whole project, not only the area of this chat's feature), record_preference (body; global true when it holds in all their projects), propose_rule (body), clean_up_decisions (as the skill decisions-maintenance says).";
const SECRET: &str = "A vault value appears in this text. Keep secrets out of project records.";

/// Each action with the fields it uses.
const USES: [(&str, &[&str]); 12] = [
    (
        "open_flag",
        &["title", "body", "feature", "stream", "next", "priority"],
    ),
    (
        "add_to_flag",
        &[
            "number", "note", "title", "feature", "stream", "next", "priority", "revision",
        ],
    ),
    (
        "resolve_flag",
        &["number", "note", "duplicate_of", "revision"],
    ),
    ("reopen_flag", &["number", "note", "revision"]),
    ("move_feature", &["number", "status", "revision"]),
    (
        "add_feature",
        &["title", "status", "stream", "summary", "criteria"],
    ),
    (
        "edit_feature",
        &[
            "number", "title", "summary", "criteria", "stream", "blockers", "revision",
        ],
    ),
    (
        "save_document",
        &[
            "number",
            "revision",
            "title",
            "body",
            "document_kind",
            "feature",
            "redlines",
        ],
    ),
    ("record_decision", &["body", "project"]),
    ("record_preference", &["body", "global"]),
    ("propose_rule", &["body"]),
    ("clean_up_decisions", &["stream", "project", "changes"]),
];

/// Refuse what the action has no use for, by name: nothing an agent sends is
/// dropped unsaid. An empty value says nothing.
fn unused(args: &Value) -> Result<(), String> {
    let action = args["action"].as_str().unwrap_or_default();
    let Some((_, uses)) = USES.iter().find(|(name, _)| *name == action) else {
        return Err(FIELDS.to_owned());
    };
    let empty =
        |v: &Value| v.is_null() || v == "" || v == false || v.as_array().is_some_and(Vec::is_empty);
    let extra: Vec<_> = (args.as_object().into_iter().flatten())
        .filter(|(name, value)| *name != "action" && !empty(value))
        .map(|(name, _)| name.as_str())
        .filter(|name| !uses.contains(name))
        .collect();
    if extra.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Nothing saved: {action} does not take {}. It takes {}.",
        extra.join(", "),
        uses.join(", ")
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: String,
    number: Option<Value>,
    title: Option<String>,
    priority: Option<String>,
    body: Option<String>,
    note: Option<String>,
    feature: Option<Value>,
    status: Option<String>,
    stream: Option<Value>,
    blockers: Option<Vec<Value>>,
    summary: Option<String>,
    criteria: Option<String>,
    document_kind: Option<String>,
    revision: Option<Value>,
    /// The whole project, for a decision. All their projects, for a preference.
    project: Option<bool>,
    global: Option<bool>,
    /// Who a flag waits for, as the tool names them.
    next: Option<String>,
    duplicate_of: Option<Value>,
    /// Redline pictures of this chat that belong with a spec.
    redlines: Option<Vec<String>>,
    changes: Option<Value>,
}

impl Args {
    fn texts(&self) -> impl Iterator<Item = &str> {
        [
            &self.title,
            &self.body,
            &self.note,
            &self.summary,
            &self.criteria,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .chain(
            (self.changes.iter().flat_map(Value::as_array).flatten())
                .filter_map(|change| change["body"].as_str()),
        )
    }
}

/// What a write left on the turn.
struct Receipt {
    kind: &'static str,
    item: Uuid,
    action: &'static str,
    detail: String,
}

fn need<'a>(value: &'a Option<String>, what: &str) -> Result<&'a str, String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Send {what}."))
}

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.len() <= 200 {
        line
    } else {
        format!("{}…", &line[..line.floor_char_boundary(199)])
    }
}

pub(super) async fn run(g: &Grant, args: Value) -> Result<String, String> {
    unused(&args)?;
    let args: Args = serde_json::from_value(args).map_err(|_| FIELDS.to_owned())?;
    if args.texts().any(scrub::contains_secret) {
        // Noted as a finding too; the refusal is unchanged.
        for text in args.texts() {
            crate::vault::detect::seen(
                crate::vault::detect::At::new(
                    "project records",
                    crate::vault::detect::Direction::Model,
                )
                .scope(g.scope()),
                text,
            );
        }
        return Err(SECRET.to_owned());
    }
    member(g).await.map_err(|why| match why.as_str() {
        super::UNAVAILABLE => super::UNSAVED.to_owned(),
        _ => why,
    })?;
    if matches!(
        args.action.as_str(),
        "record_decision" | "record_preference"
    ) {
        return decide(g, &args).await;
    }
    if args.action == "propose_rule" {
        return propose_rule(g, &args).await;
    }
    if args.action == "clean_up_decisions" {
        let stream = number(args.stream.as_ref())?;
        return super::clean_up::write(g, stream, args.project == Some(true), args.changes).await;
    }
    let mut tx = planning::editing(&g.app, g.project, &g.login)
        .await
        .map_err(|e| refusal(&e))?;
    crate::teammates::acting(&mut tx, &g.login, Some(&g.role))
        .await
        .map_err(|e| refusal(&e.into()))?;
    let receipt = match args.action.as_str() {
        "open_flag" => flags::open(g, &mut tx, &args).await,
        "add_to_flag" => flags::add(g, &mut tx, &args).await,
        "resolve_flag" => flags::resolve(g, &mut tx, &args).await,
        "reopen_flag" => flags::reopen(g, &mut tx, &args).await,
        "move_feature" => move_feature(g, &mut tx, &args).await,
        "add_feature" => add_feature(g, &mut tx, &args).await,
        "edit_feature" => edit_feature(g, &mut tx, &args).await,
        "save_document" => save_document(g, &mut tx, &args).await,
        _ => Err(Refused(FIELDS.to_owned())),
    };
    let receipt = match receipt {
        Ok(receipt) => receipt,
        Err(Refused(text)) => return Err(text),
        Err(Stop::Same(text)) => {
            // Undo the plan revision bump in `editing` too.
            let _ = tx.rollback().await;
            return Ok(text);
        }
    };
    let (number, title, label) = record(g, &mut tx, &receipt)
        .await
        .map_err(|e| refusal(&e))?;
    // What a shipped feature leaves open is looked at once.
    let left = if receipt.action == "moved" && args.status.as_deref() == Some("shipped") {
        crate::flags::left_on(&mut tx, receipt.item, &g.role)
            .await
            .map_err(|e| refusal(&e.into()))?
    } else {
        String::new()
    };
    let query = match receipt.kind {
        "flag" => planning::FLAG_RECEIPT,
        "feature" => planning::FEATURE_RECEIPT,
        _ => planning::DOC_RECEIPT,
    };
    let _ = planning::finish(&g.app, tx, g.project, receipt.item, query)
        .await
        .map_err(|e| refusal(&e))?;
    // The line under the reply.
    g.app.private_changed_in(&g.login, What::of(g.run));
    Ok(said(&receipt, &label, number, &title) + &left)
}

/// Why a write stopped: refused, or a document save that changed nothing.
enum Stop {
    Refused(String),
    Same(String),
}
use Stop::Refused;

impl From<crate::ApiError> for Stop {
    fn from(e: crate::ApiError) -> Self {
        Refused(refusal(&e))
    }
}

type Step = Result<Receipt, Stop>;

fn said(r: &Receipt, label: &str, number: Option<i32>, title: &str) -> String {
    let verb = match r.action {
        "opened" => "Opened",
        "added" => "Added to",
        "resolved" => "Resolved",
        "moved" => "Moved",
        "edited" => "Changed",
        "created" => "Added",
        "saved" => "Saved",
        "revised" => "Revised",
        "reported" => "Reported",
        "reopened" => "Reopened",
        _ => "Proposed",
    };
    let number = number.map_or_else(|| "(number unavailable)".to_owned(), |n| format!("#{n}"));
    let mut out = format!("{verb} {label} {number} · {title}");
    // A document's detail matters to the agent only when redlines went with it.
    if !r.detail.is_empty()
        && (matches!(r.action, "moved" | "edited" | "noted" | "reported")
            || r.detail.contains("redline"))
    {
        out.push_str(&format!(" ({})", r.detail));
    }
    out.push_str(match r.action {
        "reported" => ". PLN closes it. It shows on this turn.",
        "proposed" => {
            ". It shows on this turn. It is not a project rule until a project admin accepts it."
        }
        _ => ". It shows on this turn.",
    });
    out
}

/// The receipt row, labelled with the record as written.
async fn record(
    g: &Grant,
    tx: &mut Tx,
    r: &Receipt,
) -> Result<(Option<i32>, String, String), crate::ApiError> {
    let (number, title, label) = sqlx::query_as::<_, (Option<i32>, String, String)>(match r.kind {
        "flag" => {
            "SELECT n.number,t.title,'Flag' FROM flags t LEFT JOIN flag_numbers n ON n.flag_id=t.id
             WHERE t.id=$1 AND t.project_id=$2"
        }
        "feature" => {
            "SELECT n.number,f.title,'Feature' FROM features f LEFT JOIN feature_numbers n ON n.feature_id=f.id
             WHERE f.id=$1 AND f.project_id=$2"
        }
        "document" => {
            "SELECT n.number,d.title,CASE d.kind WHEN 'spec' THEN 'Spec' ELSE 'Doc' END FROM documents d
             LEFT JOIN document_numbers n ON n.document_id=d.id WHERE d.id=$1 AND d.project_id=$2"
        }
        "rule" => {
            "SELECT NULL::integer,decision_title(body),'Rule' FROM project_rules
             WHERE id=$1 AND project_id=$2"
        }
        _ => {
            "SELECT n.number,decision_title(d.body),'Decision' FROM decisions d
             LEFT JOIN decision_numbers n ON n.decision_id=d.id WHERE d.id=$1 AND d.project_id=$2"
        }
    })
    .bind(r.item)
    .bind(g.project)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,number,title,detail)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(g.run)
    .bind(g.project)
    .bind(&g.role)
    .bind(r.kind)
    .bind(r.item)
    .bind(r.action)
    .bind(number)
    .bind(&title)
    .bind(&r.detail)
    .execute(&mut **tx)
    .await?;
    Ok((number, title, label))
}

/// The id of item `n` of `table` in this project.
async fn find(g: &Grant, tx: &mut Tx, kind: &str, n: i32) -> Result<Uuid, Stop> {
    let sql = match kind {
        "feature" => "SELECT feature_id FROM feature_numbers WHERE project_id=$1 AND number=$2",
        "flag" => "SELECT flag_id FROM flag_numbers WHERE project_id=$1 AND number=$2",
        "document" => "SELECT document_id FROM document_numbers WHERE project_id=$1 AND number=$2",
        "stream" => "SELECT stream_id FROM stream_numbers WHERE project_id=$1 AND number=$2",
        _ => "SELECT decision_id FROM decision_numbers WHERE project_id=$1 AND number=$2",
    };
    sqlx::query_scalar(sql)
        .bind(g.project)
        .bind(n)
        .fetch_optional(&mut **tx)
        .await
        .map_err(crate::ApiError::from)?
        .ok_or_else(|| Refused(format!("No {kind} numbered {n} in this project.")))
}

/// The named feature, or the chat's own when none is named.
async fn feature_or_chat(
    g: &Grant,
    tx: &mut Tx,
    raw: Option<&Value>,
) -> Result<Option<Uuid>, Stop> {
    match number(raw).map_err(Refused)? {
        Some(n) => Ok(Some(find(g, tx, "feature", n).await?)),
        None => Ok(g.feature),
    }
}

/// An agent that names the revision it read does not write over what came
/// after it: a person's own edit is the last word until the agent read it.
fn unchanged(a: &Args, current: i32) -> Result<(), Stop> {
    let Some(v) = &a.revision else {
        return Ok(());
    };
    let read = v
        .as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| Refused("Use the revision number you read.".to_owned()))?;
    if read != current {
        return Err(Refused(format!(
            "Not saved: this is at revision {current} now and you named revision {read}. Read the new text, apply your change to it again, then save with revision {current}."
        )));
    }
    Ok(())
}

/// The feature a change names, or the chat's own, as it is now.
async fn feature_now(g: &Grant, tx: &mut Tx, a: &Args) -> Result<(Uuid, Feature), Stop> {
    let id = feature_or_chat(g, tx, a.number.as_ref())
        .await?
        .ok_or_else(|| {
            Refused("This chat has no feature. Send the feature's number.".to_owned())
        })?;
    type Row = (
        i32,
        String,
        Option<Uuid>,
        String,
        String,
        String,
        Vec<Uuid>,
        Vec<Uuid>,
    );
    let (revision, title, stream_id, summary, criteria, status, blockers, decisions) =
        sqlx::query_as::<_, Row>(
            "SELECT revision,title,stream_id,summary,criteria,status,
                ARRAY(SELECT blocker_id FROM feature_blockers WHERE feature_id=f.id),
                ARRAY(SELECT decision_id FROM feature_decisions WHERE feature_id=f.id)
             FROM features f WHERE id=$1 AND project_id=$2",
        )
        .bind(id)
        .bind(g.project)
        .fetch_one(&mut **tx)
        .await
        .map_err(crate::ApiError::from)?;
    unchanged(a, revision)?;
    let feature = Feature {
        id: Some(id),
        title,
        stream_id,
        summary,
        criteria,
        status,
        blockers,
        decisions,
    };
    Ok((id, feature))
}

async fn move_feature(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let status = need(&a.status, "status").map_err(Refused)?;
    let (id, mut feature) = feature_now(g, tx, a).await?;
    if feature.status == status {
        return Err(Refused(format!("That feature is already {status}.")));
    }
    let before = std::mem::replace(&mut feature.status, status.to_owned());
    planning::save_feature_in(tx, g.project, feature).await?;
    Ok(Receipt {
        kind: "feature",
        item: id,
        action: "moved",
        detail: format!("from {before} to {status}"),
    })
}

/// Change what a card says. What is left out stays as it is.
async fn edit_feature(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let (id, mut feature) = feature_now(g, tx, a).await?;
    let mut changed = Vec::new();
    for (new, old, name) in [
        (&a.title, &mut feature.title, "title"),
        (&a.summary, &mut feature.summary, "summary"),
        (&a.criteria, &mut feature.criteria, "criteria"),
    ] {
        if let Some(new) = new
            && new != old
        {
            old.clone_from(new);
            changed.push(name);
        }
    }
    if let Some(stream) = a.stream.as_ref().filter(|v| !v.is_null()) {
        let stream = match stream.as_i64() {
            Some(0) => None,
            _ => match number(Some(stream)).map_err(Refused)? {
                Some(n) => Some(find(g, tx, "stream", n).await?),
                None => None,
            },
        };
        if stream != feature.stream_id {
            feature.stream_id = stream;
            changed.push("stream");
        }
    }
    if let Some(numbers) = &a.blockers {
        let mut blockers = Vec::new();
        for n in numbers {
            if let Some(n) = number(Some(n)).map_err(Refused)? {
                let blocker = find(g, tx, "feature", n).await?;
                if !blockers.contains(&blocker) {
                    blockers.push(blocker);
                }
            }
        }
        let same = blockers.len() == feature.blockers.len()
            && blockers.iter().all(|b| feature.blockers.contains(b));
        if !same {
            feature.blockers = blockers;
            changed.push("blockers");
        }
    }
    if changed.is_empty() {
        return Err(Stop::Same(
            "Nothing changed: the card already says this.".to_owned(),
        ));
    }
    planning::save_feature_in(tx, g.project, feature).await?;
    Ok(Receipt {
        kind: "feature",
        item: id,
        action: "edited",
        detail: changed.join(", "),
    })
}

async fn add_feature(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let title = need(&a.title, "title").map_err(Refused)?;
    let stream_id = match number(a.stream.as_ref()).map_err(Refused)? {
        Some(n) => Some(find(g, tx, "stream", n).await?),
        None => None,
    };
    let status = a.status.as_deref().unwrap_or("brainstorm");
    let id = planning::save_feature_in(
        tx,
        g.project,
        Feature {
            id: None,
            title: title.to_owned(),
            stream_id,
            summary: a.summary.clone().unwrap_or_default(),
            criteria: a.criteria.clone().unwrap_or_default(),
            status: status.to_owned(),
            blockers: Vec::new(),
            decisions: Vec::new(),
        },
    )
    .await?;
    Ok(Receipt {
        kind: "feature",
        item: id,
        action: "created",
        detail: status.to_owned(),
    })
}

async fn save_document(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let body = need(&a.body, "the whole document as body").map_err(Refused)?;
    let kind = a.document_kind.as_deref();
    let Some(n) = number(a.number.as_ref()).map_err(Refused)? else {
        let title = match a.title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() => title,
            _ => crate::planner_records::title(body, "Untitled"),
        };
        let kind = kind.unwrap_or("doc");
        // A spec belongs to the chat's feature unless another is named.
        let feature_id = match number(a.feature.as_ref()).map_err(Refused)? {
            Some(f) => Some(find(g, tx, "feature", f).await?),
            None if kind == "spec" => g.feature,
            None => None,
        };
        let saved = planning::save_document_in(
            tx,
            g.project,
            Document {
                id: None,
                title: title.to_owned(),
                body: body.to_owned(),
                kind: kind.to_owned(),
                feature_id,
                retired: false,
            },
        )
        .await?;
        let (Saved::Changed(id) | Saved::Unchanged(id)) = saved;
        return Ok(Receipt {
            kind: "document",
            item: id,
            action: "saved",
            detail: redlines(g, tx, a, id).await?,
        });
    };
    let id = find(g, tx, "document", n).await?;
    type Row = (String, String, Option<Uuid>, bool, bool, i32);
    let (title, current_kind, feature_id, retired, frozen, revision) = sqlx::query_as::<_, Row>(
        "SELECT title,kind,feature_id,retired,frozen,revision FROM documents WHERE id=$1 AND project_id=$2",
    )
    .bind(id)
    .bind(g.project)
    .fetch_one(&mut **tx)
    .await
    .map_err(crate::ApiError::from)?;
    if frozen {
        return Err(Refused(format!(
            "Spec #{n} is frozen and cannot change. Save a new draft (save_document without number and with document_kind spec) to continue it."
        )));
    }
    unchanged(a, revision)?;
    let feature_id = match number(a.feature.as_ref()).map_err(Refused)? {
        Some(f) => Some(find(g, tx, "feature", f).await?),
        None => feature_id,
    };
    let saved = planning::save_document_in(
        tx,
        g.project,
        Document {
            id: Some(id),
            title: a
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(&title)
                .to_owned(),
            body: body.to_owned(),
            kind: kind.unwrap_or(&current_kind).to_owned(),
            feature_id,
            retired,
        },
    )
    .await?;
    let attached = redlines(g, tx, a, id).await?;
    let changed = match saved {
        Saved::Changed(_) => format!("revision {revision} to {}", revision + 1),
        Saved::Unchanged(_) if attached.is_empty() => {
            return Err(Stop::Same(format!(
                "No change: document #{n} already reads so."
            )));
        }
        Saved::Unchanged(_) => String::new(),
    };
    Ok(Receipt {
        kind: "document",
        item: id,
        action: "revised",
        detail: [changed, attached]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
    })
}

/// Attach the named redlines to the saved spec, and say how many. A name that
/// is not one of this chat's does not hold up the spec.
async fn redlines(g: &Grant, tx: &mut Tx, a: &Args, spec: Uuid) -> Result<String, Stop> {
    let Some(names) = a.redlines.as_ref().filter(|names| !names.is_empty()) else {
        return Ok(String::new());
    };
    let ids = crate::files::redlines_named(tx, g.run, names)
        .await
        .map_err(crate::ApiError::from)?;
    if !ids.is_empty() {
        crate::files::attach_spec(tx, &g.login, g.project, &ids, spec).await?;
    }
    let mut said = match ids.len() {
        0 => "no redline attached".to_owned(),
        1 => "1 redline attached".to_owned(),
        n => format!("{n} redlines attached"),
    };
    if ids.len() < names.len() {
        said += &format!(
            ", {} not found: name them as they are in your files folder",
            names.len() - ids.len()
        );
    }
    Ok(said)
}

/// File what the person settled. It is in force when this answers. A
/// decision belongs to the stream of this chat's card.
async fn decide(g: &Grant, a: &Args) -> Result<String, String> {
    let preference = a.action == "record_preference";
    let filing = decisions::Filing {
        project: g.project,
        login: &g.login,
        run: g.run,
        role: &g.role,
        feature: g.feature,
        body: need(&a.body, "one line as body")?,
        preference,
        wide: if preference { a.global } else { a.project }.unwrap_or(false),
    };
    decisions::file(&g.app, &filing).await
}

/// A project rule in the person's words. Only an admin saves one, by hand.
async fn propose_rule(g: &Grant, a: &Args) -> Result<String, String> {
    let body = need(&a.body, "the rule as body")?;
    let failed = |e: crate::ApiError| refusal(&e);
    let mut tx = g.app.db.begin().await.map_err(|e| failed(e.into()))?;
    let Some(item) = crate::rules::propose(&mut tx, g.project, &g.login, &g.role, body)
        .await
        .map_err(failed)?
    else {
        return Ok("This rule is already there. Nothing was added.".to_owned());
    };
    let receipt = Receipt {
        kind: "rule",
        item,
        action: "proposed",
        detail: String::new(),
    };
    let (_, title, _) = record(g, &mut tx, &receipt).await.map_err(failed)?;
    tx.commit().await.map_err(|e| failed(e.into()))?;
    g.app
        .changed_in(What::project(g.project).on(crate::changes::About::Settings));
    Ok(format!(
        "Proposed the project rule: {title}. It waits on Decisions. It is no rule until a project admin saves it."
    ))
}
