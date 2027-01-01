//! What an agent decides it marks itself, with a command: `sc review
//! approve`. The host writes it down at once and answers in plain words, so
//! the agent corrects it in the same turn. Nothing is ever read out of a
//! message: that is only words for people.
//!
//! One thing to mark is a type with `Mark`: its word after `sc`, its help,
//! what a command changes and what is still missing. A turn that may mark
//! gets a `Grant` for exactly those types, on its own row. The host knows
//! run, role and what is judged; the agent names none of it. The commands
//! come in through the turn's mailbox (`background::Mailbox`), or through the
//! tool `sc` (`Turn`) where a turn has no shell.
//!
//! A command that does something at once, such as sending a message, is an
//! `Act`. It runs to its end even when the turn stops listening. The same
//! words again in one turn give the first answer and do nothing twice.
//!
//! A turn that ends with something missing is asked once in its own session
//! (`ask`, called by each harness). What it means when that brings nothing is
//! up to the work (`delivery::marked`, `releases::drive`).
use crate::{
    App,
    models::Lead,
    receipt,
    research::tool::{Pending, Reply},
    runner::Job,
    vault::detect::{self, At, Direction, Scope},
};
use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::{
    collections::{HashMap, VecDeque},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

/// One thing an agent marks.
pub(crate) trait Mark: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The word after `sc`.
    const WORD: &'static str;
    /// The commands, for `sc WORD help`.
    const HELP: &'static str;
    /// It goes beside the work: a turn is never asked for it.
    const BESIDE: bool = false;

    /// One command. An error is told to the agent and changes nothing.
    fn take(&mut self, args: &mut Args) -> Result<String, String>;

    /// What the records say to the command just taken, before it is saved:
    /// more of the answer, or why it is refused. What belongs in the records
    /// at once is written here, in the same transaction.
    fn land<'a>(&'a mut self, _db: &'a mut PgConnection, _run: Uuid) -> Landing<'a> {
        Box::pin(async { Ok(Ok(String::new())) })
    }

    /// What the turn still has to mark, as the host asks for it. None: enough
    /// is marked.
    fn missing(&self) -> Option<String> {
        None
    }

    /// Whether what is marked counts as it is though its turn was cut off, by
    /// a usage limit or a model switch.
    fn whole(&self) -> bool {
        self.missing().is_none()
    }

    /// What the work stops for once the turn ends, in one line.
    fn stops(&self) -> Option<String> {
        None
    }

    /// What is marked so far, in a line or two. Empty: nothing.
    fn given(&self) -> String {
        String::new()
    }
}

/// What the records add to an answer, or why they refuse it.
pub(crate) type Landing<'a> =
    Pin<Box<dyn Future<Output = sqlx::Result<Result<String, String>>> + Send + 'a>>;

/// What a command does, or why it did not.
pub(crate) type Acting<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;

/// One thing an agent does at once with `sc`. Rights are checked by the act
/// itself, when it runs.
pub(crate) trait Act: Send + Sync {
    /// The word after `sc`.
    fn word(&self) -> &'static str;
    /// The commands, for `sc WORD help`.
    fn help(&self) -> String;
    /// Whether these words only read, so running them again does no harm.
    fn reads(&self, _words: &[String]) -> bool {
        false
    }
    /// The same words again do the same once more and leave nothing twice, as
    /// with a file that is saved under its name. So they always run.
    fn repeats(&self) -> bool {
        false
    }
    /// Where the person reads what it did.
    fn place(&self) -> Place {
        Place::Beside
    }
    /// One command. An error means that nothing was done.
    fn act(&self, args: Args) -> Acting<'_>;
}

/// What the host has to add once a turn marked everything, in the same session.
pub(crate) trait Follow: Send + Sync {
    /// `said`: the turn's message. None: nothing to add.
    fn follow<'a>(&'a self, grant: &'a Grant, said: &'a str) -> Following<'a>;
}

pub(crate) type Following<'a> = Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>;

/// Where the person reads what an act did.
#[derive(Clone, Copy, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Place {
    /// Above the turn's own words.
    Above,
    /// The chat shows it by itself: a form, a message, a button.
    Beside,
    /// In the host's receipts (`environments::operations::Ledger`).
    Receipts,
}

/// The words after `sc WORD`, and the file that came with them.
pub(crate) struct Args(VecDeque<String>, pub(crate) Option<std::fs::File>);

impl Args {
    pub(crate) fn new(words: impl IntoIterator<Item = String>) -> Self {
        Self(words.into_iter().collect(), None)
    }

    /// Whether `--name` is there.
    pub(crate) fn flag(&mut self, name: &str) -> bool {
        let at = self.0.iter().position(|a| *a == format!("--{name}"));
        at.and_then(|at| self.0.remove(at)).is_some()
    }

    /// The text after `--name`.
    pub(crate) fn option(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(at) = self.0.iter().position(|a| *a == format!("--{name}")) else {
            return Ok(None);
        };
        self.0.remove(at);
        match self.0.remove(at).map(|t| t.trim().to_owned()) {
            Some(text) if !text.is_empty() => Ok(Some(text)),
            _ => Err(format!("Write something after --{name}.")),
        }
    }

    /// The next word or text, if there is one.
    pub(crate) fn next(&mut self) -> Option<String> {
        let text = self.0.pop_front()?;
        Some(text.trim().to_owned()).filter(|t| !t.is_empty())
    }

    /// The next text, which has to be there: `what` names it.
    pub(crate) fn text(&mut self, what: &str) -> Result<String, String> {
        self.next().ok_or_else(|| format!("Add {what}."))
    }

    /// The next text as a number, such as `3` or `#3`.
    pub(crate) fn id(&mut self, what: &str) -> Result<i32, String> {
        let text = self.text(what)?;
        number(&text).ok_or_else(|| format!("“{text}” is no number. Add {what}."))
    }

    /// The number after `--name`.
    pub(crate) fn count(&mut self, name: &str) -> Result<Option<i32>, String> {
        let text = self.option(name)?;
        let bad = || format!("Write a number after --{name}.");
        text.map(|t| number(&t).ok_or_else(bad)).transpose()
    }

    /// Every text after a `--name`, for one that may come more than once.
    pub(crate) fn options(&mut self, name: &str) -> Result<Vec<String>, String> {
        let mut all = Vec::new();
        while let Some(text) = self.option(name)? {
            all.push(text);
        }
        Ok(all)
    }

    /// The next text as a title that fits a list.
    pub(crate) fn title(&mut self, what: &str) -> Result<String, String> {
        let text = self.text(what)?;
        if text.len() > 240 || text.contains('\n') {
            return Err(format!("Keep {what} to one line of up to 240 bytes."));
        }
        Ok(text)
    }

    /// The next word as a number from 1 to `most`.
    pub(crate) fn number(&mut self, what: &str, most: usize) -> Result<usize, String> {
        let text = self.text(what)?;
        let number = text.trim_start_matches('#').parse().ok();
        number
            .filter(|n| (1..=most).contains(n))
            .ok_or_else(|| format!("“{text}” is not {what}."))
    }

    /// The next text as a document. A path alone is a slip.
    pub(crate) fn document(&mut self, what: &str) -> Result<String, String> {
        let text = self.text(what)?;
        if !text.contains(char::is_whitespace) {
            return Err(format!(
                "“{text}” is no {what}. Give the file with --file PATH, or the text on standard input with -."
            ));
        }
        Ok(text)
    }

    /// The words as one line, as the agent typed them.
    pub(crate) fn line(&self) -> String {
        self.0
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether anything is left.
    pub(crate) fn end(&self) -> Result<(), String> {
        match self.0.front() {
            Some(left) => Err(format!(
                "“{}” is one too many. Put each text in quotes.",
                crate::questions::clip(left, 60)
            )),
            None => Ok(()),
        }
    }
}

fn number(text: &str) -> Option<i32> {
    text.trim_start_matches('#').parse().ok()
}

/// A command that was not understood, told to the agent.
pub(crate) fn unclear(why: String, word: &str) -> String {
    format!("{why} Nothing was done. See sc {word} help.")
}

type Changed<'a> =
    Pin<Box<dyn Future<Output = sqlx::Result<Result<(Value, String), String>>> + Send + 'a>>;
type Change = for<'a> fn(Value, Args, &'a mut PgConnection, Uuid) -> Changed<'a>;

/// A `Mark` without its type.
#[derive(Clone, Copy)]
struct Kind {
    word: &'static str,
    help: &'static str,
    take: Change,
    missing: fn(&Value) -> Option<String>,
    given: fn(&Value) -> String,
    stops: fn(&Value) -> Option<String>,
    beside: bool,
}

fn typed<M: Mark>(value: &Value) -> Option<M> {
    serde_json::from_value(value.clone()).ok()
}

fn change<M: Mark>(value: Value, mut args: Args, db: &mut PgConnection, run: Uuid) -> Changed<'_> {
    Box::pin(async move {
        let Some(mut mark) = typed::<M>(&value) else {
            return Ok(Err(UNAVAILABLE.into()));
        };
        let taken = mark.take(&mut args).and_then(|said| {
            args.end()?;
            Ok(said)
        });
        let said = match taken {
            Ok(said) => said,
            Err(why) => return Ok(Err(why)),
        };
        let landed = mark.land(db, run).await?;
        Ok(landed.map(|more| (json!(mark), receipt::and(said, &more))))
    })
}

fn kind<M: Mark>() -> Kind {
    Kind {
        word: M::WORD,
        help: M::HELP,
        take: change::<M>,
        missing: |value| typed::<M>(value)?.missing(),
        given: |value| typed::<M>(value).map_or(String::new(), |m| m.given()),
        stops: |value| typed::<M>(value)?.stops(),
        beside: M::BESIDE,
    }
}

const UNAVAILABLE: &str = "The app could not save this now. Try once more.";
pub(crate) const ENDED: &str = "This turn has ended or was stopped. Nothing was marked.";
const HELP: [&str; 3] = ["help", "--help", "-h"];
/// Runs the same words once more in one turn.
const AGAIN: &str = "again";
const DONE_BEFORE: &str = "Not run a second time: you gave the same command before in this turn. To run it once more, add --again. Its answer was:";
const CUT_OFF: &str = "The server stopped while this command ran, so whether it took effect is not known. To run it once more, add --again.";

/// One act of a turn, as its row keeps it: no answer while it runs.
#[derive(Serialize, serde::Deserialize)]
struct Done {
    key: String,
    said: Option<String>,
    place: Place,
}

/// What one turn may mark, on the row of its run.
#[derive(Clone)]
pub(crate) struct Grant {
    app: App,
    /// The turn's row and its table.
    run: Uuid,
    table: &'static str,
    kinds: Vec<Kind>,
    acts: Vec<Arc<dyn Act>>,
    /// One act at a time, in order.
    order: Arc<tokio::sync::Mutex<()>>,
    follow: Option<Arc<dyn Follow>>,
    followed: Arc<AtomicBool>,
    /// It was asked for what is missing, and what it had said by then.
    asked: Arc<AtomicBool>,
    said: Arc<Mutex<String>>,
    /// What its commands answered, until the agent has it.
    pub(crate) answers: receipt::Answers,
}

impl Grant {
    /// `run` is the turn's own row: a step's, or a chat turn's.
    pub(crate) fn new(app: &App, run: Uuid) -> Self {
        Self {
            app: app.clone(),
            run,
            table: "runs",
            kinds: Vec::new(),
            acts: Vec::new(),
            order: Arc::default(),
            follow: None,
            followed: Arc::default(),
            asked: Arc::default(),
            said: Arc::default(),
            answers: Default::default(),
        }
    }

    /// For the hidden turn that closes a chat out (`position::closing`).
    pub(crate) fn closing(app: &App, closing: Uuid) -> Self {
        Self {
            table: "chat_closings",
            ..Self::new(app, closing)
        }
    }

    /// Its commands as Claude Code allow rules: the host answers each itself.
    pub(crate) fn rules(&self) -> Vec<String> {
        let kinds = self.kinds.iter().map(|kind| kind.word);
        let words = kinds.chain(self.acts.iter().map(|act| act.word()));
        words.map(|word| format!("Bash(sc {word} *)")).collect()
    }

    /// Let the turn mark this. `about` is what is judged, such as a tree:
    /// parts already given about the same thing in this row stay.
    pub(crate) async fn may<M: Mark>(mut self, mark: M, about: &str) -> Result<Self> {
        sqlx::query(&format!(
            "UPDATE {} SET marks=coalesce(marks,'{{}}')||jsonb_build_object($2::text,
                jsonb_build_object('about',$3::text,'mark',$4::jsonb))
             WHERE id=$1 AND marks#>>ARRAY[$2,'about'] IS DISTINCT FROM $3",
            self.table
        ))
        .bind(self.run)
        .bind(M::WORD)
        .bind(about)
        .bind(json!(mark))
        .execute(&self.app.db)
        .await?;
        self.kinds.push(kind::<M>());
        Ok(self)
    }

    /// Say this once the turn marked everything.
    pub(crate) fn then(mut self, follow: Arc<dyn Follow>) -> Self {
        self.follow = Some(follow);
        self
    }

    /// Let the turn do this.
    pub(crate) fn can(mut self, act: impl Act + 'static) -> Self {
        self.acts.push(Arc::new(act));
        self
    }

    /// Wait for a command that still runs, so the turn's result has it.
    pub(crate) async fn settled(&self) {
        drop(self.order.lock().await);
    }

    async fn done(&self) -> Result<Vec<Done>> {
        let done = self.all().await?["done"].take();
        Ok(serde_json::from_value::<Option<_>>(done)?.unwrap_or_default())
    }

    async fn log(&self, done: &[Done]) -> Result<()> {
        sqlx::query(
            "UPDATE runs SET marks=jsonb_set(coalesce(marks,'{}'),'{done}',$2) WHERE id=$1",
        )
        .bind(self.run)
        .bind(json!(done))
        .execute(&self.app.db)
        .await?;
        Ok(())
    }

    /// What the turn's commands did, in their order, without the host's
    /// receipts: what stands above its words, or also what the chat shows.
    pub(crate) async fn did(&self, all: bool) -> Result<Vec<String>> {
        let done = self.done().await?.into_iter();
        Ok(done
            .filter(|d| d.place == Place::Above || all && d.place == Place::Beside)
            .filter_map(|d| d.said)
            .collect())
    }

    /// The same for another turn on this row, which is asked anew.
    pub(crate) fn fresh(&self) -> Self {
        Self {
            asked: Arc::default(),
            followed: Arc::default(),
            said: Arc::default(),
            ..self.clone()
        }
    }

    /// What the turn had said when the host added something (`Follow`).
    pub(crate) fn followed(&self) -> Option<String> {
        let followed = self.followed.load(Ordering::Relaxed);
        followed.then(|| self.said.lock().expect("a turn's words").clone())
    }

    /// What is marked now.
    pub(crate) async fn read<M: Mark>(&self) -> Result<M> {
        let value = sqlx::query_scalar::<_, Value>(&format!(
            "SELECT marks#>ARRAY[$2,'mark'] FROM {} WHERE id=$1 AND marks ? $2",
            self.table
        ))
        .bind(self.run)
        .bind(M::WORD)
        .fetch_one(&self.app.db)
        .await?;
        Ok(serde_json::from_value(value)?)
    }

    /// What this turn did so far, for one that goes on after a cut.
    pub(crate) async fn so_far(&self) -> Result<String> {
        let marks = self.all().await?;
        let mut did = self.did(true).await?;
        did.extend(self.kinds.iter().filter_map(|kind| {
            let given = (kind.given)(&marks[kind.word]["mark"]);
            (!given.is_empty()).then(|| format!("Marked with sc {}: {given}", kind.word))
        }));
        // What it wrote with its records tool.
        did.extend(
            sqlx::query_scalar::<_, String>(
                "SELECT concat_ws(' ',initcap(kind),'#'||number,action)||' · '||title
                 FROM run_record_writes WHERE run_id=$1 ORDER BY id",
            )
            .bind(self.run)
            .fetch_all(&self.app.db)
            .await?,
        );
        Ok(match did.is_empty() {
            true => String::new(),
            false => format!("\nDone in this turn already:\n{}\n", did.join("\n")),
        })
    }

    /// The turn is over: keep the answers it did not get for the next one.
    pub(crate) async fn leave(&self, role: &str) {
        self.answers.leave(&self.app.db, self.run, role).await;
    }

    /// Whether the turn has the act `word`.
    pub(crate) fn has(&self, word: &str) -> bool {
        self.acts.iter().any(|act| act.word() == word)
    }

    /// The files a turn saves: for the person, and what it measured. `run` is
    /// the row the person sees them on.
    pub(crate) fn saves(self, run: Uuid, role: &str) -> Self {
        let app = self.app.clone();
        self.can(crate::outputs::Publish {
            app: app.clone(),
            run,
        })
        .can(crate::benchmarks::Save {
            app,
            run,
            role: role.to_owned(),
        })
    }

    /// Whether these words after `sc` change nothing.
    pub(crate) fn reads(&self, words: &[String]) -> bool {
        let [word, rest @ ..] = words else {
            return true;
        };
        let mut acts = self.acts.iter();
        rest.first().is_none_or(|w| HELP.contains(&w.as_str()))
            || acts.any(|act| act.word() == word && act.reads(rest))
    }

    /// One command, as the agent typed it after `sc`.
    pub(crate) async fn run(&self, words: Vec<String>) -> Result<String, String> {
        self.with(words, None).await
    }

    /// The same, with the file it names.
    pub(crate) async fn with(
        &self,
        words: Vec<String>,
        file: Option<std::fs::File>,
    ) -> Result<String, String> {
        let at = At::new("sc command", Direction::Model).scope(Scope::run(self.run));
        detect::seen(at, &words.join("\n"));
        let mut masked = false;
        let words = words.into_iter().map(|w| {
            let (word, secret) = receipt::masked(w.replace('\0', ""));
            masked |= secret;
            word
        });
        let words: VecDeque<_> = words.collect();
        let said = self.answer(words, file).await?;
        Ok(receipt::and(
            said,
            if masked { receipt::MASKED } else { "" },
        ))
    }

    async fn answer(
        &self,
        mut words: VecDeque<String>,
        file: Option<std::fs::File>,
    ) -> Result<String, String> {
        let word = words.pop_front().unwrap_or_default();
        if let Some(act) = self.acts.iter().find(|a| a.word() == word) {
            // Its own task: a harness that stops waiting for the answer, or a
            // turn that is stopped, never leaves it half done.
            let (grant, act) = (self.clone(), act.clone());
            let run = self.run;
            let done = tokio::spawn(async move { grant.perform(&*act, words.into(), file).await });
            let failed = |e: anyhow::Error| {
                eprintln!("A command of {run} failed: {e:#}");
                Err(UNAVAILABLE.into())
            };
            return match done.await {
                Ok(done) => done.unwrap_or_else(failed),
                Err(e) => failed(e.into()),
            };
        }
        let Some(kind) = self.kinds.iter().find(|k| k.word == word) else {
            let words =
                (self.kinds.iter().map(|k| k.word)).chain(self.acts.iter().map(|a| a.word()));
            let known: Vec<_> = words.map(|w| format!("sc {w} help")).collect();
            return Err(format!(
                "This turn has no sc {word}. It has: {}.",
                known.join(", ")
            ));
        };
        self.command(kind, words).await.unwrap_or_else(|e| {
            eprintln!("Could not save a mark of {}: {e:#}", self.run);
            Err(UNAVAILABLE.into())
        })
    }

    /// Run one act, or answer a repeated one with what it did.
    async fn perform(
        &self,
        act: &dyn Act,
        words: Vec<String>,
        file: Option<std::fs::File>,
    ) -> Result<Result<String, String>> {
        let _turn = self.order.lock().await;
        let live = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM runs WHERE id=$1 AND status='running' AND NOT cancel_requested)",
        );
        if !live.bind(self.run).fetch_one(&self.app.db).await? {
            return Ok(Err(ENDED.into()));
        }
        if words.first().is_none_or(|w| HELP.contains(&w.as_str())) {
            return Ok(Ok(format!("{}\n{INPUT}", act.help())));
        }
        let reads = act.reads(&words);
        let mut args = Args(words.into(), file);
        if reads {
            return Ok(act.act(args).await);
        }
        let again = args.flag(AGAIN) || act.repeats();
        let key = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(act.word(), &args.0))?)
        );
        let mut done = self.done().await?;
        if let Some(at) = done.iter().position(|d| d.key == key) {
            if !again {
                return Ok(match &done[at].said {
                    Some(said) => Ok(format!("{DONE_BEFORE}\n{said}")),
                    None => Err(CUT_OFF.into()),
                });
            }
            done.remove(at);
        }
        // Written before it runs, so one that was cut off is known.
        done.push(Done {
            key,
            said: None,
            place: act.place(),
        });
        self.log(&done).await?;
        let said = act.act(args).await;
        match &said {
            Ok(said) => done.last_mut().expect("this act").said = Some(said.clone()),
            // Cut off by the server, so what it did is not known.
            Err(_) if crate::resume::stopping() => return Ok(said),
            // What did not happen can be tried again.
            Err(_) => {
                done.pop();
            }
        }
        self.log(&done).await?;
        Ok(said)
    }

    async fn command(
        &self,
        kind: &Kind,
        mut words: VecDeque<String>,
    ) -> Result<Result<String, String>> {
        let mut tx = self.app.db.begin().await?;
        let live = if self.table == "runs" {
            "AND NOT r.cancel_requested AND NOT EXISTS(SELECT FROM runs e WHERE e.id=r.parent_run
                AND (e.status<>'running' OR e.cancel_requested))"
        } else {
            ""
        };
        let value = sqlx::query_scalar::<_, Option<Value>>(&format!(
            "SELECT r.marks#>ARRAY[$2,'mark'] FROM {} r
             WHERE r.id=$1 AND r.status='running' {live} FOR UPDATE OF r",
            self.table
        ))
        .bind(self.run)
        .bind(kind.word)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        let Some(value) = value else {
            return Ok(Err(ENDED.into()));
        };
        if words.front().is_none_or(|w| HELP.contains(&w.as_str())) {
            let given = (kind.given)(&value);
            let so_far = if given.is_empty() {
                "Nothing is marked yet.".into()
            } else {
                format!("Marked so far: {given}")
            };
            return Ok(Ok(format!("{}\n{INPUT}\n\n{so_far}", kind.help)));
        }
        let args = Args::new(std::mem::take(&mut words));
        let (value, said) = match (kind.take)(value, args, &mut tx, self.run).await? {
            Ok(done) => done,
            Err(why) => {
                return Ok(Err(format!(
                    "{why} Nothing changed. See sc {} help.",
                    kind.word
                )));
            }
        };
        sqlx::query(&format!(
            "UPDATE {} SET marks=jsonb_set(marks,ARRAY[$2,'mark'],$3) WHERE id=$1",
            self.table
        ))
        .bind(self.run)
        .bind(kind.word)
        .bind(value)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Ok(said))
    }

    async fn all(&self) -> Result<Value> {
        let marks = sqlx::query_scalar::<_, Option<Value>>(&format!(
            "SELECT marks FROM {} WHERE id=$1",
            self.table
        ))
        .bind(self.run)
        .fetch_one(&self.app.db)
        .await?;
        Ok(marks.unwrap_or_default())
    }

    /// What the work stops for, if the turn marked that.
    pub(crate) async fn stops(&self) -> Result<Option<String>> {
        let marks = self.all().await?;
        Ok(self
            .kinds
            .iter()
            .find_map(|k| (k.stops)(&marks[k.word]["mark"])))
    }

    /// Whether this turn can mark an `M`.
    pub(crate) fn marks<M: Mark>(&self) -> bool {
        self.kinds.iter().any(|k| k.word == M::WORD)
    }

    /// A turn starts on this row, on this model.
    pub(crate) async fn open(&self, lead: &Lead) -> Result<()> {
        sqlx::query("UPDATE runs SET marks=marks||jsonb_build_object('open',true,'lead',$2::jsonb) WHERE id=$1")
            .bind(self.run)
            .bind(json!(lead))
            .execute(&self.app.db)
            .await?;
        Ok(())
    }

    /// It ended. Keep what it said beside its marks.
    pub(crate) async fn end(&self, said: &str) -> Result<()> {
        sqlx::query(
            "UPDATE runs SET marks=marks||jsonb_build_object('open',false,'said',$2::text) WHERE id=$1",
        )
        .bind(self.run)
        .bind(said.replace('\0', ""))
        .execute(&self.app.db)
        .await?;
        Ok(())
    }

    /// Keep what the turn said so far, in case it is cut off from here on.
    async fn keep(&self, said: &str) -> Result<()> {
        sqlx::query("UPDATE runs SET marks=marks||jsonb_build_object('said',$2::text) WHERE id=$1")
            .bind(self.run)
            .bind(said.replace('\0', ""))
            .execute(&self.app.db)
            .await?;
        Ok(())
    }

    /// The model of the turn before this one, what was said and whether it
    /// was cut off. None: there was none.
    pub(crate) async fn before(&self) -> Result<Option<(Lead, String, bool)>> {
        let marks = self.all().await?;
        if marks["lead"].is_null() {
            return Ok(None);
        }
        let said = marks["said"].as_str().unwrap_or_default().to_owned();
        let open = marks["open"] == true;
        Ok(Some((
            serde_json::from_value(marks["lead"].clone())?,
            said,
            open,
        )))
    }

    /// Take over what an earlier row of this same step marked about the same
    /// `M`, when it was cut off or did not finish marking. What it ended with
    /// was used, its liberties too.
    pub(crate) async fn take_over<M: Mark>(&self, about: &str) -> Result<()> {
        let before = sqlx::query_as::<_, (bool, Value)>(
            "SELECT o.status='complete',o.marks FROM runs o JOIN runs s ON s.id=$1
             WHERE o.parent_run=s.parent_run AND o.id<>s.id AND o.step=s.step
               AND o.step_round IS NOT DISTINCT FROM s.step_round
               AND o.item_id IS NOT DISTINCT FROM s.item_id AND o.marks#>>ARRAY[$2,'about']=$3
             ORDER BY o.created_at DESC,o.id DESC LIMIT 1",
        )
        .bind(self.run)
        .bind(M::WORD)
        .bind(about)
        .fetch_optional(&self.app.db)
        .await?;
        let Some((complete, mut marks)) = before else {
            return Ok(());
        };
        if marks["said"].is_string() && marks["open"] != true {
            let mark = serde_json::from_value::<M>(marks[M::WORD]["mark"].clone())?;
            if M::BESIDE || (complete && mark.missing().is_none()) {
                return Ok(());
            }
            if let Some(marks) = marks.as_object_mut() {
                marks.remove("liberty");
            }
        }
        sqlx::query("UPDATE runs SET marks=$2 WHERE id=$1 AND marks IS NULL")
            .bind(self.run)
            .bind(marks)
            .execute(&self.app.db)
            .await?;
        Ok(())
    }

    /// Give `M` anew where it was marked whole without what belongs beside it
    /// now: an earlier version had turns of their own for that.
    pub(crate) async fn renew<M: Mark>(&self, beside: &[&str]) -> Result<()> {
        let marks = self.all().await?;
        let whole = typed::<M>(&marks[M::WORD]["mark"]).is_some_and(|m| m.whole());
        if whole && beside.iter().any(|word| marks[word].is_null()) {
            sqlx::query("UPDATE runs SET marks=marks-$2::text WHERE id=$1")
                .bind(self.run)
                .bind(M::WORD)
                .execute(&self.app.db)
                .await?;
        }
        Ok(())
    }

    async fn missing(&self) -> Result<Option<String>> {
        let marks = self.all().await?;
        let missing: Vec<_> = (self.kinds.iter())
            .filter_map(|k| (k.missing)(&marks[k.word]["mark"]))
            .collect();
        Ok((!missing.is_empty()).then(|| missing.join("\n")))
    }

    /// Everything the turn said to people, over the question about its mark.
    pub(crate) fn words(&self, last: String) -> String {
        let said = self.said.lock().expect("a turn's words");
        match (said.is_empty(), last.trim().is_empty()) {
            (true, _) => last,
            (_, true) => said.clone(),
            _ => format!("{said}\n\n{last}"),
        }
    }
}

const INPUT: &str = "Put each text in quotes. For a long one write - in its place and give it on standard input, or --file PATH.";

/// A turn is about to end with `answer`. When something is still to be marked,
/// or the host has something to add, it goes on once with what this returns.
pub(crate) async fn ask(job: &Job, answer: &str) -> Result<Option<String>> {
    match &job.marks {
        Some(grant) => question(grant, answer).await,
        None => Ok(None),
    }
}

async fn question(grant: &Grant, answer: &str) -> Result<Option<String>> {
    let text = match grant.missing().await? {
        Some(_) if grant.asked.swap(true, Ordering::Relaxed) => return Ok(None),
        Some(missing) => format!(
            "{missing} Do not do the work again. The app reads nothing in your message: only the command counts."
        ),
        None => {
            let Some(follow) = &grant.follow else {
                return Ok(None);
            };
            if grant.followed.swap(true, Ordering::Relaxed) {
                return Ok(None);
            }
            grant.keep(&grant.words(answer.trim().to_owned())).await?;
            match follow.follow(grant, answer).await {
                Some(text) => text,
                None => return Ok(None),
            }
        }
    };
    let said = grant.words(answer.trim().to_owned());
    *grant.said.lock().expect("a turn's words") = said;
    Ok(Some(text))
}

/// Whether a turn may end without a word: what it decides is its mark, and
/// one that is missing was asked for already; or its commands say what it did.
pub(crate) async fn done(job: &Job) -> bool {
    let Some(grant) = &job.marks else {
        return false;
    };
    let decides = grant.kinds.iter().any(|kind| !kind.beside);
    decides || matches!(grant.done().await, Ok(did) if !did.is_empty())
}

pub(crate) const TOOL: &str = "sc";
pub(crate) const DESCRIPTION: &str = "The sc command of Subfloor, as your assignment names it. This turn has no shell, so give its words here, each text whole: [\"review\",\"approve\"]. [\"review\",\"help\"] explains one.";

pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{
        "words":{"type":"array","minItems":1,"items":{"type":"string"},"description":"The words after sc."}
    },"required":["words"],"additionalProperties":false})
}

/// The tool, for a turn that marks and has no shell to run `sc` in.
pub(crate) struct Turn {
    grant: Grant,
    answers: Arc<Mutex<HashMap<String, Reply>>>,
}

impl Turn {
    pub(crate) fn of(job: &Job) -> Option<Self> {
        let grant = job.marks.as_ref().filter(|_| !job.shell())?;
        Some(Self {
            grant: grant.clone(),
            answers: Arc::default(),
        })
    }

    pub(crate) fn replay(&self, call: &str) -> Reply {
        let answers = self.answers.lock().unwrap();
        answers.get(call).cloned().unwrap_or_else(|| Reply {
            ok: false,
            text: "Duplicate call refused.".into(),
            images: Vec::new(),
        })
    }

    pub(crate) fn call(&self, call: &str, args: Value) -> Pending {
        let (grant, answers) = (self.grant.clone(), self.answers.clone());
        let call = call.to_owned();
        Box::pin(async move {
            let result = match serde_json::from_value::<Vec<String>>(args["words"].clone()) {
                Ok(words) => grant.run(words).await,
                Err(_) => Err("Give the words after sc as a list of texts.".into()),
            };
            let reply = Reply {
                ok: result.is_ok(),
                text: result.unwrap_or_else(|e| e),
                images: Vec::new(),
            };
            answers.lock().unwrap().insert(call, reply.clone());
            reply
        })
    }
}

#[cfg(test)]
mod tests;
