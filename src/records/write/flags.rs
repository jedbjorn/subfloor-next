//! An agent's changes to flags. Every role opens, files and adds to them.
//! Closing is PLN's: the same call from another role reports the flag as
//! fixed or duplicate, with the proof, and leaves it open for PLN.
use super::*;
use crate::planning::Flag;

/// A flag as it is now, ready to be saved again.
struct Now {
    id: Uuid,
    /// What it says before anything is added.
    flag: Flag,
    /// The stream it counts for.
    stream: Option<Uuid>,
}

async fn now(g: &Grant, tx: &mut Tx, a: &Args) -> Result<(i32, Now), Stop> {
    let n = number(a.number.as_ref())
        .map_err(Refused)?
        .ok_or_else(|| Refused("Send the flag's number.".to_owned()))?;
    let id = find(g, tx, "flag", n).await?;
    type Row = (i32, String, String, Option<Uuid>, bool, Option<Uuid>);
    let (revision, title, body, feature_id, resolved, stream) = sqlx::query_as::<_, Row>(
        "SELECT f.revision,f.title,f.body,f.feature_id,f.resolved,s.stream_id
         FROM flags f JOIN flag_streams s ON s.flag_id=f.id WHERE f.id=$1 AND f.project_id=$2",
    )
    .bind(id)
    .bind(g.project)
    .fetch_one(&mut **tx)
    .await
    .map_err(crate::ApiError::from)?;
    let revision = match &a.revision {
        Some(v) => revision_of(v)?,
        None => revision,
    };
    let flag = Flag {
        id: Some(id),
        revision: Some(revision),
        title,
        body,
        feature_id,
        resolved,
        ..Flag::default()
    };
    Ok((n, Now { id, flag, stream }))
}

impl Now {
    fn note(&mut self, text: &str) {
        let body = self.flag.body.trim_end();
        self.flag.body = if body.is_empty() {
            text.to_owned()
        } else {
            format!("{body}\n\n{text}")
        };
    }

    async fn save(self, g: &Grant, tx: &mut Tx, action: &'static str, detail: String) -> Step {
        planning::save_flag_in(tx, g.project, self.flag).await?;
        Ok(Receipt {
            kind: "flag",
            item: self.id,
            action,
            detail,
        })
    }
}

/// Who is next, in the words of the tool.
fn next(a: &Args) -> Result<Option<String>, Stop> {
    match a.next.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some("person") => Ok(Some("you".into())),
        Some(who @ ("agent" | "outside")) => Ok(Some(who.into())),
        Some(_) => Err(Refused("next is person, agent or outside.".into())),
    }
}

/// A feature or stream by number; 0 for none. The outer None: not named.
async fn named(
    g: &Grant,
    tx: &mut Tx,
    kind: &str,
    raw: Option<&Value>,
) -> Result<Option<Option<Uuid>>, Stop> {
    let Some(raw) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if raw.as_i64() == Some(0) {
        return Ok(Some(None));
    }
    match number(Some(raw)).map_err(Refused)? {
        Some(n) => Ok(Some(Some(find(g, tx, kind, n).await?))),
        None => Ok(None),
    }
}

pub(super) async fn open(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let title = need(&a.title, "title").map_err(Refused)?;
    let there: Option<i32> = sqlx::query_scalar(
        "SELECT n.number FROM flags f JOIN flag_numbers n ON n.flag_id=f.id
         WHERE f.project_id=$1 AND NOT f.resolved AND lower(f.title)=lower($2) LIMIT 1",
    )
    .bind(g.project)
    .bind(title)
    .fetch_optional(&mut **tx)
    .await
    .map_err(crate::ApiError::from)?;
    if let Some(n) = there {
        return Err(Stop::Same(format!(
            "Flag #{n} is open under this title. Nothing was opened: put what is new there with add_to_flag."
        )));
    }
    let stream = named(g, tx, "stream", a.stream.as_ref()).await?.flatten();
    // A stream without a feature means just that, also in a feature's chat.
    let feature_id = match named(g, tx, "feature", a.feature.as_ref()).await? {
        Some(feature) => feature,
        None if stream.is_some() => None,
        None => g.feature,
    };
    let id = planning::save_flag_in(
        tx,
        g.project,
        Flag {
            title: title.to_owned(),
            body: a.body.clone().unwrap_or_default(),
            feature_id,
            priority: a.priority.clone(),
            stream_id: Some(stream),
            next_up: next(a)?,
            ..Flag::default()
        },
    )
    .await?;
    Ok(Receipt {
        kind: "flag",
        item: id,
        action: "opened",
        detail: String::new(),
    })
}

/// Add a note, or change what a flag says and where it belongs.
pub(super) async fn add(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let (_, mut now) = now(g, tx, a).await?;
    let mut changed = Vec::new();
    if let Some(title) = a.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        now.flag.title = title.to_owned();
        changed.push("title");
    }
    let stream = named(g, tx, "stream", a.stream.as_ref()).await?;
    if let Some(feature) = named(g, tx, "feature", a.feature.as_ref()).await? {
        now.flag.feature_id = feature;
        // Taken off its feature, it stays in that stream.
        if feature.is_none() && stream.is_none() {
            now.flag.stream_id = Some(now.stream);
        }
        changed.push("feature");
    }
    if let Some(stream) = stream {
        now.flag.stream_id = Some(stream);
        // Its feature's stream would win. Moved elsewhere, it leaves it.
        if a.feature.is_none() && stream != now.stream {
            now.flag.feature_id = None;
        }
        changed.push("stream");
    }
    now.flag.next_up = next(a)?;
    if now.flag.next_up.is_some() {
        changed.push("next");
    }
    now.flag.priority = a.priority.clone();
    if a.priority.is_some() {
        changed.push("priority");
    }
    let note = a
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    if let Some(note) = note {
        now.note(&note);
        // PLN looked at a flag reported as done and still had something to say.
        if g.role == "PLN" {
            now.flag.reported = Some(None);
        }
        return now.save(g, tx, "added", short(&note)).await;
    }
    if changed.is_empty() {
        return Err(Refused("Send a note or what changes.".to_owned()));
    }
    now.save(g, tx, "edited", changed.join(", ")).await
}

/// PLN closes a flag. Another role reports it.
pub(super) async fn resolve(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let (n, mut now) = now(g, tx, a).await?;
    if now.flag.resolved {
        return Err(Refused(format!("Flag #{n} is already resolved.")));
    }
    let other = number(a.duplicate_of.as_ref()).map_err(Refused)?;
    let proof = match other {
        Some(same) if same == n => {
            return Err(Refused("A flag is no duplicate of itself.".to_owned()));
        }
        Some(same) => {
            find(g, tx, "flag", same).await?;
            let note = a.note.as_deref().map(str::trim).unwrap_or_default();
            format!("Duplicate of Flag #{same}. {note}")
                .trim_end()
                .to_owned()
        }
        None => need(&a.note, "a note with the proof")
            .map_err(Refused)?
            .to_owned(),
    };
    if g.role == "PLN" {
        now.flag.resolved = true;
        now.note(&format!("Resolved: {proof}"));
        return now.save(g, tx, "resolved", short(&proof)).await;
    }
    let what = if other.is_some() {
        "duplicate"
    } else {
        "fixed"
    };
    now.flag.reported = Some(Some(what));
    now.note(&format!("Reported {what} by {}: {proof}", g.role));
    now.save(g, tx, "reported", what.to_owned()).await
}

pub(super) async fn reopen(g: &Grant, tx: &mut Tx, a: &Args) -> Step {
    let (n, mut now) = now(g, tx, a).await?;
    if !now.flag.resolved {
        return Err(Refused(format!("Flag #{n} is open.")));
    }
    let note = need(&a.note, "a note on what shows it is back").map_err(Refused)?;
    now.flag.resolved = false;
    now.note(&format!("Reopened: {note}"));
    now.save(g, tx, "reopened", short(note)).await
}
