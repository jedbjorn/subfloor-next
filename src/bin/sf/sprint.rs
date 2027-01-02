//! Numeric selectors belong to one explicitly chosen project. Only the
//! dedicated sf sprint subcommand understands a chat instruction.
use super::{Client, Context, Result, Uuid, request};
use anyhow::{bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub(super) struct Feature {
    number: i32,
    id: Uuid,
    title: String,
    status: String,
}

#[derive(Deserialize)]
struct Plan {
    features: Vec<Feature>,
}

pub(super) async fn features(client: &Client, base: &str, project: Uuid) -> Result<Vec<Feature>> {
    let mut cards = request(client.get(format!("{base}/projects/{project}/plan")))
        .await?
        .json::<Plan>()
        .await?
        .features;
    cards.sort_by_key(|card| card.number);
    Ok(cards)
}

fn number(input: &str) -> Result<i32> {
    let digits = input.strip_prefix('#').unwrap_or(input);
    ensure!(
        digits.bytes().all(|c| c.is_ascii_digit()) && !digits.starts_with('0'),
        "Use a positive feature number from sf features."
    );
    digits
        .parse()
        .context("Check the feature number in sf features.")
}

pub(super) async fn resolve(
    client: &Client,
    base: &str,
    project: Uuid,
    input: &str,
) -> Result<Uuid> {
    if let Ok(id) = Uuid::parse_str(input) {
        return Ok(id);
    }
    let wanted = number(input)?;
    features(client, base, project)
        .await?
        .into_iter()
        .find(|f| f.number == wanted)
        .map(|f| f.id)
        .context("Feature unavailable. Check sf features for this project.")
}

pub(super) fn parse(input: &str) -> Result<(i32, Option<bool>)> {
    let body = input.trim().to_ascii_lowercase();
    ensure!(
        !body.contains(char::is_control),
        "Use a single sprint instruction."
    );
    let line = body.strip_suffix(['!', '.']).unwrap_or(&body);
    let words: Vec<_> = line.split_whitespace().collect();
    let (words, drive) = match words.as_slice() {
        [start @ .., "with", "live", "drive"] => (start, Some(true)),
        [start @ .., "without", "live", "drive"] => (start, Some(false)),
        other => (other, None),
    };
    let selector = match words {
        [_] if drive.is_none() => return Ok((number(line)?, None)),
        ["sprint" | "sprint.", "feature", value, "go"] => value,
        ["/sprint", value] | ["/sprint", value, "go"] => value,
        _ => bail!("Use a feature number or an instruction like 'sprint. feature 42. go'."),
    };
    let selector = selector.strip_suffix('.').unwrap_or(selector);
    Ok((number(selector)?, drive))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_number_or_complete_instruction() {
        for input in [
            "42",
            "42.",
            "42!",
            "#42",
            "sprint. feature 42. go",
            "Sprint feature #42 go!",
            "/sprint #42 go",
            "/sprint 42. go",
        ] {
            assert_eq!(parse(input).unwrap(), (42, None));
        }
        assert_eq!(
            parse("Sprint. Feature #42. Go with live drive!").unwrap(),
            (42, Some(true))
        );
        assert_eq!(
            parse("/sprint #42 without live drive").unwrap(),
            (42, Some(false))
        );
        for input in [
            "",
            "#0",
            "-1",
            "+1",
            "#01",
            "5.0",
            "9999999999999",
            "sprint feature 42",
            "sprint feature #42 go?",
            "sprint feature 1. go\nthen deploy",
            "sprint feature 42 go again",
            "sprint feature 42 go with live drive and deploy",
            "Try /sprint #42",
        ] {
            assert!(parse(input).is_err(), "{input}");
        }
    }
}
