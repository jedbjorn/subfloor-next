//! The context of a stream in short lines: this person's decisions in force
//! there, its features and its open flags. `project_records` gives it with
//! kind `context`, once per thread and stream: the row in `stream_contexts`
//! is the count, so it holds however often and by whomever it is asked.
//!
//! One function (`load`) reads it: for the call, for the start of a chat's
//! next session, which has lost the tool's answer, and for what changed since.
//! A chat that goes on hears that in the one note of `decisions::given`.
use super::{Grant, MAX_TEXT, UNAVAILABLE, number};
use crate::{
    decisions::given::{self, Difference, Given},
    vault::scrub,
};
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

/// Shipped features and open flags written out.
const SHIPPED: usize = 10;
const FLAGS: usize = 20;
/// Characters of a feature's summary and of a stream's purpose.
const LINE: usize = 160;
/// Bytes of one packet. What scrubbing may add still fits in one answer.
const ROOM: usize = MAX_TEXT - 1024;

pub(super) const NO_CARD: &str =
    "This chat has no card in a stream. Name a stream: kind context with its number.";

/// Whose context it is.
pub(crate) struct Reader<'a> {
    pub chat: Uuid,
    pub person: &'a str,
    pub project: Uuid,
    /// The card the session started with. Its start holds the decisions of
    /// that card's stream.
    pub card: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct Feature {
    id: Uuid,
    number: i32,
    title: String,
    status: String,
    summary: String,
    /// This chat changed it last, so it knows.
    own: bool,
}

impl Feature {
    fn name(&self) -> String {
        format!(
            "Feature #{} · {} · {}",
            self.number, self.title, self.status
        )
    }

    fn line(&self) -> String {
        match sentence(&self.summary) {
            summary if summary.is_empty() => self.name(),
            summary => format!("{} · {summary}", self.name()),
        }
    }

    /// Its state and its name, as a session's part keeps them. No text.
    fn state(&self) -> String {
        format!(
            "{} {}",
            self.status,
            &crate::resume::mark(&[&self.title])[..8]
        )
    }
}

#[derive(sqlx::FromRow)]
struct Flag {
    id: Uuid,
    line: String,
    own: bool,
}

/// One stream as this person's agents read it now.
struct Context {
    number: i32,
    name: String,
    purpose: String,
    day: String,
    /// None: the session has them from its start.
    decisions: Option<Given>,
    /// How many decisions of teammates are in force here.
    teammates: i64,
    features: Vec<Feature>,
    flags: Vec<Flag>,
}

/// Each item this chat was the last to change.
macro_rules! own {
    () => {
        "WITH own AS (SELECT w.item_id,max(w.created_at) AS at FROM runs r JOIN run_record_writes w ON w.run_id=r.id
            WHERE r.conversation_id=$3 GROUP BY w.item_id) "
    };
}

/// None: this project has no such stream.
async fn load(
    db: &mut PgConnection,
    who: &Reader<'_>,
    stream: Uuid,
) -> sqlx::Result<Option<Context>> {
    type Row = (i32, String, String, String, bool, i64);
    let Some((number, name, purpose, day, started, teammates)) = sqlx::query_as::<_, Row>(
        "SELECT n.number,s.name,s.purpose,to_char(now() AT TIME ZONE 'UTC','FMDD FMMonth YYYY'),
            EXISTS(SELECT FROM features f WHERE f.id=$3 AND f.project_id=$1 AND f.stream_id=s.id),
            (SELECT count(*) FROM decisions d WHERE d.project_id=$1 AND d.stream_id=s.id AND d.status='active'
                AND coalesce(d.accepted_by,d.author)<>$4
                AND entry_read_by($4,coalesce(d.accepted_by,d.author),'decision',d.project_id))
         FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.project_id=$1 AND s.id=$2",
    )
    .bind(who.project)
    .bind(stream)
    .bind(who.card)
    .bind(who.person)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(None);
    };
    let decisions = if started {
        None
    } else {
        let named = format!("Stream #{number}");
        Some(given::of_stream(&mut *db, who.person, who.project, stream, &named).await?)
    };
    let features = sqlx::query_as(concat!(
        own!(),
        "SELECT f.id,n.number,f.title,f.status,left(f.summary,1000) AS summary,
            coalesce(own.at>=f.updated_at,false) AS own
         FROM features f JOIN feature_numbers n ON n.feature_id=f.id LEFT JOIN own ON own.item_id=f.id
         WHERE f.project_id=$1 AND f.stream_id=$2 ORDER BY f.updated_at DESC,n.number"
    ))
    .bind(who.project)
    .bind(stream)
    .bind(who.chat)
    .fetch_all(&mut *db)
    .await?;
    let flags = sqlx::query_as(concat!(
        own!(),
        "SELECT t.id,'Flag #'||n.number||' · '||t.title||flag_marks(t)||coalesce(' · Feature #'||fn.number,'') AS line,
            coalesce(own.at>=t.updated_at,false) AS own
         FROM flags t JOIN flag_streams l ON l.flag_id=t.id JOIN flag_numbers n ON n.flag_id=t.id
         LEFT JOIN feature_numbers fn ON fn.feature_id=t.feature_id LEFT JOIN own ON own.item_id=t.id
         WHERE t.project_id=$1 AND l.stream_id=$2 AND NOT t.resolved
         ORDER BY array_position(ARRAY['high','medium','low'],t.priority),n.number DESC"
    ))
    .bind(who.project)
    .bind(stream)
    .bind(who.chat)
    .fetch_all(&mut *db)
    .await?;
    Ok(Some(Context {
        number,
        name,
        purpose,
        day,
        decisions,
        teammates,
        features,
        flags,
    }))
}

impl Context {
    /// The packet. Every list says how many there are. Should it all not fit
    /// in one answer, lines go from the end of the least telling list first.
    fn packet(&self) -> String {
        let of = |status: fn(&str) -> bool| {
            let found = self.features.iter().filter(move |f| status(&f.status));
            found.map(Feature::line).collect::<Vec<_>>()
        };
        let mut open = of(|s| !matches!(s, "shipped" | "retired"));
        let mut shipped = of(|s| s == "shipped");
        let mut flags: Vec<String> = self.flags.iter().map(|f| f.line.clone()).collect();
        let (mut own, mut related, all_related) =
            (self.decisions.as_ref()).map_or_else(Default::default, Given::short);
        let all = (own.len(), open.len(), shipped.len(), flags.len());
        let retired = self.features.len() - all.1 - all.2;
        shipped.truncate(SHIPPED);
        flags.truncate(FLAGS);

        let mut head = format!("Stream #{} · {}", self.number, self.name);
        let purpose = short(&self.purpose);
        if !purpose.is_empty() {
            head += &format!(": {purpose}");
        }
        head += &format!(
            "\nRead {}. This chat has it now. Changes come as a note; read one item with its kind and number.\n",
            self.day
        );
        let mut size = head.len() + 1024;
        for line in [&own, &related, &open, &shipped, &flags]
            .into_iter()
            .flatten()
        {
            size += line.len() + 3;
        }
        for list in [&mut shipped, &mut related, &mut flags, &mut open, &mut own] {
            while size > ROOM
                && let Some(line) = list.pop()
            {
                size -= line.len() + 3;
            }
        }
        let count = |shown: usize, all: usize| match shown == all {
            true => all.to_string(),
            false => format!("{shown} of {all}"),
        };
        let mut out = head;
        let mut list = |heading: String, lines: &[String]| {
            out += &format!("\n{heading}{}\n", if lines.is_empty() { "." } else { ":" });
            for line in lines {
                out += &format!("- {line}\n");
            }
        };
        if self.decisions.is_none() {
            list(
                "This session has this stream's decisions from its start".into(),
                &[],
            );
        } else {
            list(
                format!("Stream decisions (yours, {})", count(own.len(), all.0)),
                &own,
            );
            if all_related > 0 {
                list(
                    format!("Related decisions ({})", count(related.len(), all_related)),
                    &related,
                );
            }
            if self.teammates > 0 {
                let plural = if self.teammates == 1 { "" } else { "s" };
                list(
                    format!(
                        "Teammates: {} decision{plural} in this stream. Read them with kind stream, number {}",
                        self.teammates, self.number
                    ),
                    &[],
                );
            }
        }
        let mut counts = format!(
            "{} open, {} shipped",
            count(open.len(), all.1),
            count(shipped.len(), all.2)
        );
        if retired > 0 {
            counts += &format!(", {retired} retired");
        }
        open.append(&mut shipped);
        list(format!("Features ({counts})"), &open);
        list(
            format!("Open flags ({})", count(flags.len(), all.3)),
            &flags,
        );
        out
    }

    /// What the session keeps of it. Identifiers and codes only.
    fn part(&self) -> Value {
        let mut part = self
            .decisions
            .as_ref()
            .map_or_else(|| json!({}), Given::part);
        let features: Map<String, Value> = (self.features.iter())
            .map(|f| (f.id.to_string(), json!(f.state())))
            .collect();
        part["features"] = json!(features);
        part["flags"] = json!(self.flags.iter().map(|f| f.id).collect::<Vec<_>>());
        part
    }

    /// One line for each difference from `had`. `also`: the part with the
    /// lists of the session's start.
    async fn changes(
        &self,
        db: &mut PgConnection,
        who: &Reader<'_>,
        had: &Value,
        also: &Value,
    ) -> sqlx::Result<Vec<Difference>> {
        let mut lines = match &self.decisions {
            Some(now) => now.changes(&mut *db, had, &[also], who.chat).await?,
            None => Vec::new(),
        };
        let mut line = |id, text| {
            lines.push(Difference {
                id,
                impact: 0.5,
                text,
            })
        };
        let stream = format!("Stream #{}", self.number);
        for f in &self.features {
            match had["features"][f.id.to_string()].as_str() {
                _ if f.own => {}
                Some(state) if state == f.state() => {}
                Some(_) => line(f.id, format!("Changed, {stream} feature: {}", f.name())),
                None => line(f.id, format!("New {stream} feature: {}", f.line())),
            }
        }
        let open: Vec<Uuid> = serde_json::from_value(had["flags"].clone()).unwrap_or_default();
        for f in self
            .flags
            .iter()
            .filter(|f| !f.own && !open.contains(&f.id))
        {
            line(f.id, format!("New {stream} flag: {}", f.line));
        }
        let mut left: Vec<Uuid> = (had["features"].as_object().into_iter().flatten())
            .filter_map(|(id, _)| id.parse().ok())
            .filter(|id| self.features.iter().all(|f| f.id != *id))
            .collect();
        left.extend(
            open.iter()
                .filter(|id| self.flags.iter().all(|f| f.id != **id)),
        );
        if !left.is_empty() {
            let gone: Vec<(Uuid, String)> = sqlx::query_as(concat!(
                own!(),
                "SELECT id,line FROM (
                    SELECT f.id,'No longer in '||$4||': Feature #'||n.number||' · '||f.title
                        ||coalesce(' · now in Stream #'||sn.number,'') AS line,f.updated_at
                    FROM features f JOIN feature_numbers n ON n.feature_id=f.id
                    LEFT JOIN stream_numbers sn ON sn.stream_id=f.stream_id WHERE f.project_id=$1 AND f.id=ANY($2)
                    UNION ALL
                    SELECT t.id,CASE WHEN t.resolved THEN 'Closed' ELSE 'No longer in '||$4 END||': Flag #'||n.number||' · '||t.title,
                        t.updated_at
                    FROM flags t JOIN flag_numbers n ON n.flag_id=t.id WHERE t.project_id=$1 AND t.id=ANY($2)
                 ) gone LEFT JOIN own ON own.item_id=id WHERE (own.at>=updated_at) IS NOT TRUE ORDER BY line"
            ))
            .bind(who.project)
            .bind(&left)
            .bind(who.chat)
            .bind(&stream)
            .fetch_all(&mut *db)
            .await?;
            for (id, text) in gone {
                line(id, text);
            }
        }
        Ok(lines)
    }
}

/// On one line, cut at [`LINE`] characters.
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LINE) {
        None => line,
        Some(_) => {
            let kept: String = line.chars().take(LINE - 1).collect();
            format!("{}…", kept.trim_end())
        }
    }
}

/// The first sentence of a text.
fn sentence(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = [". ", "! ", "? "]
        .iter()
        .filter_map(|stop| line.find(stop))
        .min();
    short(end.map_or(&line, |at| &line[..=at]))
}

// ---------- The call ----------

/// The thread a turn reads for.
struct Thread {
    id: Uuid,
    chat: Uuid,
    /// The turn or the step.
    run: Uuid,
    /// A DEV unit in a new session, which began with the chat's own start.
    from_chat: bool,
}

/// A turn of the chat and the DEV step that goes on in its session read for
/// the chat. Any other step reads for the step its session began in, so a
/// repair that goes on in DEV's session is the same thread.
async fn thread(db: &mut PgConnection, g: &Grant) -> sqlx::Result<Thread> {
    let (chat, run, id, from_chat) = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>, bool)>(
        "SELECT r.conversation_id,coalesce(s.id,r.id),
            CASE WHEN first.step='develop' OR (s.id IS NULL AND NOT $3)
                OR ($2 IS NOT NULL AND EXISTS(SELECT FROM runs c WHERE c.conversation_id=r.conversation_id AND c.id<>r.id
                    AND $2 IN (c.session_id,c.live_session))) THEN r.conversation_id ELSE first.id END,
            coalesce(first.step='unit' AND w.kind IS DISTINCT FROM 'report',false)
         FROM runs r LEFT JOIN runs s ON s.parent_run=r.id AND s.status='running' AND NOT $3
         LEFT JOIN LATERAL (SELECT f.id,f.step,f.item_id FROM runs f
             WHERE f.parent_run=r.id AND NOT $3 AND (f.id=s.id OR f.session_id=$2)
             ORDER BY f.created_at,f.id LIMIT 1) first ON true
         LEFT JOIN work_items w ON w.id=first.item_id WHERE r.id=$1",
    )
    .bind(g.run)
    .bind(g.session)
    .bind(g.alone)
    .fetch_one(db)
    .await?;
    Ok(Thread {
        id: id.unwrap_or(g.launch),
        chat,
        run,
        from_chat,
    })
}

/// Kind `context`: the packet the first time, and one sentence after that.
pub(super) async fn run(g: &Grant, args: &Value) -> Result<String, String> {
    let asked = number(args.get("number"))?;
    super::read::member(g).await?;
    match read(g, asked).await {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(match asked {
            Some(n) => format!("No stream numbered {n} in this project."),
            None => NO_CARD.to_owned(),
        }),
        Err(e) => {
            eprintln!("Stream context lookup failed: {e}");
            Err(UNAVAILABLE.to_owned())
        }
    }
}

async fn read(g: &Grant, asked: Option<i32>) -> sqlx::Result<Option<String>> {
    let mut db = g.app.db.acquire().await?;
    let mut tx = db.begin().await?;
    let stream = sqlx::query_scalar::<_, Uuid>(
        "SELECT s.id FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.project_id=$1
         AND CASE WHEN $2::int IS NULL THEN s.id=(SELECT stream_id FROM features WHERE id=$3 AND project_id=$1)
             ELSE n.number=$2 END",
    )
    .bind(g.project)
    .bind(asked)
    .bind(g.feature)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(stream) = stream else {
        return Ok(None);
    };
    let thread = thread(&mut tx, g).await?;
    // Of two at once the second waits here for the first, and then has none.
    // A step that starts over in a new session lost what it had read.
    let first = sqlx::query(
        "INSERT INTO stream_contexts AS had(thread,stream_id,conversation_id,run_id,launch,part)
         SELECT $1,$2,$3,$4,$5,'{}' WHERE NOT ($6 AND EXISTS(SELECT FROM stream_contexts WHERE thread=$3 AND stream_id=$2))
         ON CONFLICT (thread,stream_id) DO UPDATE SET run_id=EXCLUDED.run_id,launch=EXCLUDED.launch,read_at=now()
            WHERE $7 AND had.thread<>had.conversation_id AND had.launch<>EXCLUDED.launch",
    )
    .bind(thread.id)
    .bind(stream)
    .bind(thread.chat)
    .bind(thread.run)
    .bind(g.launch)
    .bind(thread.from_chat)
    .bind(g.session.is_none())
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !first {
        let (number, day): (i32, String) = sqlx::query_as(
            "SELECT n.number,to_char(max(h.read_at) AT TIME ZONE 'UTC','FMDD FMMonth YYYY')
             FROM stream_contexts h JOIN stream_numbers n ON n.stream_id=h.stream_id
             WHERE h.stream_id=$1 AND (h.thread=$2 OR ($4 AND h.thread=$3)) GROUP BY n.number",
        )
        .bind(stream)
        .bind(thread.id)
        .bind(thread.chat)
        .bind(thread.from_chat)
        .fetch_one(&mut *tx)
        .await?;
        return Ok(Some(format!(
            "This chat already has the context of Stream #{number}, read on {day}. Changes come as a note. Read one item with its kind and number."
        )));
    }
    let who = Reader {
        chat: thread.chat,
        person: &g.login,
        project: g.project,
        // A subagent starts without the lists.
        card: g.feature.filter(|_| !g.alone),
    };
    let Some(context) = load(&mut tx, &who, stream).await? else {
        return Ok(None);
    };
    sqlx::query("UPDATE stream_contexts SET part=$3 WHERE thread=$1 AND stream_id=$2")
        .bind(thread.id)
        .bind(stream)
        .bind(context.part())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(format!("{}{}", super::read::HEAD, context.packet())))
}

// ---------- The chat's sessions ----------

/// The streams this chat has read, each with the part its session has: as
/// last told, or as the tool gave it since the session's last message.
pub(crate) async fn held(
    db: &mut PgConnection,
    chat: Uuid,
    parts: &Value,
) -> sqlx::Result<Vec<(Uuid, Value)>> {
    let mut read: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT h.stream_id,h.part FROM stream_contexts h JOIN stream_numbers n ON n.stream_id=h.stream_id
         WHERE h.thread=$1 ORDER BY n.number",
    )
    .bind(chat)
    .fetch_all(db)
    .await?;
    for (stream, part) in &mut read {
        let told = &parts["streams"][stream.to_string()];
        if !told.is_null() {
            *part = told.clone();
        }
    }
    Ok(read)
}

/// The packets a new session starts with, as they are now, and their parts
/// in `parts`.
pub(crate) async fn packets(
    db: &mut PgConnection,
    who: &Reader<'_>,
    held: &[(Uuid, Value)],
    parts: &mut Value,
) -> sqlx::Result<String> {
    let mut text = String::new();
    for (stream, _) in held {
        if let Some(context) = load(&mut *db, who, *stream).await? {
            text += &format!(
                "\nContext of a stream, which this chat asked for. {}",
                super::read::HEAD
            );
            text += &context.packet();
            parts["streams"][stream.to_string()] = context.part();
        }
    }
    Ok(scrub::scrub_owned(text))
}

/// What is not as the session has it, for the note at the end of its next
/// message, and the new parts in `parts`. `start`: the part with the lists
/// the session started with.
pub(crate) async fn changes(
    db: &mut PgConnection,
    who: &Reader<'_>,
    held: &[(Uuid, Value)],
    start: &Value,
    parts: &mut Value,
) -> sqlx::Result<Vec<Difference>> {
    let mut lines = Vec::new();
    for (stream, had) in held {
        if let Some(context) = load(&mut *db, who, *stream).await? {
            lines.extend(context.changes(&mut *db, who, had, start).await?);
            parts["streams"][stream.to_string()] = context.part();
        }
    }
    for line in &mut lines {
        line.text = scrub::scrub_owned(std::mem::take(&mut line.text));
    }
    Ok(lines)
}
