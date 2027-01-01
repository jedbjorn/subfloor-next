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
    github::{
        boundary::{Checker, Finding, MARK, Mark, Marks, Piece, Scan, Taker},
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
    collections::{BTreeMap, HashSet},
    fs,
    io::{BufWriter, Read as _, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// The text of one portion, in bytes.
pub(super) const PORTION: usize = 120_000;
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
}

impl Block {
    /// Its heading and text, as it stands in a prompt.
    pub(super) fn text(&self, id: usize) -> String {
        let mut out = format!("## Place {id}: {}", self.place);
        if let Some(commit) = &self.commit {
            out += &format!(", commit {}", &commit[..commit.len().min(12)]);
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
        self.lines.is_empty()
    }

    fn in_commit(&self) -> bool {
        self.file && self.commit.is_some()
    }

    /// The same as a finding keeps it. Marks mean nothing to a person.
    pub(super) fn at(&self, line: Option<usize>) -> Place {
        Place {
            place: plain(&self.place),
            line: line.filter(|_| self.in_commit() && !self.is_picture()),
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
pub(super) struct Counts {
    pub commits: usize,
    pub texts: usize,
    pub files: usize,
    pub images: usize,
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
}

/// Written last: with it the folder is complete.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Index {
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
        serde_json::from_slice(&fs::read(self.0.join("index.json")).ok()?).ok()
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
        Ok((status.success() && !out.truncated).then_some(out.bytes))
    }
}

fn hash(parts: &[&str]) -> u64 {
    let mut sum = Sha256::new();
    for part in parts {
        sum.update((part.len() as u64).to_be_bytes());
        sum.update(part.as_bytes());
    }
    u64::from_be_bytes(sum.finalize()[..8].try_into().expect("eight bytes"))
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
    text.contains('\0') || text.matches('\u{fffd}').count() * 20 > text.chars().count()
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

/// Takes what the checks read and find, and writes the blocks.
struct Collector {
    out: BufWriter<fs::File>,
    repository: PathBuf,
    place: u64,
    at: Vec<(u64, usize)>,
    hashes: Vec<u64>,
    /// Size in a prompt, whether it has marks, whether it is a picture.
    sizes: Vec<(usize, bool, bool)>,
    marks: Marks,
    found: Vec<Found>,
    /// Blocks that were given already, here or by an earlier try.
    given: HashSet<u64>,
    /// Those of an earlier try.
    earlier: HashSet<u64>,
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
            marks: Marks::default(),
            found: Vec::new(),
            given: HashSet::new(),
            earlier,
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
        if skipped.names.len() < NAMED && !skipped.names.contains(&name) {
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
        self.sizes
            .push((text.len(), text.contains(MARK), block.is_picture()));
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
        self.read.images += 1;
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
        };
        self.write(&block, sum);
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
        });
        (self.url, self.stamp) = (None, String::new());
    }
}

/// A long line in pieces that overlap a little.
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

    fn piece(&mut self, piece: Piece) {
        let Piece {
            commit,
            place,
            file,
            blob,
            lines,
        } = piece;
        if file {
            let new = self.file.0 != commit || self.file.1 != place;
            if new {
                self.read.files += 1;
                self.file = (commit.clone(), place.clone(), 0, false);
            }
            if pictured(&place) {
                // A merge names the file again without a picture of its own.
                // `look` shows no picture over PICTURE bytes.
                if let Some(blob) = blob.filter(|_| new) {
                    if blob_size(&self.repository, &blob).is_some_and(|size| size <= PICTURE as u64)
                    {
                        self.picture(&place, Some(commit), Some(blob), None);
                    } else {
                        self.skip("large picture", &place);
                    }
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
        } else if place == "commit message" {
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
    job.releases().await?;
    job.names(&known).await?;
    job.history(&known).await?;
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
    files: Option<&Path>,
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
    if let Some(files) = files {
        let inside = folder.0.join("inside");
        super::private_dir(&inside)?;
        job.unpack("v1.0.0", Some(url), "1", files, &inside).await?;
    }
    job.names(&[]).await?;
    job.history(&[]).await?;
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
        self.out
            .text(&self.checker, place, text, row["html_url"].as_str());
    }

    /// The notes and files of every release that changed.
    async fn releases(&mut self) -> Result<()> {
        let since = self.since.clone().unwrap_or_default();
        let new = |row: &Value| {
            ["created_at", "published_at", "updated_at"]
                .iter()
                .any(|at| row[at].as_str().is_some_and(|at| at >= since.as_str()))
        };
        for release in self.rows(Read::Releases).await? {
            if release["draft"] == true {
                continue;
            }
            let tag = said(&release, "tag_name").to_owned();
            if since.is_empty() || new(&release) {
                let text = format!("{}\n\n{}", said(&release, "name"), said(&release, "body"));
                self.say(&format!("release {tag}"), &text, &release);
            }
            let id = release["id"].as_i64().unwrap_or_default();
            for asset in self.rows(Read::Assets(id)).await? {
                // A list without times says nothing: read the file again.
                let dated = asset["updated_at"].is_string() || asset["created_at"].is_string();
                if since.is_empty() || !dated || new(&asset) {
                    self.asset(&tag, &release, &asset).await?;
                }
            }
        }
        self.store().await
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
        let url = url.filter(|u| u.starts_with("https://github.com/"));
        self.out.url = url.map(Into::into);
        // The same name can come back with another file.
        id.clone_into(&mut self.out.stamp);
        // `1.2.0: app.tar.gz/etc/settings`, with marks for what a name holds.
        let named = |place: &str| format!("release {tag}: {place}");
        for mut finding in found {
            let mut marks = Marks::default();
            let place = self.checker.hide(&named(&finding.place), "", &mut marks);
            finding.place = plain(&place);
            self.out.finding(finding);
        }
        let all = scan::places(files, inside);
        let ids = self.published(&all).await?;
        // An archive is read by what it holds.
        let archives: HashSet<&str> = (all.iter())
            .flat_map(|(_, place)| place.match_indices('/').map(|(at, _)| &place[..at]))
            .collect();
        for ((path, place), known) in all.iter().zip(ids) {
            self.out.read.files += 1;
            for (finding, private) in self.checker.built("a release file name", place) {
                if private.is_none() {
                    self.out.finding(finding);
                }
            }
            if !known && !archives.contains(place.as_str()) {
                self.contents(path, &named(place))?;
            }
        }
        (self.out.url, self.out.stamp) = (None, String::new());
        Ok(())
    }

    /// Hand one file of a release to the model, if it is text or a picture.
    fn contents(&mut self, path: &Path, place: &str) -> Result<()> {
        let place = self.checker.hide(place, "", &mut self.out.marks);
        let size = fs::metadata(path)?.len();
        if pictured(&place) {
            if size > PICTURE as u64 {
                self.out.skip("large picture", &place);
                return Ok(());
            }
            let data = fs::read(path)?;
            let name = format!("{:x}", Sha256::digest(&data));
            super::private_dir(&self.folder.0.join("pictures"))?;
            fs::write(self.folder.0.join("pictures").join(&name), data)?;
            self.out.picture(&place, None, None, Some(name));
            return Ok(());
        }
        let why = generated(&place).or((size > LARGE as u64).then_some("over 1 MB"));
        if let Some(why) = why {
            self.out.skip(why, &place);
            return Ok(());
        }
        let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
        if binary(&text) {
            self.out.skip("binary", &place);
            return Ok(());
        }
        let shown = self.checker.hide(&text, &place, &mut self.out.marks);
        if shown.lines().any(|l| l.len() > LONG) {
            self.out.skip("minified", &place);
            return Ok(());
        }
        let lines = shown.lines().zip(1..);
        self.out.push(Block {
            place,
            file: true,
            commit: None,
            url: self.out.url.clone(),
            blob: None,
            picture: None,
            stamp: self.out.stamp.clone(),
            first: 0,
            lines: lines.map(|(l, n)| (n, true, l.to_owned())).collect(),
        });
        Ok(())
    }

    /// Which of these files the repository has, too: their text is read there.
    async fn published(&self, files: &[(PathBuf, String)]) -> Result<Vec<bool>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::new();
        for (path, _) in files {
            input.extend_from_slice(path.to_str().unwrap_or("/dev/null").as_bytes());
            input.push(b'\n');
        }
        let mut cmd = git(&self.folder.repository());
        cmd.args(["hash-object", "--no-filters", "--stdin-paths"]);
        let room = files.len() * 66 + 1;
        let (status, ids, _) =
            process::execute(&mut cmd, &input, |p| process::capture(p, room)).await?;
        if !status.success() {
            // A name with a line break in it: read them all.
            return Ok(vec![false; files.len()]);
        }
        let there = self.there(&ids.bytes).await?;
        Ok(if there.len() == files.len() {
            there
        } else {
            vec![false; files.len()]
        })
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
            .arg("--format=%x00%H%x00%an <%ae>%x00%cn <%ce>%x00%B%x00")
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
            out,
            folder,
            audit,
            began,
            ..
        } = self;
        let Collector {
            out: file,
            sizes,
            at,
            hashes,
            marks,
            read,
            skipped,
            ..
        } = out;
        file.into_inner().context("blocks")?.sync_all()?;
        let index = Index {
            first: usize::try_from(audit.portion).unwrap_or_default(),
            portions: portions(&sizes),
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

/// As much text in each as fits, in the order it came. Those with marks go
/// first, pictures last.
fn portions(sizes: &[(usize, bool, bool)]) -> Vec<Portion> {
    let mut texts: Vec<(bool, Vec<usize>)> = Vec::new();
    let mut size = PORTION;
    let mut pictures = Vec::new();
    for (id, (len, marked, picture)) in sizes.iter().enumerate() {
        if *picture {
            pictures.push(id);
            continue;
        }
        if size + len > PORTION {
            texts.push((false, Vec::new()));
            size = 0;
        }
        let last = texts.last_mut().expect("a portion");
        last.0 |= marked;
        last.1.push(id);
        size += len;
    }
    texts.sort_by_key(|(marked, _)| !marked);
    let texts = texts.into_iter().map(|(_, blocks)| Portion {
        blocks,
        pictures: false,
    });
    let pictures = pictures.chunks(PICTURES).map(|ids| Portion {
        blocks: ids.to_vec(),
        pictures: true,
    });
    texts.chain(pictures).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portions_with_marks_come_first_and_pictures_last() {
        let text = |len| (len, false, false);
        let mut sizes = vec![
            text(PORTION - 10),
            (0, false, true),
            text(20),
            (PORTION - 50, true, false),
            text(PORTION + 1),
        ];
        sizes.extend([(0, false, true); PICTURES]);
        let cut = portions(&sizes);
        let ids: Vec<_> = cut.iter().map(|p| (p.pictures, p.blocks.clone())).collect();
        assert_eq!(ids[0], (false, vec![2, 3]));
        assert_eq!(ids[1], (false, vec![0]));
        assert_eq!(ids[2], (false, vec![4]));
        assert_eq!((ids[3].0, ids[3].1.len()), (true, PICTURES));
        assert_eq!((ids[4].0, ids[4].1.len()), (true, 1));
        assert_eq!(ids.len(), 5);
        assert!(portions(&[]).is_empty());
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
