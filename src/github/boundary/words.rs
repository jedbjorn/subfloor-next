//! The words a project's admins never want posted, each with an optional
//! stand-in. Only a signed-in admin reads or changes them. They reach no
//! prompt, log or error.
use super::private::{Known, StandIns};
use crate::{Api, App, api::access, auth::Operator, bad, changes::What, vault::detect};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Deserialize, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub(crate) struct Word {
    word: String,
    #[serde(default)]
    stand_in: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct List {
    words: Vec<Word>,
}

async fn list(db: &PgPool, project: Uuid) -> sqlx::Result<Vec<Word>> {
    sqlx::query_as("SELECT word,stand_in FROM github_words WHERE project_id=$1 ORDER BY word")
        .bind(project)
        .fetch_all(db)
        .await
}

/// As the check compares them, the longest first.
pub(super) async fn load(
    db: &PgPool,
    project: Uuid,
) -> sqlx::Result<Vec<(String, Option<String>)>> {
    Ok(compared(&list(db, project).await?))
}

/// The list by itself, for a name that has to stay the same whether or not
/// the repository is public now.
pub(crate) struct Words(Known);

impl Words {
    pub(crate) async fn load(db: &PgPool, project: Uuid) -> sqlx::Result<Self> {
        Ok(Self::of(load(db, project).await?))
    }

    /// Words in small letters, the longest first.
    pub(crate) fn of(words: Vec<(String, Option<String>)>) -> Self {
        Self(Known {
            words,
            ..Known::default()
        })
    }

    pub(crate) fn hold(&self, text: &str) -> bool {
        !self.0.find(text, &mut StandIns::default()).is_empty()
    }

    pub(crate) fn replaced(&self, text: &str) -> String {
        let mut out = String::new();
        let mut done = 0;
        for hit in self.0.find(text, &mut StandIns::default()) {
            out += &text[done..hit.range.start];
            out += &hit.stand_in;
            done = hit.range.end;
        }
        out + &text[done..]
    }
}

fn compared(words: &[Word]) -> Vec<(String, Option<String>)> {
    let mut words: Vec<_> = words
        .iter()
        .map(|w| (w.word.to_ascii_lowercase(), w.stand_in.clone()))
        .collect();
    words.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    words
}

pub(crate) async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, true).await?;
    Ok(Json(json!({"words": list(&app.db, project).await?})))
}

/// The whole list as it should be from now on.
pub(crate) async fn save(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(List { mut words }): Json<List>,
) -> Api {
    access(&app, project, &login, true).await?;
    for word in &mut words {
        word.word = word.word.trim().to_owned();
        word.stand_in = word
            .stand_in
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let texts = [Some(&word.word), word.stand_in.as_ref()];
        if texts
            .into_iter()
            .flatten()
            .any(|t| t.contains(char::is_control))
        {
            return Err(bad("Use one line for each word."));
        }
    }
    words.retain(|w| !w.word.is_empty());
    let check = Known {
        words: compared(&words),
        ..Known::default()
    };
    let held = |text: &str| !check.find(text, &mut StandIns::default()).is_empty();
    // Those the server makes itself count too.
    let own = "example@example.com server.example.ts.net /home/example \
        Subfloor Next <server@subfloornext.local> DEV 1 <dev1-example@subfloornext.local> \
        Co-authored-by: PLN 1 REV 1 ADM DevOps";
    if held(own) {
        return Err(bad(
            "That word is too common: Subfloor uses it in its own names and examples.",
        ));
    }
    if words
        .iter()
        .any(|w| held(w.stand_in.as_deref().unwrap_or("example")))
    {
        return Err(bad("“Write instead” can't contain a word from this list."));
    }
    let mut tx = app.db.begin().await?;
    let repository: Option<String> =
        sqlx::query_scalar("SELECT repository FROM github_projects WHERE project_id=$1")
            .bind(project)
            .fetch_optional(&mut *tx)
            .await?;
    let old: Vec<String> =
        sqlx::query_scalar("DELETE FROM github_words WHERE project_id=$1 RETURNING word")
            .bind(project)
            .fetch_all(&mut *tx)
            .await?;
    for word in &words {
        sqlx::query(
            "INSERT INTO github_words(project_id,word,stand_in) VALUES ($1,$2,$3)
             ON CONFLICT (project_id,word) DO UPDATE SET stand_in=$3",
        )
        .bind(project)
        .bind(&word.word)
        .bind(&word.stand_in)
        .execute(&mut *tx)
        .await?;
        // Listing a word takes back that it was allowed once.
        if let Some(repository) = &repository
            && !old.contains(&word.word)
        {
            sqlx::query("DELETE FROM github_allowed WHERE repository=lower($1) AND digest=$2")
                .bind(repository)
                .bind(detect::allow_digest(
                    repository,
                    &word.word.to_ascii_lowercase(),
                ))
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    app.changed_in(What::project(project).on(crate::changes::About::Github));
    Ok(Json(json!({"words": list(&app.db, project).await?})))
}
