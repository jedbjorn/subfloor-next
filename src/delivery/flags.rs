//! The end of a sprint settles its flags. PLN is shown what its reviews
//! raised and what is open on the feature and in its stream, and marks
//! which are done or belong elsewhere. What it leaves out stays open. Written
//! with the conclusion, in one transaction, and shown on the turn.
use super::*;
use crate::vault::scrub;

/// Lines of the list. The rest are counted.
const LINES: i64 = 40;
/// The longest proof, in characters.
pub(super) const PROOF: usize = 2000;

const ASK: &str = r#"This is the one look at them before the work ends. A flag is a claim: check it in the delivered code. Close what is done with sc conclude flag 12 --closed "THE PROOF, FIT FOR THE WHOLE PROJECT TO READ" and move what belongs elsewhere with --feature 4 or --stream 2 instead. Leave out what is still real. If the stream is left with many, offer in summary to clear them in mini-sprints.
"#;

#[derive(Serialize, Deserialize)]
pub(crate) struct Settled {
    pub(crate) number: i32,
    pub(crate) closed: Option<String>,
    pub(crate) feature: Option<i32>,
    pub(crate) stream: Option<i32>,
}

/// The flags PLN looks at when this run concludes, with what to do about
/// them, and their numbers. Both are empty without flags.
pub(crate) async fn to_settle(app: &App, run: Uuid) -> Result<(String, Vec<i32>)> {
    let rows = sqlx::query_as::<_, (String, bool, i64, i32)>(
        "SELECT '- Flag #'||n.number||' · '||t.title||flag_marks(t)
                ||coalesce(' · Feature #'||fn.number||' · '||f.title,'')
                ||CASE WHEN d.raised THEN ' · from this review' ELSE '' END
                ||CASE WHEN s.stream_id IS NULL THEN ' · no stream' ELSE '' END
                ||coalesce(E'\n  '||nullif(left(regexp_replace(btrim(t.body),'\\s+',' ','g'),300),''),''),
            s.stream_id IS NULL,count(*) OVER(),n.number
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN flags t ON t.project_id=c.project_id AND NOT t.resolved
         JOIN flag_numbers n ON n.flag_id=t.id JOIN flag_streams s ON s.flag_id=t.id
         LEFT JOIN features f ON f.id=t.feature_id LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         CROSS JOIN LATERAL (SELECT EXISTS(SELECT FROM delivery_flags x WHERE x.flag_id=t.id
            AND (x.run_id=r.id OR x.run_id IN (SELECT unit_run FROM work_items WHERE run_id=r.id))) AS raised) d
         WHERE r.id=$1 AND (d.raised OR t.feature_id=r.feature_id
            OR s.stream_id=(SELECT stream_id FROM features WHERE id=r.feature_id))
         ORDER BY d.raised DESC,t.feature_id IS NOT DISTINCT FROM r.feature_id DESC,
            array_position(ARRAY['high','medium','low'],t.priority),n.number DESC LIMIT $2",
    )
    .bind(run)
    .bind(LINES)
    .fetch_all(&app.db)
    .await?;
    let Some(total) = rows.first().map(|r| r.2) else {
        return Ok((String::new(), Vec::new()));
    };
    let mut out = String::from("Open flags here:\n");
    let left = total - rows.len() as i64;
    let unfiled = rows.iter().any(|r| r.1);
    let numbers = rows.iter().map(|r| r.3).collect();
    for (line, ..) in rows {
        out += &format!("{line}\n");
    }
    if left > 0 {
        out += &format!("- and {left} more in this stream\n");
    }
    if unfiled {
        let streams = sqlx::query_scalar::<_, String>(
            "SELECT '#'||n.number||' · '||s.name FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN streams s ON s.project_id=c.project_id JOIN stream_numbers n ON n.stream_id=s.id
             WHERE r.id=$1 ORDER BY n.number",
        )
        .bind(run)
        .fetch_all(&app.db)
        .await?;
        if !streams.is_empty() {
            out += &format!(
                "Every flag needs a stream. Streams: {}\n",
                streams.join("; ")
            );
        }
    }
    Ok((out + ASK, numbers))
}

/// The flags DEV reported fixed in this work, closed with this proof.
pub(super) async fn fixed(app: &App, run: Uuid, proof: &str) -> Result<Vec<Settled>> {
    let numbers = sqlx::query_scalar::<_, i32>(
        "SELECT DISTINCT n.number FROM run_record_writes w
         JOIN flags t ON t.id=w.item_id AND t.reported='fixed' AND NOT t.resolved
         JOIN flag_numbers n ON n.flag_id=t.id
         WHERE (w.run_id=$1 OR w.run_id IN (SELECT id FROM runs WHERE parent_run=$1))
           AND w.kind='flag' AND w.action='reported' ORDER BY n.number",
    )
    .bind(run)
    .fetch_all(&app.db)
    .await?;
    let closed = numbers.into_iter().map(|number| Settled {
        number,
        closed: Some(proof.into()),
        feature: None,
        stream: None,
    });
    Ok(closed.collect())
}

/// Write what PLN settled. One that names a flag closed meanwhile changes
/// nothing and is returned: the rest still counts.
pub(crate) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    settled: &[Settled],
) -> Result<Vec<(String, String)>> {
    let mut left = Vec::new();
    if settled.is_empty() {
        return Ok(left);
    }
    let (project, _) = planner_records::scope(tx, run, "PLN").await?;
    let mut any = false;
    for item in settled {
        let proof = item.closed.as_deref().map(str::trim).unwrap_or_default();
        let (action, detail) = if proof.is_empty() {
            ("edited", String::from("moved"))
        } else {
            ("resolved", scrub::scrub(proof).into_owned())
        };
        let done = if action == "resolved" {
            sqlx::query_as::<_, (Uuid, String)>(
                "UPDATE flags t SET resolved=true,reported=NULL,revision=revision+1,updated_at=now(),
                    body=ltrim(rtrim(t.body)||E'\n\nResolved: '||$3,E'\n')
                 FROM flag_numbers n WHERE n.flag_id=t.id AND n.project_id=$1 AND n.number=$2 AND NOT t.resolved
                 RETURNING t.id,t.title",
            )
            .bind(project)
            .bind(item.number)
            .bind(&detail)
            .fetch_optional(&mut **tx)
            .await?
        } else {
            // On a feature it counts for that feature's stream. Moved to a
            // stream alone, it leaves its feature.
            sqlx::query_as(
                "WITH place AS (SELECT
                    (SELECT feature_id FROM feature_numbers WHERE project_id=$1 AND number=$3) AS feature_id,
                    (SELECT stream_id FROM stream_numbers WHERE project_id=$1 AND number=$4) AS stream_id)
                 UPDATE flags t SET revision=revision+1,updated_at=now(),feature_id=p.feature_id,
                    stream_id=coalesce(p.stream_id,t.stream_id)
                 FROM flag_numbers n,place p WHERE n.flag_id=t.id AND n.project_id=$1 AND n.number=$2 AND NOT t.resolved
                   AND (p.feature_id IS NOT NULL OR p.stream_id IS NOT NULL)
                 RETURNING t.id,t.title",
            )
            .bind(project)
            .bind(item.number)
            .bind(item.feature)
            .bind(item.stream)
            .fetch_optional(&mut **tx)
            .await?
        };
        let Some((id, title)) = done else {
            let why = "it or its new place was closed or removed meanwhile";
            left.push((format!("Flag #{}", item.number), why.into()));
            continue;
        };
        any = true;
        let detail: String = detail.chars().take(200).collect();
        sqlx::query(
            "INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,number,title,detail)
             VALUES($1,$2,'PLN','flag',$3,$4,$5,$6,$7)",
        )
        .bind(run)
        .bind(project)
        .bind(id)
        .bind(action)
        .bind(item.number)
        .bind(title)
        .bind(detail)
        .execute(&mut **tx)
        .await?;
    }
    if any {
        planner_records::changed(tx, project).await?;
    }
    Ok(left)
}
