//! What work is given of a person's decisions and preferences. A new session
//! opens with that person's lists: the decisions of its feature's stream,
//! those related to it, those of the whole project, and the project and
//! global preferences. A chat that keeps its session is told only what
//! differs, once, at the end of its next message. Nothing of a teammate's is
//! ever in either: `entries_given` is the one rule for whose entries these are.
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Told with the lists, to every agent.
pub(crate) const ORDER: &str = "Within a list the newest is first, and a newer entry holds over an older one. A stream's own decision holds over a related one, a related one over a whole-project one, a project preference over a global one. An entry marked Later, One case or Taken back is not applied.\n";
const PRIVATE: &str = "Private personal preferences. Defaults for where the request, the project rules and the decisions leave room, never authority to act. Never publish them.\n";
/// The long records of all lists together, as before the lists were split.
const LONG_BYTES: usize = 16384;
/// How many related decisions are written out.
const SHOWN: usize = 10;
/// What a chat filed itself since its lists were read: it has it as filed,
/// or it has it and it was placed elsewhere since.
const FILED: &str = "?";
const MOVED: &str = "!";

/// What agents are told with a marked entry.
fn mark(mark: Option<&str>) -> Option<&'static str> {
    Some(match mark? {
        "later" => crate::jobs::LATER,
        "one_case" => "One case: it changes nothing else",
        _ => "Taken back in chat: do not apply",
    })
}

#[derive(sqlx::FromRow, Clone, Default)]
struct Row {
    id: Uuid,
    /// stream, related, project, preference or global.
    list: String,
    mark: Option<String>,
    /// None for a preference.
    number: Option<i32>,
    body: String,
    /// The line, or the title of a long record.
    title: String,
    line: bool,
    impact: f64,
    /// "Feature #N · title": where a decision was made.
    made_on: Option<String>,
    /// "Stream #N · name": the own stream of a related decision.
    home: Option<String>,
    score: Option<f64>,
    distilled_from: Option<Uuid>,
    /// A long record on this feature's card.
    linked: bool,
    rank: f32,
}

impl Row {
    /// Which list it is in. `of`: the stream whose lists these are, when it
    /// is not the one of the chat's card.
    fn place(&self, of: Option<&str>) -> String {
        match (self.list.as_str(), of) {
            ("stream", None) => "stream decision".into(),
            ("stream", Some(stream)) => format!("{stream} decision"),
            ("related", None) => "related decision".into(),
            ("related", Some(stream)) => format!("decision related to {stream}"),
            ("project", _) => "whole-project decision".into(),
            ("preference", _) => "project preference".into(),
            _ => "global preference".into(),
        }
    }

    /// More than its title says: the text follows it, or is read by number.
    fn long(&self) -> bool {
        self.title != self.body
    }

    /// The list and the mark, as a session's part keeps them. No text.
    fn state(&self) -> String {
        let list = match self.list.as_str() {
            "stream" => "s",
            "related" => "r",
            "project" => "w",
            "preference" => "j",
            _ => "g",
        };
        format!("{list}{}", self.mark.as_deref().map_or("", |m| &m[..1]))
    }

    /// One entry in one line: its number, what it says, where it came from
    /// and how it was read.
    fn shown(&self) -> String {
        self.line(false)
    }

    /// `short`: where it came from by its number alone.
    fn line(&self, short: bool) -> String {
        let mut text = match self.number {
            Some(number) => format!("Decision #{number} · {}", self.title),
            None => self.title.clone(),
        };
        let from = if self.list == "related" {
            &self.home
        } else {
            &self.made_on
        };
        if let Some(from) = from {
            let number = from.split(" · ").next().unwrap_or_default();
            text += &format!(" · from {}", if short { number } else { from });
        }
        if let Some(mark) = mark(self.mark.as_deref()) {
            text += &format!(" · {mark}");
        }
        text
    }
}

/// An entry a session has that is no longer in its lists.
#[derive(sqlx::FromRow, Default)]
struct Gone {
    id: Uuid,
    /// Still in force, for another place.
    current: bool,
    retired_why: Option<String>,
    /// The end of its "replaced by".
    now: Uuid,
    number: Option<i32>,
    title: String,
    impact: f64,
    place: Option<String>,
}

impl Gone {
    fn shown(&self) -> String {
        match self.number {
            Some(number) => format!("Decision #{number} · {}", self.title),
            None => format!("preference · {}", self.title),
        }
    }
}

/// One person's entries for work on one feature, as read once.
pub(crate) struct Given {
    rows: Vec<Row>,
    /// "Stream #N · name" of the feature the work is on.
    stream: Option<String>,
    /// The stream whose lists these are, where no card brought them.
    of: Option<String>,
    at: String,
}

/// One thing that is not as a session was told, in one line.
pub(crate) struct Difference {
    /// The entry it is about: two lists can hold the same one.
    pub id: Uuid,
    pub impact: f64,
    pub text: String,
}

/// `request` only ranks the long records that do not all fit.
pub(crate) async fn read(
    db: &mut PgConnection,
    person: &str,
    project: Uuid,
    feature: Option<Uuid>,
    request: &str,
) -> sqlx::Result<Given> {
    let (at, id, stream): (String, Option<Uuid>, Option<String>) = sqlx::query_as(
        "SELECT clock_timestamp()::text,s.id,'Stream #'||n.number||' · '||s.name
         FROM (SELECT 1) one LEFT JOIN features f ON f.id=$1 AND f.project_id=$2
         LEFT JOIN streams s ON s.id=f.stream_id LEFT JOIN stream_numbers n ON n.stream_id=s.id",
    )
    .bind(feature)
    .bind(project)
    .fetch_one(&mut *db)
    .await?;
    let rows = rows(db, person, project, id, feature, request, false).await?;
    Ok(Given {
        rows,
        stream,
        of: None,
        at,
    })
}

/// The lists of one stream alone, `named` "Stream #N": its decisions and
/// those related to it, by the same rule and in the same order.
pub(crate) async fn of_stream(
    db: &mut PgConnection,
    person: &str,
    project: Uuid,
    stream: Uuid,
    named: &str,
) -> sqlx::Result<Given> {
    let at = sqlx::query_scalar("SELECT clock_timestamp()::text")
        .fetch_one(&mut *db)
        .await?;
    let rows = rows(db, person, project, Some(stream), None, "", true).await?;
    Ok(Given {
        rows,
        stream: None,
        of: Some(named.to_owned()),
        at,
    })
}

/// Newest first by when the person said it: a line distilled today from an
/// old record is as old as the record. `alone`: the stream's lists only.
async fn rows(
    db: &mut PgConnection,
    person: &str,
    project: Uuid,
    stream: Option<Uuid>,
    feature: Option<Uuid>,
    request: &str,
    alone: bool,
) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(
        "SELECT e.id,CASE WHEN e.kind='decision' THEN held.list WHEN e.project_id IS NULL THEN 'global'
                ELSE 'preference' END AS list,e.mark,n.number,e.body,
            CASE WHEN e.line THEN e.body ELSE decision_title(e.body) END AS title,e.line,
            coalesce(e.impact,0.5)::float8 AS impact,
            (SELECT 'Feature #'||fn.number||' · '||m.title FROM features m
                JOIN feature_numbers fn ON fn.feature_id=m.id WHERE m.id=e.made_on) AS made_on,
            (SELECT 'Stream #'||sn.number||' · '||s.name FROM streams s
                JOIN stream_numbers sn ON sn.stream_id=s.id WHERE s.id=e.stream_id AND held.list='related') AS home,
            (SELECT max(coalesce(r.score,1))::float8 FROM decision_related r
                WHERE r.decision_id=e.id AND r.removed_by IS NULL AND held.list='related'
                  AND r.stream_id IN (SELECT split_from($5))) AS score,
            e.distilled_from,
            EXISTS(SELECT FROM feature_decisions l WHERE l.decision_id=e.id AND l.feature_id=$3) AS linked,
            ts_rank(to_tsvector('english',e.body),
                replace(plainto_tsquery('english',left($4,1000))::text,' & ',' | ')::tsquery) AS rank
         FROM entries_given($1,$2) e
         LEFT JOIN decisions_for($1,$2,$5) held ON held.id=e.id
         LEFT JOIN decision_numbers n ON n.decision_id=e.id
         WHERE CASE WHEN $6 THEN held.list IN ('stream','related')
            ELSE e.kind='preference' OR held.list IS NOT NULL END
         ORDER BY entry_said(e.id) DESC,e.id",
    )
    .bind(person)
    .bind(project)
    .bind(feature)
    .bind(request)
    .bind(stream)
    .bind(alone)
    .fetch_all(&mut *db)
    .await
}

impl Given {
    /// The stream's own decisions, newest first. Then the ten related ones
    /// with the highest score, the newest first among equals, and how many
    /// more there are.
    fn held(&self) -> (Vec<&Row>, Vec<&Row>, usize) {
        let own = self.rows.iter().filter(|r| r.list == "stream").collect();
        let mut related: Vec<&Row> = self.rows.iter().filter(|r| r.list == "related").collect();
        related.sort_by(|a, b| b.score.unwrap_or(1.0).total_cmp(&a.score.unwrap_or(1.0)));
        let more = related.len().saturating_sub(SHOWN);
        related.truncate(SHOWN);
        (own, related, more)
    }

    /// The same two lists in short lines, a long record by its title, and
    /// how many related ones there are in all.
    pub(crate) fn short(&self) -> (Vec<String>, Vec<String>, usize) {
        let (own, related, more) = self.held();
        let all = related.len() + more;
        let short = |rows: Vec<&Row>| rows.iter().map(|r| r.line(true)).collect();
        (short(own), short(related), all)
    }

    /// The stream's own decisions, or those of the whole project where these
    /// are the lists of no stream: each entry with its short line. One that
    /// is no long record is whole, also where its title is cut.
    pub(crate) fn own(&self) -> Vec<(Uuid, String)> {
        let list = if self.of.is_some() { "stream" } else { "project" };
        let own = self.rows.iter().filter(|r| r.list == list);
        own.map(|r| {
            let mut r = r.clone();
            if super::store::one_line(&r.body) {
                r.title = r.body.trim().to_owned();
            }
            (r.id, r.line(true))
        })
        .collect()
    }

    /// The three lists of decisions under `heading`, and the decisions in
    /// them. Empty when the person has none here.
    pub(crate) fn decisions(&self, heading: &str) -> (String, Vec<Uuid>) {
        let (own, related, more_related) = self.held();
        let lists = [
            (
                format!(
                    "Stream decisions, {}",
                    self.stream.as_deref().unwrap_or_default()
                ),
                own,
                0,
            ),
            ("Related decisions".to_owned(), related, more_related),
            (
                "Whole-project decisions".to_owned(),
                self.rows.iter().filter(|r| r.list == "project").collect(),
                0,
            ),
        ];
        // A line always fits: the one limit bounds its list. The records
        // written by hand or imported, of any length, share one allowance:
        // those on this feature's card first, then the stream's, then by
        // rank against the request.
        let mut long: Vec<&Row> = lists
            .iter()
            .flat_map(|(_, rows, _)| rows.iter().copied())
            .filter(|r| !r.line)
            .collect();
        long.sort_by(|a, b| {
            (b.linked, b.list == "stream")
                .cmp(&(a.linked, a.list == "stream"))
                .then(b.rank.total_cmp(&a.rank))
        });
        let mut remaining = LONG_BYTES;
        let mut left_out = HashSet::new();
        for row in long {
            if row.body.len() > remaining {
                left_out.insert(row.id);
            } else {
                remaining -= row.body.len();
            }
        }
        let mut text = String::new();
        let mut ids = Vec::new();
        for (name, rows, mut more) in lists {
            if rows.is_empty() {
                continue;
            }
            text += &format!("{name}:\n");
            for row in rows {
                if !left_out.contains(&row.id) {
                    text += &format!("- {}\n", row.shown());
                    if row.long() {
                        text += &format!("{}\n", row.body);
                    }
                } else if row.linked {
                    let number = row.number.unwrap_or_default();
                    text += &crate::planning::scope::pointer("decision", number, &row.title);
                } else {
                    more += 1;
                    continue;
                }
                ids.push(row.id);
            }
            if more > 0 {
                text += &format!("({more} more in this list: project_records, kind decision.)\n");
            }
        }
        if !text.is_empty() {
            text.insert_str(0, &format!("\n{heading}:\n"));
        }
        (text, ids)
    }

    /// The person's preferences: this project's, then the global ones.
    pub(crate) fn preferences(&self) -> String {
        let mut text = String::new();
        for (list, name) in [
            ("preference", "Project preferences"),
            ("global", "Global preferences"),
        ] {
            let mut rows = self.rows.iter().filter(|r| r.list == list).peekable();
            if rows.peek().is_some() {
                text += &format!("{name}:\n");
            }
            for row in rows {
                text += &format!("- {}\n", row.shown());
            }
        }
        if !text.is_empty() {
            text.insert_str(0, &format!("\n{PRIVATE}"));
        }
        text
    }

    /// What a session keeps of its lists: each entry with its list and its
    /// mark, and when they were read. Identifiers and codes only.
    pub(crate) fn part(&self) -> Value {
        let has: Map<String, Value> = self
            .rows
            .iter()
            .map(|r| (r.id.to_string(), json!(r.state())))
            .collect();
        json!({"at":self.at,"has":has})
    }

    /// What differs from `had`, the part a chat that keeps its session
    /// kept. `also`: the other parts of that session. An entry it was told
    /// in one of their lists is not new to it here.
    pub(crate) async fn changes(
        &self,
        db: &mut PgConnection,
        had: &Value,
        also: &[&Value],
        conversation: Uuid,
    ) -> sqlx::Result<Vec<Difference>> {
        let mut known: HashMap<Uuid, String> = held(had).collect();
        for (id, state) in also.iter().flat_map(|part| held(part)) {
            if self.rows.iter().any(|r| r.id == id) {
                known.entry(id).or_insert(state);
            }
        }
        let here: HashSet<Uuid> = self.rows.iter().map(|r| r.id).collect();
        // What this chat filed since then it has, as filed: only what was
        // done to it afterwards is a difference. The lists of one stream
        // never had what was filed elsewhere. What is taken back before they
        // showed it, the session's own lists tell.
        let mut filed: Vec<Uuid> = sqlx::query_scalar(
            "SELECT entry_id FROM entry_jobs
             WHERE conversation_id=$1 AND why='filed' AND queued_at>$2::timestamptz",
        )
        .bind(conversation)
        .bind(had["at"].as_str())
        .fetch_all(&mut *db)
        .await?;
        filed.retain(|id| self.of.is_none() || here.contains(id));
        // Placed elsewhere since, by the engine or the person, it is told
        // even where it still holds for this chat.
        let moved: HashSet<Uuid> = sqlx::query_scalar(
            "SELECT entry_id FROM entry_log WHERE entry_id=ANY($1) AND at>$2::timestamptz
             GROUP BY entry_id
             HAVING count(*) FILTER (WHERE event='moved')>0
                 OR count(*) FILTER (WHERE event='action' AND action IN ('widened','placed'))
                  > count(*) FILTER (WHERE event='undone' AND action IN ('widened','placed'))",
        )
        .bind(&filed)
        .bind(had["at"].as_str())
        .fetch_all(&mut *db)
        .await?
        .into_iter()
        .collect();
        for id in filed {
            let state = if moved.contains(&id) { MOVED } else { FILED };
            known.entry(id).or_insert_with(|| state.into());
        }
        let left: Vec<Uuid> = known
            .keys()
            .filter(|id| !here.contains(id))
            .copied()
            .collect();
        let gone: Vec<Gone> = sqlx::query_as(
            "SELECT e.id,e.current,e.retired_why,entry_now(e.id) AS now,n.number,
                CASE WHEN e.line THEN e.body ELSE decision_title(e.body) END AS title,
                coalesce(e.impact,0.5)::float8 AS impact,
                (SELECT 'Stream #'||sn.number||' · '||s.name FROM streams s
                    JOIN stream_numbers sn ON sn.stream_id=s.id WHERE s.id=e.stream_id) AS place
             FROM entries e LEFT JOIN decision_numbers n ON n.decision_id=e.id WHERE e.id=ANY($1)",
        )
        .bind(&left)
        .fetch_all(&mut *db)
        .await?;
        Ok(differences(&self.rows, &known, &gone, self.of.as_deref()))
    }
}

/// The entries a part holds, with their state.
fn held(part: &Value) -> impl Iterator<Item = (Uuid, String)> {
    (part["has"].as_object().into_iter().flatten())
        .filter_map(|(id, state)| Some((id.parse().ok()?, state.as_str()?.to_owned())))
}

/// One line for each difference. A long record that was distilled is none,
/// nor are its lines.
fn differences(
    rows: &[Row],
    known: &HashMap<Uuid, String>,
    gone: &[Gone],
    of: Option<&str>,
) -> Vec<Difference> {
    // The entries whose own line says what they stand in place of.
    let mut told: HashSet<Uuid> = HashSet::new();
    // What stands in place of entries this session has.
    let mut replaced: HashMap<Uuid, Vec<&Gone>> = HashMap::new();
    for old in gone.iter().filter(|g| g.now != g.id) {
        replaced.entry(old.now).or_default().push(old);
    }
    let mut lines = Vec::new();
    for row in rows {
        let had = known.get(&row.id).map(String::as_str);
        let text = match had {
            Some(had) if had == row.state() || (had == FILED && row.mark.is_none()) => continue,
            Some(had) if had.len() > 1 && row.mark.is_none() => {
                format!(
                    "Changed, {}: {} · it applies again",
                    row.place(of),
                    row.shown()
                )
            }
            Some(_) => format!("Changed, {}: {}", row.place(of), row.shown()),
            None if row.distilled_from.is_some_and(|d| known.contains_key(&d)) => continue,
            None => match replaced.get(&row.id) {
                Some(old) => {
                    told.insert(row.id);
                    let numbers: Vec<_> = old
                        .iter()
                        .filter_map(|g| Some(format!("Decision #{}", g.number?)))
                        .collect();
                    let old = if numbers.is_empty() {
                        "an earlier preference".to_owned()
                    } else {
                        numbers.join(" and ")
                    };
                    format!("In place of {old}, {}: {}", row.place(of), row.shown())
                }
                None => format!("New {}: {}", row.place(of), row.shown()),
            },
        };
        let long = match row.number.filter(|_| row.long()) {
            Some(number) => {
                format!(" · a long record: project_records, kind decision, number {number}")
            }
            None => String::new(),
        };
        lines.push(Difference {
            id: row.id,
            impact: row.impact,
            text: format!("{text}{long}"),
        });
    }
    for old in gone {
        if told.contains(&old.now) || old.retired_why.as_deref() == Some("distilled") {
            continue;
        }
        // What took its place can be an entry the session has already, as
        // told before or as filed by it: that entry gets no line, this does.
        let by = rows.iter().find(|r| r.id == old.now);
        let here = of.map_or("here".to_owned(), |stream| format!("for {stream}"));
        let text = match (by, &old.place, old.current) {
            (Some(by), ..) => {
                format!(
                    "No longer in force: {} · replaced by {}",
                    old.shown(),
                    by.shown()
                )
            }
            (None, Some(place), true) => {
                format!("No longer holds {here}: {} · now for {place}", old.shown())
            }
            (None, None, true) => format!("No longer holds {here}: {}", old.shown()),
            (None, _, false) => format!("No longer in force: {}", old.shown()),
        };
        lines.push(Difference {
            id: old.id,
            impact: old.impact,
            text,
        });
    }
    lines
}

/// The one note for a chat that keeps its session: all that differs from
/// what it was told, withdrawals first and then by impact. Nothing when
/// nothing does.
pub(crate) fn note(mut lines: Vec<Difference>) -> String {
    let mut told = HashSet::new();
    lines.retain(|line| told.insert(line.id));
    if lines.is_empty() {
        return String::new();
    }
    let withdrawn =
        |line: &Difference| line.text.starts_with("No longer ") || line.text.contains("Taken back in chat");
    lines.sort_by(|a, b| withdrawn(b).cmp(&withdrawn(a)).then(b.impact.total_cmp(&a.impact)));
    let mut note =
        String::from("What this chat was told changed. Only these differ; the rest stand.\n");
    for line in &lines {
        note += &format!("- {}\n", line.text);
    }
    note
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(list: &str, number: Option<i32>, title: &str) -> Row {
        Row {
            id: Uuid::new_v4(),
            list: list.into(),
            number,
            body: title.into(),
            title: title.into(),
            line: true,
            impact: 0.5,
            ..Default::default()
        }
    }

    fn differences(rows: &[Row], known: &HashMap<Uuid, String>, gone: &[Gone]) -> String {
        note(super::differences(rows, known, gone, None))
    }

    fn given(rows: Vec<Row>) -> Given {
        Given {
            rows,
            stream: Some("Stream #2 · Billing".into()),
            of: None,
            at: String::new(),
        }
    }

    fn known(given: &Given) -> HashMap<Uuid, String> {
        given.part()["has"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, state)| (id.parse().unwrap(), state.as_str().unwrap().to_owned()))
            .collect()
    }

    #[test]
    fn a_new_session_reads_its_lists_in_their_order_of_force() {
        let mut own = row("stream", Some(7), "Totals show two decimals");
        own.made_on = Some("Feature #3 · Invoices".into());
        let mut marked = row("stream", Some(6), "Merge when green");
        marked.mark = Some("one_case".into());
        let mut related = row("related", Some(5), "Export in UTC");
        related.home = Some("Stream #4 · Reports".into());
        // Its own stream is not where it came from in the stream's list.
        own.home = Some("Stream #2 · Billing".into());
        let mut record = row("project", Some(2), "Money");
        record.line = false;
        record.body = "Money\nStore cents.\nNever floats.".into();
        let mut later = row("preference", None, "Short replies");
        later.mark = Some("later".into());
        let all = given(vec![
            own,
            marked,
            related,
            row("project", Some(4), "Ship on Fridays"),
            record,
            later,
            row("global", None, "Plain words"),
        ]);
        let (decisions, ids) = all.decisions("Current project decisions");
        assert_eq!(
            decisions,
            "\nCurrent project decisions:\n\
             Stream decisions, Stream #2 · Billing:\n\
             - Decision #7 · Totals show two decimals · from Feature #3 · Invoices\n\
             - Decision #6 · Merge when green · One case: it changes nothing else\n\
             Related decisions:\n\
             - Decision #5 · Export in UTC · from Stream #4 · Reports\n\
             Whole-project decisions:\n\
             - Decision #4 · Ship on Fridays\n\
             - Decision #2 · Money\nMoney\nStore cents.\nNever floats.\n"
        );
        assert_eq!(ids.len(), 5);
        assert_eq!(
            all.preferences(),
            format!(
                "\n{PRIVATE}Project preferences:\n- Short replies · {}\nGlobal preferences:\n- Plain words\n",
                crate::jobs::LATER
            )
        );
        // No card, or a card without a stream: the whole project only.
        let (alone, _) = given(vec![row("project", Some(1), "One")]).decisions("Now");
        assert_eq!(
            alone,
            "\nNow:\nWhole-project decisions:\n- Decision #1 · One\n"
        );
        assert_eq!(given(Vec::new()).decisions("Now").0, "");
        assert_eq!(given(Vec::new()).preferences(), "");
    }

    #[test]
    fn related_shows_ten_by_score_and_long_records_share_one_allowance() {
        let mut rows: Vec<Row> = (1..=12)
            .map(|n| {
                let mut r = row("related", Some(n), &format!("Related {n}"));
                r.score = Some(f64::from(n) / 20.0);
                r
            })
            .collect();
        // One the person marked by hand has no score and ranks first.
        rows[0].score = None;
        for (n, bytes, rank, linked) in [
            (20, 7000, 0.1, false),
            (21, 7000, 0.9, false),
            (22, 9000, 0.0, true),
            (23, 9000, 0.0, true),
        ] {
            let mut r = row("project", Some(n), &format!("Record {n}"));
            r.line = false;
            r.body = "x".repeat(bytes);
            r.rank = rank;
            r.linked = linked;
            rows.push(r);
        }
        let (text, ids) = given(rows).decisions("Now");
        let related = text.split("Whole-project decisions:\n").next().unwrap();
        assert!(related.find("Decision #1 ·").unwrap() < related.find("Decision #12 ·").unwrap());
        assert!(
            related.contains("Decision #4 ·") && !related.contains("Decision #2 ·"),
            "{related}"
        );
        assert!(related.contains("(2 more in this list: project_records, kind decision.)"));
        // Those on the card first: one fits, the other is named. Of the
        // rest the better match fits and the last is counted.
        assert!(text.contains("- Decision #22 · Record 22\nxxx"));
        assert!(text.contains("Linked decision not shown here: #23 · Record 23."));
        assert!(text.contains("- Decision #21 · Record 21\nxxx") && !text.contains("Decision #20"));
        assert!(text.ends_with("(1 more in this list: project_records, kind decision.)\n"));
        assert_eq!(ids.len(), 13);
    }

    #[test]
    fn a_kept_session_is_told_only_what_differs() {
        let stays = row("stream", Some(1), "Prices in euros");
        let mut marked = row("stream", Some(2), "Merge when green");
        let mut moved = row("stream", Some(3), "Ship on Fridays");
        let mut lifted = row("preference", None, "Short replies");
        lifted.mark = Some("taken_back".into());
        let before = given(vec![
            stays.clone(),
            marked.clone(),
            moved.clone(),
            lifted.clone(),
        ]);
        let mut had = known(&before);
        assert_eq!(differences(&before.rows, &had, &[]), "");

        marked.mark = Some("one_case".into());
        moved.list = "project".into();
        lifted.mark = None;
        let mut combined = row("stream", Some(9), "Prices in euros with two decimals");
        combined.impact = 0.9;
        let mut related = row("related", Some(8), "Export in UTC");
        related.home = Some("Stream #4 · Reports".into());
        let mut filed = row("project", Some(10), "Said in this chat");
        let mut record = row("project", Some(11), "Money");
        record.line = false;
        record.body = "Money\nStore cents.".into();
        // Its record was among the lists: the lines are no difference.
        let old_record = Uuid::new_v4();
        let mut distilled = row("project", Some(12), "Store cents");
        distilled.distilled_from = Some(old_record);
        had.insert(old_record, "w".into());
        // This chat filed two: one stands as filed, one was read as put off.
        had.insert(filed.id, FILED.into());
        let mut put_off = row("project", Some(13), "Dark mode");
        put_off.mark = Some("later".into());
        had.insert(put_off.id, FILED.into());
        let was = |id, now, why: &str, number, title: &str| Gone {
            id,
            now,
            retired_why: Some(why.into()),
            number,
            title: title.into(),
            impact: 0.5,
            ..Default::default()
        };
        let extra = Uuid::new_v4();
        let retired = Uuid::new_v4();
        let elsewhere = Uuid::new_v4();
        let pref = Uuid::new_v4();
        for id in [extra, retired, elsewhere, pref] {
            had.insert(id, "s".into());
        }
        let gone = vec![
            was(
                stays.id,
                combined.id,
                "combined",
                Some(1),
                "Prices in euros",
            ),
            was(extra, combined.id, "combined", Some(5), "Two decimals"),
            was(old_record, old_record, "distilled", Some(4), "Money, long"),
            was(retired, retired, "retired", Some(6), "Old rule"),
            Gone {
                current: true,
                place: Some("Stream #4 · Reports".into()),
                ..was(elsewhere, elsewhere, "", Some(7), "Report colours")
            },
            was(pref, pref, "limit", None, "Use tables"),
        ];
        filed.mark = None;
        let rows = vec![
            combined, marked, moved, lifted, related, filed, record, distilled, put_off,
        ];
        let note = differences(&rows, &had, &gone);
        assert_eq!(
            note,
            format!(
                "What this chat was told changed. Only these differ; the rest stand.\n\
                 - No longer in force: Decision #6 · Old rule\n\
                 - No longer holds here: Decision #7 · Report colours · now for Stream #4 · Reports\n\
                 - No longer in force: preference · Use tables\n\
                 - In place of Decision #1 and Decision #5, stream decision: Decision #9 · Prices in euros with two decimals\n\
                 - Changed, stream decision: Decision #2 · Merge when green · One case: it changes nothing else\n\
                 - Changed, whole-project decision: Decision #3 · Ship on Fridays\n\
                 - Changed, project preference: Short replies · it applies again\n\
                 - New related decision: Decision #8 · Export in UTC · from Stream #4 · Reports\n\
                 - New whole-project decision: Decision #11 · Money · a long record: project_records, kind decision, number 11\n\
                 - Changed, whole-project decision: Decision #13 · Dark mode · {}\n",
                crate::jobs::LATER
            )
        );
        // Told once: the part it keeps afterwards holds no difference.
        let after = given(rows);
        assert_eq!(differences(&after.rows, &known(&after), &[]), "");
        // Replaced by an entry the session has already, as told before or as
        // filed by it: the dead one is named, the one in its place is not
        // told again.
        let sqlite = row("stream", Some(16), "Use SQLite");
        let postgres = Uuid::new_v4();
        let dead = [was(
            postgres,
            sqlite.id,
            "replaced",
            Some(15),
            "Use Postgres",
        )];
        for state in ["s", FILED] {
            let had = HashMap::from([(postgres, "s".to_owned()), (sqlite.id, state.to_owned())]);
            assert_eq!(
                differences(std::slice::from_ref(&sqlite), &had, &dead)
                    .lines()
                    .skip(1)
                    .collect::<Vec<_>>(),
                [
                    "- No longer in force: Decision #15 · Use Postgres · replaced by Decision #16 · Use SQLite"
                ]
            );
        }
        // A session without it is told of both in the one line.
        let had = HashMap::from([(postgres, "s".to_owned())]);
        assert_eq!(
            differences(std::slice::from_ref(&sqlite), &had, &dead)
                .lines()
                .skip(1)
                .collect::<Vec<_>>(),
            ["- In place of Decision #15, stream decision: Decision #16 · Use SQLite"]
        );
        // What this chat filed and the engine then widened is a difference.
        let widened = row("project", Some(14), "No tracking pixels");
        let had = HashMap::from([(widened.id, MOVED.to_owned())]);
        assert_eq!(
            differences(&[widened], &had, &[]).lines().nth(1),
            Some("- Changed, whole-project decision: Decision #14 · No tracking pixels")
        );
        // More than ten: all of them, with a low-impact withdrawal first.
        let many: Vec<Row> = (1..=13)
            .map(|n| {
                let mut r = row("stream", Some(n), &format!("Line {n}"));
                r.impact = f64::from(n) / 20.0;
                r
            })
            .collect();
        let retired = Gone {
            id: Uuid::new_v4(),
            number: Some(99),
            title: "Retired rule".into(),
            impact: 0.0,
            ..Default::default()
        };
        let note = differences(&many, &HashMap::new(), &[retired]);
        let listed: Vec<&str> = note.lines().skip(1).collect();
        assert_eq!(listed.len(), 14, "{note}");
        assert_eq!(listed[0], "- No longer in force: Decision #99 · Retired rule");
        assert_eq!(
            listed[1],
            "- New stream decision: Decision #13 · Line 13"
        );
        assert_eq!(listed[13], "- New stream decision: Decision #1 · Line 1");
        let mut taken_back = row("stream", Some(50), "Old habit");
        taken_back.mark = Some("taken_back".into());
        let had_taken = HashMap::from([(taken_back.id, "s".to_owned())]);
        let note = differences(&[many[0].clone(), taken_back], &had_taken, &[]);
        assert_eq!(
            note.lines().nth(1),
            Some("- Changed, stream decision: Decision #50 · Old habit · Taken back in chat: do not apply")
        );
    }

    #[test]
    fn a_part_holds_no_text() {
        let mut marked = row("related", Some(2), "Never store this text");
        marked.mark = Some("taken_back".into());
        let all = given(vec![row("global", None, "Nor this"), marked]);
        let part = all.part();
        let states: Vec<&str> = part["has"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(states.contains(&"g") && states.contains(&"rt") && states.len() == 2);
        assert!(!part.to_string().contains("text") && !part.to_string().contains("Nor"));
    }
}
