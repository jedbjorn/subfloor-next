//! Approve for me on OpenCode: a permission request for editing work (its
//! built-in asks) goes to the person in Check in. OpenCode 2.6.3 ends the
//! prompt when a call is refused, so a refusal is followed by one more
//! prompt that says what the person decided.
use crate::{
    held,
    runner::{Job, approval, process::Interactive},
};
use anyhow::{Result, bail};
use serde_json::{Value, json};

const MOST_ASKED: usize = 1000;

#[derive(Default)]
pub(super) struct Approvals<'a> {
    waiting: Option<Waiting<'a>>,
    asked: usize,
    /// What was refused: the next prompt tells OpenCode.
    pub refused: Option<String>,
}

struct Waiting<'a> {
    id: Value,
    allow: String,
    reject: String,
    what: String,
    reply: held::Pending<'a>,
}

fn option(params: &Value, kind: &str) -> Option<String> {
    params["options"]
        .as_array()?
        .iter()
        .find(|o| o["kind"] == kind)?["optionId"]
        .as_str()
        .map(str::to_owned)
}

/// What the call wants to do, as the person sees it.
fn wanted(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or("a tool");
    let input = &call["rawInput"];
    match input["command"].as_str() {
        Some(command) if name == "shell" => command.to_owned(),
        _ => {
            let detail = call["title"].as_str().unwrap_or_default();
            format!("{name} {detail}").trim().to_owned()
        }
    }
}

fn answer(option: &str) -> Value {
    json!({"outcome":{"outcome":"selected","optionId":option}})
}

impl<'a> Approvals<'a> {
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// One `session/request_permission` on an editing turn. `busy`: the
    /// person is answering something else of this turn.
    pub async fn request(
        &mut self,
        cli: &mut Interactive,
        job: &'a Job,
        frame: &Value,
        sid: &str,
        busy: bool,
    ) -> Result<()> {
        let params = &frame["params"];
        let id = frame["id"].clone();
        let (Some(allow), Some(reject)) =
            (option(params, "allow_once"), option(params, "reject_once"))
        else {
            bail!(
                "OpenCode asked for something Subfloor cannot show. Tell it how to go on in chat."
            );
        };
        let call = &params["toolCall"];
        let what = wanted(call);
        let key = call["toolCallId"].as_str().unwrap_or_default().to_owned();
        if params["sessionId"] == sid
            && self.waiting.is_none()
            && !busy
            && self.asked < MOST_ASKED
            && !key.is_empty()
            && let Some(reply) = approval::ask(job, sid, &key, "OpenCode", &what, None).await?
        {
            self.asked += 1;
            self.waiting = Some(Waiting {
                id,
                allow,
                reject,
                what,
                reply,
            });
            return Ok(());
        }
        self.refused = Some(what);
        cli.send(&json!({"jsonrpc":"2.0","id":id,"result":answer(&reject)}))
            .await
    }

    pub async fn reply(&mut self) -> Result<held::Reply> {
        self.waiting.as_mut().unwrap().reply.as_mut().await
    }

    pub async fn send(
        &mut self,
        cli: &mut Interactive,
        job: &Job,
        reply: held::Reply,
    ) -> Result<()> {
        let waiting = self.waiting.take().unwrap();
        let chosen = if approval::allowed(&reply) {
            &waiting.allow
        } else {
            self.refused = Some(waiting.what.clone());
            &waiting.reject
        };
        cli.send(&json!({"jsonrpc":"2.0","id":waiting.id,"result":answer(chosen)}))
            .await?;
        reply.sent(job).await
    }

    /// The prompt ended: no answer is awaited any more.
    pub async fn withdraw(&mut self, job: &Job) -> Result<()> {
        if self.waiting.take().is_some() {
            held::withdraw(job).await?;
        }
        Ok(())
    }

    /// The next prompt after a refusal ended the last one. A review never
    /// asks the person, so nobody is said to have refused.
    pub fn follow_up(&mut self, job: &Job) -> Option<String> {
        self.refused.take().map(|what| {
            let who = if approval::offered(job) {
                "The person did not allow this in Check in"
            } else {
                "This is not allowed here"
            };
            format!(
                "{who}: {what}\nDo not run it or work around it. Finish what you can without it and say what is left."
            )
        })
    }
}

#[test]
fn a_shell_call_shows_its_command_and_others_their_title() {
    let shell = json!({"name":"shell","title":"ls","rawInput":{"command":"ls -la"}});
    assert_eq!(wanted(&shell), "ls -la");
    let outside = json!({"name":"external_directory","title":"/etc","rawInput":{}});
    assert_eq!(wanted(&outside), "external_directory /etc");
    let params = json!({"options":[{"optionId":"once","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]});
    assert_eq!(option(&params, "reject_once").as_deref(), Some("no"));
    assert!(option(&json!({"options":[]}), "allow_once").is_none());
}

#[test]
fn a_review_is_not_told_that_a_person_refused() {
    let mut review = crate::runner::test_job("review", "opencode", false);
    review.commands = crate::commands::Mode::Approve;
    let mut approvals = Approvals {
        refused: Some("external_directory /etc".into()),
        ..Default::default()
    };
    let text = approvals.follow_up(&review).unwrap();
    assert!(text.starts_with("This is not allowed here: external_directory /etc\n"));
    assert!(approvals.follow_up(&review).is_none());
}
