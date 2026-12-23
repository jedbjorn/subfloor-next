//! A model as a person names it in a chat or on the command line: a preset
//! ("quick"), or a model with or without its effort ("opus high", "codex
//! sol", "ollama-cloud/kimi-k3.1-pro"). It is matched against the lists each
//! harness and key gives this person now. A name that fits nothing, or
//! several models, is an answer the person can act on.
use super::{Lead, Selection, catalog, effort_level, presets::families};
use crate::{App, runner::opencode};
use std::collections::HashMap;
use uuid::Uuid;

struct Offer {
    provider: &'static str,
    id: String,
    /// The id and the name its list shows, folded.
    text: String,
    efforts: Vec<String>,
}

/// Lower case letters and digits, every other character a space.
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The workload a preset goes by.
pub(crate) fn workload(text: &str) -> Option<&'static str> {
    let text = fold(text);
    match text.strip_suffix(" preset").unwrap_or(&text) {
        "quick" | "quick fix" => Some("quick"),
        "medium" | "medium feature" => Some("medium"),
        "big" | "large" | "something big" => Some("big"),
        _ => None,
    }
}

async fn offers(app: &App, login: &str, project: Uuid) -> Vec<Offer> {
    let mut all = Vec::new();
    for provider in ["claude", "codex"] {
        let listing = catalog::listing(app, login, provider, false).await;
        if listing.usable() {
            all.extend(listing.models().iter().map(|m| Offer {
                provider,
                id: m.id().into(),
                text: fold(&format!("{} {}", m.id(), m.label())),
                efforts: m.efforts().unwrap_or_default().to_vec(),
            }));
        }
    }
    if let Ok((_, ids)) = opencode::models(&app.cfg, login, Some(project)).await {
        let mut levels: HashMap<_, _> = opencode::levels(&app.cfg, login).await;
        all.extend(ids.into_iter().map(|id| Offer {
            provider: "opencode",
            text: fold(&id),
            efforts: levels.remove(&id).unwrap_or_default(),
            id,
        }));
    }
    all
}

/// The provider named first, if any, and the rest.
fn provider(text: &str) -> (Option<&'static str>, &str) {
    for (name, provider) in [
        ("claude code", "claude"),
        ("claude", "claude"),
        ("codex", "codex"),
        ("opencode", "opencode"),
    ] {
        if let Some(rest) = text.strip_prefix(name)
            && (rest.is_empty() || rest.starts_with(' '))
        {
            return (Some(provider), rest.trim());
        }
    }
    (None, text)
}

fn pick(all: &[Offer], text: &str) -> Result<Lead, String> {
    let asked: String = text.trim().chars().take(60).collect();
    let folded = fold(&asked);
    // An exact id is one, even where a word of it is also an effort.
    let exact = |name: &str| all.iter().find(|o| o.id.eq_ignore_ascii_case(name));
    let words: Vec<&str> = asked.split_whitespace().collect();
    let name = folded.strip_suffix(" effort").unwrap_or(&folded);
    let (name, effort) = match name.rsplit_once(' ') {
        _ if exact(&asked).is_some() => (name, None),
        Some((name, level)) if effort_level(level) || level == "max" => (name, Some(level)),
        _ => (name, None),
    };
    let found = exact(&asked).or_else(|| words.first().and_then(|w| exact(w)));
    let offer = match found {
        Some(offer) => offer,
        None => {
            let (wanted, name) = provider(name);
            let tokens: Vec<&str> = name.split(' ').filter(|t| !t.is_empty()).collect();
            let mut fits: Vec<&Offer> = all
                .iter()
                .filter(|o| wanted.is_none_or(|p| p == o.provider))
                .filter(|o| {
                    !tokens.is_empty() && tokens.iter().all(|t| o.text.split(' ').any(|w| w == *t))
                })
                .collect();
            // A CLI the person is signed in to before a key for the same name.
            if fits.iter().any(|o| o.provider != "opencode") {
                fits.retain(|o| o.provider != "opencode");
            }
            one(&fits, name).ok_or_else(|| match fits.as_slice() {
                [] => format!("no model you can use now matches “{asked}”."),
                many => format!(
                    "“{asked}” fits several models: {}.",
                    many.iter()
                        .take(5)
                        .map(|o| o.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })?
        }
    };
    if let Some(level) = effort
        && !offer.efforts.is_empty()
        && !offer.efforts.iter().any(|e| e == level)
    {
        return Err(format!(
            "{} has no {level} effort. It lists {}.",
            offer.id,
            offer.efforts.join(", ")
        ));
    }
    Ok(Lead {
        provider: offer.provider.into(),
        model: Some(offer.id.clone()),
        effort: effort.map(Into::into),
    })
}

/// The one model a name stands for: the only one, the plain name a CLI keeps
/// at the newest release, the newest numbered release of one Codex family,
/// or the same model behind several keys.
fn one<'a>(fits: &[&'a Offer], name: &str) -> Option<&'a Offer> {
    if let [only] = fits {
        return Some(only);
    }
    if let Some(plain) = fits.iter().find(|o| fold(&o.id) == name) {
        return Some(plain);
    }
    if fits.iter().all(|o| o.provider == "codex") {
        let family = families::family(&fits.first()?.id)?;
        let releases: Option<Vec<_>> = fits
            .iter()
            .map(|o| Some((families::version(&o.id, family)?, *o)))
            .collect();
        return releases?.into_iter().max_by_key(|(v, _)| *v).map(|r| r.1);
    }
    let model = |o: &Offer| o.id.rsplit('/').next().unwrap_or_default().to_owned();
    let same = fits.iter().all(|o| model(o) == model(fits[0]));
    (same && fits[0].provider == "opencode")
        .then(|| fits.iter().min_by_key(|o| o.id.len()))
        .flatten()
        .copied()
}

/// What `text` names for this person in this project.
pub(crate) async fn resolve(
    app: &App,
    login: &str,
    project: Uuid,
    text: &str,
) -> Result<Selection, String> {
    if let Some(workload) = workload(text) {
        return Ok(Selection::preset(workload));
    }
    let lead = pick(&offers(app, login, project).await, text)?;
    Ok(Selection {
        provider: Some(lead.provider),
        model: lead.model,
        effort: lead.effort,
        ..Selection::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Offer> {
        [
            ("claude", "opus", "Opus 5.6"),
            ("claude", "sonnet", "Sonnet 5.6"),
            ("codex", "gpt-6.1-sol", ""),
            ("codex", "gpt-6.2-sol", ""),
            ("codex", "gpt-6.2-astra", ""),
            ("opencode", "ollama-cloud/kimi-k3.1-pro", ""),
            ("opencode", "openrouter/moonshot/kimi-k3.1-pro", ""),
            ("opencode", "openrouter/anthropic/claude-opus-5.5", ""),
            ("opencode", "ollama-cloud/deepseek-v4.1-flash", ""),
            ("opencode", "ollama-cloud/deepseek-v4.1-pro", ""),
        ]
        .into_iter()
        .map(|(provider, id, label)| Offer {
            provider,
            id: id.into(),
            text: fold(&format!("{id} {label}")),
            efforts: if provider == "claude" {
                vec!["low".into(), "high".into(), "max".into()]
            } else {
                Vec::new()
            },
        })
        .collect()
    }

    #[test]
    fn a_name_finds_the_model_a_person_means() {
        for (text, id, effort) in [
            ("opus", "opus", None),
            ("Opus 5.6 high", "opus", Some("high")),
            ("Claude Code opus · max effort", "opus", Some("max")),
            ("sol", "gpt-6.2-sol", None),
            ("codex sol medium", "gpt-6.2-sol", Some("medium")),
            ("gpt-6.1-sol low", "gpt-6.1-sol", Some("low")),
            ("kimi", "ollama-cloud/kimi-k3.1-pro", None),
            ("kimi k3.1 pro", "ollama-cloud/kimi-k3.1-pro", None),
            (
                "opencode opus",
                "openrouter/anthropic/claude-opus-5.5",
                None,
            ),
            (
                "ollama-cloud/deepseek-v4.1-flash high",
                "ollama-cloud/deepseek-v4.1-flash",
                Some("high"),
            ),
        ] {
            let lead = pick(&all(), text).unwrap();
            assert_eq!(
                (lead.model.as_deref(), lead.effort.as_deref()),
                (Some(id), effort),
                "{text}"
            );
        }
        for (text, why) in [
            ("gemini", "no model"),
            ("", "no model"),
            ("codex", "no model"),
            ("deepseek", "fits several models"),
            ("codex gpt", "fits several models"),
            ("opus medium", "no medium effort"),
        ] {
            let error = pick(&all(), text).err().unwrap();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn a_preset_goes_by_its_name() {
        assert_eq!(workload("Quick fix"), Some("quick"));
        assert_eq!(workload("the big one"), None);
        assert_eq!(workload("large preset"), Some("big"));
    }
}
