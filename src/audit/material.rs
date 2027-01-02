//! What one audit reads: everything the repository shows that is new since
//! the last finished audit. One pass runs the fixed checks over all of it and
//! writes it down for the model, with a mark in place of every found value.
//! All of it lies in a private folder that goes when the audit ends.
use super::{
    Audit,
    findings::{self, Found, Place},
};
use crate::{
    App,
    connections::rfc3339,
    github::{
        boundary::{
            BARE_HOST, Candidate, CandidatePlace, Checker, Finding, MARK, Mark, Marks, Piece,
            Reported, Scan, Taker, URL_HOST,
        },
        broker::{Read, Repository},
        sync,
    },
    releases::scan,
    runner::{git::git, process},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{BufWriter, Read as _, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// The text of one portion, in bytes.
pub(super) const PORTION: usize = 120_000;
/// Older collections can be rebuilt using the row's completed block hashes.
const INDEX_FORMAT: u8 = 2;
/// Full-text portions and pictures the model may read.
pub(super) const READ: usize = 12;
const VALUE_PARTS: usize = 6;
const IMAGE_LIMIT: usize = 40;

/// The largest file the model gets.
pub(super) const LARGE: usize = 1 << 20;
/// A line this long is not written by a person.
const LONG: usize = 10_000;
/// Pictures in one portion, and the largest one a model takes.
const PICTURES: usize = 20;
pub(super) const PICTURE: usize = 3_750_000;
/// Lines that a cut text repeats.
const AGAIN: usize = 3;
/// Names listed for each reason why something was not read.
const NAMED: usize = 20;

/// One text at one place, as the model gets it: marks instead of values.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Block {
    /// The place's name, with marks for what it holds.
    pub place: String,
    pub file: bool,
    pub commit: Option<String>,
    pub url: Option<String>,
    /// The whole file in the fetched repository.
    pub blob: Option<String>,
    /// A picture from a release, in the folder.
    pub picture: Option<String>,
    /// What its text was, for a place without a commit.
    pub stamp: String,
    /// The first block of the same text.
    pub first: usize,
    /// Number, whether the line is new, and the line.
    pub lines: Vec<(usize, bool, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Listed>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Listed {
    pub kind: String,
    pub text: String,
    pub count: usize,
    pub line: usize,
    pub excerpt: String,
    pub source: Option<usize>,
}

type TextPlace = (String, Option<String>, String);

fn value_priority(kind: &str) -> u8 {
    match kind {
        "connection string" => 1,
        "email address" => 2,
        "network address" => 3,
        "account" | "home folder" | "author name" => 4,
        "MAC address" | "phone number" => 5,
        URL_HOST | "machine name" => 6,
        BARE_HOST => 7,
        _ => 0, // Key shapes.
    }
}

fn host_kind(kind: &str) -> bool {
    matches!(kind, URL_HOST | BARE_HOST | "machine name")
}

impl Block {
    fn source(&self) -> TextPlace {
        (self.place.clone(), self.commit.clone(), self.stamp.clone())
    }

    /// Its heading and text, as it stands in a prompt.
    pub(super) fn text(&self, id: usize) -> String {
        let mut out = format!("## Place {id}: {}", self.place);
        if let Some(commit) = &self.commit {
            out += &format!(", commit {}", &commit[..commit.len().min(12)]);
        }
        if let Some(value) = &self.value {
            out += &format!(
                ", line {}\n{} ({} occurrences): {}\nFirst line: {}\n",
                value.line,
                value.kind,
                value.count,
                &value.text[..value
                    .text
                    .floor_char_boundary(value.text.len().min(PORTION - 2_000))],
                value.excerpt,
            );
            return out;
        }
        if let Some((number, ..)) = self.lines.first().filter(|_| self.file) {
            out += &format!(", from line {number}");
        }
        out.push('\n');
        for (_, added, line) in &self.lines {
            if self.file {
                out.push(if *added { '+' } else { ' ' });
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// What its lines say, without the signs in front.
    pub(super) fn body(&self) -> String {
        let lines: Vec<_> = self.lines.iter().map(|(.., line)| line.as_str()).collect();
        lines.join("\n")
    }

    pub(super) fn is_picture(&self) -> bool {
        self.lines.is_empty() && self.value.is_none()
    }

    fn in_commit(&self) -> bool {
        self.file && self.commit.is_some()
    }

    /// The same as a finding keeps it. Marks mean nothing to a person.
    pub(super) fn at(&self, line: Option<usize>) -> Place {
        Place {
            place: plain(&self.place),
            line: line.filter(|_| self.file && !self.is_picture()),
            commit: self.commit.clone(),
            url: self.url.clone(),
            file: self.in_commit() && !self.place.contains(MARK),
        }
    }
}

/// A name without its marks.
fn plain(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once(MARK) {
        out += before;
        out.push('…');
        rest = after.split_once(']').map_or("", |(_, rest)| rest);
    }
    out + rest
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Counts {
    pub commits: usize,
    pub texts: usize,
    pub files: usize,
    pub images: usize,
    pub full_parts: usize,
    pub images_read: usize,
    pub value_parts: usize,
    pub values_read: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Skipped {
    pub count: usize,
    pub names: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Portion {
    pub blocks: Vec<usize>,
    pub pictures: bool,
    #[serde(default)]
    pub values: bool,
}

/// Written last: with it the folder is complete.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Index {
    format: u8,
    /// The number of the first portion here: those before it were read by an
    /// earlier try.
    pub first: usize,
    pub portions: Vec<Portion>,
    /// Where each block stands in the file, and how long it is.
    at: Vec<(u64, usize)>,
    /// Each block's part hash: what a finished portion adds to `leak_audits.given`.
    hashes: Vec<u64>,
    pub marks: Vec<Mark>,
    pub refs: Vec<String>,
    /// When collecting began.
    pub began: String,
    pub read: Counts,
    pub skipped: BTreeMap<String, Skipped>,
}

impl Index {
    pub(super) fn given(&self, portion: &Portion) -> Vec<u8> {
        let ids = portion.blocks.iter();
        ids.flat_map(|id| self.hashes[*id].to_be_bytes()).collect()
    }

    pub(super) fn pending(&self, given: &[u8]) -> Vec<usize> {
        let known: HashSet<_> = given
            .as_chunks()
            .0
            .iter()
            .map(|b| u64::from_be_bytes(*b))
            .collect();
        self.portions
            .iter()
            .enumerate()
            .filter(|(_, portion)| {
                !portion
                    .blocks
                    .iter()
                    .all(|id| known.contains(&self.hashes[*id]))
            })
            .map(|(n, _)| self.first + n)
            .collect()
    }

    pub(super) fn blocks(&self) -> usize {
        self.at.len()
    }
}

/// One audit's folder.
#[derive(Clone, Debug)]
pub(super) struct Folder(pub PathBuf);

impl Folder {
    pub(super) fn repository(&self) -> PathBuf {
        self.0.join("repository")
    }

    /// What was collected, if that was finished.
    pub(super) fn index(&self) -> Option<Index> {
        let index: Index =
            serde_json::from_slice(&fs::read(self.0.join("index.json")).ok()?).ok()?;
        (index.format == INDEX_FORMAT).then_some(index)
    }

    pub(super) fn block(&self, index: &Index, id: usize) -> Result<Block> {
        let (at, len) = *index.at.get(id).context("no such place")?;
        let mut file = fs::File::open(self.0.join("blocks"))?;
        file.seek(SeekFrom::Start(at))?;
        let mut data = vec![0; len];
        file.read_exact(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    }

    /// Every block in turn, until `each` has enough.
    pub(super) fn all(&self, mut each: impl FnMut(usize, Block) -> bool) -> Result<()> {
        use std::io::BufRead;
        let file = std::io::BufReader::new(fs::File::open(self.0.join("blocks"))?);
        for (id, line) in file.lines().enumerate() {
            if !each(id, serde_json::from_str(&line?)?) {
                break;
            }
        }
        Ok(())
    }

    /// A file of the repository as it stood in that commit, unless it is large.
    pub(super) async fn blob(&self, id: &str, most: usize) -> Result<Option<Vec<u8>>> {
        ensure!(
            id.len() >= 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid Git ID"
        );
        let mut cmd = git(&self.repository());
        cmd.args(["cat-file", "blob", id]);
        let (status, out, _) =
            process::execute(&mut cmd, &[], |p| process::capture(p, most)).await?;
        ensure!(status.success(), "Cannot read the file");
        Ok((!out.truncated).then_some(out.bytes))
    }
}

fn hash(parts: &[&str]) -> u64 {
    let mut sum = ring::digest::Context::new(&ring::digest::SHA256);
    for part in parts {
        sum.update(&(part.len() as u64).to_be_bytes());
        sum.update(part.as_bytes());
    }
    u64::from_be_bytes(sum.finish().as_ref()[..8].try_into().expect("eight bytes"))
}

fn line_hash(line: &str) -> u64 {
    hash(&[line.trim_end_matches('\r')])
}

/// Files that programs write, by their names.
fn generated(name: &str) -> Option<&'static str> {
    let name = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let lock = [
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "go.sum",
        "bun.lockb",
    ];
    if name.ends_with(".lock") || lock.contains(&name.as_str()) {
        return Some("lock file");
    }
    (name.contains(".min.") || name.ends_with(".map")).then_some("minified")
}

fn pictured(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif"]
        .iter()
        .any(|end| name.ends_with(end))
}

fn binary(text: &str) -> bool {
    text.contains('\0')
        || text.contains('\u{fffd}') && text.matches('\u{fffd}').count() * 20 > text.chars().count()
}

/// How many bytes a blob in the folder's repository has.
fn blob_size(repository: &Path, blob: &str) -> Option<u64> {
    let mut cmd = git(repository);
    cmd.args(["cat-file", "-s", blob]);
    let out = cmd.as_std_mut().output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

struct SizedBlock {
    len: usize,
    marked: bool,
    kind: u8,
    place: String,
    time: i64,
    picture: bool,
    blob: Option<String>,
}

fn priority(block: &Block) -> u8 {
    if !block.file
        && (block.place == "commit message"
            || block.commit.is_none()
                && !matches!(block.place.as_str(), "branch names" | "tag names"))
    {
        return 0;
    }
    let place = block.place.to_ascii_lowercase();
    let build = place
        .split('/')
        .any(|dir| matches!(dir, "build" | "dist" | "target" | "node_modules" | "_site"));
    if block.file
        && !build
        && [".md", ".txt", ".html"]
            .iter()
            .any(|ext| place.ends_with(ext))
    {
        return 1;
    }
    2
}

/// Takes what the checks read and find, and writes the blocks.
struct Collector {
    out: BufWriter<fs::File>,
    repository: PathBuf,
    place: u64,
    at: Vec<(u64, usize)>,
    hashes: Vec<u64>,
    sizes: Vec<SizedBlock>,
    time: i64,
    marks: Marks,
    found: Vec<Found>,
    /// Blocks that were given already, here or by an earlier try.
    given: HashSet<u64>,
    /// Those of an earlier try.
    earlier: HashSet<u64>,
    /// Each value's first place, in collection order.
    values: Vec<Block>,
    listed: HashMap<String, usize>,
    sources: HashMap<TextPlace, usize>,
    /// Complete lines in the repository text of this audit.
    repository_lines: HashSet<u64>,
    read: Counts,
    skipped: BTreeMap<String, Skipped>,
    /// The file the last piece belonged to, and how much of it there was.
    file: (String, String, usize, bool),
    /// The URL of texts that are no part of a commit.
    url: Option<String>,
    stamp: String,
}

impl Collector {
    fn new(folder: &Folder, given: &[u8]) -> Result<Self> {
        let earlier: HashSet<u64> = given
            .as_chunks()
            .0
            .iter()
            .map(|b| u64::from_be_bytes(*b))
            .collect();
        Ok(Self {
            out: BufWriter::new(fs::File::create(folder.0.join("blocks"))?),
            repository: folder.repository(),
            place: 0,
            at: Vec::new(),
            hashes: Vec::new(),
            sizes: Vec::new(),
            time: 0,
            marks: Marks::default(),
            found: Vec::new(),
            given: HashSet::new(),
            earlier,
            values: Vec::new(),
            listed: HashMap::new(),
            sources: HashMap::new(),
            repository_lines: HashSet::new(),
            read: Counts::default(),
            skipped: BTreeMap::new(),
            file: Default::default(),
            url: None,
            stamp: String::new(),
        })
    }

    fn skip(&mut self, why: &str, name: &str) {
        let skipped = self.skipped.entry(why.to_owned()).or_default();
        skipped.count += 1;
        let name = plain(name);
        let all = matches!(
            why,
            "large picture" | "picture limit" | "older release files"
        );
        if (all || skipped.names.len() < NAMED) && !skipped.names.contains(&name) {
            skipped.names.push(name);
        }
    }

    fn write(&mut self, block: &Block, hash: u64) {
        let mut line = serde_json::to_vec(block).expect("a block");
        self.at.push((self.place, line.len()));
        line.push(b'\n');
        self.place += line.len() as u64;
        self.hashes.push(hash);
        let text = block.text(self.at.len());
        self.sizes.push(SizedBlock {
            len: text.len(),
            marked: text.contains(MARK),
            place: block.place.clone(),
            kind: priority(block),
            time: self.time,
            picture: block.is_picture(),
            blob: block.blob.as_ref().filter(|_| block.is_picture()).cloned(),
        });
        // A full disk shows when the file is closed.
        let _ = self.out.write_all(&line);
    }

    /// Cut a text that is too large for one portion, and leave out what was
    /// given before.
    fn push(&mut self, mut block: Block) {
        let added: Vec<_> = (block.lines.iter())
            .filter(|(_, added, _)| *added)
            .map(|(.., line)| line.as_str())
            .collect();
        if added.iter().all(|line| line.trim().is_empty()) {
            return;
        }
        // The whole text's hash finds repeats within one collect. In `given`
        // each part stands on its own, so a part read before is left out alone.
        let sum = hash(&[&block.place, &added.join("\n")]);
        if !self.given.insert(sum) {
            return;
        }
        let room = PORTION - 2_000;
        let mut lines: Vec<_> = std::mem::take(&mut block.lines);
        // One line of a text can be longer than a portion.
        if lines.iter().any(|(.., line)| line.len() > room) {
            lines = lines
                .into_iter()
                .flat_map(|(n, added, line)| {
                    let parts = split(&line, room);
                    parts.into_iter().map(move |part| (n, added, part))
                })
                .collect();
        }
        let mut parts = Vec::new();
        let mut from = 0;
        while from < lines.len() {
            let mut size = 0;
            let fits = lines[from..].iter().take_while(|(.., line)| {
                size += line.len() + 2;
                size <= room
            });
            let to = from + fits.count().max(1);
            parts.push((from, to));
            if to == lines.len() {
                break;
            }
            from = to.saturating_sub(AGAIN).max(from + 1);
        }
        let total = parts.len();
        let whole = sum.to_string();
        let mut first = None;
        for (part, (from, to)) in parts.into_iter().enumerate() {
            let key = hash(&[&whole, &(part + 1).to_string(), &total.to_string()]);
            if self.earlier.contains(&key) {
                continue;
            }
            block.first = *first.get_or_insert(self.at.len());
            if block.first == self.at.len() {
                self.sources.entry(block.source()).or_insert(block.first);
            }
            block.lines = lines[from..to].to_vec();
            self.write(&block, key);
        }
    }

    fn picture(
        &mut self,
        place: &str,
        commit: Option<String>,
        blob: Option<String>,
        file: Option<String>,
    ) {
        let id = blob.as_deref().or(file.as_deref()).unwrap_or_default();
        let sum = hash(&["picture", id]);
        if !self.given.insert(sum) {
            return;
        }
        if self.earlier.contains(&sum) {
            return;
        }
        let block = Block {
            place: place.to_owned(),
            file: commit.is_some(),
            commit,
            url: self.url.clone(),
            blob,
            picture: file,
            stamp: self.stamp.clone(),
            first: self.at.len(),
            lines: Vec::new(),
            value: None,
        };
        self.write(&block, sum);
    }

    fn reading_plan(&mut self, previous: &Value) -> Vec<Portion> {
        let count = |key: &str| previous[key].as_u64().unwrap_or(0) as usize;
        self.read.full_parts = count("full_parts");
        self.read.images_read = count("images_read");
        self.read.values_read = count("values_read");
        let text_limit = READ.saturating_sub(self.read.full_parts);
        let mut texts: Vec<_> = (0..self.sizes.len())
            .filter(|&id| !self.sizes[id].picture)
            .collect();
        let mut full = pack(texts.iter().copied(), &self.sizes);
        if full.len() > text_limit {
            texts.sort_by_key(|&id| (self.sizes[id].kind, Reverse(self.sizes[id].time)));
            full = pack(texts.into_iter(), &self.sizes);
            let kept = text_limit.min(full.len());
            for (_, blocks) in full.drain(kept..) {
                for id in blocks {
                    let place = self.sizes[id].place.clone();
                    self.skip("full reading limit", &place);
                }
            }
        }
        full.sort_by_key(|(marked, _)| !marked);
        let mut images: Vec<_> = (0..self.sizes.len())
            .filter(|&id| self.sizes[id].picture)
            .collect();
        images.sort_by_key(|&id| Reverse(self.sizes[id].time));
        let mut shown = Vec::new();
        let image_limit = IMAGE_LIMIT.saturating_sub(self.read.images_read);
        for id in images {
            let item = &self.sizes[id];
            let why = if shown.len() == image_limit {
                "picture limit"
            } else if item.blob.as_ref().is_some_and(|blob| {
                blob_size(&self.repository, blob).is_none_or(|size| size > PICTURE as u64)
            }) {
                "large picture"
            } else {
                shown.push(id);
                continue;
            };
            let place = item.place.clone();
            self.skip(why, &place);
        }
        self.read.images = shown.len() + self.read.images_read;
        full.into_iter()
            .map(|(_, blocks)| Portion {
                blocks,
                pictures: false,
                values: false,
            })
            .chain(shown.chunks(PICTURES).map(|ids| Portion {
                blocks: ids.to_vec(),
                pictures: true,
                values: false,
            }))
            .collect()
    }

    fn candidates_in(&mut self, checker: &Checker, place: CandidatePlace<'_>, text: &str) {
        let lines = offsets(text, 1);
        let values = checker.audit_values(
            text,
            place.place,
            &lines,
            0..text.len(),
            &mut self.marks,
            None,
        );
        self.candidates(place, values);
    }

    fn write_values(&mut self, checker: &Checker) -> Vec<Portion> {
        let start = self.at.len();
        let limit = VALUE_PARTS.saturating_sub(self.read.values_read);
        let mut values = std::mem::take(&mut self.values);
        values.sort_by_cached_key(|block| {
            let value = block.value.as_ref().expect("listed value");
            // Sorting by suffix keeps hosts of a domain together.
            let suffix = host_kind(&value.kind).then(|| {
                value
                    .text
                    .bytes()
                    .rev()
                    .map(|b| b.to_ascii_lowercase())
                    .collect::<Vec<_>>()
            });
            (value_priority(&value.kind), suffix)
        });
        let mut portions: Vec<Portion> = Vec::new();
        let mut room = 0;
        for mut block in values {
            let source = self.sources.get(&block.source()).copied();
            let value = block.value.as_mut().expect("listed value");
            value.source = source;
            let mark = value
                .text
                .strip_prefix(MARK)
                .and_then(|text| text.strip_suffix(']'))
                .and_then(|text| text.parse::<usize>().ok())
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| self.marks.list.get(i));
            let sum = match mark {
                Some(mark) => hash(&[
                    "marked value",
                    &mark
                        .entry
                        .map_or_else(String::new, |entry| entry.to_string()),
                    mark.digest.as_deref().unwrap_or_default(),
                ]),
                None => hash(&["value", &checker.digest(&value.text)]),
            };
            if self.earlier.contains(&sum) {
                continue;
            }
            let host = host_kind(&value.kind);
            let size = block.text(self.at.len() + 1).len();
            if size > room {
                if portions.len() == limit {
                    let why = if host {
                        "unjudged hosts"
                    } else {
                        "unjudged values"
                    };
                    self.skipped.entry(why.into()).or_default().count += 1;
                    continue;
                }
                portions.push(Portion {
                    blocks: Vec::new(),
                    pictures: false,
                    values: true,
                });
                room = PORTION;
            }
            let id = self.at.len();
            portions.last_mut().expect("value portion").blocks.push(id);
            room = room.saturating_sub(size);
            block.first = id;
            self.write(&block, sum);
        }
        self.sizes.truncate(start);
        portions
    }

    /// A text on GitHub that is no part of a commit.
    fn text(&mut self, checker: &Checker, place: &str, text: &str, url: Option<&str>) {
        let text = text.replace("\r\n", "\n");
        let place = checker.hide(place, "", &mut self.marks);
        let shown = checker.hide(&text, "", &mut self.marks);
        self.read.texts += 1;
        self.url = url
            .filter(|u| u.starts_with("https://github.com/") && checker.mark(u).is_none())
            .map(Into::into);
        self.stamp = format!("{:x}", hash(&[&shown]));
        for finding in checker.text(&plain(&place), &text) {
            self.finding(finding);
        }
        self.candidates_in(
            checker,
            CandidatePlace {
                place: &place,
                commit: None,
                blob: None,
                file: false,
            },
            &text,
        );
        let lines = shown.lines().zip(1..);
        self.push(Block {
            place,
            file: false,
            commit: None,
            url: self.url.clone(),
            blob: None,
            picture: None,
            stamp: self.stamp.clone(),
            first: 0,
            lines: lines.map(|(l, n)| (n, true, l.to_owned())).collect(),
            value: None,
        });
        (self.url, self.stamp) = (None, String::new());
    }
}

/// A long line in pieces that overlap a little.
fn offsets(text: &str, first: usize) -> Vec<(usize, usize, bool)> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .zip(first..)
        .map(|(at, n)| (at, n, true))
        .collect()
}

fn split(line: &str, room: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    loop {
        let to = line.floor_char_boundary(from + room);
        out.push(line[from..to].to_owned());
        if to == line.len() {
            return out;
        }
        from = line.floor_char_boundary(to - 200);
    }
}

impl Taker for Collector {
    fn finding(&mut self, f: Finding) {
        // Line numbers of messages and comments say little: GitHub has none.
        let named = matches!(
            f.place.as_str(),
            "commit message" | "commit author" | "committer" | "a file name"
        );
        let file = f.commit.is_some()
            && !named
            && f.place != "a file with a private detail in its name"
            && f.place != "a file with a secret in its name";
        self.found.push(Found {
            mark: Mark {
                detail: f.stand_in.is_some(),
                entry: f.entry,
                digest: f.digest,
                kind: f.kind,
            },
            place: Place {
                place: f.place,
                line: f.line.filter(|_| file),
                commit: f.commit,
                url: self.url.clone(),
                file,
            },
            stamp: self.stamp.clone(),
        });
    }

    fn marks(&mut self) -> &mut Marks {
        &mut self.marks
    }

    fn candidates(&mut self, place: CandidatePlace<'_>, values: Vec<Candidate>) {
        for Candidate {
            kind,
            value,
            line,
            context,
            excerpt,
        } in values
        {
            let key = match kind {
                URL_HOST | BARE_HOST | "machine name" | "email address" => {
                    value.to_ascii_lowercase()
                }
                "network address" => value
                    .parse::<std::net::IpAddr>()
                    .map_or_else(|_| value.clone(), |ip| ip.to_string()),
                "MAC address" => value.to_ascii_lowercase().replace([':', '-', '.'], ""),
                "phone number" => value.replace([' ', '-', '(', ')', '.'], ""),
                _ => value.clone(),
            };
            if let Some(&id) = self.listed.get(&key) {
                let listed = self.values[id].value.as_mut().expect("listed value");
                listed.count += 1;
                if host_kind(kind)
                    && host_kind(&listed.kind)
                    && value_priority(kind) < value_priority(&listed.kind)
                {
                    listed.kind = kind.into();
                }
                continue;
            }
            self.listed.insert(key, self.values.len());
            self.values.push(Block {
                place: place.place.into(),
                file: place.file,
                commit: place.commit.map(Into::into),
                blob: place.blob.map(Into::into),
                url: self.url.clone(),
                picture: None,
                stamp: self.stamp.clone(),
                first: 0,
                lines: context,
                value: Some(Listed {
                    kind: kind.into(),
                    text: value,
                    count: 1,
                    line,
                    excerpt,
                    source: None,
                }),
            });
        }
    }

    fn repository_lines(&mut self, lines: &str) {
        self.repository_lines.extend(lines.lines().map(line_hash));
    }

    fn piece(&mut self, piece: Piece) {
        let Piece {
            commit,
            time,
            place,
            file,
            blob,
            lines,
        } = piece;
        self.time = time;
        if file {
            let new = self.file.0 != commit || self.file.1 != place;
            if new {
                self.read.files += 1;
                self.file = (commit.clone(), place.clone(), 0, false);
            }
            if pictured(&place) {
                // A merge may name the file again without a picture of its own.
                if let Some(blob) = blob.filter(|_| new) {
                    self.picture(&place, Some(commit), Some(blob), None);
                }
                return;
            }
            let why = generated(&place).or_else(|| {
                let Some(lines) = &lines else {
                    return Some("over 1 MB");
                };
                self.file.2 += lines.iter().map(|(.., l)| l.len() + 1).sum::<usize>();
                if self.file.2 > LARGE {
                    Some("over 1 MB")
                } else if lines.iter().any(|(.., l)| binary(l)) {
                    Some("binary")
                } else {
                    (lines.iter().any(|(.., l)| l.len() > LONG)).then_some("minified")
                }
            });
            if let Some(why) = why {
                // Once per file, whichever of its changes is the first left out.
                if !std::mem::replace(&mut self.file.3, true) {
                    self.skip(why, &place);
                }
                return;
            }
        } else if place == "commit author" {
            self.read.commits += 1;
        }
        let Some(lines) = lines else {
            self.skip("over 1 MB", &place);
            return;
        };
        self.push(Block {
            place,
            file,
            commit: Some(commit),
            url: None,
            blob,
            picture: None,
            stamp: String::new(),
            first: 0,
            lines,
            value: None,
        });
    }
}

/// What an audit collects, step by step. Findings are stored after each.
struct Collect<'a> {
    app: &'a App,
    audit: &'a Audit,
    checker: Checker,
    folder: &'a Folder,
    began: String,
    since: Option<String>,
    out: Collector,
}

/// Collect everything that is new into the audit's folder.
pub(super) async fn collect(
    app: &App,
    audit: &Audit,
    checker: Checker,
    folder: &Folder,
) -> Result<Index> {
    let _ = fs::remove_dir_all(&folder.0);
    super::private_dir(&folder.0)?;
    super::private_dir(&folder.repository())?;
    // The clocks of two computers differ a little: read a minute twice.
    let began: String = sqlx::query_scalar(
        "SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')",
    )
    .fetch_one(&app.db)
    .await?;
    let (refs, since) = sqlx::query_as::<_, (Value, Option<String>)>(
        "SELECT refs,to_char((since-interval '1 minute') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
         FROM leak_audits WHERE project_id=$1 AND lower(repository)=lower($2) AND status='done' AND refs IS NOT NULL
         ORDER BY since DESC LIMIT 1",
    )
    .bind(audit.project_id)
    .bind(&audit.repository)
    .fetch_optional(&app.db)
    .await?
    .unwrap_or_default();
    let known: Vec<String> = serde_json::from_value(refs).unwrap_or_default();
    let mut job = Collect {
        app,
        audit,
        checker,
        folder,
        began,
        since,
        out: Collector::new(folder, &audit.given)?,
    };
    sync::mirror(audit.project_id, &audit.repository, &folder.repository()).await?;
    job.texts().await?;
    job.names(&known).await?;
    job.history(&known).await?;
    job.releases().await?;
    job.finish().await
}

/// The same without GitHub: the folder has the repository already, and these
/// are its texts and the folder with the files of a release.
#[cfg(test)]
pub(super) async fn collect_from(
    app: &App,
    audit: &Audit,
    checker: Checker,
    folder: &Folder,
    texts: &[(&str, &str)],
    releases: &[(&str, &Path)],
) -> Result<Index> {
    let out = Collector::new(folder, &audit.given)?;
    let mut job = Collect {
        app,
        audit,
        checker,
        folder,
        began: "2026-01-01T00:00:00Z".into(),
        since: None,
        out,
    };
    let url = "https://github.com/example/calculator/pull/1";
    for (place, text) in texts {
        job.out.text(&job.checker, place, text, Some(url));
    }
    job.names(&[]).await?;
    job.history(&[]).await?;
    if let Some(((tag, files), older)) = releases.split_first() {
        let inside = folder.0.join("inside");
        super::private_dir(&inside)?;
        job.unpack(tag, Some(url), "1", files, &inside).await?;
        fs::remove_dir_all(inside)?;
        for (tag, _) in older {
            job.unopened(tag);
        }
    }
    job.store().await?;
    job.finish().await
}

impl Collect<'_> {
    fn repo(&self) -> Repository<'_> {
        self.audit.repo(self.app)
    }

    async fn store(&mut self) -> Result<()> {
        let found = std::mem::take(&mut self.out.found);
        findings::store(self.app, self.audit, &self.began, found).await
    }

    async fn rows(&self, read: Read<'_>) -> Result<Vec<Value>> {
        let rows = self.repo().get(read).await?;
        Ok(rows.as_array().cloned().unwrap_or_default())
    }

    /// Issues, pull requests, comments and reviews, the newest first.
    async fn texts(&mut self) -> Result<()> {
        let since = self.since.clone();
        let since = since.as_deref();
        let issues = self.rows(Read::Issues(since)).await?;
        let mut reviews = Vec::new();
        for pull in issues.iter().filter(|i| i["pull_request"].is_object()) {
            let number = pull["number"].as_i64().unwrap_or_default();
            reviews.extend(self.rows(Read::Reviews(number)).await?);
        }
        let comments = self.rows(Read::IssueComments(since)).await?;
        let remarks = self.rows(Read::ReviewComments(since)).await?;
        for issue in issues.iter().rev() {
            let pull = issue["pull_request"].is_object();
            let what = if pull { "pull request" } else { "issue" };
            let text = format!("{}\n\n{}", said(issue, "title"), said(issue, "body"));
            self.say(&format!("{what} #{}", issue["number"]), &text, issue);
        }
        for (what, rows, of) in [
            ("comment on", &comments, "issue_url"),
            ("review comment on", &remarks, "pull_request_url"),
            ("review of", &reviews, "pull_request_url"),
        ] {
            for row in rows.iter().rev() {
                let number = said(row, of).rsplit('/').next().unwrap_or_default();
                let body = said(row, "body");
                if !body.trim().is_empty() {
                    self.say(&format!("{what} #{number}"), body, row);
                }
            }
        }
        self.store().await
    }

    fn say(&mut self, place: &str, text: &str, row: &Value) {
        self.out.time = ["updated_at", "published_at", "submitted_at", "created_at"]
            .iter()
            .find_map(|field| row[field].as_str().and_then(rfc3339))
            .unwrap_or_default();
        self.out
            .text(&self.checker, place, text, row["html_url"].as_str());
    }

    /// Notes for changed releases, and files from the newest covered release.
    async fn releases(&mut self) -> Result<()> {
        let since = self.since.clone().unwrap_or_default();
        let new = |row: &Value| {
            ["created_at", "published_at", "updated_at"]
                .iter()
                .any(|at| row[at].as_str().is_some_and(|at| at >= since.as_str()))
        };
        let mut releases = self.rows(Read::Releases).await?;
        releases.retain(|row| row["draft"] != true);
        fn time(row: &Value) -> &str {
            row["published_at"]
                .as_str()
                .or(row["created_at"].as_str())
                .unwrap_or_default()
        }
        releases.sort_by(|a, b| {
            time(b)
                .cmp(time(a))
                .then_with(|| b["id"].as_i64().cmp(&a["id"].as_i64()))
        });
        let mut newest = None;
        for release in releases {
            let tag = said(&release, "tag_name");
            let notes = since.is_empty() || new(&release);
            if notes {
                let text = format!("{}\n\n{}", said(&release, "name"), said(&release, "body"));
                self.say(&format!("release {tag}"), &text, &release);
            }
            let embedded = release["assets"].as_array();
            // The release list usually includes the asset timestamps. Ask
            // separately if they are missing or the embedded list may be cut.
            let files = if !notes && embedded.is_none_or(|assets| assets.len() >= 100) {
                let id = release["id"].as_i64().unwrap_or_default();
                Some(self.rows(Read::Assets(id)).await?)
            } else {
                None
            };
            let changed = files
                .as_ref()
                .or(embedded)
                .is_some_and(|assets| assets.iter().any(new));
            if notes || changed {
                if newest.is_none() {
                    newest = Some((release, files));
                } else {
                    self.unopened(tag);
                }
            }
        }
        if let Some((release, files)) = newest {
            let tag = said(&release, "tag_name");
            let id = release["id"].as_i64().unwrap_or_default();
            let files = match files {
                Some(files) => files,
                None => self.rows(Read::Assets(id)).await?,
            };
            for asset in files {
                let dated = asset["updated_at"].is_string() || asset["created_at"].is_string();
                if since.is_empty() || !dated || new(&asset) {
                    self.asset(tag, &release, &asset).await?;
                }
            }
        }
        self.store().await
    }

    fn unopened(&mut self, tag: &str) {
        let tag = self.checker.hide(tag, "", &mut self.out.marks);
        self.out.skip("older release files", &tag);
    }

    /// One file of a release, and what its archives hold. Gone again after.
    async fn asset(&mut self, tag: &str, release: &Value, asset: &Value) -> Result<()> {
        let id = asset["id"].as_i64().context("a file without a number")?;
        let size = asset["size"].as_u64().unwrap_or_default();
        let name = said(asset, "name");
        let safe = !name.starts_with('.') && !name.contains(['/', '\0']) && !name.is_empty();
        let name = if safe { name } else { "file" };
        let (files, inside) = (self.folder.0.join("files"), self.folder.0.join("inside"));
        for dir in [&files, &inside] {
            super::private_dir(dir)?;
        }
        let path = files.join(name);
        let (_, got) = self.repo().fetch_asset(id, size, Some(&path)).await?;
        ensure!(got == size, "a release file arrived cut");
        let url = release["html_url"].as_str();
        self.out.time = release["published_at"]
            .as_str()
            .and_then(rfc3339)
            .unwrap_or_default();
        self.unpack(tag, url, &id.to_string(), &files, &inside)
            .await?;
        for dir in [&files, &inside] {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    async fn unpack(
        &mut self,
        tag: &str,
        url: Option<&str>,
        id: &str,
        files: &Path,
        inside: &Path,
    ) -> Result<()> {
        let repository = self.folder.repository();
        // What the project's own files say in public is not private.
        let commit = match self.commit(&format!("refs/tags/{tag}")).await? {
            Some(commit) => commit,
            None => self.commit("HEAD").await?.unwrap_or_default(),
        };
        let found =
            scan::unpacked(self.checker.clone(), &repository, &commit, files, inside).await?;
        let url =
            url.filter(|u| u.starts_with("https://github.com/") && self.checker.mark(u).is_none());
        self.out.url = url.map(Into::into);
        // The same name can come back with another file.
        id.clone_into(&mut self.out.stamp);
        // `1.2.0: app.tar.gz/etc/settings`, with marks for what a name holds.
        let named = |place: &str| format!("release {tag}: {place}");
        let mut reported: HashMap<String, Reported> = HashMap::new();
        for mut finding in found {
            reported
                .entry(finding.place.clone())
                .or_default()
                .insert((finding.entry, finding.digest.clone()));
            let mut marks = Marks::default();
            let place = self.checker.hide(&named(&finding.place), "", &mut marks);
            finding.place = plain(&place);
            self.out.finding(finding);
        }
        let all = scan::places(files, inside);
        // An archive is read by what it holds.
        let archives: HashSet<&str> = (all.iter())
            .flat_map(|(_, place)| place.match_indices('/').map(|(at, _)| &place[..at]))
            .collect();
        let empty = Reported::new();
        for (path, place) in &all {
            self.out.read.files += 1;
            let heading = self.checker.hide(&named(place), "", &mut self.out.marks);
            let mut names = Reported::new();
            for (finding, private) in self.checker.built("a release file name", place) {
                if private.is_none() {
                    names.insert((finding.entry, finding.digest.clone()));
                    self.out.finding(finding);
                }
            }
            let values = self.checker.audit_values(
                place,
                &heading,
                &[(0, 1, true)],
                0..place.len(),
                &mut self.out.marks,
                Some(&names),
            );
            self.out.candidates(
                CandidatePlace {
                    place: &heading,
                    commit: None,
                    blob: None,
                    file: true,
                },
                values,
            );
            if !archives.contains(place.as_str()) {
                self.file_values(path, &heading, reported.get(place).unwrap_or(&empty))?;
                self.contents(path, &heading)?;
            }
        }
        (self.out.url, self.out.stamp) = (None, String::new());
        Ok(())
    }

    fn file_values(&mut self, path: &Path, place: &str, reported: &Reported) -> Result<()> {
        const WINDOW: usize = 4 << 20;
        const OVERLAP: usize = 128 << 10;
        const WINDOWS: usize = 4;
        let mut file = fs::File::open(path)?;
        let mut data = Vec::new();
        let (mut first, mut from) = (1, 0);
        let mut done = false;
        while !done {
            let mut windows = Vec::new();
            for _ in 0..WINDOWS {
                let got = (&mut file).take(WINDOW as u64).read_to_end(&mut data)?;
                done = got < WINDOW;
                // Keep the overlap in the original bytes, even for lossy text.
                let next = if done {
                    data.len()
                } else {
                    data.len() - OVERLAP / 2
                };
                windows.push((std::mem::take(&mut data), first, from, next));
                if done {
                    break;
                }
                let bytes = &windows.last().expect("a window").0;
                let keep = bytes.len() - OVERLAP;
                first += bytes[..keep].iter().filter(|&&b| b == b'\n').count();
                from = next - keep;
                data.extend_from_slice(&bytes[keep..]);
            }
            let checker = &self.checker;
            let prepare = |bytes: &[u8]| {
                let text = String::from_utf8_lossy(bytes).into_owned();
                let scan = checker.prepare_file_values(&text, place);
                (text, scan)
            };
            let scanned = if let [(bytes, ..)] = windows.as_slice() {
                vec![prepare(bytes)]
            } else {
                std::thread::scope(|scope| {
                    let jobs: Vec<_> = windows
                        .iter()
                        .map(|(bytes, ..)| scope.spawn(|| prepare(bytes)))
                        .collect();
                    jobs.into_iter()
                        .map(|job| job.join().expect("release value scan"))
                        .collect()
                })
            };
            // Assign marks and choose each value's first place in file order.
            for ((bytes, first, from, next), (text, scan)) in windows.into_iter().zip(scanned) {
                let from_text = String::from_utf8_lossy(&bytes[..from]).len();
                let next_text = if bytes.get(next).is_none_or(|b| b & 0xc0 != 0x80) {
                    text.len() - String::from_utf8_lossy(&bytes[next..]).len()
                } else {
                    String::from_utf8_lossy(&bytes[..next]).len()
                };
                let lines = offsets(&text, first);
                let mut values = scan.candidates(
                    &text,
                    &lines,
                    from_text..next_text,
                    &mut self.out.marks,
                    Some(reported),
                );
                let mut shared_lines = vec![None; lines.len()];
                let mut shared = |n: usize| {
                    let i = n - first;
                    *shared_lines[i].get_or_insert_with(|| {
                        let start = lines[i].0;
                        let end = lines.get(i + 1).map_or(text.len(), |line| line.0);
                        self.out
                            .repository_lines
                            .contains(&line_hash(text[start..end].trim_end_matches('\n')))
                    })
                };
                for value in &mut values {
                    value.context.retain(|(n, ..)| !shared(*n));
                    if shared(value.line) {
                        value.excerpt.clear();
                    }
                }
                self.out.candidates(
                    CandidatePlace {
                        place,
                        commit: None,
                        blob: None,
                        file: true,
                    },
                    values,
                );
            }
        }
        Ok(())
    }

    /// Hand one file of a release to the model, if it is text or a picture.
    fn contents(&mut self, path: &Path, place: &str) -> Result<()> {
        let size = fs::metadata(path)?.len();
        if pictured(&place) {
            if size > PICTURE as u64 {
                self.out.skip("large picture", place);
                return Ok(());
            }
            let data = fs::read(path)?;
            let name = format!("{:x}", Sha256::digest(&data));
            super::private_dir(&self.folder.0.join("pictures"))?;
            fs::write(self.folder.0.join("pictures").join(&name), data)?;
            self.out.picture(place, None, None, Some(name));
            return Ok(());
        }
        let why = generated(&place).or((size > LARGE as u64).then_some("over 1 MB"));
        if let Some(why) = why {
            self.out.skip(why, place);
            return Ok(());
        }
        let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
        if binary(&text) {
            self.out.skip("binary", place);
            return Ok(());
        }
        let shown = self.checker.hide_lines(&text, place, &mut self.out.marks);
        if shown.iter().any(|l| l.len() > LONG) {
            self.out.skip("minified", place);
            return Ok(());
        }
        let lines = text
            .lines()
            .zip(shown)
            .zip(1..)
            .filter(|((raw, _), _)| !self.out.repository_lines.contains(&line_hash(raw)))
            .map(|((_, line), n)| (n, true, line))
            .collect();
        self.out.push(Block {
            place: place.into(),
            file: true,
            commit: None,
            url: self.out.url.clone(),
            blob: None,
            picture: None,
            stamp: self.out.stamp.clone(),
            first: 0,
            lines,
            value: None,
        });
        Ok(())
    }

    /// Whether the repository has each of these objects, one per line.
    async fn there(&self, ids: &[u8]) -> Result<Vec<bool>> {
        let mut cmd = git(&self.folder.repository());
        cmd.args(["cat-file", "--batch-check"]);
        let room = ids.len() * 3 + 1024;
        let (status, out, _) =
            process::execute(&mut cmd, ids, |p| process::capture(p, room)).await?;
        ensure!(
            status.success() && !out.truncated,
            "Cannot read the repository"
        );
        let text = String::from_utf8_lossy(&out.bytes);
        Ok(text.lines().map(|l| !l.ends_with(" missing")).collect())
    }

    async fn commit(&self, name: &str) -> Result<Option<String>> {
        let mut cmd = git(&self.folder.repository());
        cmd.args(["rev-parse", "-q", "--verify", "--end-of-options"]);
        cmd.arg(format!("{name}^{{commit}}"));
        let (status, out, _) =
            process::execute(&mut cmd, &[], |p| process::capture(p, 256)).await?;
        let id = String::from_utf8_lossy(&out.bytes).trim().to_owned();
        Ok(status.success().then_some(id))
    }

    /// Every ref: the object it names, whether that is a tag's own text, and
    /// its name.
    async fn refs(&self) -> Result<Vec<(String, bool, String)>> {
        let mut cmd = git(&self.folder.repository());
        cmd.args([
            "for-each-ref",
            "--format=%(objectname) %(objecttype) %(refname)",
        ]);
        let text = lossy(&mut cmd, 64 << 20).await?;
        let lines = text.lines().filter_map(|line| {
            let mut parts = line.splitn(3, ' ');
            let (id, kind, name) = (parts.next()?, parts.next()?, parts.next()?);
            Some((id.to_owned(), kind == "tag", name.to_owned()))
        });
        Ok(lines.collect())
    }

    /// The names of branches and tags, and what tags say. The checks read
    /// every name, the model those that are new or moved.
    async fn names(&mut self, known: &[String]) -> Result<()> {
        let known: HashSet<&str> = known.iter().map(String::as_str).collect();
        let mut new: [Vec<String>; 2] = Default::default();
        for (id, texted, name) in self.refs().await? {
            let (at, place, name) = if let Some(name) = name.strip_prefix("refs/heads/") {
                (0, "a branch name", name)
            } else if let Some(name) = name.strip_prefix("refs/tags/") {
                (1, "a tag name", name)
            } else {
                continue;
            };
            for finding in self.checker.text(place, name) {
                self.out.finding(finding);
            }
            self.out.candidates_in(
                &self.checker,
                CandidatePlace {
                    place,
                    commit: None,
                    blob: None,
                    file: false,
                },
                name,
            );
            if known.contains(id.as_str()) {
                continue;
            }
            new[at].push(self.checker.hide(name, "", &mut self.out.marks));
            if texted {
                let mut cmd = git(&self.folder.repository());
                cmd.args(["cat-file", "tag", &id]);
                let text = lossy(&mut cmd, LARGE).await?;
                let place = format!("text of the tag {name}");
                self.out.text(&self.checker, &place, &text, None);
            }
        }
        for (place, names) in ["branch names", "tag names"].into_iter().zip(new) {
            let lines = names.into_iter().zip(1..);
            self.out.push(Block {
                place: place.into(),
                file: false,
                commit: None,
                url: None,
                blob: None,
                picture: None,
                stamp: String::new(),
                first: 0,
                lines: lines.map(|(name, n)| (n, true, name)).collect(),
                value: None,
            });
        }
        self.store().await
    }

    /// Every commit that the last audit did not have, the newest first.
    async fn history(&mut self, known: &[String]) -> Result<()> {
        // A commit that a forced push took away is gone here: what came in
        // its place is read, and too much rather than too little.
        let mut ids: Vec<u8> = Vec::new();
        for id in known {
            ids.extend_from_slice(format!("{id}\n").as_bytes());
        }
        let there = self.there(&ids).await?;
        let not: String = (known.iter().zip(there))
            .filter(|(_, there)| *there)
            .map(|(id, _)| format!("^{id}\n"))
            .collect();
        let mut cmd = git(&self.folder.repository());
        cmd.args(["-c", "core.quotePath=false", "log", "-p", "-c", "-M"])
            .args(["--text", "-U3", "--full-index", "--no-color", "--no-notes"])
            .args([
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=",
                "--dst-prefix=",
            ])
            .arg("--format=%x00%H%x00%ct%x00%an <%ae>%x00%cn <%ce>%x00%B%x00")
            .args(["--all", "--stdin"]);
        let Self { checker, out, .. } = self;
        let mut scan = Scan::taking(checker, out);
        let (status, (), _) = process::execute(&mut cmd, not.as_bytes(), |pipe| async {
            let mut pipe = pipe;
            let read = scan.read(&mut pipe).await;
            // What is left would block the child for ever.
            tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
            read
        })
        .await?;
        ensure!(status.success(), "Cannot read the history");
        self.store().await
    }

    /// Cut the portions and write the index.
    async fn finish(self) -> Result<Index> {
        let refs = self.refs().await?;
        let mut refs: Vec<String> = refs.into_iter().map(|(id, ..)| id).collect();
        refs.sort();
        refs.dedup();
        let Self {
            mut out,
            folder,
            audit,
            began,
            checker,
            ..
        } = self;
        let full = out.reading_plan(&audit.read);
        let values = out.write_values(&checker);
        if let Some(unseen) = audit.skipped.get("unseen pictures").cloned() {
            out.skipped
                .insert("unseen pictures".into(), serde_json::from_value(unseen)?);
        }
        out.read.value_parts = out.read.values_read + values.len();
        let Collector {
            out: file,
            at,
            hashes,
            marks,
            read,
            skipped,
            ..
        } = out;
        file.into_inner().context("blocks")?.sync_all()?;
        let index = Index {
            format: INDEX_FORMAT,
            first: usize::try_from(audit.portion).unwrap_or_default(),
            portions: values.into_iter().chain(full).collect(),
            at,
            hashes,
            marks: marks.list,
            refs,
            began,
            read,
            skipped,
        };
        let path = folder.0.join("index.json");
        let draft = folder.0.join("index.new");
        fs::write(&draft, serde_json::to_vec(&index)?)?;
        fs::rename(draft, path)?;
        Ok(index)
    }
}

/// What Git says, whatever its encoding.
async fn lossy(cmd: &mut tokio::process::Command, most: usize) -> Result<String> {
    let (status, out, _) = process::execute(cmd, &[], |p| process::capture(p, most)).await?;
    ensure!(status.success(), "Cannot read the repository");
    Ok(String::from_utf8_lossy(&out.bytes).into_owned())
}

fn said<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or_default()
}

/// Pack text in the supplied order, with as much in each portion as fits.
fn pack(ids: impl Iterator<Item = usize>, sizes: &[SizedBlock]) -> Vec<(bool, Vec<usize>)> {
    let mut texts: Vec<(bool, Vec<usize>)> = Vec::new();
    let mut size = PORTION;
    for id in ids {
        let block = &sizes[id];
        if size + block.len > PORTION {
            texts.push((false, Vec::new()));
            size = 0;
        }
        let last = texts.last_mut().expect("a portion");
        last.0 |= block.marked;
        last.1.push(id);
        size += block.len;
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_value_parts_keep_priority_and_count_unjudged_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder(dir.path().into());
        let mut out = Collector::new(&folder, &[]).unwrap();
        let candidate = |kind, value| Candidate {
            kind,
            value,
            line: 1,
            context: Vec::new(),
            excerpt: "Example text. ".repeat(14),
        };
        let place = CandidatePlace {
            place: "example.md",
            commit: None,
            blob: None,
            file: true,
        };
        let kinds = [
            "API key",
            "connection string",
            "email address",
            "network address",
            "home folder",
            "account",
            "MAC address",
            "phone number",
            URL_HOST,
        ];
        let mut values: Vec<_> = (0..4_000)
            .map(|n| candidate(BARE_HOST, format!("host-{n}.example.xyz")))
            .collect();
        values.extend(
            kinds
                .iter()
                .rev()
                .map(|&kind| candidate(kind, format!("example {kind}"))),
        );
        values.push(candidate(URL_HOST, "host-0.example.xyz".into()));
        values.push(candidate(BARE_HOST, "one.example.net".into()));
        values.push(candidate(BARE_HOST, "one.example.com".into()));
        values.push(candidate(BARE_HOST, "two.example.net".into()));
        out.candidates(place, values);
        let checker = Checker::sample(&[]);
        let portions = out.write_values(&checker);
        assert_eq!(portions.len(), VALUE_PARTS);
        assert_eq!(
            portions.iter().map(|p| p.blocks.len()).sum::<usize>()
                + out.skipped["unjudged hosts"].count,
            4_003 + kinds.len()
        );
        out.out.flush().unwrap();
        let mut listed = Vec::new();
        folder
            .all(|_, block| {
                listed.push(block.value.unwrap());
                true
            })
            .unwrap();
        assert!(
            listed
                .windows(2)
                .all(|pair| value_priority(&pair[0].kind) <= value_priority(&pair[1].kind))
        );
        assert!(
            kinds
                .iter()
                .all(|kind| listed.iter().any(|v| v.kind == *kind))
        );
        let promoted = listed
            .iter()
            .find(|v| v.text == "host-0.example.xyz")
            .unwrap();
        assert_eq!(promoted.count, 2);
        assert_eq!(promoted.kind, URL_HOST);
        let net = listed
            .iter()
            .position(|v| v.text == "one.example.net")
            .unwrap();
        assert_eq!(listed[net + 1].text, "two.example.net");
    }

    #[test]
    fn text_portions_hold_as_much_as_fits() {
        let sizes = [
            (PORTION - 10, false),
            (20, false),
            (PORTION - 50, true),
            (PORTION + 1, false),
        ]
        .map(|(len, marked)| SizedBlock {
            len,
            marked,
            kind: 0,
            place: String::new(),
            time: 0,
            picture: false,
            blob: None,
        });
        assert_eq!(
            pack(0..sizes.len(), &sizes),
            [(false, vec![0]), (true, vec![1, 2]), (false, vec![3])]
        );
        assert!(pack(0..0, &[]).is_empty());
    }

    #[test]
    fn a_long_line_is_cut_into_pieces_that_overlap() {
        let line = "sum é ".repeat(2_000);
        let parts = split(&line, 5_000);
        assert!(parts.iter().all(|p| p.len() <= 5_000));
        assert!(parts.windows(2).all(|w| {
            let end = &w[0][w[0].ceil_char_boundary(w[0].len() - 100)..];
            w[1].contains(end)
        }));
        assert!(line.starts_with(&parts[0]) && line.ends_with(parts.last().unwrap()));
        assert_eq!(split("short", 5_000), ["short"]);
    }

    #[test]
    fn what_programs_write_is_named_by_its_reason() {
        assert_eq!(generated("web/package-lock.json"), Some("lock file"));
        assert_eq!(generated("Cargo.lock"), Some("lock file"));
        assert_eq!(generated("dist/app.min.js"), Some("minified"));
        assert_eq!(generated("src/main.rs"), None);
        assert_eq!(generated("docs/lock.md"), None);
    }
}
