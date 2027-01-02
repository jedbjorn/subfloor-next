//! All that the auditing model has: three tools over this audit's own folder.
//! Every answer goes through the current checks again, and says nothing about
//! what a mark hides.
use super::{
    Audit,
    findings::{self, Judged},
    material::{Block, Folder, Index, LARGE, PORTION, Portion},
};
use crate::{
    App,
    github::boundary::{Checker, MARK, Mark, Marks},
    relay,
    research::{child::Desk, web::ToolResult},
};
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const KINDS: [&str; 14] = [
    "key",
    "password",
    "token",
    "sign-in",
    "address",
    "network",
    "port",
    "person",
    "account",
    "customer",
    "private project",
    "internal note",
    "internal link",
    "wrong attribution",
];
/// Places one search names.
const PLACES: usize = 50;
/// Lines shown before and after the one asked for.
const AROUND: usize = 100;
/// The longest reason that is kept.
const WHY: usize = 600;

fn specs() -> Value {
    let place = json!({"type":"integer","minimum":0,"description":"The number of a place."});
    json!([
        {"name":"look","description":"Show more of one place: the whole message or comment, a file around a line, or a picture.",
            "inputSchema":{"type":"object","properties":{
                "place":place,
                "line":{"type":"integer","minimum":1,"description":"For a file: show what is around this line."}
            },"required":["place"],"additionalProperties":false}},
        {"name":"search","description":"Find a literal text in everything this audit reads. Names up to 50 places.",
            "inputSchema":{"type":"object","properties":{
                "text":{"type":"string","description":"The exact text. Case does not matter."}
            },"required":["text"],"additionalProperties":false}},
        {"name":"finding","description":"Record one finding: a mark by its number, or a place with the shortest exact text there.",
            "inputSchema":{"type":"object","properties":{
                "mark":{"type":"integer","minimum":1,"description":"The number in [hidden N]."},
                "place":place,
                "text":{"type":"string","description":"The leak itself, exactly as it stands at that place."},
                "kind":{"type":"string","enum":KINDS},
                "why":{"type":"string","description":"One or two sentences. Never repeat the text."},
                "real":{"type":"boolean","description":"Whether it looks like a real leak."}
            },"required":["kind","why","real"],"additionalProperties":false}}
    ])
}

/// One session's way into the audit's folder.
pub(super) struct Reading {
    app: App,
    audit: Audit,
    folder: Folder,
    index: Arc<Index>,
    marks: Mutex<Marks>,
    /// Only these pictures are assigned to this session.
    pictures: HashSet<usize>,
    opened: Mutex<HashSet<usize>>,
    /// A tool failed on the server in this session: the portion is not read.
    failed: AtomicBool,
    #[cfg(test)]
    pub fixed: Option<Checker>,
}

/// What the model gets to read instead of an answer. `server` marks a failure
/// on our side, as against a refusal of what the model asked.
struct Refused {
    text: String,
    server: bool,
}

fn refuse(text: &str) -> Refused {
    Refused {
        text: text.to_owned(),
        server: false,
    }
}

impl<E: Into<anyhow::Error>> From<E> for Refused {
    fn from(e: E) -> Self {
        // Never what was asked: that may hold a value.
        let e = crate::vault::scrub::scrub_owned(format!("{:#}", e.into()));
        eprintln!("A tool of the release audit failed: {e}");
        Self {
            text: "That did not work. Go on with the rest.".to_owned(),
            server: true,
        }
    }
}

type Answer<T = String> = std::result::Result<T, Refused>;

impl Reading {
    pub(super) fn new(
        app: &App,
        audit: &Audit,
        folder: &Folder,
        index: Arc<Index>,
        pictures: &[usize],
    ) -> Self {
        Self {
            app: app.clone(),
            audit: audit.clone(),
            folder: folder.clone(),
            marks: Mutex::new(Marks::from(index.marks.clone())),
            index,
            pictures: pictures.iter().copied().collect(),
            opened: Mutex::default(),
            failed: AtomicBool::new(false),
            #[cfg(test)]
            fixed: None,
        }
    }

    /// Whether a tool failed on the server in this session.
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub(super) fn opened(&self) -> HashSet<usize> {
        self.opened.lock().expect("opened pictures").clone()
    }

    /// The checks as they are now.
    async fn checker(&self) -> Result<Checker> {
        #[cfg(test)]
        if let Some(checker) = &self.fixed {
            return Ok(checker.clone());
        }
        let checker = Checker::public(&self.audit.repo(&self.app)).await;
        checker.map_err(|reason| anyhow::anyhow!(reason))
    }

    fn hide(&self, checker: &Checker, text: &str, path: &str) -> String {
        let mut marks = self.marks.lock().expect("marks");
        checker.hide_again(text, path, &mut marks)
    }

    fn block(&self, id: usize) -> Answer<Block> {
        if id >= self.index.blocks() {
            return Err(refuse(&format!("There is no place {id}.")));
        }
        Ok(self.folder.block(&self.index, id)?)
    }

    /// One block as the model gets it now. What the checks know only since
    /// then is hidden too, and becomes a finding.
    async fn current(&self, checker: &Checker, mut block: Block) -> Result<Block> {
        let body = block.body();
        let (before, hidden, new) = {
            let mut marks = self.marks.lock().expect("marks");
            let before = marks.list.len();
            let hidden = checker.hide_again(&body, &block.place, &mut marks);
            block.place = checker.hide_again(&block.place, "", &mut marks);
            if let Some(value) = &mut block.value {
                value.text = checker.hide_again(&value.text, &block.place, &mut marks);
                value.excerpt = checker
                    .hide_again(&value.excerpt, &block.place, &mut marks)
                    .chars()
                    .take(200)
                    .collect();
            }
            (before, hidden, marks.list[before..].to_vec())
        };
        if hidden != body {
            let old = std::mem::take(&mut block.lines);
            let (number, added) = old.first().map_or((1, true), |l| (l.0, l.1));
            let lines = hidden.split('\n').enumerate();
            block.lines = lines
                .map(|(n, line)| {
                    let (number, added) = old.get(n).map_or((number + n, added), |l| (l.0, l.1));
                    (number, added, line.to_owned())
                })
                .collect();
        }
        for (mark, number) in new.iter().zip(before + 1..) {
            let line = self.line(&block, &format!("{MARK}{number}]"));
            let place = [(block.at(line), block.stamp.clone())];
            findings::put(
                &self.app,
                &self.audit,
                &self.index.began,
                mark,
                &place,
                None,
            )
            .await?;
        }
        Ok(block)
    }

    fn line(&self, block: &Block, text: &str) -> Option<usize> {
        let first = text.lines().next()?;
        if let Some(value) = &block.value
            && value.text.contains(first)
        {
            return Some(value.line);
        }
        let line = block.lines.iter().find(|(.., l)| l.contains(first))?;
        Some(line.0)
    }

    /// The whole assignment of one session.
    pub(super) async fn prompt(
        &self,
        portion: &Portion,
        number: usize,
        of: usize,
    ) -> Result<String> {
        let checker = self.checker().await?;
        let mut out = format!(
            "{}\nThe repository is {}. This is portion {number} of {of}; other sessions read the rest.\n",
            include_str!("prompt.md"),
            self.audit.repository,
        );
        if portion.values {
            out += "This portion is a list of distinct concrete values. Judge every value. Use `look` at its first place when the line is not enough.\n";
        }
        if portion.pictures {
            out += "These places are pictures. Open each one with `look` and read what it shows: names, addresses, keys, notifications, windows in the background.\n";
        }
        out += "\nPORTION BEGINS\n";
        for id in &portion.blocks {
            let block = self.folder.block(&self.index, *id)?;
            let block = self.current(&checker, block).await?;
            out.push('\n');
            out += &block.text(*id);
        }
        out += "\nPORTION ENDS\n";
        Ok(out)
    }

    async fn look(&self, args: &Value) -> Answer<(String, Vec<String>)> {
        let id = number_of(&args["place"]).ok_or_else(|| refuse("Give the number of a place."))?;
        let mut block = self.block(id)?;
        if block.is_picture() {
            if !self.pictures.contains(&id) {
                return Err(refuse("That picture is outside this session's portion."));
            }
            let result = self.picture(&block).await?;
            self.opened.lock().expect("opened pictures").insert(id);
            return Ok(result);
        }
        let checker = self.checker().await?;
        let wanted = number_of(&args["line"]);
        let line = wanted.or_else(|| block.value.as_ref().map(|value| value.line));
        if let (Some(line), Some(blob)) = (line, &block.blob)
            && let Some(data) = self.folder.blob(blob, LARGE).await?
        {
            let text = String::from_utf8_lossy(&data);
            let text = {
                let mut marks = self.marks.lock().expect("marks");
                checker.hide(&text, &block.place, &mut marks)
            };
            let from = line.saturating_sub(AROUND + 1);
            let lines = text.lines().zip(1..).skip(from).take(2 * AROUND + 1);
            let place = self.hide(&checker, &block.place, "");
            let mut out = format!("Place {id}, {place} from line {}:\n", from + 1);
            for (line, _) in lines {
                out += line;
                out.push('\n');
            }
            return Ok((clip(&out, PORTION), Vec::new()));
        }
        if wanted.is_some() && block.blob.is_some() && block.value.is_none() {
            return Err(refuse("That file is too large to show."));
        }
        let mut start = block.first;
        if let Some(value) = &block.value {
            if let Some(source) = value.source {
                // Start with the source part that contains this line.
                for part in source..self.index.blocks() {
                    let source_block = self.folder.block(&self.index, part)?;
                    if source_block.first != source {
                        break;
                    }
                    if source_block.lines.iter().any(|(n, ..)| *n == value.line) {
                        start = part;
                        break;
                    }
                }
            }
            if start == block.first {
                block = self.current(&checker, block).await?;
                block.value = None;
                return Ok((clip(&block.text(id), PORTION), Vec::new()));
            }
            block = self.folder.block(&self.index, start)?;
        }
        // All parts of a text that was cut.
        let mut out = String::new();
        for id in start..self.index.blocks() {
            let part = self.folder.block(&self.index, id)?;
            if part.first != block.first || out.len() > PORTION {
                break;
            }
            out += &self.current(&checker, part).await?.text(id);
        }
        Ok((clip(&out, PORTION), Vec::new()))
    }

    async fn picture(&self, block: &Block) -> Answer<(String, Vec<String>)> {
        let data = match (&block.picture, &block.blob) {
            (Some(name), _) => Some(std::fs::read(self.folder.0.join("pictures").join(name))?),
            (None, Some(blob)) => self.folder.blob(blob, super::material::PICTURE).await?,
            (None, None) => None,
        };
        let data = data.map(|data| STANDARD.encode(data));
        let Some(data) = data.filter(|data| relay::picture(data).is_some()) else {
            return Err(refuse("This picture can't be shown."));
        };
        Ok(("The picture at this place.".to_owned(), vec![data]))
    }

    async fn search(&self, args: &Value) -> Answer {
        let wanted = args["text"].as_str().unwrap_or_default().trim();
        if wanted.is_empty() {
            return Err(refuse("Give the text to find."));
        }
        let wanted = wanted.to_lowercase();
        let folder = self.folder.clone();
        let found = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            folder.all(|id, block| {
                let hit = (block.lines.iter())
                    .find(|(.., line)| line.to_lowercase().contains(&wanted))
                    .map(|(n, _, line)| (*n, near(line, &wanted)))
                    .or_else(|| {
                        let named = block.place.to_lowercase().contains(&wanted);
                        named.then(|| (0, String::new()))
                    });
                if let Some((line, text)) = hit {
                    found.push((id, block.place, line, text));
                }
                found.len() < PLACES
            })?;
            Ok::<_, anyhow::Error>(found)
        })
        .await??;
        if found.is_empty() {
            return Ok("It stands nowhere in this audit.".to_owned());
        }
        let checker = self.checker().await?;
        let mut out = format!("{} places:\n", found.len());
        for (id, place, line, text) in found {
            let place = self.hide(&checker, &place, "");
            let text = self.hide(&checker, &text, &place);
            out += &format!("Place {id}, {place}, line {line}: {text}\n");
        }
        Ok(out)
    }

    async fn finding(&self, args: &Value) -> Answer {
        let (Some(kind), Some(why), Some(real)) = (
            args["kind"].as_str().filter(|kind| KINDS.contains(kind)),
            args["why"].as_str().filter(|why| !why.trim().is_empty()),
            args["real"].as_bool(),
        ) else {
            return Err(refuse("Give kind, why and real."));
        };
        let checker = self.checker().await?;
        let digests = findings::digests(&self.app, &self.audit).await?;
        // Without the value, and without any other that is known by now.
        let reason = |value: Option<&str>| {
            let mut why = why.replace(char::is_control, " ");
            if let Some(value) = value {
                why = findings::without(&why, value);
            }
            let why = findings::recognised(&checker.redact(&why), &checker, &digests);
            clip(why.trim(), WHY)
        };
        if let Some(number) = args.get("mark").filter(|m| !m.is_null()) {
            let marks = self.marks.lock().expect("marks").list.clone();
            let found = number_of(number).and_then(|n| Some((n, marks.get(n.checked_sub(1)?)?)));
            let Some((number, mark)) = found else {
                return Err(refuse("There is no such mark."));
            };
            if mark.digest.as_ref().is_some_and(|d| checker.allows(d)) {
                return Ok(NOTED.to_owned());
            }
            let mut mark = mark.clone();
            let places = if findings::known(&self.app, &self.audit, &mark).await? {
                if mark.detail && !real {
                    return Ok(NOTED.into());
                }
                Vec::new()
            } else if let Some(block) = self.marked(number).await? {
                // A release file can hold a private-looking value the fixed
                // check left for the model to judge.
                if block.file && block.commit.is_none() {
                    mark.detail = false;
                }
                let line = self.line(&block, &format!("{MARK}{number}]"));
                vec![(block.at(line), block.stamp)]
            } else {
                Vec::new()
            };
            let judged = Judged {
                why: reason(None),
                real,
            };
            let began = &self.index.began;
            findings::put(&self.app, &self.audit, began, &mark, &places, Some(judged)).await?;
            return Ok(NOTED.to_owned());
        }
        let (Some(id), Some(text)) = (number_of(&args["place"]), args["text"].as_str()) else {
            return Err(refuse(
                "Give the number of a mark, or a place and the exact text there.",
            ));
        };
        let text = text.trim();
        if text.is_empty() {
            return Err(refuse("Give the exact text at that place."));
        }
        if text.contains(MARK) {
            return Err(refuse(
                "That text holds a mark. Give the mark's number instead.",
            ));
        }
        let block = self.block(id)?;
        if block.is_picture() && !self.opened.lock().expect("opened pictures").contains(&id) {
            return Err(refuse("Open the picture with look first."));
        }
        let Some((text, line)) = self.stands(&checker, &block, text).await? else {
            return Err(refuse(&format!("That text does not stand at place {id}.")));
        };
        let text = text.as_str();
        let digest = checker.digest(text);
        if checker.allows(&digest) {
            return Ok("That was looked at before.".to_owned());
        }
        // The checks may know it by now: then it is theirs to judge.
        let mark = checker.mark(text).unwrap_or(Mark {
            entry: None,
            digest: Some(digest),
            kind: Some(kind.to_owned()),
            detail: false,
        });
        let mut place = findings::cleaned(&block.at(line), text);
        let name = findings::recognised(&place.place, &checker, &digests);
        place.file &= name == place.place;
        place.place = name;
        let judged = Judged {
            why: reason(Some(text)),
            real,
        };
        findings::forget(&self.app, &self.audit, text).await?;
        findings::put(
            &self.app,
            &self.audit,
            &self.index.began,
            &mark,
            &[(place, block.stamp.clone())],
            Some(judged),
        )
        .await?;
        Ok(NOTED.to_owned())
    }

    /// The text as it stands at that place, and its line. In a picture only
    /// the model can tell.
    async fn stands(
        &self,
        checker: &Checker,
        block: &Block,
        text: &str,
    ) -> Result<Option<(String, Option<usize>)>> {
        // A quote of several lines may still have the signs in front.
        let bare: Vec<&str> = text
            .lines()
            .map(|l| l.strip_prefix(['+', ' ']).unwrap_or(l))
            .collect();
        let bare = bare.join("\n");
        if block.is_picture() {
            return Ok(Some((text.to_owned(), None)));
        }
        if let Some(value) = &block.value
            && value.text.contains(text)
        {
            return Ok(Some((text.to_owned(), Some(value.line))));
        }
        let body = block.body();
        for text in [text, bare.trim()] {
            if text.is_empty() {
                continue;
            }
            if body.contains(text) {
                return Ok(Some((text.to_owned(), self.line(block, text))));
            }
            if block.place.contains(text) {
                return Ok(Some((text.to_owned(), None)));
            }
        }
        // `look` shows the rest of a file, and the other parts of a text.
        if let Some(blob) = &block.blob
            && let Some(data) = self.folder.blob(blob, LARGE).await?
        {
            let whole = {
                let mut marks = self.marks.lock().expect("marks");
                checker.hide(&String::from_utf8_lossy(&data), &block.place, &mut marks)
            };
            if let Some(at) = whole.find(text) {
                let line = 1 + whole[..at].matches('\n').count();
                return Ok(Some((text.to_owned(), Some(line))));
            }
        }
        for id in block.first..self.index.blocks() {
            let part = self.folder.block(&self.index, id)?;
            if part.first != block.first {
                break;
            }
            if part.body().contains(text) {
                return Ok(Some((text.to_owned(), self.line(&part, text))));
            }
        }
        Ok(None)
    }

    /// Where this mark stands first.
    async fn marked(&self, number: usize) -> Result<Option<Block>> {
        let (folder, mark) = (self.folder.clone(), format!("{MARK}{number}]"));
        tokio::task::spawn_blocking(move || {
            let mut found = None;
            folder.all(|_, block| {
                if block.place.contains(&mark)
                    || block.lines.iter().any(|l| l.2.contains(&mark))
                    || block
                        .value
                        .as_ref()
                        .is_some_and(|value| value.text.contains(&mark))
                {
                    found = Some(block);
                }
                found.is_none()
            })?;
            Ok::<_, anyhow::Error>(found)
        })
        .await?
    }

    async fn answer(&self, tool: &str, args: &Value) -> Answer<(String, Vec<String>)> {
        let out = match tool {
            "look" => self.look(args).await,
            "search" => self.search(args).await.map(|text| (text, Vec::new())),
            "finding" => self.finding(args).await.map(|text| (text, Vec::new())),
            _ => Err(refuse("There is no such tool.")),
        };
        if out.as_ref().is_err_and(|refused| refused.server) {
            self.failed.store(true, Ordering::Relaxed);
        }
        out
    }
}

const NOTED: &str = "Noted.";

/// A whole number, also where a model writes it as text.
fn number_of(value: &Value) -> Option<usize> {
    let written = || {
        let text = value.as_str()?;
        let text = text.trim_start_matches(MARK).trim_end_matches(']');
        text.trim().parse().ok()
    };
    let given = value.as_u64().and_then(|n| n.try_into().ok());
    given.or_else(written)
}

fn clip(text: &str, most: usize) -> String {
    text[..text.floor_char_boundary(most)].to_owned()
}

/// A long line around what was found in it.
fn near(line: &str, wanted: &str) -> String {
    const MOST: usize = 300;
    if line.len() <= MOST {
        return line.to_owned();
    }
    let at = line.to_lowercase().find(wanted).unwrap_or_default();
    let from = line.floor_char_boundary(at.min(line.len()).saturating_sub(MOST / 2));
    clip(&line[from..], MOST)
}

impl Desk for Reading {
    fn tools(&self) -> Value {
        specs()
    }

    fn call<'a>(
        &'a self,
        tool: &'a str,
        args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = ToolResult> + Send + 'a>> {
        Box::pin(async move {
            let (text, is_error, images) = match self.answer(tool, args).await {
                Ok((text, images)) => (text, false, images),
                Err(refused) => (refused.text, true, Vec::new()),
            };
            ToolResult {
                text,
                is_error,
                images,
            }
        })
    }
}

/// The three tools with nothing behind them, for the harnesses' own tests.
#[cfg(test)]
pub(crate) fn desk_for_tests() -> std::sync::Arc<dyn Desk> {
    struct Empty;
    impl Desk for Empty {
        fn tools(&self) -> Value {
            specs()
        }
        fn call<'a>(
            &'a self,
            _: &'a str,
            _: &'a Value,
        ) -> Pin<Box<dyn Future<Output = ToolResult> + Send + 'a>> {
            Box::pin(async {
                ToolResult {
                    text: NOTED.to_owned(),
                    is_error: false,
                    images: Vec::new(),
                }
            })
        }
    }
    std::sync::Arc::new(Empty)
}
