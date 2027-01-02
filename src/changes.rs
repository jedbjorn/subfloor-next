//! What an open screen hears when something changed: in which project, and
//! what it is about. A screen reads only what is open and touched. Whatever a
//! caller leaves out counts as all of it: `App::changed()` still means that
//! everything may be different, so a forgotten detail costs a read and never
//! shows something old.
use crate::{App, Change, auth};
use axum::{
    extract::{
        Extension, Query, State,
        ws::{Message, WebSocketUpgrade},
    },
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

/// What a change is about. The reading side is `web/src/changes.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum About {
    /// Chats and their turns, with what hangs on them.
    Work,
    /// A turn joined or left the queue in its project.
    Queue,
    /// Work and its pull requests.
    Github,
    /// Docs and flags. Nothing in a chat or on the board shows their text.
    Records,
    Decisions,
    Settings,
    Machines,
    Releases,
    Research,
    /// The server itself and its CLIs.
    Server,
    /// A sign to the person that should not wait.
    Attention,
}

/// The whole of it, or as much as the caller knows.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct What {
    project: Option<Uuid>,
    about: Option<About>,
    /// A run or a chat: its project and chats are looked up once.
    of: Option<Uuid>,
    /// No other chat is different. Its owner hears which.
    only: bool,
}

impl What {
    pub(crate) fn about(about: About) -> Self {
        Self {
            about: Some(about),
            ..Self::default()
        }
    }

    pub(crate) fn project(project: Uuid) -> Self {
        Self {
            project: Some(project),
            ..Self::default()
        }
    }

    /// The work of one run or chat.
    pub(crate) fn of(run_or_chat: Uuid) -> Self {
        Self {
            only: true,
            ..Self::around(run_or_chat).on(About::Work)
        }
    }

    /// Work that a turn started, or the person without one.
    pub(crate) fn work(project: Uuid, run: Option<Uuid>) -> Self {
        run.map_or(Self::project(project).on(About::Work), Self::of)
    }

    /// Anything in the project of this run or chat.
    pub(crate) fn around(run_or_chat: Uuid) -> Self {
        Self {
            of: Some(run_or_chat),
            ..Self::default()
        }
    }

    pub(crate) fn on(self, about: About) -> Self {
        Self {
            about: Some(about),
            ..self
        }
    }
}

impl Change {
    /// Whether this may be about one of these, as the server's loops ask. A
    /// turn's text never is.
    pub(crate) fn touches(&self, subjects: &[About]) -> bool {
        match self {
            Self::Activity(_) => false,
            Self::Access => true,
            Self::Shared(what) | Self::Private(_, what) => {
                what.about.is_none_or(|about| subjects.contains(&about))
            }
        }
    }
}

/// The text a running turn shows right now, for its owner. It travels inside
/// its event, so nothing is read for it.
pub(crate) struct Live {
    pub(crate) login: String,
    pub(crate) project: Option<Uuid>,
    pub(crate) turn: Value,
}

/// Where a run or chat belongs, and every chat that shows it: its own, and
/// for a step, a unit, a follow-up or started work the one it came from. A
/// sprint names none: what happens to it happens to its units.
/// None of this changes once the row is there.
#[derive(Clone)]
struct Place {
    project: Option<Uuid>,
    owner: String,
    chats: Option<Arc<[Uuid]>>,
}

async fn place(app: &App, id: Uuid) -> sqlx::Result<Option<Place>> {
    static KNOWN: LazyLock<Mutex<HashMap<Uuid, Place>>> = LazyLock::new(Mutex::default);
    if let Some(known) = KNOWN.lock().unwrap().get(&id) {
        return Ok(Some(known.clone()));
    }
    let Some((project, owner, chats)) = sqlx::query_as::<_, (Option<Uuid>, String, Option<Vec<Uuid>>)>(
        "WITH RECURSIVE up(id) AS (
            SELECT $1::uuid
            UNION SELECT x.id FROM up JOIN runs r ON r.id=up.id CROSS JOIN LATERAL (
                VALUES (r.parent_run),(r.sprint_run),(r.job_parent),(r.mini_return),
                       ((SELECT p.run_id FROM launch_proposals p WHERE p.launched_run=r.id LIMIT 1))) x(id)
            WHERE x.id IS NOT NULL)
         SELECT c.project_id,c.owner_login,CASE WHEN NOT EXISTS(
                SELECT FROM runs WHERE id=$1 AND kind='sprint' AND sprint_run IS NULL) THEN array_agg(c.id) END
         FROM conversations c
         WHERE c.id=$1 OR c.id IN (SELECT r.conversation_id FROM up JOIN runs r ON r.id=up.id)
         GROUP BY c.project_id,c.owner_login",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    else {
        return Ok(None);
    };
    let place = Place {
        project,
        owner,
        chats: chats.map(Into::into),
    };
    let mut known = KNOWN.lock().unwrap();
    if known.len() >= 4096 {
        known.clear();
    }
    known.insert(id, place.clone());
    Ok(Some(place))
}

/// One person's connection: which projects they may hear about.
struct Ear {
    app: App,
    login: String,
    member: HashMap<Uuid, bool>,
}

impl Ear {
    async fn may_hear(&mut self, project: Uuid) -> sqlx::Result<bool> {
        if let Some(&known) = self.member.get(&project) {
            return Ok(known);
        }
        let member = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM members WHERE project_id=$1 AND login=$2)",
        )
        .bind(project)
        .bind(&self.login)
        .fetch_one(&self.app.db)
        .await?;
        self.member.insert(project, member);
        Ok(member)
    }

    /// The event as this person gets it.
    async fn frame(&mut self, what: What, private: bool) -> Option<Value> {
        let What {
            project,
            about,
            of,
            only,
        } = what;
        let (project, place) = match of {
            None => (project, None),
            Some(id) => match place(&self.app, id).await {
                Ok(Some(place)) => (place.project, Some(place)),
                Ok(None) => return None,
                Err(_) => return Some(json!({})),
            },
        };
        let member = match (project, &place) {
            (Some(project), _) => match self.may_hear(project).await {
                Ok(member) => member,
                Err(_) => return Some(json!({})),
            },
            // The server's own DevOps chat.
            (None, Some(place)) => private || place.owner == self.login,
            (None, None) => true,
        };
        if !member {
            return None;
        }
        let mut frame = json!({});
        if let Some(project) = project {
            frame["project"] = json!(project);
        }
        if let Some(about) = about {
            frame["about"] = json!(about);
        }
        match place {
            Some(place) if only && place.owner == self.login => {
                if let Some(chats) = place.chats {
                    frame["chats"] = json!(&*chats);
                }
            }
            // A teammate hears that it was none of theirs, not which chat it
            // was. What is for one person and sits in another's chat names none.
            Some(_) if only && !private => frame["chats"] = json!([]),
            _ => {}
        }
        Some(frame)
    }
}

#[derive(Deserialize)]
pub(crate) struct EventOptions {
    #[serde(default)]
    details: bool,
}

pub(crate) async fn events(
    State(app): State<App>,
    Extension(auth::Operator(login)): Extension<auth::Operator>,
    Extension(auth::LocalConnection(local)): Extension<auth::LocalConnection>,
    device: Option<Extension<auth::OperatorDevice>>,
    Query(options): Query<EventOptions>,
    ws: WebSocketUpgrade,
) -> Response {
    let mut updates = app.events.subscribe();
    let mut permissions = app.permissions.subscribe();
    let origin = app.access();
    ws.on_upgrade(move |mut socket| async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        // A client that did not ask for details reads everything each time.
        let mut details = options.details;
        let mut ear = Ear { app: app.clone(), login: login.clone(), member: HashMap::new() };
        permissions.mark_changed();
        loop {
            if permissions.has_changed().unwrap_or(true) {
                permissions.borrow_and_update();
                ear.member.clear();
                if !local && (origin != app.access()
                    || (login != auth::LOCAL && !auth::permitted(&app, &login).await.unwrap_or(false)))
                {
                    let _ = socket.send(Message::Text("access-changed".into())).await;
                    break;
                }
            }
            let frame = tokio::select! {
                update = updates.recv() => match update {
                    Ok(Change::Private(owner, _)) if *owner != login => continue,
                    Ok(Change::Activity(live)) if live.login != login => continue,
                    Err(RecvError::Closed) => break,
                    // Even a still-permitted login can lose the current project.
                    Ok(Change::Access) | Err(RecvError::Lagged(_)) => {
                        ear.member.clear();
                        Message::Text(if details { "revalidate" } else { "refresh" }.into())
                    }
                    Ok(Change::Activity(live)) => {
                        if let Some(project) = live.project
                            && !ear.may_hear(project).await.unwrap_or(false)
                        {
                            continue;
                        }
                        let text = if details {
                            json!({"project": live.project, "live": live.turn}).to_string()
                        } else {
                            "refresh".into()
                        };
                        Message::Text(text.into())
                    }
                    Ok(Change::Shared(what)) => match ear.frame(what, false).await {
                        Some(frame) => Message::Text(if details { frame.to_string() } else { "refresh".into() }.into()),
                        None => continue,
                    },
                    Ok(Change::Private(_, what)) => match ear.frame(what, true).await {
                        Some(frame) => Message::Text(if details { frame.to_string() } else { "refresh".into() }.into()),
                        None => continue,
                    },
                },
                _ = tick.tick() => {
                    // An operator device whose tag was removed is disconnected.
                    if let Some(Extension(auth::OperatorDevice(ip))) = device
                        && !auth::operator_device(&app.access(), ip).await
                    {
                        let _ = socket.send(Message::Text("access-changed".into())).await;
                        break;
                    }
                    Message::Ping(Default::default())
                }
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(Message::Text(text))) if text == "details" => {
                        details = true;
                        continue;
                    }
                    Some(Ok(Message::Text(text))) if text == "ping" => Message::Text("pong".into()),
                    _ => continue,
                },
            };
            if socket.send(frame).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, auth::LOCAL, connections::Access, test_db::Cluster};
    use clap::Parser;

    #[tokio::test]
    async fn a_person_hears_only_of_their_projects_and_chats() -> anyhow::Result<()> {
        let Some(cluster) = Cluster::start() else {
            eprintln!("test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let state = tempfile::tempdir()?;
        let app = App {
            cfg: Arc::new(Config::parse_from([
                "subfloord",
                "--state",
                state.path().to_str().unwrap(),
            ])),
            db: cluster.pool("postgres").await,
            events: tokio::sync::broadcast::channel(4).0,
            input: Arc::default(),
            permissions: tokio::sync::watch::channel(()).0,
            markdown: Arc::default(),
            access: Arc::new(std::sync::RwLock::new(Access {
                owner: LOCAL.into(),
                host: None,
                port: None,
                operators: false,
            })),
            harness: Arc::default(),
        };
        sqlx::migrate!().run(&app.db).await?;
        let project: Uuid = sqlx::query_scalar(
            "WITH p AS (INSERT INTO projects(path,name,mode,dev,verify)
                VALUES('/p','p','small','Local','') RETURNING id,machine_id)
             INSERT INTO project_environments(project_id,machine_id)
             SELECT id,machine_id FROM p RETURNING project_id",
        )
        .fetch_one(&app.db)
        .await?;
        for login in ["one@example.com", "two@example.com", "out@example.com"] {
            sqlx::query("INSERT INTO operators(login) VALUES($1)")
                .bind(login)
                .execute(&app.db)
                .await?;
            if !login.starts_with("out") {
                sqlx::query("INSERT INTO members(project_id,login,role) VALUES($1,$2,'user')")
                    .bind(project)
                    .bind(login)
                    .execute(&app.db)
                    .await?;
            }
        }
        let run = async |parent: Option<Uuid>| {
            sqlx::query_as::<_, (Uuid, Uuid)>(
                "WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                    VALUES($1,'one@example.com','x','DEV') RETURNING id)
                 INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,job_parent)
                 SELECT id,'build','x','','','complete',$2 FROM c RETURNING id,conversation_id",
            )
            .bind(project)
            .bind(parent)
            .fetch_one(&app.db)
            .await
        };
        let (first, origin) = run(None).await?;
        let (later, chat) = run(Some(first)).await?;
        let ear = |login: &str| Ear {
            app: app.clone(),
            login: login.into(),
            member: HashMap::new(),
        };
        let (mut one, mut two, mut out) = (
            ear("one@example.com"),
            ear("two@example.com"),
            ear("out@example.com"),
        );
        // A follow-up shows where the work began too.
        let work = one.frame(What::of(later), false).await.unwrap();
        let mut chats: Vec<Uuid> = serde_json::from_value(work["chats"].clone())?;
        chats.sort();
        let mut both = vec![origin, chat];
        both.sort();
        assert_eq!((chats, &work["about"]), (both, &json!("work")));
        assert_eq!(work["project"], json!(project));
        assert_eq!(
            two.frame(What::of(later), false).await,
            Some(json!({"project": project, "about": "work", "chats": []}))
        );
        // For one person, about something in another's chat: any of theirs.
        assert_eq!(
            two.frame(What::of(later), true).await,
            Some(json!({"project": project, "about": "work"}))
        );
        assert_eq!(
            one.frame(What::around(later), false).await,
            Some(json!({"project": project}))
        );
        for what in [What::of(later), What::around(later), What::project(project)] {
            assert_eq!(out.frame(what, false).await, None);
        }
        assert_eq!(
            out.frame(What::of(later).on(About::Queue), false).await,
            None
        );
        // An answer goes on for a mini-sprint, which another chat launched.
        let (ask, launching) = run(None).await?;
        let (mini, its) = run(None).await?;
        let (answered, goes_on) = run(None).await?;
        sqlx::query(
            "INSERT INTO launch_proposals(run_id,proposal,launched_run) VALUES($1,'{}',$2)",
        )
        .bind(ask)
        .bind(mini)
        .execute(&app.db)
        .await?;
        sqlx::query("UPDATE runs SET kind='ask',mini_return=$2 WHERE id=$1")
            .bind(answered)
            .bind(mini)
            .execute(&app.db)
            .await?;
        let work = one.frame(What::of(answered), true).await.unwrap();
        let mut chats: Vec<Uuid> = serde_json::from_value(work["chats"].clone())?;
        chats.sort();
        let mut all = vec![launching, its, goes_on];
        all.sort();
        assert_eq!(chats, all);
        // Its result, read in its own chat, goes from the launching one too.
        let result: Uuid =
            sqlx::query_scalar("SELECT id FROM unseen_results WHERE run_id=$1 AND kind='work'")
                .bind(mini)
                .fetch_one(&app.db)
                .await?;
        let mut events = app.events.subscribe();
        let read = crate::team::seen(
            State(app.clone()),
            Extension(auth::Operator("one@example.com".into())),
            axum::extract::Path(its),
            axum::Json(crate::team::Seen {
                results: vec![result],
            }),
        );
        assert!(read.await.is_ok());
        let Change::Private(_, what) = events.try_recv()? else {
            panic!("not for its owner alone");
        };
        assert_eq!(
            one.frame(what, true).await,
            Some(json!({"project": project, "about": "work"}))
        );
        // What happens to a sprint happens to the chats of its units too.
        let (sprint, _) = run(None).await?;
        sqlx::query("UPDATE runs SET kind='sprint' WHERE id=$1")
            .bind(sprint)
            .execute(&app.db)
            .await?;
        assert_eq!(
            one.frame(What::of(sprint), false).await,
            Some(json!({"project": project, "about": "work"}))
        );
        assert_eq!(out.frame(What::default(), false).await, Some(json!({})));
        let missing = What::of(Uuid::new_v4());
        assert_eq!(out.frame(missing, false).await, None);
        app.db.close().await;
        assert_eq!(out.frame(missing, false).await, Some(json!({})));
        assert_eq!(
            ear("out@example.com")
                .frame(What::project(project), false)
                .await,
            Some(json!({}))
        );
        Ok(())
    }
}
