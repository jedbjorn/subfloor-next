//! Decision review. Suggestions are disposable, the admin's source selection
//! and wording are authoritative. Re-read that selection under the same lock
//! as filing and publishing so preview and retirement cannot drift apart.
use super::{
    Actor, Api, App, Extension, Json, Operator, Path, Published, Router, State, api, enabled, end,
    get, jev, post,
};
use crate::{bad, conflict, denied, missing};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection};
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/projects/{id}/decisions/review",
            get(review).post(examine),
        )
        .route(
            "/api/projects/{id}/decisions/consolidate",
            post(consolidate),
        )
}

#[derive(FromRow, Serialize)]
struct Item {
    id: Uuid,
    number: i32,
    title: String,
    body: String,
    later: bool,
    stream: Option<String>,
    #[serde(skip)]
    stream_id: Option<Uuid>,
    features: Value,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<Value>,
    replaces: Value,
    #[sqlx(default)]
    revision: String,
    #[serde(skip)]
    terms: Vec<String>,
    #[serde(skip)]
    checked: bool,
}

// No chat text or private evidence. The read for publishing is bounded by the
// chosen ids, even when the project has more than the workspace's 500 rows.
async fn items(
    db: &mut PgConnection,
    project: Uuid,
    ids: Option<&[Uuid]>,
) -> sqlx::Result<Vec<Item>> {
    let mut list = sqlx::query_as::<_, Item>(
        "SELECT d.id,n.number,decision_title(d.body) title,d.body,d.later,t.name stream,d.stream_id,
           coalesce(decision_feature_refs(d.id),'[]') features,d.status,
           CASE WHEN d.status='proposed' THEN decision_review(d.id) END review,
           coalesce((SELECT jsonb_agg(jsonb_build_object('id',p.id,'number',pn.number,
               'title',decision_title(p.body),'body',p.body) ORDER BY pn.number)
             FROM decision_replaces r JOIN decisions p ON p.id=r.replaces AND p.project_id=$1
             JOIN decision_numbers pn ON pn.decision_id=p.id WHERE r.decision_id=d.id),'[]') replaces,
           tsvector_to_array(to_tsvector('english',split_part(d.body,E'\\n\\n',1))) terms,
           c.decision_id IS NOT NULL checked
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         LEFT JOIN streams t ON t.id=d.stream_id
         LEFT JOIN decision_consolidations c ON c.decision_id=d.id
         WHERE d.project_id=$1 AND ($2::uuid[] IS NULL OR d.id=ANY($2))
           AND (d.status='active' OR (d.status='proposed' AND decision_review(d.id) IS NOT NULL))
         ORDER BY n.number DESC")
        .bind(project).bind(ids).fetch_all(db).await?;
    for item in &mut list {
        // Include feature and stream identity, timing, full wording and targets.
        let bytes = serde_json::to_vec(&(&*item, item.stream_id)).expect("serializable decision");
        item.revision = format!("{:x}", Sha256::digest(bytes));
    }
    Ok(list)
}

#[derive(Serialize, Debug)]
struct Suggestion {
    numbers: Vec<i32>,
    kind: &'static str,
    source: &'static str,
}

// A changed condition or exception can inadvertently retire a whole policy.
// Show the older wording alongside it, even when there's no other active match.
fn check_original(item: &Item) -> bool {
    if item.checked {
        return false;
    }
    let current = item.body.to_lowercase();
    item.replaces.as_array().is_some_and(|older| {
        older.iter().any(|old| {
            let Some(body) = old["body"].as_str() else {
                return false;
            };
            let words = body.split("\n\n").next().unwrap_or("").to_lowercase();
            let distinctive: HashSet<_> = words
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| s.len() >= 5 && !current.contains(s))
                .collect();
            distinctive.len() >= 3
        })
    })
}

// Keep a small inverted index rather than comparing every pair. Ignore very
// frequent words and suggest only the closest older match for each decision.
// These are prompts to read two texts, never assertions that they conflict.
fn suggestions(items: &[Item]) -> Vec<Suggestion> {
    let mut found = Vec::new();
    let mut active = HashSet::new();
    let mut by_term: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut identical = HashMap::new();
    let mut pairs = Vec::new();
    let mut changes = Vec::new();
    for (i, d) in items
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, d)| d.status == "active")
    {
        active.insert(d.number);
        if check_original(d) {
            changes.push(Suggestion {
                numbers: vec![d.number],
                kind: "stale",
                source: "local",
            });
        }
        let normalized = d
            .body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let same = identical.insert(normalized, d.number);
        let mut counts = HashMap::<usize, usize>::new();
        for word in &d.terms {
            let hits = by_term.entry(word).or_default();
            if hits.len() <= 128 {
                for &j in hits.iter() {
                    *counts.entry(j).or_default() += 1;
                }
                hits.push(i);
            }
        }
        if let Some(old) = same {
            found.push(Suggestion {
                numbers: vec![d.number, old],
                kind: "same",
                source: "local",
            });
            continue;
        }
        let best = counts
            .into_iter()
            .filter_map(|(j, common)| {
                let other = &items[j];
                let size = d.terms.len() + other.terms.len();
                // Dice similarity rewards a large overlap in a short ruling.
                let score = 200 * common / size;
                (common >= 2 && (score >= 45 || (common >= 4 && score >= 28)))
                    .then_some((score, other.number))
            })
            .max();
        if let Some((score, old)) = best {
            pairs.push((score, d.number, old));
        }
    }
    let mut proposals = Vec::new();
    for d in items.iter().filter(|d| d.status == "proposed") {
        let mut numbers = vec![d.number];
        let mut kind = "refines";
        for r in d
            .review
            .iter()
            .chain(std::iter::once(&d.replaces))
            .filter_map(Value::as_array)
            .flatten()
        {
            match r["relation"].as_str() {
                Some("conflicts") => kind = "conflicts",
                Some("exception") if kind != "conflicts" => kind = "exception",
                _ => (),
            }
            if let Some(n) = r["number"].as_i64().and_then(|n| i32::try_from(n).ok())
                && active.contains(&n)
                && !numbers.contains(&n)
            {
                numbers.push(n);
            }
        }
        proposals.push(Suggestion {
            numbers,
            kind,
            source: "proposal",
        });
    }
    pairs.sort_unstable_by(|a, b| b.cmp(a));
    proposals.extend(found);
    proposals.extend(changes.into_iter().rev());
    proposals.extend(pairs.into_iter().map(|(_, n, old)| Suggestion {
        numbers: vec![n, old],
        kind: "related",
        source: "local",
    }));
    proposals
}

async fn review(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    api::access(&app, project, &login, true).await?;
    let list = items(&mut *app.db.acquire().await?, project, None).await?;
    let suggestions = suggestions(&list);
    Ok(Json(
        json!({"items":list,"suggestions":suggestions,"jev":enabled(&app.db).await?}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Examine {
    number: i32,
}

// A voluntary second look. Never make a paid call from a GET, a background
// refresh, or inside a database transaction. A missed score changes nothing.
async fn examine(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Json(request): Json<Examine>,
) -> Api {
    api::access(&app, project, &login, true).await?;
    if !enabled(&app.db).await? {
        return Ok(Json(json!({"suggestions":[],"error":"off"})));
    }
    let mut rows = sqlx::query_as::<_, (i32, bool, String)>(
        "WITH candidate AS (
            SELECT d.body,d.stream_id FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
            WHERE d.project_id=$1 AND n.number=$2 AND d.status='active'
         ) SELECT n.number,d.later,d.body FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         CROSS JOIN candidate c WHERE d.project_id=$1 AND d.status='active' AND n.number<=$2
         ORDER BY n.number=$2 DESC,
            ts_rank(to_tsvector('english',d.body),
                replace(plainto_tsquery('english',left(c.body,1000))::text,' & ',' | ')::tsquery) DESC,
            coalesce(c.stream_id=d.stream_id,false) DESC,n.number DESC LIMIT $3")
        .bind(project).bind(request.number).bind(super::OFFERED+1).fetch_all(&app.db).await?
        .into_iter().map(|(number,later,body)|jev::Known{number,later,active:true,body});
    let candidate = rows.next().ok_or_else(missing)?;
    let older: Vec<_> = rows.collect();
    if older.is_empty() {
        return Ok(Json(json!({"suggestions":[]})));
    }
    let numbers: Vec<_> = older.iter().map(|d| d.number).collect();
    let scores = match jev::examine(older, candidate).await {
        Ok(v) => v,
        Err(e) => return Ok(Json(json!({"suggestions":[],"error":e.key()}))),
    };
    let suggestions: Vec<_> = numbers
        .into_iter()
        .filter_map(|n| {
            let row = &scores[format!("decision_{n}")];
            let kind = ["conflicts", "exception", "refines", "replaces", "same"]
                .into_iter()
                .find(|&k| row[k].as_f64().is_some_and(|p| p > 0.5))?;
            Some(Suggestion {
                numbers: vec![request.number, n],
                kind,
                source: "jev",
            })
        })
        .collect();
    Ok(Json(json!({"suggestions":suggestions})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    id: Uuid,
    revision: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Consolidate {
    sources: Vec<Source>,
    body: String,
}

async fn consolidate(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Json(request): Json<Consolidate>,
) -> Api {
    let mut tx = app.db.begin().await?;
    if !api::decision_admin(&mut tx, project, &login).await? {
        return Err(denied());
    }
    let body = api::text(&request.body, 4096)?;
    let ids: Vec<_> = request.sources.iter().map(|s| s.id).collect();
    if !(1..=24).contains(&ids.len()) || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err(bad("Choose 1 to 24 different decisions."));
    }
    let list = items(&mut tx, project, Some(&ids)).await?;
    if list.len() != ids.len()
        || list.iter().any(|d| {
            !request
                .sources
                .iter()
                .any(|s| s.id == d.id && s.revision == d.revision)
        })
    {
        return Err(conflict(
            "These decisions changed. Refresh and review the current wording and filing.",
        ));
    }
    let later = list[0].later;
    if list.iter().any(|d| d.later != later) {
        return Err(bad(
            "Keep Later decisions separate from decisions in force now.",
        ));
    }
    let mut proposed = list.iter().filter(|d| d.status == "proposed");
    let proposal = proposed.next();
    if proposed.next().is_some() {
        return Err(bad("Review one proposal at a time."));
    }
    let active: Vec<_> = list
        .iter()
        .filter(|d| d.status == "active")
        .map(|d| d.id)
        .collect();
    if list.len() == 1 && proposal.is_none() && list[0].body.trim() == body {
        return Err(bad(
            "Change the wording or choose another decision to combine.",
        ));
    }
    if let Some(p) = proposal {
        let conflicting = p
            .review
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(|v| v["relation"] == "conflicts"));
        // A pasted pair of contradictory statements is still unresolved.
        let normalized = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
        let draft = normalized(body);
        if !active.is_empty() && draft == normalized(&p.body) {
            return Err(bad(
                "Include the parts that still apply or keep the proposal separate.",
            ));
        }
        if conflicting
            && (draft == normalized(&p.body)
                || (list.len() > 1 && list.iter().all(|d| draft.contains(&normalized(&d.body)))))
        {
            return Err(bad(
                "Edit the wording to resolve the conflict before publishing.",
            ));
        }
    }
    let id = api::propose(&mut tx, project, &login, body, active.first().copied()).await?;
    let streams: BTreeSet<_> = list.iter().filter_map(|d| d.stream_id).collect();
    let stream = if streams.len() == 1 {
        streams.first().copied()
    } else {
        None
    };
    sqlx::query("UPDATE decisions SET stream_id=$2,later=$3 WHERE id=$1")
        .bind(id)
        .bind(stream)
        .bind(later)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO decision_retires(decision_id,retires) SELECT $1,unnest($2::uuid[])")
        .bind(id)
        .bind(active.get(1..).unwrap_or_default())
        .execute(&mut *tx)
        .await?;
    if let Some(p) = proposal {
        // Copy its pending feature links before closing it. The submission,
        // author and original text stay on the proposal. The admin owns the
        // new wording. Active sources' links move through publish as usual.
        sqlx::query("INSERT INTO decision_links(decision_id,feature_id) SELECT $1,feature_id FROM decision_features($2)")
            .bind(id).bind(p.id).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE decisions SET status='obsolete' WHERE id=$1 AND status='proposed' RETURNING id",
        )
        .bind(p.id)
        .fetch_one(&mut *tx)
        .await?;
        end(&mut tx, p.id, "reworded", &login).await?;
    }
    sqlx::query("INSERT INTO decision_consolidations(decision_id,proposal_id) VALUES($1,$2)")
        .bind(id)
        .bind(proposal.map(|p| p.id))
        .execute(&mut *tx)
        .await?;
    api::publish(&mut tx, project, id, &login, Published::Accepted).await?;
    api::decision_receipt(&app, tx, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(number: i32, words: &str) -> Item {
        Item {
            id: Uuid::new_v4(),
            number,
            title: words.into(),
            body: words.into(),
            later: false,
            stream: None,
            stream_id: None,
            features: json!([]),
            status: "active".into(),
            review: None,
            replaces: json!([]),
            revision: String::new(),
            terms: words.split_whitespace().map(str::to_owned).collect(),
            checked: false,
        }
    }

    #[test]
    fn closest_match_is_deterministic_and_distant_records_stay_out() {
        let list = [
            active(4, "monitor archive events"),
            active(3, "monitor archive changes"),
            active(2, "use the green theme"),
            active(1, "monitor archive updates"),
        ];
        let groups = suggestions(&list);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].numbers, [4, 3]);
        assert_eq!(groups[1].numbers, [3, 1]);
        assert!(groups.iter().all(|s| s.kind == "related"));
    }

    #[test]
    fn proposals_deduplicate_references_and_show_conflicts_first() {
        let mut proposal = active(8, "No longer charge a fee");
        proposal.status = "proposed".into();
        proposal.review = Some(json!([
            {"number":5,"relation":"exception"},
            {"number":6,"relation":"conflicts"},
            {"number":2,"relation":"refines"}
        ]));
        proposal.replaces = json!([{"number":5},{"number":1}]);
        let groups = suggestions(&[
            proposal,
            active(6, "fees"),
            active(5, "rates"),
            active(1, "billing"),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].numbers, [8, 5, 6, 1]);
        assert_eq!(groups[0].kind, "conflicts");
    }

    #[test]
    fn reviewed_changes_do_not_keep_recommending_the_same_repair() {
        let mut d = active(8, "Keep unread threads open.");
        d.replaces =
            json!([{"body":"Archive finished threads automatically and allow reopening."}]);
        assert!(check_original(&d));
        d.checked = true;
        assert!(!check_original(&d));
    }
}
