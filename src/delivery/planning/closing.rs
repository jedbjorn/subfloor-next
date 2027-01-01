//! What PLN marks when it concludes: `sc conclude`.
use super::*;
use crate::marks::{Args, Landing, Mark};
use sqlx::PgConnection;

#[derive(Serialize, Deserialize, Default)]
pub(in crate::delivery) struct Closing {
    pub(super) summary: String,
    pub(super) guide: String,
    /// What of the card is not built. Empty: nothing.
    pub(super) left: Option<String>,
    pub(super) flags: Vec<flags::Settled>,
    /// PLN speaks for the Roadmap card here.
    card: bool,
    /// The flags it was shown.
    open: Vec<i32>,
    /// This command settled the last of `flags`.
    #[serde(skip)]
    settled: bool,
}

impl Closing {
    pub(in crate::delivery) fn new(card: bool, open: Vec<i32>) -> Self {
        Self {
            card,
            open,
            ..Self::default()
        }
    }

    pub(super) fn of_mini(
        summary: String,
        left: Option<String>,
        flags: Vec<flags::Settled>,
    ) -> Self {
        Self {
            summary,
            left,
            flags,
            ..Self::default()
        }
    }

    /// One text can stand for both where the person accepts that.
    pub(in crate::delivery) fn acceptable(&self) -> bool {
        !self.summary.is_empty() || !self.guide.is_empty()
    }

    pub(super) fn accepted(mut self) -> Self {
        if self.guide.is_empty() {
            self.guide = self.summary.clone();
        } else if self.summary.is_empty() {
            self.summary = self.guide.clone();
        }
        self
    }
}

impl Mark for Closing {
    const WORD: &'static str = "conclude";
    const HELP: &'static str = r#"sc conclude summary "TEXT"      what was delivered, for the person who runs the work
sc conclude guide --file PATH   the guide in Markdown (or - for standard input)
sc conclude built               the card's whole spec is built now
sc conclude left "TEXT"         what of the card's spec is still not built, in one line
sc conclude flag NUMBER --closed "PROOF" | --feature NUMBER | --stream NUMBER
Marking a part again replaces it."#;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "summary" => {
                self.summary = args.text("the summary")?;
                Ok("Summary saved.".into())
            }
            "guide" => {
                self.guide = args.document("guide")?;
                Ok("Guide saved.".into())
            }
            word @ ("built" | "left") => {
                if !self.card {
                    return Err("This work has no card to speak for. Leave it out.".into());
                }
                self.left = Some(match word {
                    "left" => card::kept(args.text("what is not built")?)?,
                    _ => String::new(),
                });
                Ok("Saved for the card.".into())
            }
            "flag" => {
                let closed = args.option("closed")?;
                if let Some(proof) = &closed {
                    crate::receipt::fits(proof, flags::PROOF, "the proof")?;
                }
                let place = |text: Option<String>| match text {
                    Some(n) => n.trim_start_matches('#').parse().map(Some),
                    None => Ok(None),
                };
                let feature = args.option("feature")?;
                let stream = args.option("stream")?;
                let given = [&closed, &feature, &stream].into_iter().flatten().count();
                if given != 1 {
                    return Err("Give one of --closed, --feature or --stream.".into());
                }
                let number = args.text("the flag’s number")?;
                let number = number.trim_start_matches('#').parse().ok();
                let number = number
                    .filter(|n| self.open.contains(n))
                    .ok_or("Name one of the open flags you were shown by its number.")?;
                let number_only = |_| "Give the feature or stream by its number.";
                let settled = flags::Settled {
                    number,
                    closed,
                    feature: place(feature).map_err(number_only)?,
                    stream: place(stream).map_err(number_only)?,
                };
                self.flags.retain(|f| f.number != number);
                let when = "when the work concludes";
                let said = match (&settled.closed, settled.feature, settled.stream) {
                    (Some(_), ..) => format!("Flag #{number} is closed {when}."),
                    (_, Some(n), _) => format!("Flag #{number} moves to Feature #{n} {when}."),
                    (_, _, n) => format!(
                        "Flag #{number} moves to Stream #{} {when}.",
                        n.unwrap_or_default()
                    ),
                };
                self.flags.push(settled);
                self.settled = true;
                Ok(said)
            }
            other => Err(format!("sc conclude has no “{other}”.")),
        }
    }

    fn land<'a>(&'a mut self, db: &'a mut PgConnection, run: Uuid) -> Landing<'a> {
        Box::pin(async move {
            let Some(flag) = self.flags.last().filter(|_| self.settled) else {
                return Ok(Ok(String::new()));
            };
            let (open, feature, stream) = sqlx::query_as::<_, (bool, bool, bool)>(
                "WITH here AS (SELECT c.project_id AS id FROM runs r LEFT JOIN runs p ON p.id=r.parent_run
                    JOIN conversations c ON c.id=coalesce(r.conversation_id,p.conversation_id) WHERE r.id=$1)
                 SELECT EXISTS(SELECT FROM flags f JOIN flag_numbers n ON n.flag_id=f.id
                        WHERE n.project_id=here.id AND n.number=$2 AND NOT f.resolved),
                    $3::int IS NULL OR EXISTS(SELECT FROM feature_numbers WHERE project_id=here.id AND number=$3),
                    $4::int IS NULL OR EXISTS(SELECT FROM stream_numbers WHERE project_id=here.id AND number=$4)
                 FROM here",
            )
            .bind(run)
            .bind(flag.number)
            .bind(flag.feature)
            .bind(flag.stream)
            .fetch_one(db)
            .await?;
            let gone = |what: &str, n: Option<i32>| {
                format!(
                    "There is no {what} #{} in this project.",
                    n.unwrap_or_default()
                )
            };
            Ok(match (open, feature, stream) {
                (false, ..) => Err(format!("Flag #{} is closed already.", flag.number)),
                (_, false, _) => Err(gone("feature", flag.feature)),
                (.., false) => Err(gone("stream", flag.stream)),
                _ => Ok(String::new()),
            })
        })
    }

    fn missing(&self) -> Option<String> {
        let parts = [
            (self.summary.is_empty(), "the summary (sc conclude summary)"),
            (self.guide.is_empty(), "the guide (sc conclude guide)"),
            (
                self.card && self.left.is_none(),
                "whether the card’s spec is built (sc conclude built, or left)",
            ),
        ];
        let missing: Vec<_> = parts.iter().filter(|p| p.0).map(|p| p.1).collect();
        (!missing.is_empty()).then(|| {
            format!(
                "Your conclusion is saved, but without {}.",
                missing.join(" and ")
            )
        })
    }

    fn given(&self) -> String {
        let mut parts = Vec::new();
        for (name, text) in [("the summary", &self.summary), ("the guide", &self.guide)] {
            if !text.is_empty() {
                parts.push(format!("{name} {}", json!(text)));
            }
        }
        if let Some(left) = &self.left {
            parts.push(format!("left of the card {}", json!(left)));
        }
        parts.extend(self.flags.iter().map(|f| format!("Flag #{}", f.number)));
        parts.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_is_kept_and_only_the_missing_one_is_asked_for() {
        let mut done = Closing::new(true, vec![12]);
        let mut mark =
            |words: &[&str]| done.take(&mut Args::new(words.iter().map(|w| w.to_string())));
        mark(&["guide", "# How it adds"]).unwrap();
        assert!(mark(&["flag", "13", "--closed", "Gone"]).is_err());
        assert!(mark(&["flag", "12", "--closed", "Gone", "--stream", "2"]).is_err());
        mark(&["flag", "#12", "--stream", "2"]).unwrap();
        mark(&["left", "The export"]).unwrap();
        let missing = done.missing().unwrap();
        assert!(missing.contains("the summary") && !missing.contains("the guide"));
        assert!(done.acceptable() && done.accepted().summary == "# How it adds");
    }
    #[tokio::test]
    async fn a_flag_is_looked_up_when_it_is_settled() {
        use crate::test_db::Cluster;
        let Some(cluster) = Cluster::start() else {
            eprintln!("closing tests skipped: PostgreSQL server tools are not installed");
            return;
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await.unwrap();
        let [project, chat, run, step] = std::array::from_fn(|_| Uuid::new_v4());
        sqlx::raw_sql(&format!(
            "ALTER TABLE projects DROP CONSTRAINT active_assignment;
             INSERT INTO operators(login) VALUES('ann');
             INSERT INTO projects(id,path,name,mode,dev,verify) VALUES('{project}','/nowhere/p','p','small','true','true');
             INSERT INTO streams(project_id,name) VALUES('{project}','Own');
             INSERT INTO flags(project_id,title,body) VALUES('{project}','One',''),('{project}','Two','');
             UPDATE flags SET resolved=true WHERE title='Two';
             INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{chat}','{project}','ann','PLN','chat');
             INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status,delivery) VALUES('{run}','{chat}','build','x','true','true','running','{{}}');
             INSERT INTO runs(id,parent_run,kind,prompt,dev,verify,status,step) VALUES('{step}','{run}','step','x','true','true','running','conclude')"
        ))
        .execute(&db)
        .await
        .unwrap();
        let open: i32 = sqlx::query_scalar(
            "SELECT n.number FROM flag_numbers n JOIN flags f ON f.id=n.flag_id WHERE NOT f.resolved",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let shut = 3 - open;
        let app = crate::test_db::app(db.clone());
        let grant = crate::marks::Grant::new(&app, step)
            .may(Closing::new(false, vec![1, 2]), "")
            .await
            .unwrap();
        let mark = async |words: String| {
            let words = words.split(' ').map(str::to_owned).collect();
            grant.run(words).await
        };
        assert_eq!(
            mark(format!("conclude flag {open} --stream 1"))
                .await
                .unwrap(),
            format!("Flag #{open} moves to Stream #1 when the work concludes.")
        );
        for (words, why) in [
            (
                format!("conclude flag {open} --stream 7"),
                "There is no stream #7".to_owned(),
            ),
            (
                format!("conclude flag {open} --feature 1"),
                "There is no feature #1".to_owned(),
            ),
            (
                format!("conclude flag {shut} --closed Done"),
                format!("Flag #{shut} is closed already."),
            ),
        ] {
            let said = mark(words).await.unwrap_err();
            assert!(said.starts_with(&why), "{said}");
        }
        // What was refused changed nothing.
        let kept: Closing = grant.read().await.unwrap();
        assert!(kept.flags.len() == 1 && kept.flags[0].stream == Some(1));

        // Closed meanwhile: the end says so.
        sqlx::query("UPDATE flags SET resolved=true")
            .execute(&db)
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        let left = flags::settle(&mut tx, run, &kept.flags).await.unwrap();
        assert!(left.len() == 1 && left[0].0 == format!("Flag #{open}"));
    }
}
