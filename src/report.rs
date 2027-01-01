//! A read-only view of committed sprint and mini-sprint receipts. Scripts, prompts,
//! working paths, provider sessions and private chat context stay out of it.
use crate::{Api, App, auth::Operator, missing, outputs, progress};
use axum::{
    extract::{Extension, Path, Query, State},
    http::header,
    response::{Html, IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Options {
    #[serde(default)]
    download: bool,
}

#[derive(sqlx::FromRow)]
struct Media {
    id: Uuid,
    round: i32,
    mime: String,
    /// None while the work on its feature goes on.
    expires: Option<String>,
    expired: bool,
    moved: bool,
    bytes: Option<Vec<u8>>,
}

pub async fn open(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Query(Options { download }): Query<Options>,
) -> Api<Response> {
    let run = progress::project(
        sqlx::query_scalar(include_str!("report.sql"))
            .bind(id)
            .bind(&login)
            .fetch_one(&app.db)
            .await?,
    );
    let delivery = &run["delivery"];
    let rounds = delivery["rounds"].as_array().ok_or_else(missing)?;
    if text(&delivery["conclusion"]["summary"]).trim().is_empty() || !reviewed(delivery, rounds) {
        return Err(missing());
    }
    // Only the files attested for this exact round are eligible. No developer
    // attachments, no reliance on filenames alone and no second durable copy.
    let media = sqlx::query_as::<_, Media>(
        "SELECT o.id,o.drive_round AS round,o.mime,o.kept_at IS NULL AND o.expires_at<=now() AS expired,
            to_char(nullif(o.expires_at,'infinity') AT TIME ZONE 'UTC','DD Mon YYYY HH24:MI \"UTC\"') AS expires,
            o.moved_to IS NOT NULL AS moved,
            CASE WHEN $3 AND (o.kept_at IS NOT NULL OR o.expires_at>now()) THEN o.bytes END AS bytes
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN outputs o ON o.run_id=r.id,
         jsonb_array_elements(r.delivery->'rounds') WITH ORDINALITY AS attempt(item,n),
         jsonb_array_elements(attempt.item#>'{drive,proofs}') AS proof
         WHERE r.id=$1 AND c.owner_login=$2 AND o.drive_round=attempt.n
            AND o.id::text=proof->>'id' AND o.name=proof->>'name' AND o.kind=proof->>'kind'
            AND ((o.kept_at IS NULL AND o.expires_at<=now()) OR encode(sha256(o.bytes),'hex')=proof->>'sha256')",
    )
    .bind(id)
    .bind(&login)
    .bind(download)
    .fetch_all(&app.db)
    .await?;
    let policy = if download {
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; media-src data:; form-action 'none'; base-uri 'none'"
    } else {
        "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; media-src 'self'; form-action 'none'; base-uri 'none'"
    };
    let report = Report {
        id,
        run: &run,
        download,
        media: &media,
    };
    let html = report.render(policy, rounds);
    let disposition = if download {
        format!(
            "attachment; filename=\"subfloor-{}-{id}.html\"",
            report.noun()
        )
    } else {
        "inline".into()
    };
    Ok((
        [
            (
                header::CONTENT_SECURITY_POLICY,
                format!("{policy}; frame-ancestors 'none'"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Html(html),
    )
        .into_response())
}

/// REV approved the whole candidate, or each unit that had its own.
fn reviewed(delivery: &Value, rounds: &[Value]) -> bool {
    let one_branch = delivery["flow"].is_u64();
    if !delivery["parts"].is_null() && !one_branch {
        return items(&delivery["parts"]).iter().all(|p| {
            p["kind"] == "report" || (p["last"]["verdict"] == "approved" && sound(&p["last"]))
        });
    }
    let Some((last, previous)) = rounds.split_last() else {
        return false;
    };
    last["verdict"] == "approved"
        && (!delivery["parts"].is_null() || unit_chain(delivery, &rounds[0]["tree"]))
        // Approved work also goes back: it failed when it was used, a check
        // failed on GitHub or the default branch moved.
        && (one_branch || previous.iter().all(|r| r["verdict"] == "changes_requested"))
        && sound(last)
        && !last["reviewer"].is_null()
        && ["base", "tree", "evidence"]
            .iter()
            .all(|k| !text(&last[k]).trim().is_empty())
        && text(&last["gaps"]).trim().is_empty()
        && (delivery["live_drive"] != true || last["drive"]["passed"] == true)
}

/// Whether a round's check passed, or REV judged that its failure is not
/// from this change.
fn sound(round: &Value) -> bool {
    round["check"] == "passed"
        || (round["check"] == "failed" && !text(&round["unrelated"]["why"]).trim().is_empty())
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

// Unit checkpoints describe the original candidate. A later repair has its
// own receipt and must never be attributed to the last DEV work unit.
fn unit_chain(delivery: &Value, candidate: &Value) -> bool {
    let units = progress::ordered_units(delivery);
    if units.is_empty() {
        return true;
    }
    let mut tree = &delivery["plan"]["tree"];
    for unit in units {
        if unit["state"] != "done"
            || text(tree).is_empty()
            || unit["before"] != *tree
            || text(&unit["after"]).is_empty()
            || (unit["kind"] == "report" && unit["after"] != *tree)
        {
            return false;
        }
        tree = &unit["after"];
    }
    tree == candidate
}

// Always render free text as text. This includes author names, project titles,
// filenames, raw output, Markdown in the spec and every field from a model.
fn escape(v: &Value) -> String {
    html_text(text(v))
}

fn escaped_label(v: &Value) -> String {
    html_text(&crate::labels::single_line(text(v)))
}

fn html_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn agent(v: &Value) -> String {
    ["provider", "model", "effort"]
        .iter()
        .filter(|key| v[**key].is_string())
        .map(|key| escape(&v[*key]))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Why a step did not run on the preset's first choice, in two or three
/// words. Nothing when it did.
fn why(reason: &Value) -> &'static str {
    match reason.as_str().unwrap_or_default() {
        "fallback after limit" => "fallback after limit",
        "switched by you" => "switched by you",
        "switched by planner" => "switched by planner",
        r if r.contains("Using your fallback") => "fallback at 90%",
        r if r.contains(", the next ") && r.contains("usage or more") => "fallback at 90%",
        r if r.contains(", the next ") => "fallback",
        _ => "",
    }
}

/// The model that ran a step, and why when it was not the preset's first.
fn ran(lead: &Value, reason: &Value) -> String {
    match why(reason) {
        "" => agent(lead),
        short => format!("{} ({short})", agent(lead)),
    }
}

fn elapsed(seconds: f64) -> String {
    // Keep the measured milliseconds. Rounding near a boundary could make
    // a late finish look identical to the upper bound.
    let ms = (seconds * 1000.).round() as u64;
    let minutes = ms / 60_000;
    let rest = (ms % 60_000) as f64 / 1000.;
    match (minutes, rest) {
        (0, _) => format!("{rest} s"),
        (_, 0.) => format!("{minutes} min"),
        _ => format!("{minutes} min {rest} s"),
    }
}

fn duration(clock: &Value) -> String {
    match (clock["started_ms"].as_i64(), clock["ended_ms"].as_i64()) {
        (Some(start), Some(end)) if end > start && clock["interrupted"] != true => {
            let wait = clock["wait_ms"].as_i64().unwrap_or_default();
            elapsed((end - start - wait) as f64 / 1000.)
        }
        _ => "Unavailable".to_owned(),
    }
}

fn answer_wait(clock: &Value) -> String {
    clock["wait_ms"].as_u64().map_or_else(String::new, |ms| {
        format!("{} waiting for answers", elapsed(ms as f64 / 1000.))
    })
}

fn work_units(html: &mut String, delivery: &Value, clock: &Value) {
    let units = progress::ordered_units(delivery);
    if units.is_empty() {
        return;
    }
    *html += &format!(
        r##"<section class="units"><h2>DEV work units <span>· {} of {} authorized</span></h2>
<p class="note">Shown in execution order with PLN’s original unit numbers. <a href="#round-1">Round 1</a> covers the combined candidate.</p>"##,
        units.len(),
        delivery["max_units"].as_u64().unwrap_or(units.len() as u64)
    );
    for unit in &units {
        let id = unit["id"].as_u64().unwrap_or_default();
        let kind = if unit["kind"] == "report" {
            "Read-only report"
        } else {
            "Build"
        };
        let needs = items(&unit["requires"])
            .iter()
            .filter_map(Value::as_u64)
            .map(|n| {
                let title = units
                    .iter()
                    .find(|other| other["id"] == n)
                    .map(|other| escaped_label(&other["title"]))
                    .unwrap_or_else(|| "Title unavailable".into());
                format!("Unit {n} · {title}")
            })
            .collect::<Vec<_>>();
        let dependencies = if needs.is_empty() {
            "No prerequisites".to_owned()
        } else {
            format!("Requires {}", needs.join(", "))
        };
        let step = items(&clock["steps"])
            .iter()
            .find(|step| step["unit"] == id)
            .unwrap_or(unit);
        let mut time = duration(step);
        if step["wait_ms"].is_number() {
            time += &format!(" AI time · {}", answer_wait(step));
        }
        *html += &format!(
            r#"<div class="unit"><h3>Unit {id} · {}</h3>
<div class="note">{kind} · {dependencies} · {} · {}</div>
<p><b>PLN task</b> · {}</p>"#,
            escaped_label(&unit["title"]),
            time,
            ran(&unit["developer"], &unit["route_reason"]),
            escape(&unit["task"])
        );
        if !text(&unit["summary"]).is_empty() {
            *html += &format!("<p><b>DEV summary</b> · {}</p>", escape(&unit["summary"]));
        }
        if !text(&unit["route_reason"]).is_empty() {
            *html += &format!(
                "<p class='note'>Model route · {}</p>",
                escape(&unit["route_reason"])
            );
        }
        let before = escape(&unit["before"]);
        if unit["before"] == unit["after"] {
            *html += &format!(r#"<div class="note">Tree unchanged <code>{before}</code></div>"#);
        } else {
            *html += &format!(
                r#"<div class="note trees"><span>Tree before <code>{before}</code></span>
<span>Tree after <code>{}</code></span></div>"#,
                escape(&unit["after"])
            );
        }
        *html += "</div>";
    }
    *html += "</section>";
}

/// The totals of a sprint whose units each had a pull request.
fn part_totals(html: &mut String, parts: &[Value]) {
    let built = parts.iter().filter(|p| p["kind"] != "report");
    let count = built.clone().count();
    let reviews: u64 = built.filter_map(|p| p["rounds"].as_u64()).sum();
    *html += &format!(
        r#"<dl><div><dt>Units</dt><dd>{}</dd></div>
<div><dt>Pull requests</dt><dd>{}</dd></div>
<div><dt>Reviews</dt><dd>{reviews}</dd></div>
<div><dt>Repairs</dt><dd>{}</dd></div></dl></section>"#,
        parts.len(),
        parts.iter().filter(|p| p["number"].is_u64()).count(),
        reviews.saturating_sub(count as u64)
    );
}

/// The units of a sprint that ran side by side, each as REV approved it.
fn parts(html: &mut String, delivery: &Value) {
    *html += r#"<section class="units"><h2>DEV work units</h2>"#;
    for kept in items(&delivery["kept"]) {
        *html += &format!(
            r#"<div class="unit"><h3>{}</h3><div class="note">Kept from Sprint #{}</div><p><b>DEV summary</b> · {}</p></div>"#,
            escaped_label(&kept["title"]),
            delivery["linked"].as_u64().unwrap_or_default(),
            escape(&kept["summary"])
        );
    }
    for part in items(&delivery["parts"]) {
        let last = &part["last"];
        let mut about = vec![
            if part["kind"] == "report" {
                "Read-only report"
            } else {
                "Build"
            }
            .to_owned(),
        ];
        if part["left_out"] == true {
            about.push("Left out on your word".into());
        }
        if let Some(number) = part["number"].as_u64() {
            about.push(format!("{}#{number}", escape(&part["repository"])));
        }
        match part["rounds"].as_u64() {
            Some(1) => about.push("1 review round".into()),
            Some(rounds) => about.push(format!("{rounds} review rounds")),
            None => {}
        }
        let needs: Vec<_> = items(&part["requires"])
            .iter()
            .filter_map(Value::as_u64)
            .map(|n| n.to_string())
            .collect();
        if !needs.is_empty() {
            about.push(format!("After unit {}", needs.join(", ")));
        }
        *html += &format!(
            r#"<div class="unit"><h3>Unit {} · {}</h3><div class="note">{}</div><p><b>PLN task</b> · {}</p>"#,
            part["unit"].as_u64().unwrap_or_default(),
            escaped_label(&part["title"]),
            about.join(" · "),
            escape(&part["task"])
        );
        if !text(&part["summary"]).is_empty() {
            *html += &format!("<p><b>DEV summary</b> · {}</p>", escape(&part["summary"]));
        }
        if !last.is_null() {
            *html += &format!(
                r#"<p><b>REV approved</b> · {}</p><div class="note"><b>DEV</b> {} &nbsp; <b>REV</b> {}<br>
Tree <code>{}</code></div>"#,
                escape(&last["evidence"]),
                ran(&last["developer"], &last["dev_route_reason"]),
                ran(&last["reviewer"], &last["route_reason"]),
                escape(&last["tree"])
            );
        }
        liberties(html, part);
        *html += "</div>";
    }
    *html += "</section>";
}

// Both forecasts are frozen by the host. Each carries its own start and
// measured interval. Never substitute total elapsed time for the PLN interval.
/// The liberties YOLO work took, as the check marked them.
fn liberties(html: &mut String, delivery: &Value) {
    // Without YOLO, only choices made after a missed question are listed.
    if delivery["yolo"] != true && delivery["liberties"].is_null() {
        return;
    }
    let report = &delivery["liberties"];
    *html += r#"<section class="liberties"><h2>Liberties taken</h2>"#;
    if report["checked"] != true {
        *html += &format!("<p class=\"note\">{}</p>", escape(&report["skipped"]));
    }
    let list = items(&report["items"]);
    if list.is_empty() {
        *html += "<p>None. The team took no liberties beyond the request.</p>";
    }
    for item in list {
        let mark = match text(&item["mark"]) {
            "confirmed" => "Confirmed in code",
            "not_found" => "Not found in code",
            "undeclared" => "Found, not declared",
            "host" => "Recorded by the host",
            _ => "Not checked",
        };
        let place = if item["where"].is_string() {
            format!(" · <code>{}</code>", escape(&item["where"]))
        } else {
            String::new()
        };
        let more: String = [("Variance", "variance"), ("Leaned on", "decision")]
            .iter()
            .filter(|(_, key)| item[key].is_string())
            .map(|(label, key)| {
                format!(
                    "<br><span class=\"note\">{label}: {}</span>",
                    escape(&item[key])
                )
            })
            .collect();
        *html += &format!(
            "<p><strong>{mark}</strong> · {}{place}<br><span class=\"note\">{} · {}</span>{more}</p>",
            escape(&item["what"]),
            escape(&item["by"]),
            escape(if item["note"].is_string() {
                &item["note"]
            } else {
                &item["why"]
            })
        );
    }
    *html += "</section>";
}

fn comparison(label: &str, forecast: &Value) -> String {
    let (Some(low), Some(high)) = (
        forecast["low_seconds"].as_f64(),
        forecast["high_seconds"].as_f64(),
    ) else {
        return format!(
            r#"<tr><th scope="row">{label}</th><td colspan="3">No estimate recorded</td></tr>"#
        );
    };
    let range = if low == high {
        elapsed(low)
    } else if high < 60. {
        format!("{low}–{high} s")
    } else if low % 60. == 0. && high % 60. == 0. {
        format!("{}–{} min", low / 60., high / 60.)
    } else {
        format!("{}–{}", elapsed(low), elapsed(high))
    };
    let mut row = format!(r#"<tr><th scope="row">{label}</th><td>{range}</td>"#);
    let result = match text(&forecast["result"]) {
        "early" => Some(("early", "Early")),
        "within" => Some(("passed", "In range")),
        "late" => Some(("failed", "Late")),
        _ => None,
    };
    if let (Some(actual), Some((class, verdict))) = (forecast["actual_seconds"].as_f64(), result) {
        let wait = if forecast["wait_ms"].is_number() {
            format!("<small>{}</small>", answer_wait(forecast))
        } else {
            String::new()
        };
        row += &format!(
            r#"<td>{}{wait}</td><td><b class="{class}">{verdict}</b></td></tr>"#,
            elapsed(actual)
        );
    } else {
        row += r#"<td colspan="2">Timing unavailable</td></tr>"#;
    }
    row
}

fn timing(clock: &Value, mini: bool) -> String {
    let history = &clock["initial"];
    let planner = &clock["planner"];
    let samples = clock["samples"].as_u64().unwrap_or_default();
    let sparse = if (1..progress::MIN_SAMPLES as u64).contains(&samples) {
        format!(
            "Too little history · {samples} of {} comparable runs",
            progress::MIN_SAMPLES
        )
    } else {
        String::new()
    };
    if history.is_null() && planner.is_null() {
        let kinds = if mini {
            "historical"
        } else {
            "historical or PLN"
        };
        return format!("<p class='note'>No {kinds} estimates recorded. {sparse}</p>");
    }
    let mut source = "History · From start".to_string();
    if let Some(samples) = history["samples"].as_u64() {
        let routes = if history["mixed_routes"] == true {
            " · Across model routes"
        } else {
            ""
        };
        source += &format!("<small>{samples} runs{routes}</small>");
    } else if !sparse.is_empty() {
        source += &format!("<small>{sparse}</small>");
    }
    format!(
        r#"<table class="timing"><thead><tr><th scope="col">AI execution time</th>
<th scope="col">Estimate</th><th scope="col">Actual</th><th scope="col">Result</th></tr></thead>
<tbody>{}{}</tbody></table>"#,
        comparison(&source, history),
        if mini {
            String::new()
        } else {
            comparison("PLN · After planning", planner)
        }
    )
}

// A later edit to a mutable guide or flag must not relabel an old review.
fn reference(kind: &str, number: &Value, title: &Value) -> String {
    let number = number
        .as_u64()
        .map(|n| format!(" #{n}"))
        .unwrap_or_default();
    let title = if text(title).is_empty() {
        "Original title unavailable".into()
    } else {
        escaped_label(title)
    };
    format!("{kind}{number} · {title}")
}

// Omit the heading only if the linked title already contains it verbatim.
// Embedded links, tags and other Markdown stay inert.
fn document(label: &str, title: &Value, body: &Value) -> String {
    let escaped = escape(body);
    let body = escaped
        .strip_prefix("# ")
        .and_then(|s| s.split_once('\n'))
        .filter(|(heading, _)| *heading == escape(title))
        .map_or(escaped.as_str(), |(_, rest)| rest);
    format!("<h3>{label}</h3><p>{body}</p>")
}

/// What was seen when the approved work was used, before its merge.
fn verified(html: &mut String, verified: &Value) {
    if !verified.is_object() {
        return;
    }
    *html += &format!("<p><b>Verified</b> · {}</p>", escape(&verified["summary"]));
    for item in items(&verified["criteria"]) {
        let result = match text(&item["result"]) {
            "seen" => "Seen working",
            "failed" => "Failed",
            "flagged" => "Flagged",
            "noted" => "Note",
            "production" => "Only in production",
            _ => "Not verified",
        };
        *html += &format!("<p><b>{result}</b> · {}", escape(&item["criterion"]));
        if !text(&item["note"]).is_empty() {
            *html += &format!("<br><span class='note'>{}</span>", escape(&item["note"]));
        }
        *html += "</p>";
    }
}

/// What the delivery meant for its Roadmap card when it ended. The report does
/// not change with the card; the chat and Review show how it stands now.
fn card(html: &mut String, card: &Value) {
    let line = if card["shipped"] == true {
        "Card shipped".to_owned()
    } else if card["left"].is_string() {
        format!("Card left open · Left: {}", escape(&card["left"]))
    } else if card.is_object() {
        "Card built, not shipped yet".to_owned()
    } else {
        return;
    };
    *html += &format!("<p class='byline'>{line}</p>");
}

fn footer(noun: &str) -> String {
    format!(
        r##"<footer><span>Private {noun} report</span><a href="#top">Back to top ↑</a></footer>
</main></body></html>"##
    )
}

struct Report<'a> {
    id: Uuid,
    run: &'a Value,
    download: bool,
    media: &'a [Media],
}

impl Report<'_> {
    /// A mini-sprint's spec was agreed before launch: PLN did not plan it.
    fn mini(&self) -> bool {
        self.run["delivery"]["agreed"] == true
    }

    /// Whether PLN ended it, with a guide: a sprint, or a mini-sprint before 0192.
    fn concluded(&self) -> bool {
        !self.run["delivery"]["conclusion"]["planner"].is_null()
    }

    fn noun(&self) -> &'static str {
        if self.mini() { "mini-sprint" } else { "sprint" }
    }

    fn render(&self, policy: &str, rounds: &[Value]) -> String {
        let r = self.run;
        let d = &r["delivery"];
        let id = self.id;
        // The private board title can contain part of the chat prompt. Bind the
        // sprint number to its published, frozen name in both report formats.
        let noun = self.noun();
        let (name, kind) = if self.mini() {
            ("Mini-sprint", "Mini-sprint report")
        } else {
            ("Sprint", "Sprint report")
        };
        let title = reference(name, &r["work_number"], &r["title"]);
        let feature = match (r["feature_id"].as_str(), r["feature_label"].as_str()) {
            (Some(id), Some(_)) => format!(
                r#"<p class="byline">{}</p>"#,
                self.link(
                    "roadmap",
                    "feature",
                    id,
                    &escaped_label(&r["feature_label"])
                )
            ),
            _ => String::new(),
        };
        let controls = if self.download {
            "Private · Offline copy".to_owned()
        } else {
            format!(
                r#"<a href="/?review={id}">Open Review</a><a class="save" href="/api/runs/{id}/report?download=true" download>Save offline</a>"#
            )
        };
        let mut html = format!(
            r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="{policy}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Subfloor {noun} report</title>
<style>{}</style></head>
<body><main id="top">
<header><div class="brand">{} Subfloor <span>{kind}</span></div>
<nav>{controls}</nav></header>
<section class="intro">
<div class="line"><span class="overline">{}</span><span>{}</span></div>
<h1>{title}</h1>{feature}
<p class="summary">{}</p>
<p class="byline">{}REV approved {}. Release remains with the operator.</p>
"#,
            include_str!("report.css"),
            include_str!("../web/public/mark.svg"),
            escaped_label(&r["project"]),
            escape(&r["closed"]),
            escape(&d["conclusion"]["summary"]),
            if self.concluded() {
                "<strong>PLN concluded</strong> · "
            } else {
                ""
            },
            if d["parts"].is_null() || d["flow"].is_u64() {
                format!("round {}", rounds.len())
            } else {
                "each unit in its own pull request".to_owned()
            }
        );
        card(&mut html, &r["card"]);
        if r["outdated"] == true {
            html += "<p class='notice'>The dev target has changed. Results apply only to the recorded environment.</p>";
        }
        if r["later"] == true {
            html += "<p class='notice'>Later work in this conversation may have changed the worktree.</p>";
        }
        if !d["parts"].is_null() && !d["flow"].is_u64() {
            part_totals(&mut html, items(&d["parts"]));
            parts(&mut html, d);
            self.records(&mut html);
            html += &footer(noun);
            return html;
        }
        let count = rounds.len();
        let flags = r["flags"].as_object().map_or(0, |f| f.len());
        let duration = duration(&r["timing"]);
        let wait = if r["timing"]["wait_ms"].is_number() {
            format!(
                "<p class=\"note\">AI time excludes {}.</p>",
                answer_wait(&r["timing"])
            )
        } else {
            String::new()
        };
        html += &format!(
            r#"<dl>
<div><dt>Reviews</dt><dd>{count}</dd></div>
<div><dt>Repairs</dt><dd>{}</dd></div>
<div><dt>Flags raised</dt><dd>{flags}</dd></div>
<div><dt>Active time</dt><dd>{duration}</dd></div></dl>{wait}</section>"#,
            count - 1
        );
        for (i, round) in rounds.iter().enumerate().rev() {
            self.round(&mut html, round, i + 1, count);
        }
        if d["parts"].is_null() {
            work_units(&mut html, d, &r["timing"]);
        } else {
            parts(&mut html, d);
        }
        liberties(&mut html, d);
        self.records(&mut html);
        html += r#"<section class="logs"><h2>Verification logs</h2>"#;
        for (i, round) in rounds.iter().enumerate().rev() {
            let n = i + 1;
            html += &format!(
                r##"<h3 id="log-{n}"><a href="#round-{n}">Round {n}</a> · Dev check</h3><pre>{}</pre>"##,
                escape(&round["verification"])
            );
            if !round["drive"].is_null() {
                html += &format!(
                    r##"<h3 id="drive-{n}"><a href="#round-{n}">Round {n}</a> · Live drive</h3><pre>{}</pre>"##,
                    escape(&round["drive"]["log"])
                );
            }
        }
        html += "</section>";
        html += &footer(noun);
        html
    }

    fn round(&self, html: &mut String, round: &Value, n: usize, count: usize) {
        let last = n == count;
        let failed = items(&round["verified"]["criteria"])
            .iter()
            .any(|c| c["result"] == "failed");
        let (status, tone) = match text(&round["verdict"]) {
            "approved" if failed => ("Failed when used", "fix"),
            "approved" => ("REV approved", "pass"),
            "changes_requested" => ("REV requested changes", "fix"),
            _ => ("Not reviewed", "fix"),
        };
        let kind = if n == 1 {
            "Original candidate"
        } else if round["sync"].is_object() {
            "The default branch moved"
        } else {
            "Repair"
        };
        *html += &format!(
            r#"<article id="round-{n}">
<div class="line"><h2>Round {n} <span>· {kind}</span></h2><strong class="{tone}">{status}</strong></div>
<div class="checks">"#
        );
        for (name, key, passed) in [
            ("Dev check", "log", round["check"] == "passed"),
            ("Live drive", "drive", round["drive"]["passed"] == true),
        ] {
            if key == "drive" && round["drive"].is_null() {
                *html += "<span>Live drive off</span>";
                continue;
            }
            let result = if passed { "passed" } else { "failed" };
            *html += &format!(r##"<a class="{result}" href="#{key}-{n}">{name} {result}</a>"##);
        }
        if round["has_patch"] == true && !self.download {
            *html += &format!(
                r#"<a href="/api/runs/{}/patch?round={n}" download>Round {n} patch ↓</a>"#,
                self.id
            );
        }
        *html += "</div>";
        self.receipts(html, round);
        for before in items(&round["before"]) {
            let was = if before["red"] == true {
                "failed before this change too"
            } else {
                "passed before this change"
            };
            *html += &format!("<p class='note'>{} {was}.</p>", escape(&before["label"]));
        }
        *html += &format!("<p>{}</p>", escape(&round["evidence"]));
        if !round["unrelated"].is_null() {
            *html += &format!(
                "<p><strong>Not from this change</strong> · {}. {}</p>",
                escape(&round["unrelated"]["title"]),
                escape(&round["unrelated"]["why"])
            );
        }
        if !text(&round["gaps"]).trim().is_empty() {
            *html += &format!(
                "<p><strong>Remaining gaps</strong> · {}</p>",
                escape(&round["gaps"])
            );
        }
        verified(html, &round["verified"]);
        let drive = &round["drive"];
        if !drive.is_null() {
            for proof in items(&drive["proofs"]) {
                self.proof(html, proof, n);
            }
            if items(&drive["proofs"]).is_empty() {
                *html += "<p class='note'>Live drive recorded a log without media.</p>";
            }
            if drive["omitted"] == true {
                *html +=
                    "<p class='notice'>Live drive omitted some proof files during capture.</p>";
            }
        }
        for item in items(&round["findings"]) {
            let severity = match text(&item["severity"]) {
                "high" => "High",
                "medium" => "Medium",
                "note" => "Note",
                _ => "Low",
            };
            *html += &format!(
                r#"<div class="finding"><strong>{severity} · {}</strong><p>{}</p></div>"#,
                escape(&item["title"]),
                escape(&item["body"])
            );
        }
        *html += "<div class='links'>";
        for flag in items(&round["flags"]) {
            let key = text(flag);
            let record = &self.run["flags"][key];
            if let Some(resolved) = record["resolved"].as_bool() {
                let state = if resolved { "resolved" } else { "open" };
                let label = reference("Flag", &record["number"], &record["title"]);
                *html += &self.link("flags", "flag", key, &format!("{label} · {state}"));
            }
        }
        if !last {
            let next = if round["verdict"] == "changes_requested" {
                "Review after repair"
            } else {
                "Next round"
            };
            *html += &format!(r##"<a href="#round-{}">{next} ↑</a>"##, n + 1);
        }
        *html += &format!(
            r#"</div><div class="note"><b>DEV</b> {} &nbsp; <b>REV</b> {}<br>
Tree <code>{}</code></div>"#,
            ran(&round["developer"], &round["dev_route_reason"]),
            ran(&round["reviewer"], &round["route_reason"]),
            escape(&round["tree"])
        );
        if round["binary_omitted"] == true {
            *html += "<p class='notice'>Binary payloads were omitted from the text diff provided to REV.</p>";
        }
        *html += "</article>";
    }

    fn receipts(&self, html: &mut String, round: &Value) {
        let checks = items(&round["checks"]);
        if checks.is_empty() {
            return;
        }
        *html += &format!(
            r#"<table class="timing receipts"><caption><bdi>{}</bdi> · Environment {}</caption>
<thead><tr><th scope="col">Check</th><th scope="col">Result</th>
<th scope="col">Duration</th><th scope="col">Recorded (UTC)</th></tr></thead><tbody>"#,
            escape(&self.run["target"]),
            self.run["environment"].as_u64().unwrap_or_default()
        );
        for check in checks {
            let (tone, status) = match text(&check["status"]) {
                "passed" => ("passed", "Passed"),
                "failed" => ("failed", "Failed"),
                "blocked" => ("failed", "Blocked"),
                "skipped" => ("", "Skipped"),
                _ => ("", "Unknown"),
            };
            let duration = check["duration_ms"]
                .as_u64()
                .map_or_else(|| "—".to_owned(), |ms| elapsed(ms as f64 / 1000.));
            let recorded = &self.run["check_times"][check["checked_ms"].to_string()];
            *html += &format!(
                r#"<tr><th scope="row"><bdi>{}</bdi></th><td><b class="{tone}">{status}</b></td><td>{duration}</td><td>{}</td></tr>"#,
                escape(&check["label"]),
                escape(recorded)
            );
        }
        *html += "</tbody></table>";
    }

    fn link(&self, tab: &str, field: &str, id: &str, label: &str) -> String {
        if self.download {
            format!("<span>{label}</span>")
        } else {
            format!(
                r#"<a href="/?project={}&amp;tab={tab}&amp;{field}={id}">{label}</a>"#,
                text(&self.run["pid"])
            )
        }
    }

    fn proof(&self, html: &mut String, proof: &Value, round: usize) {
        let name = escape(&proof["name"]);
        let file = self
            .media
            .iter()
            .find(|f| f.id.to_string() == text(&proof["id"]) && f.round as usize == round);
        let unavailable = format!("<p class='notice'>{name} · Proof unavailable or changed.</p>");
        let Some(file) = file else {
            *html += &unavailable;
            return;
        };
        if file.expired {
            // A moved file says when, not where: the report travels.
            let gone = if file.moved { "moved off" } else { "expired" };
            *html += &format!(
                "<p class='notice'>{name} · Proof {gone} {}.</p>",
                file.expires.as_deref().unwrap_or_default()
            );
            return;
        }
        let url = format!("/api/outputs/{}", file.id);
        let caption = if self.download {
            let raw = text(&proof["name"])
                .strip_prefix(&format!("drive-{round}-"))
                .unwrap_or_default();
            if !file
                .bytes
                .as_deref()
                .and_then(|b| outputs::proof_format(raw, b))
                .is_some_and(|(k, m)| k == text(&proof["kind"]) && m == file.mime)
            {
                *html += &unavailable;
                return;
            }
            format!("{name} · Saved in this copy")
        } else {
            let expires = file.expires.as_deref().map_or_else(
                || "Stays while the work goes on".into(),
                |at| format!("Expires {at}"),
            );
            format!(r#"<a href="{url}">{name}</a> · {expires}"#)
        };
        let image = proof["kind"] == "image";
        if image {
            *html +=
                &format!(r#"<figure><img alt="Live drive proof for round {round} · {name}" src=""#);
        } else {
            *html += &format!(
                r#"<figure><video controls preload="metadata" aria-label="Live drive proof for round {round} · {name}" src=""#
            );
        }
        if let Some(bytes) = &file.bytes {
            *html += &format!("data:{};base64,", file.mime);
            STANDARD.encode_string(bytes, html);
        } else {
            *html += &url;
        }
        *html += if image { "\">" } else { "\"></video>" };
        *html += &format!("<figcaption>{caption}</figcaption></figure>");
    }

    fn records(&self, html: &mut String) {
        let r = self.run;
        let d = &r["delivery"];
        let label = reference("Frozen spec", &r["spec_number"], &r["title"]);
        let spec = self.link("docs", "doc", text(&r["spec_id"]), &label);
        let spec = format!("{spec} · revision {}", r["spec_revision"]);
        let label = reference("Doc", &r["doc_number"], &r["doc_title"]);
        let guide = self.link("docs", "doc", text(&r["doc_id"]), &label);
        *html += r#"<section class="records"><h2>Project records</h2>"#;
        *html += &document(&spec, &r["title"], &r["spec"]);
        if !self.concluded() {
        } else if r["guide"].is_string() {
            *html += &document(&guide, &r["doc_title"], &r["guide"]);
        } else {
            *html += &format!(
                "<h3>{guide}</h3><p>The guide has changed since this {}. See Docs for the current revision.</p>",
                self.noun()
            );
        }
        // A mini-sprint had no planning turn. Its rounds' base is a commit,
        // not the checkout it started from, so no starting tree is shown.
        let (planned, start) = if self.mini() {
            Default::default()
        } else {
            (
                format!(
                    "PLN plan · {} &nbsp; ",
                    ran(&d["plan"]["planner"], &d["plan"]["route_reason"])
                ),
                format!(
                    "<br>\nStarting tree <code>{}</code>",
                    escape(&d["plan"]["tree"])
                ),
            )
        };
        let concluded = if self.concluded() {
            format!(
                "PLN conclusion · {}<br>\n",
                ran(
                    &d["conclusion"]["planner"],
                    &d["conclusion"]["route_reason"]
                )
            )
        } else {
            String::new()
        };
        *html += &format!(
            r#"<div class="execution"><h3>Execution</h3><div class="note">
{planned}{concluded}{} · Environment {} · {} accepted updates{start}</div>{}</div></section>"#,
            escape(&r["target"]),
            r["environment"].as_u64().unwrap_or_default(),
            r["updates"].as_u64().unwrap_or_default(),
            timing(&r["timing"], self.mini())
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_step_names_its_model_and_why_it_was_not_the_first_choice() {
        let lead = json!({"provider":"codex","model":"standard","effort":"high"});
        assert_eq!(ran(&lead, &Value::Null), "codex · standard · high");
        assert_eq!(
            ran(&lead, &json!("fallback after limit")),
            "codex · standard · high (fallback after limit)"
        );
        assert_eq!(
            ran(&lead, &json!("switched by planner")),
            "codex · standard · high (switched by planner)"
        );
        assert_eq!(
            ran(
                &lead,
                &json!("Using your fallback: Claude Code is at 92% of its weekly limit.")
            ),
            "codex · standard · high (fallback at 90%)"
        );
        for (reason, why) in [
            (
                "Codex sol is at 90% usage or more. Using Claude Code opus, the next fallback.",
                "fallback at 90%",
            ),
            (
                "Codex sol is not available. Using Claude Code opus, the next default.",
                "fallback",
            ),
        ] {
            assert_eq!(
                ran(&lead, &json!(reason)),
                format!("codex · standard · high ({why})")
            );
        }
        assert_eq!(
            ran(&lead, &json!("anything else")),
            "codex · standard · high"
        );
    }
}
