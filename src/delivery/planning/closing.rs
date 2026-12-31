//! What PLN marks when it concludes: `sc conclude`.
use super::*;
use crate::marks::{Args, Mark};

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
}

impl Closing {
    pub(in crate::delivery) fn new(card: bool, open: Vec<i32>) -> Self {
        Self {
            card,
            open,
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
                    "left" => args.text("what is not built")?,
                    _ => String::new(),
                });
                Ok("Saved for the card.".into())
            }
            "flag" => {
                let closed = args.option("closed")?;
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
                self.flags.push(settled);
                Ok(format!("Flag #{number} saved."))
            }
            other => Err(format!("sc conclude has no “{other}”.")),
        }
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
}
