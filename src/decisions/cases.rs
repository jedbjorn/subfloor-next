//! The cases of Spec #97 as fixtures (`cases.json`), and the one command that
//! sends them to the real Jev: `sf jev-cases`. Each request is built by the
//! code that builds it in the pass, from fixture text only, and each answer
//! is read by the same fixed lines. Nothing here reads or changes an entry,
//! writes a receipt or calls the writer model. The suites answer the same
//! fixtures from a loopback Jev with the scores the file holds.
use super::{
    jev,
    lines::{self, Scores},
    packets::{self, Around, Ask, Older, Stream, Streams, Subject},
};
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    denied,
};
use axum::{
    Json,
    extract::{Extension, State},
};
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Fixtures {
    streams: Vec<Stream>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    case: u32,
    kind: String,
    place: String,
    #[serde(default)]
    made_on: String,
    /// The person's current entries, by a name the steps use.
    #[serde(default)]
    entries: BTreeMap<String, Older>,
    new: Option<New>,
    record: Option<Record>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct New {
    line: String,
    #[serde(default)]
    around: Around,
}

#[derive(Deserialize)]
struct Record {
    text: String,
}

/// One request of a case, the scores the loopback Jev answers it with, and
/// the reading the case expects.
#[derive(Deserialize)]
struct Step {
    request: String,
    /// Request 1: "line" or "impact". Request 4: "home" or "related".
    #[serde(default)]
    ask: String,
    /// The line it is about, where that is not the case's new line: a
    /// reworded one, a combined one, one line of a long record.
    line: Option<String>,
    entry: Option<String>,
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    lines: Vec<String>,
    #[serde(default)]
    home: String,
    /// Request 6a: the record has no stream, so `project` is asked.
    #[serde(default)]
    project: bool,
    reads: String,
}

fn fixtures() -> Fixtures {
    serde_json::from_str(include_str!("cases.json")).expect("the cases")
}

impl Case {
    /// The entry the case is about, with what was said around it. For a
    /// line of a long record the record is what was said.
    fn subject(&self, step: &Step) -> Subject {
        let around = match (&self.new, &self.record) {
            (Some(new), _) => new.around.clone(),
            (None, Some(record)) => Around {
                said: vec![record.text.clone()],
                ..Default::default()
            },
            (None, None) => Around::default(),
        };
        let line = step
            .line
            .clone()
            .or_else(|| self.new.as_ref().map(|new| new.line.clone()));
        Subject {
            kind: self.kind.clone(),
            place: self.place.clone(),
            made_on: self.made_on.clone(),
            line: line.unwrap_or_default(),
            context: packets::context(&around),
        }
    }

    fn entry(&self, name: &str) -> Older {
        self.entries.get(name).cloned().unwrap_or_default()
    }

    /// A decision in a stream or without one yet is asked about the whole project.
    fn asks_project(&self) -> bool {
        self.kind == "decision" && self.place != "the whole project"
    }

    fn in_stream(&self) -> bool {
        self.place.starts_with("Stream #")
    }
}

/// The request of one step, as the pass builds it.
fn packet(all: &Fixtures, case: &Case, step: &Step) -> Value {
    let subject = case.subject(step);
    let record = case
        .record
        .as_ref()
        .map(|r| r.text.as_str())
        .unwrap_or_default();
    let inputs: Vec<Older> = step.inputs.iter().map(|name| case.entry(name)).collect();
    match (step.request.as_str(), step.ask.as_str()) {
        ("1", "line") => packets::request_1(&subject, Ask::Line),
        ("1", "impact") => packets::request_1(&subject, Ask::Impact),
        ("1", _) => packets::request_1(
            &subject,
            Ask::Entry {
                project: case.asks_project(),
            },
        ),
        ("2", _) => packets::request_2(
            &subject,
            &case.entry(step.entry.as_deref().unwrap_or_default()),
        ),
        ("3", _) => packets::request_3(&subject, &subject.line, &inputs),
        ("4", ask) => {
            let ask = if ask == "home" {
                Streams::Home
            } else {
                Streams::Related
            };
            let others: Vec<Stream> = all
                .streams
                .iter()
                .filter(|s| !step.home.starts_with(&format!("Stream #{} ", s.number)))
                .cloned()
                .collect();
            let pages = packets::request_4(&subject, &step.home, &others, ask);
            pages.into_iter().next().unwrap_or_default()
        }
        ("6a", _) => packets::request_6a(&case.place, record, &subject.line, step.project),
        _ => packets::request_6b(&case.place, record, &step.lines),
    }
}

fn passes(scores: &Scores) -> String {
    match lines::failed(scores).as_slice() {
        [] => "passes".to_owned(),
        failed => format!("fails: {}", failed.join(", ")),
    }
}

/// What the fixed lines make of the answers to one step.
fn reading(case: &Case, step: &Step, scores: &Scores) -> String {
    let score = |name: &str| scores.get(name).copied().unwrap_or_default();
    let by_stream = |prefix: &str| -> Vec<(i32, f64)> {
        scores
            .iter()
            .filter_map(|(q, s)| Some((q.strip_prefix(prefix)?.parse().ok()?, *s)))
            .collect()
    };
    match (step.request.as_str(), step.ask.as_str()) {
        ("1", "line") => format!("line {}", passes(scores)),
        ("1", "impact") => "ranked".to_owned(),
        ("1", _) => {
            if let Some(mark) = lines::mark(score("withdrawn"), score("later"), score("standing")) {
                return mark.replace('_', " ");
            }
            let standing = if lines::standing(score("standing")) {
                "standing"
            } else {
                "not standing"
            };
            let place = match (scores.get("project"), case.in_stream()) {
                (Some(p), true) if lines::widens(*p) => ", widened to the whole project",
                (Some(_), true) => ", stays in its stream",
                (Some(p), false) if lines::whole_project(*p) => ", stays for the whole project",
                (Some(_), false) => ", asks for its stream",
                (None, _) => "",
            };
            format!("no mark, line {}, {standing}{place}", passes(scores))
        }
        ("2", _) => lines::pair(score("same"), score("breaks"), score("left"), score("adds"))
            .name()
            .to_owned(),
        ("4", "home") => match lines::home(&by_stream("home_")) {
            Some(number) => format!("placed in Stream #{number}"),
            None => "stays for the whole project".to_owned(),
        },
        ("4", _) => {
            let related: Vec<String> = by_stream("affects_")
                .into_iter()
                .filter(|(_, score)| lines::affects(*score))
                .map(|(number, _)| format!("Stream #{number}"))
                .collect();
            match related.is_empty() {
                true => "related to none".to_owned(),
                false => format!("related: {}", related.join(", ")),
            }
        }
        ("6a", _) => {
            let place = match scores.get("project") {
                Some(p) if lines::whole_project(*p) => ", for the whole project",
                Some(_) => ", asks for its stream",
                None => "",
            };
            format!("{}{place}", passes(scores))
        }
        _ => passes(scores),
    }
}

/// The line an answer is compared with.
fn compared(request: &str, question: &str) -> String {
    let name = question.split('_').next().unwrap_or(question);
    let (yes, clear, no, one, there, wrong) = (
        lines::YES,
        lines::CLEARLY_YES,
        lines::CLEARLY_NO,
        lines::ONE_CASE,
        lines::THERE,
        lines::WRONG,
    );
    match (name, request) {
        ("captures" | "complete" | "kept", _) => format!("{there:.2} or more"),
        ("invents" | "stale", _) => format!("{wrong:.2} or less"),
        ("standing", _) => format!("{one:.2} or less, {yes:.2} or more"),
        ("project", "1") => format!("{clear:.2} in a stream, {yes:.2} without one"),
        ("impact", _) => "ranks only".to_owned(),
        ("same", _) => format!("{yes:.2}, {clear:.2}"),
        ("breaks", _) => format!("{no:.2}, {yes:.2}, {clear:.2}"),
        ("left" | "adds", _) => format!("{no:.2} or less"),
        _ => format!("{yes:.2} or more"),
    }
}

/// Every request of every case, in order.
fn requests(all: &Fixtures) -> Vec<(&Case, &Step, Value)> {
    all.cases
        .iter()
        .flat_map(|case| {
            case.steps
                .iter()
                .map(move |step| (case, step, packet(all, case, step)))
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Send {
    #[serde(default)]
    yes: bool,
}

/// How many requests the cases are, and with the owner's yes their answers
/// as one table: case, request, question, score, the line it is compared
/// with, the reading the code makes of it, and whether the case expects it.
pub(super) async fn run(
    State(_): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(send): Json<Send>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let all = fixtures();
    let sent = requests(&all);
    if !send.yes {
        return Ok(Json(json!({"requests": sent.len(), "sent": false})));
    }
    let packets: Vec<&Value> = sent.iter().map(|(_, _, packet)| packet).collect();
    let answers: Vec<_> = stream::iter(packets)
        .map(jev::yes_or_no)
        .buffered(4)
        .collect()
        .await;
    let mut table = String::from(
        "| Case | Request | Question | Score | Compared with | Reading | Expected | As expected |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    let mut as_expected = 0;
    for ((case, step, _), answer) in sent.iter().zip(&answers) {
        let (n, request, expected) = (case.case, &step.request, &step.reads);
        let scores = match answer {
            Ok(scores) => scores,
            Err(why) => {
                table += &format!(
                    "| {n} | {request} | | | | not answered: {} | {expected} | no |\n",
                    why.code()
                );
                continue;
            }
        };
        let reading = reading(case, step, scores);
        let ok = reading == *expected;
        as_expected += usize::from(ok);
        let mark = if ok { "yes" } else { "no" };
        for (question, score) in scores {
            let line = compared(request, question);
            table += &format!(
                "| {n} | {request} | {question} | {score:.2} | {line} | {reading} | {expected} | {mark} |\n"
            );
        }
    }
    Ok(Json(
        json!({"requests": sent.len(), "sent": true, "as_expected": as_expected, "table": table}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loopback Jev finds a step by the lines of its request, so no two
    /// steps may share them, and every case of the spec is here.
    #[test]
    fn the_cases_are_all_here_and_each_step_is_its_own() {
        let all = fixtures();
        let numbers: Vec<u32> = all.cases.iter().map(|c| c.case).collect();
        assert_eq!(numbers, (1..=23).collect::<Vec<_>>());
        let mut keys = std::collections::HashSet::new();
        for (case, step, packet) in requests(&all) {
            assert!(jev::fits(&packet), "case {}", case.case);
            let state = &packet["state"];
            let key = format!(
                "{} {} {} {} {} {}",
                step.request,
                step.ask,
                state["line"],
                state["new"]["line"],
                state["entry"]["line"],
                state["lines"]
            );
            assert!(keys.insert(key.clone()), "{key}");
        }
    }

    /// With the scores the file holds, every step reads as its case expects.
    #[test]
    fn every_case_reads_as_expected_from_its_fixture_scores() {
        let text: Value = serde_json::from_str(include_str!("cases.json")).unwrap();
        let all = fixtures();
        for (c, case) in all.cases.iter().enumerate() {
            for (s, step) in case.steps.iter().enumerate() {
                let packet = packet(&all, case, step);
                let fixture = text["cases"][c]["steps"][s]["scores"].as_object().unwrap();
                // Request 4 holds its scores by the stream's name.
                let scores: Scores = packet["questions"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|question| {
                        let by_name = question.split_once('_').and_then(|(_, n)| {
                            let stream = all.streams.iter().find(|x| x.number.to_string() == n)?;
                            fixture.get(&stream.name)
                        });
                        let score = by_name
                            .or_else(|| fixture.get(question))
                            .and_then(Value::as_f64);
                        (
                            question.clone(),
                            score.unwrap_or_else(|| panic!("case {} {question}", case.case)),
                        )
                    })
                    .collect();
                assert_eq!(
                    reading(case, step, &scores),
                    step.reads,
                    "case {} step {s}",
                    case.case
                );
            }
        }
    }
}
