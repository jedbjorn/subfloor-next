//! Questions an agent asks the person: `sf_question`, the same for every
//! role and harness. Each harness's own question tool is off in every turn.
//!
//! Asking returns at once, so no agent waits blocked. A question belongs to
//! the person's work in the project, not to the turn or the chat that asked:
//! it stays open until the person answers it, hands it back or puts it off,
//! or the role that asked withdraws it. What comes back is saved first and
//! then brought to an agent (`answers`).
//!
//! Scope is the run's owner, project and role, checked on every call. The
//! host words the notes an agent gets; an answer grants no permission.
//! Commands that wait for Allow or Deny are not questions (`held`).
mod answers;
mod person;
pub(crate) use answers::{after_step, brings, live, read, reviewed, wake};
pub(crate) use person::pass_on;
pub use person::routes;

use crate::{
    App,
    changes::What,
    held::safe,
    research::tool::{Pending, Reply},
    runner::Job,
    vault::{
        detect::{At, Direction, Scope, seen},
        scrub::scrub_owned,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

pub(crate) const TOOL: &str = "sf_question";
/// Five pages of ten: what one chat can have open.
const MOST: i64 = 50;
/// How many open questions a turn is reminded of by name.
const SHOWN: usize = 20;

/// How long an editing step of reviewed work holds for the answer to what it
/// asked. Each question has its own. Nothing else holds for one.
const HOLD: Duration = Duration::from_secs(1200);

/// When to ask, for every turn that can. It is guidance: the agent judges, and
/// no code decides, counts or limits. The skill `sf-question` has examples.
macro_rules! rule {
    () => {
        "Ask the person when both hold. One: the choice changes what the finished thing does in a way they would notice, moderately or a lot. Two: the request, the spec and the decisions leave it open, or contradict each other. Look first, in this order: the decisions in force for this feature, then those of other features in the project's records. What one of them settles is not a question. Whether to extend an existing service or UI part or to add a new one is a question too when you are still unsure after that, also in the middle of the work. Three things are settled with the person before they are built, unless a decision or the spec settles them: who approves what, who can see or change whose data, and the database schema (a new table, a key or relation, a changed meaning; not a plain column). Decide everything else yourself and list it. One question for one choice, with two to four choices that really differ and the one you recommend. Say in the question what you go on with until they answer. A fair number of questions is fine; a question nobody had to ask is not."
    };
}

pub(crate) const GUIDANCE: &str = concat!(
    rule!(),
    " Ask with sf_question: it returns at once and the answer reaches you later as a message. Do what does not depend on it, or end your turn; never wait for it, and never leave a question only in your reply. Never ask for a password, key or other credential.\n"
);
/// Reviewed work: a step that plans or reviews does not wait at all.
pub(crate) const STEP: &str = concat!(
    rule!(),
    " Ask with sf_question. Do not wait for the answer: go on with the choice you recommend and say so.\n"
);
/// Beside a unit that builds, whose turn has the rule already.
pub(crate) const UNIT: &str =
    "Ask with sf_question when a choice passes both tests, and do the rest meanwhile.";

/// What an answer does to work that went on. Only the agent that asked reads
/// it, where the answer is brought to it (`answers`, `steering`) and in the
/// skill. The saved answer is without it: REV and PLN read that as a requirement.
pub(crate) const LATE: &str = "An answer never interrupts a step. Finish what you are doing. If the answer differs from what you built, change that part afterwards as a small repair. If the work is already verified or delivered, say what the answer would change and offer it as a follow-up. Never throw away or restart work for an answer.";

/// Whose questions a turn asks, and as which role.
#[derive(Clone)]
pub(crate) struct Grant {
    app: App,
    login: String,
    /// None for server DevOps.
    project: Option<Uuid>,
    conversation: Uuid,
    run: Uuid,
    role: String,
    /// An editing step of reviewed work: the host waits for its answers when
    /// it ends (`answers::after_step`).
    waits: Arc<AtomicBool>,
}

impl Grant {
    pub(crate) fn new(
        app: &App,
        login: &str,
        project: Option<Uuid>,
        conversation: Uuid,
        run: Uuid,
        role: &str,
    ) -> Self {
        Self {
            app: app.clone(),
            login: login.to_owned(),
            project,
            conversation,
            run,
            role: role.to_owned(),
            waits: Arc::default(),
        }
    }

    pub(crate) fn waits(&self, on: bool) {
        self.waits.store(on, Ordering::Relaxed);
    }
}

/// Every lead turn that carries a grant. A bare snapshot has no tools.
pub(crate) fn offered(job: &Job) -> Option<&Grant> {
    job.questions.as_ref().filter(|_| {
        matches!(
            job.kind.as_str(),
            "ask" | "build" | "sprint" | "review" | "ops"
        )
    })
}

pub(crate) const DESCRIPTION: &str = "Ask the person one or more questions beside the chat. Returns at once; answers come later as a message. Give each question 2 to 4 real choices, mark the one you recommend, and write it so it makes sense by itself weeks later. The person can choose, write a comment, hand it back to you or put it off. Call it without arguments to list what is open. Withdraw or replace a question that no longer fits.";

pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{
        "questions":{"type":"array","maxItems":MOST,"items":{"type":"object","properties":{
            "topic":{"type":"string","description":"One to three words, such as Database."},
            "question":{"type":"string","description":"The whole question with the context it needs."},
            "options":{"type":"array","minItems":2,"maxItems":4,"items":{"type":"object","properties":{
                "label":{"type":"string"},
                "description":{"type":"string","description":"What it means or costs, in one sentence."},
                "recommended":{"type":"boolean"}
            },"required":["label"],"additionalProperties":false}},
            "replaces":{"type":"string","description":"An open question this one takes the place of, such as Q57."}
        },"required":["question","options"],"additionalProperties":false}},
        "withdraw":{"type":"array","items":{"type":"object","properties":{
            "id":{"type":"string","description":"Such as Q57."},
            "reason":{"type":"string","description":"Why it no longer needs an answer, in one sentence."}
        },"required":["id","reason"],"additionalProperties":false}}
    },"additionalProperties":false})
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct New {
    #[serde(default)]
    topic: String,
    question: String,
    #[serde(default)]
    options: Vec<Choice>,
    #[serde(default)]
    replaces: Option<Value>,
    /// Something secret in it was masked.
    #[serde(skip)]
    secret: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdraw {
    id: Value,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Args {
    questions: Vec<New>,
    withdraw: Vec<Withdraw>,
}

/// One line: a question reads the same in a panel, a list and a flag.
fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn clip(text: &str, most: usize) -> String {
    if text.len() <= most {
        text.to_owned()
    } else {
        format!("{}…", &text[..text.floor_char_boundary(most - 3)])
    }
}

/// "Q57", "57" or 57.
fn number(id: &Value) -> Option<i64> {
    id.as_i64().or_else(|| {
        let text = id.as_str()?.trim();
        text.trim_start_matches(['Q', 'q', '#']).parse().ok()
    })
}

impl New {
    /// Clean text with nothing secret in it, or what to change.
    fn check(mut self) -> Result<Self, String> {
        let mut secret = false;
        let mut clean = |text: &str| {
            let text = line(text);
            seen(At::new("question", Direction::Model), &text);
            let (text, masked) = crate::receipt::masked(text);
            secret |= masked;
            text
        };
        self.topic = clean(&self.topic);
        crate::receipt::fits(&self.topic, 60, "the topic")?;
        self.question = clean(&self.question);
        let named = clip(&self.question, 60);
        if self.question.is_empty() {
            return Err("Write the question.".into());
        }
        if !(2..=4).contains(&self.options.len()) {
            return Err(format!("Give “{named}” 2 to 4 choices."));
        }
        let mut labels = HashSet::new();
        for option in &mut self.options {
            option.label = clean(&option.label);
            option.description = clean(&option.description);
            if option.label.is_empty() || !labels.insert(option.label.to_lowercase()) {
                return Err(format!("Give each choice of “{named}” its own label."));
            }
        }
        if self.options.iter().filter(|o| o.recommended).count() > 1 {
            return Err(format!("Recommend one choice of “{named}”."));
        }
        let fits = safe(&self.question, 2048)
            && safe(&self.topic, 64)
            && self
                .options
                .iter()
                .all(|o| safe(&o.label, 256) && safe(&o.description, 1024));
        if !fits {
            return Err(
                "Shorten the question and its choices, and leave out anything that looks like a key or password. Write a made-up one as examplepassword1."
                    .into(),
            );
        }
        self.secret = secret;
        Ok(self)
    }
}

const UNAVAILABLE: &str = "Questions are unavailable now. Say what you need in your reply.";
const ENDED: &str = "This turn has ended or access was removed. Nothing was asked.";

fn broken(e: impl std::fmt::Display) -> String {
    eprintln!("Could not save a question: {e}");
    UNAVAILABLE.into()
}

/// One call of the tool or of `sc question` in the sandbox.
pub(crate) async fn run(g: &Grant, args: Value) -> Result<String, String> {
    let args: Args = if args.is_null() {
        Args::default()
    } else {
        serde_json::from_value(args).map_err(|e| {
            format!(
                "{}. Check the arguments of {TOOL}.",
                clip(&e.to_string(), 200)
            )
        })?
    };
    if args.questions.is_empty() && args.withdraw.is_empty() {
        let list = open(g, usize::MAX).await.map_err(broken)?;
        return Ok(if list.is_empty() {
            "Nothing is open with the person.".into()
        } else {
            list
        });
    }
    let mut asked = Vec::new();
    for new in args.questions {
        asked.push(new.check()?);
    }
    let mut tx = g.app.db.begin().await.map_err(broken)?;
    // The chat's row keeps places apart when two calls ask at once. The run
    // comes first, as in the receipt of a helper asked in the same reply.
    let turn = sqlx::query_as::<_, (Option<Uuid>, bool)>(
        "SELECT r.feature_id,r.delivery IS NOT NULL
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.id=$2 AND c.owner_login=$3 AND r.status='running' AND NOT r.cancel_requested
           AND (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS'))
           AND (c.role<>'OPS' OR c.project_id IS NULL OR m.role='admin')
         FOR KEY SHARE OF r FOR UPDATE OF c",
    )
    .bind(g.run)
    .bind(g.conversation)
    .bind(&g.login)
    .fetch_optional(&mut *tx)
    .await
    .map_err(broken)?;
    let Some((feature, reviewed)) = turn else {
        return Err(ENDED.into());
    };
    let mut done = Vec::new();
    let mut secret = asked.iter().any(|q| q.secret);
    for w in args.withdraw {
        let n = number(&w.id).ok_or("Name an open question, such as Q57.")?;
        let (reason, masked) = crate::receipt::masked(line(&w.reason));
        crate::receipt::fits(&reason, 400, "the reason")?;
        secret |= masked;
        let gone = sqlx::query(
            "UPDATE questions SET status='withdrawn',reason=$5,closed_at=clock_timestamp(),changed_at=clock_timestamp()
             WHERE number=$1 AND owner_login=$2 AND project_id IS NOT DISTINCT FROM $3 AND role=$4 AND status='open'",
        )
        .bind(n)
        .bind(&g.login)
        .bind(g.project)
        .bind(&g.role)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(broken)?;
        done.push(if gone.rows_affected() == 1 {
            format!("Withdrew Q{n}.")
        } else {
            format!("Q{n} is not open.")
        });
    }
    let (before, list, last) = sqlx::query_as::<_, (i64, i32, i32)>(
        "SELECT count(*) FILTER (WHERE status='open'),coalesce(max(list),0),
            coalesce(max(position) FILTER (WHERE list=(SELECT max(list) FROM questions WHERE conversation_id=$1)),0)
         FROM questions WHERE conversation_id=$1",
    )
    .bind(g.conversation)
    .fetch_one(&mut *tx)
    .await
    .map_err(broken)?;
    let added = asked.iter().filter(|q| q.replaces.is_none()).count() as i64;
    if before + added > MOST {
        return Err(format!(
            "{before} questions are open here and the most is {MOST}. Ask the ones that matter most, or withdraw some."
        ));
    }
    let (list, mut last) = if before > 0 {
        (list, last)
    } else {
        (list + 1, 0)
    };
    let waits = g.waits.load(Ordering::Relaxed);
    let due = waits.then(|| crate::held::patience(HOLD).as_secs_f64());
    let mut numbers = Vec::new();
    for q in asked {
        let options = json!(q.options);
        if let Some(old) = &q.replaces {
            let n = number(old).ok_or("Name an open question, such as Q57.")?;
            let replaced = sqlx::query(
                "UPDATE questions SET was=body,topic=$5,body=$6,options=$7,changed_at=clock_timestamp(),
                    due_at=CASE WHEN run_id=$8 THEN clock_timestamp()+$9*interval '1 second' ELSE due_at END,
                    waited_at=CASE WHEN run_id<>$8 THEN waited_at END,
                    missed_at=CASE WHEN run_id<>$8 THEN missed_at END
                 WHERE number=$1 AND owner_login=$2 AND project_id IS NOT DISTINCT FROM $3 AND role=$4 AND status='open'",
            )
            .bind(n)
            .bind(&g.login)
            .bind(g.project)
            .bind(&g.role)
            .bind(&q.topic)
            .bind(&q.question)
            .bind(&options)
            .bind(g.run)
            .bind(due)
            .execute(&mut *tx)
            .await
            .map_err(broken)?;
            if replaced.rows_affected() == 0 {
                return Err(format!("Q{n} is not open. Ask without replaces."));
            }
            numbers.push(format!("Q{n}"));
            continue;
        }
        last += 1;
        let n: i64 = sqlx::query_scalar(
            "INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,feature_id,list,position,topic,body,options,due_at)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,clock_timestamp()+$12*interval '1 second') RETURNING number",
        )
        .bind(g.project)
        .bind(&g.login)
        .bind(&g.role)
        .bind(g.conversation)
        .bind(g.run)
        .bind(feature)
        .bind(list)
        .bind(last)
        .bind(&q.topic)
        .bind(&q.question)
        .bind(&options)
        .bind(due)
        .fetch_one(&mut *tx)
        .await
        .map_err(broken)?;
        numbers.push(format!("Q{n}"));
    }
    tx.commit().await.map_err(broken)?;
    g.app.changed_in(What::of(g.run));
    // The server's DevOps works while nobody looks at its chat.
    if added > 0 && g.role == "OPS" && g.project.is_none() {
        crate::maintenance::notify::question(&g.app, g.run);
    }
    if !numbers.is_empty() {
        done.push(format!(
            "Asked {}. {}",
            numbers.join(", "),
            if waits {
                "Do everything that does not depend on it, then end your turn: the host waits for the answer for a while, and tells you to go on with your recommendation if none comes."
            } else if reviewed {
                "Go on with the choice you recommend and say so. A later answer counts as a correction."
            } else {
                "Go on with what does not depend on it, or end your turn. The answer reaches you as a message."
            }
        ));
    }
    if secret {
        done.push(crate::receipt::MASKED.into());
    }
    Ok(done.join(" "))
}

/// The open questions of this role in the project, the chat's own first.
/// Every message carries them, so a shortened or new chat still knows.
async fn open(g: &Grant, most: usize) -> sqlx::Result<String> {
    let rows = sqlx::query_as::<_, (i64, String, Option<String>, bool)>(
        "SELECT q.number,q.body,CASE WHEN q.conversation_id IS DISTINCT FROM $4 THEN
                coalesce((SELECT title FROM conversations WHERE id=q.conversation_id),'a deleted chat') END,q.missed_at IS NOT NULL
         FROM waiting_questions q WHERE q.owner_login=$1 AND q.project_id IS NOT DISTINCT FROM $2 AND q.role=$3
         ORDER BY q.conversation_id IS DISTINCT FROM $4,q.created_at,q.position LIMIT 500",
    )
    .bind(&g.login)
    .bind(g.project)
    .bind(&g.role)
    .bind(g.conversation)
    .fetch_all(&g.app.db)
    .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }
    let mut text = String::from(
        "\nStill open with the person (asked with sf_question; do not ask again, withdraw what no longer matters):\n",
    );
    let rest = rows.len().saturating_sub(most);
    for (n, body, chat, missed) in rows.into_iter().take(most) {
        text += &format!("- Q{n}: {}", clip(&body, 240));
        if let Some(chat) = chat {
            text += &format!(" (from the chat {})", json!(clip(&chat, 80)));
        }
        if missed {
            text += " (you decided this meanwhile; an answer is a correction)";
        }
        text.push('\n');
    }
    if rest > 0 {
        text += &format!("- and {rest} more: call sf_question without arguments.\n");
    }
    Ok(text)
}

/// What a message to the agent says about its open questions.
pub(crate) async fn reminder(g: &Grant) -> sqlx::Result<String> {
    open(g, SHOWN).await
}

/// The same in one line, beside an update to a turn that runs.
pub(crate) async fn still_open(app: &App, run: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT string_agg('Q'||q.number||CASE WHEN q.topic='' THEN '' ELSE ' '||q.topic END,', ' ORDER BY q.created_at)
         FROM (SELECT q.* FROM waiting_questions q JOIN runs r ON r.id=$1 JOIN conversations c ON c.id=r.conversation_id
             WHERE q.owner_login=c.owner_login AND q.project_id IS NOT DISTINCT FROM c.project_id AND q.role=c.role
             ORDER BY q.conversation_id IS DISTINCT FROM c.id,q.created_at LIMIT 20) q",
    )
    .bind(run)
    .fetch_one(&app.db)
    .await
}

/// Whether this turn asked something the person has not settled.
pub(crate) async fn asking(app: &App, run: Uuid) -> bool {
    sqlx::query_scalar("SELECT EXISTS(SELECT FROM questions WHERE run_id=$1 AND status='open')")
        .bind(run)
        .fetch_one(&app.db)
        .await
        .unwrap_or(false)
}

/// The tool of one lead turn and its replay answers.
pub(crate) struct Turn {
    grant: Grant,
    answers: Arc<Mutex<HashMap<String, Reply>>>,
}

impl Turn {
    pub(crate) fn new(grant: &Grant) -> Self {
        Self {
            grant: grant.clone(),
            answers: Arc::default(),
        }
    }

    /// A question is never asked twice for one call.
    pub(crate) fn replay(&self, call: &str) -> Reply {
        let answers = self.answers.lock().unwrap();
        answers.get(call).cloned().unwrap_or_else(|| Reply {
            ok: false,
            text: "Duplicate question refused.".into(),
            images: Vec::new(),
        })
    }

    pub(crate) fn call(&self, call: &str, args: Value) -> Pending {
        let (grant, answers) = (self.grant.clone(), self.answers.clone());
        let call = call.to_owned();
        Box::pin(async move {
            let result = run(&grant, args).await;
            let ok = result.is_ok();
            let text = scrub_owned(result.unwrap_or_else(|e| e));
            seen(
                At::new("questions", Direction::Host).scope(Scope {
                    project: grant.project,
                    chat: None,
                    run: Some(grant.run),
                }),
                &text,
            );
            let reply = Reply {
                ok,
                text,
                images: Vec::new(),
            };
            let mut answers = answers.lock().unwrap();
            answers.entry(call).or_insert_with(|| reply.clone());
            reply
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(question: &str, labels: &[&str]) -> New {
        serde_json::from_value(json!({"topic":"Data","question":question,
            "options":labels.iter().map(|l| json!({"label":l})).collect::<Vec<_>>()}))
        .unwrap()
    }

    #[test]
    fn a_question_needs_real_choices_and_no_secret() {
        assert!(
            new("Which\n database?", &["A", "B"])
                .check()
                .unwrap()
                .question
                == "Which database?"
        );
        for labels in [
            &["A"][..],
            &["A", "a"],
            &["A", ""],
            &["A", "B", "C", "D", "E"],
        ] {
            assert!(new("Which?", labels).check().is_err(), "{labels:?}");
        }
        assert!(new(" ", &["A", "B"]).check().is_err());
        let token = format!("ghp_{}", "a1B2".repeat(9));
        assert!(
            new(&format!("Is {token} right?"), &["A", "B"])
                .check()
                .is_err()
        );
        assert!(
            new("Which password rules apply?", &["A", "B"])
                .check()
                .is_ok()
        );
        let mut two = new("Which?", &["A", "B"]);
        two.options.iter_mut().for_each(|o| o.recommended = true);
        assert!(two.check().is_err());
    }

    /// One text says when to ask, and the skill repeats what an answer does.
    #[test]
    fn every_turn_that_asks_has_the_rule_once() {
        for text in [GUIDANCE, STEP] {
            assert_eq!(text.matches(rule!()).count(), 1, "{text}");
        }
        assert!(!UNIT.contains(rule!()));
        assert!(include_str!("../skills/sf-question/SKILL.md").contains(LATE));
    }

    #[test]
    fn a_question_is_named_in_any_usual_way() {
        for id in [json!("Q57"), json!("57"), json!(57), json!(" q57 ")] {
            assert_eq!(number(&id), Some(57), "{id}");
        }
        assert_eq!(number(&json!("next")), None);
    }

    #[test]
    fn unknown_arguments_are_refused() {
        assert!(serde_json::from_value::<Args>(json!({"question":"Which?"})).is_err());
        assert!(serde_json::from_value::<Args>(json!({})).is_ok());
    }
}
