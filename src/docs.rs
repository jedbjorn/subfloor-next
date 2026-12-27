//! Offline operator guides. The same six sources and section IDs ship in
//! web/build-help.mjs. A request can select text here, never a file to open.
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

pub const PAGES: &[(&str, &str)] = &[
    ("workspace", include_str!("../docs/workspace.md")),
    ("models", include_str!("../docs/models.md")),
    ("delivery", include_str!("../docs/delivery.md")),
    ("jobs", include_str!("../docs/jobs.md")),
    ("admin", include_str!("../docs/admin.md")),
    ("tailscale", include_str!("../docs/tailscale.md")),
];

pub fn site_url() -> &'static str {
    include_str!("../docs/site-url.txt").trim()
}

// Internal destinations shared with the app navigation. Paths here come
// from bundled guide names and fixed routes.
fn url_at(base: &str, path: &str) -> String {
    if base.contains("/blob/main/") {
        let (page, anchor) = path.split_once('#').unwrap_or((path, ""));
        let target = match page {
            "" | "index.html" | "guide/index.html" => "docs/README.md".to_owned(),
            _ => format!(
                "docs/{}.md",
                page.strip_prefix("help/")
                    .and_then(|name| name.strip_suffix(".html"))
                    .expect("known documentation path")
            ),
        };
        if anchor.is_empty() {
            format!("{base}{target}")
        } else {
            format!("{base}{target}#{anchor}")
        }
    } else {
        format!("{base}{path}")
    }
}

pub fn url(path: &str) -> String {
    url_at(site_url(), path)
}

const LIMIT: usize = 3968; // Leave room for the host reference marker inside 4 KiB.
const INVALID: &str =
    "Use a short topic or an exact Subfloor help section such as admin#live-drive.";
const MISSING: &str = "No matching Subfloor guide. Try a feature name or page#section.";

pub struct Section {
    pub id: String,
    pub link: String,
    url: String,
    title: &'static str,
    parent: &'static str,
    level: usize,
    blocks: Vec<String>,
    aliases: &'static str,
}

pub struct Index {
    pub sections: Vec<Section>,
    pub source: String,
}

pub static GUIDES: LazyLock<Index> = LazyLock::new(|| {
    let mut hash = Sha256::new();
    let mut sections = Vec::new();
    for &(page, markdown) in PAGES {
        hash.update(markdown);
        sections.extend(parse(page, markdown));
    }
    for (id, labels) in ALIASES.lines().filter_map(|line| line.split_once(' ')) {
        if let Some(section) = sections.iter_mut().find(|section| section.id == id) {
            section.aliases = labels;
        }
    }
    let revision = format!("{:x}", hash.finalize());
    Index {
        sections,
        source: format!("{} · {}", env!("CARGO_PKG_VERSION"), &revision[..12]),
    }
});

// Like helpSections(), remove punctuation before collapsing spaces. In
// particular, the number in a numbered heading is part of the link.
fn slug(title: &str) -> String {
    let mut slug = String::new();
    let mut space = false;
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            slug.push(c);
            space = false;
        } else if c == ' ' && !space {
            slug.push('-');
            space = true;
        }
    }
    slug
}

fn parse(page: &str, markdown: &'static str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut parent = "";
    let mut fence = None;
    let mut block = String::new();
    for line in markdown.lines().chain([""]) {
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().unwrap_or(' ');
        let length = trimmed.chars().take_while(|&c| c == marker).count();
        let literal = fence.is_some();
        if let Some((kind, size)) = fence {
            if marker == kind && length >= size && trimmed[length..].trim().is_empty() {
                fence = None;
            }
        } else if line.len() - trimmed.len() <= 3 {
            if matches!(marker, '`' | '~') && length >= 3 {
                fence = Some((marker, length));
            }
            if marker == '#'
                && (1..=6).contains(&length)
                && trimmed[length..].starts_with([' ', '\t'])
            {
                if let Some(last) = sections.last_mut()
                    && !block.is_empty()
                {
                    last.blocks.push(std::mem::take(&mut block));
                }
                let title = trimmed[length..].trim();
                let anchor = slug(title);
                let url = help_url(page, &anchor);
                sections.push(Section {
                    id: format!("{page}#{anchor}"),
                    link: format!("[{title}]({url})"),
                    url,
                    title,
                    level: length,
                    parent: if length > 2 { parent } else { "" },
                    blocks: vec![],
                    aliases: "",
                });
                if length == 2 {
                    parent = title;
                }
                continue;
            }
        }
        if !literal && trimmed.is_empty() {
            if let Some(last) = sections.last_mut()
                && !block.is_empty()
            {
                last.blocks.push(std::mem::take(&mut block));
            }
        } else {
            if !block.is_empty() {
                block.push('\n');
            }
            if literal || fence.is_some() {
                block.push_str(line);
            } else {
                rewrite_links(&mut block, line, page);
            }
        }
    }
    // Keep sample credentials, device identities and trust grants in the
    // human guide. An example can accidentally resemble a real inventory
    // entry. Only the host can supply the actual pairing command.
    for section in &mut sections {
        match section.id.as_str() {
            "tailscale#or-write-the-entry-yourself" => {
                section.blocks.truncate(1);
                section
                    .blocks
                    .push("See the linked guide for the private SSH configuration.".into());
            }
            "tailscale#4-pair-the-dev-runner" => {
                section.blocks.truncate(2);
                if let Some(steps) = section.blocks.get_mut(1) {
                    *steps = steps.lines().take(2).collect::<Vec<_>>().join("\n");
                }
                section.blocks.push("Use the exact command in Runner setup for that machine. See the linked guide for the private SSH configuration.".into());
            }
            "models#configure-opencode"
            | "delivery#get-a-private-ntfy-alert"
            | "tailscale#1-set-up-access-in-tailscale" => {
                for block in &mut section.blocks {
                    if block.starts_with("```json") {
                        *block = "See the linked guide for the configuration example.".into();
                    }
                }
            }
            _ => {}
        }
    }
    sections
}

pub fn help_url(page: &str, anchor: &str) -> String {
    url(&format!("help/{page}.html#{anchor}"))
}

// Keep the labels of source-only links and previews. Cite the published
// guides while leaving code examples intact.
fn rewrite_links(out: &mut String, mut line: &str, page: &str) {
    while let Some((before, rest)) = line.split_once('[')
        && let Some((label, rest)) = rest.split_once("](")
        && let Some((target, after)) = rest.split_once(')')
    {
        out.push_str(before);
        let (file, anchor) = target.split_once('#').unwrap_or((target, ""));
        let name = if file.is_empty() {
            page
        } else {
            file.strip_suffix(".md").unwrap_or("")
        };
        if let Some(&(_, source)) = PAGES.iter().find(|(p, _)| *p == name) {
            let id = if anchor.is_empty() {
                slug(source.lines().next().unwrap().trim_start_matches("# "))
            } else {
                anchor.to_owned()
            };
            out.push_str(&format!("[{label}]({})", help_url(name, &id)));
        } else {
            out.push_str(label);
        }
        line = after;
    }
    out.push_str(line);
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
}

// People often ask for a control's label or a goal, not the guide title.
// Keep the vocabulary beside the index and test every destination.
const ALIASES: &str = include_str!("docs/aliases.txt");

fn matches_in(text: &str, terms: &[&str]) -> usize {
    let lower = text.to_ascii_lowercase();
    terms
        .iter()
        .filter(|&&term| words(&lower).any(|w| w == term))
        .count()
}

fn score(section: &Section, query: &str, terms: &[&str]) -> usize {
    // Prefer phrases people use in the app, then matching headings.
    // Prose needs all significant terms together in a single paragraph.
    let aliases = section.aliases;
    let alias = aliases
        .split('|')
        .filter(|a| !a.is_empty() && query.contains(&format!(" {a} ")))
        .map(|a| a.split_whitespace().count())
        .max()
        .unwrap_or(0);
    let hits = matches_in(section.title, terms);
    if alias > 0 {
        return 100 * alias + hits;
    }
    if !terms.is_empty() && hits == terms.len() {
        return 30 + hits;
    }
    if terms.len() >= 2
        && section.blocks.iter().any(|block| {
            let lower = block.to_ascii_lowercase();
            terms.iter().all(|term| words(&lower).any(|w| w == *term))
        })
    {
        return 1 + hits;
    }
    0
}

pub struct Excerpt {
    pub section: &'static str,
    pub text: String,
}

pub fn search(query: &str) -> Result<Excerpt, &'static str> {
    find(query, false)
}

pub fn suggest(query: &str) -> Result<Excerpt, &'static str> {
    find(query, true)
}

fn matches_reference(section: &Section, reference: &str) -> bool {
    // Older replies in saved chats still contain this section's former URL.
    if let Some(base) = reference.strip_suffix("#native-helpers-and-independent-review") {
        return matches_reference(section, &format!("{base}#subagents-and-independent-review"));
    }
    reference == section.id
        || reference == section.url
        || reference
            .trim_start_matches('/')
            .trim_start_matches("help/")
            .split_once(".html#")
            .is_some_and(|parts| section.id.split_once('#') == Some(parts))
}

pub fn is_reference(reference: &str) -> bool {
    reference.contains('#')
        && GUIDES
            .sections
            .iter()
            .any(|section| matches_reference(section, reference))
}

fn find(query: &str, automatic: bool) -> Result<Excerpt, &'static str> {
    let limit = if automatic { 2304 } else { LIMIT };
    if query.len() > 256 || query.chars().any(char::is_control) {
        return Err(INVALID);
    }
    let raw = query.trim();
    let raw = if raw.eq_ignore_ascii_case("dev") {
        "admin#choose-a-dev-environment"
    } else {
        raw
    };
    let sections = &GUIDES.sections;
    if raw.contains('#') {
        return sections
            .iter()
            .enumerate()
            .find(|(_, s)| matches_reference(s, raw))
            .map(|(i, _)| excerpt(i, &[], &[], limit))
            .ok_or(INVALID);
    }
    let lower = raw.trim_end_matches('?').to_ascii_lowercase();
    if lower.is_empty()
        || lower.contains(['/', '\\', ':', '?', '=', '&', '@'])
        || lower.contains("..")
    {
        return Err(INVALID);
    }
    if let Some(i) = sections
        .iter()
        .position(|s| lower.eq_ignore_ascii_case(s.title))
    {
        return Ok(excerpt(i, &[], &[], limit));
    }
    let query = format!(" {} ", words(&lower).collect::<Vec<_>>().join(" "));
    const FILLER: &str = "a an the i my how can do does to in subfloor on me please help for up set setup configure about what is where enable show guide and are with you";
    let mut terms = words(&query)
        .filter(|word| !FILLER.split_whitespace().any(|w| w == *word))
        .collect::<Vec<_>>();
    terms.sort_unstable();
    terms.dedup();
    let mut ranked = sections
        .iter()
        .enumerate()
        .filter_map(|(i, section)| {
            let weight = score(section, &query, &terms);
            (weight > 0).then_some((i, weight))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
    let &(best, weight) = ranked.first().ok_or(MISSING)?;
    // Prose matches alone are too weak to inject help into an ordinary turn.
    if automatic && weight < 30 {
        return Err(MISSING);
    }
    let other = ranked
        .iter()
        .skip(1)
        .take(2)
        .filter_map(|&(i, n)| (n + 2 >= weight || n >= 100).then_some(i))
        .collect::<Vec<_>>();
    Ok(excerpt(best, &terms, &other, limit))
}

pub fn lookup(query: &str) -> Result<String, &'static str> {
    search(query).map(|result| result.text)
}

fn excerpt(index: usize, terms: &[&str], other: &[usize], limit: usize) -> Excerpt {
    let sections = &GUIDES.sections;
    let section = &sections[index];
    let mut text = format!("Subfloor {}\n", GUIDES.source);
    if !section.parent.is_empty() {
        text.push_str(section.parent);
        text.push_str(" → ");
    }
    text.push_str(&section.link);
    let mut related = String::new();
    for &i in other {
        related.push_str(&format!("\nAlso see {}", sections[i].link));
    }
    let mut blocks = section
        .blocks
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    // Some introductory headings are followed immediately by the first
    // concrete steps (for example enrolling a trusted machine).
    if blocks.iter().map(|b| b.len()).sum::<usize>() < 300
        && let Some(child) = sections.get(index + 1).filter(|s| s.level > section.level)
    {
        blocks.push(&child.link);
        blocks.extend(child.blocks.iter().map(String::as_str));
    }
    let ceiling = limit.saturating_sub(related.len() + "\n\n[… More in the linked guide.]".len());
    // Prefer a complete matching paragraph when a section is long. Never
    // cut through a command, a fence or a multibyte character.
    let mut start = 0;
    if !terms.is_empty()
        && !blocks.is_empty()
        && blocks.iter().map(|p| p.len() + 2).sum::<usize>() + text.len() > ceiling
    {
        let mut best = 0;
        for (i, block) in blocks.iter().enumerate() {
            let hits = matches_in(block, terms);
            if hits > best && text.len() + block.len() + 2 <= ceiling {
                best = hits;
                start = i;
            }
        }
        let mut size = text.len() + blocks[start].len() + 2;
        while start > 0 && size + blocks[start - 1].len() + 2 <= ceiling {
            start -= 1;
            size += blocks[start].len() + 2;
        }
    }
    let mut clipped = start > 0;
    for block in blocks.into_iter().skip(start) {
        if text.len() + block.len() + 2 > ceiling {
            clipped = true;
            break;
        }
        text.push_str("\n\n");
        text.push_str(block);
    }
    if clipped {
        text.push_str("\n\n[… More in the linked guide.]");
    }
    text.push_str(&related);
    Excerpt {
        section: &section.id,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn documentation_destinations_support_both_github_modes() {
        let pages = "https://example.github.io/project/";
        let repository = "https://github.com/example/project/blob/main/";
        for (page, markdown) in [
            ("help/admin.html#live-drive", "docs/admin.md#live-drive"),
            ("help/admin.html", "docs/admin.md"),
            ("guide/index.html", "docs/README.md"),
            ("index.html", "docs/README.md"),
            ("", "docs/README.md"),
        ] {
            assert_eq!(url_at(pages, page), format!("{pages}{page}"));
            assert_eq!(url_at(repository, page), format!("{repository}{markdown}"));
        }
    }

    #[test]
    fn headings_and_literal_examples_stay_distinct() {
        let sections = parse(
            "demo",
            "# Demo\n\n## 2. A  runner's VM!\n\n~~~text\n# example\n\n~~~\n\n### Next\nReady.",
        );
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[1].id, "demo#2-a-runners-vm");
        assert_eq!(sections[1].blocks, ["~~~text\n# example\n\n~~~"]);
        assert_eq!(sections[2].parent, "2. A  runner's VM!");
        assert_eq!(sections[2].blocks, ["Ready."]);
    }

    #[test]
    fn known_links_only_and_no_trust_examples() {
        let mut ids = BTreeSet::new();
        for section in &GUIDES.sections {
            assert!(ids.insert(section.id.as_str()), "{}", section.id);
            let url = section
                .link
                .split_once("](")
                .unwrap()
                .1
                .trim_end_matches(')');
            let text = lookup(&section.id).unwrap();
            assert!(text.len() <= LIMIT && text.contains(&section.link));
            assert_eq!(text, lookup(url).unwrap());
            let (page, anchor) = section.id.split_once('#').unwrap();
            for form in ["/help/", "help/", ""] {
                let link = format!("{form}{page}.html#{anchor}");
                assert_eq!(text, lookup(&link).unwrap());
            }
            assert_eq!(url, help_url(page, anchor));
            assert!(is_reference(url));
            assert!(!is_reference(&format!("{url}?private")));
            assert_eq!(text.matches("```").count() % 2, 0);
            for target in text.split("](").skip(1) {
                let (url, _) = target.split_once(')').unwrap();
                assert!(
                    GUIDES
                        .sections
                        .iter()
                        .any(|s| s.link.ends_with(&format!("]({url})"))),
                    "{url}"
                );
            }
            for private in [
                "IdentityFile",
                "builder.example.ts.net",
                "dev-builder",
                "builder-01",
                "sfdev",
                "--pair",
                "local-example",
                "REPLACE_IN_THE_PRIVATE_FILE",
            ] {
                assert!(!text.contains(private), "{}", section.id);
            }
        }
        for line in ALIASES.lines() {
            let (id, _) = line.split_once(' ').unwrap();
            assert!(ids.contains(id), "No destination for {id}");
        }
    }

    #[test]
    fn searches_for_operator_goals() {
        for (query, expected) in [
            ("dev", "admin#choose-a-dev-environment"),
            ("set up checks", "admin#give-adm-a-setup-goal"),
            (
                "How do I set up Live drive in Subfloor?",
                "admin#live-drive",
            ),
            ("Windows Revit", "admin#add-ons"),
            (
                "migrate my old subfloor project",
                "admin#transfer-v1-project-knowledge",
            ),
            (
                "onboard a legacy project",
                "admin#transfer-v1-project-knowledge",
            ),
            ("add-ons", "admin#add-ons"),
            ("configure SSH", "tailscale#what-a-person-does-once"),
            ("local VM", "tailscale#test-boxes"),
            (
                "Help me connect my first Linux dev VM.",
                "tailscale#test-boxes",
            ),
            ("onboard a test VM", "tailscale#test-boxes"),
            ("request a VM", "admin#use-test-boxes"),
            ("change box account", "admin#use-test-boxes"),
            (
                "private dev machine",
                "tailscale#let-devops-enroll-a-trusted-dev-machine",
            ),
            ("pair a dev machine", "tailscale#4-pair-the-dev-runner"),
            ("Tailscale", "tailscale#1-set-up-access-in-tailscale"),
            (
                "check my login",
                "tailscale#pair-the-host-and-use-official-sign-in",
            ),
            (
                "How do I connect my phone over Tailscale?",
                "tailscale#pair-the-host-and-use-official-sign-in",
            ),
            ("project invite", "tailscale#invite-collaborators"),
            ("CLI jobs", "jobs#start-a-job"),
            ("background test", "jobs#start-a-job"),
            (
                "job follow-up",
                "jobs#inspect-jobs-and-continue-automatically",
            ),
            ("Quality", "delivery#delivery-defaults"),
            ("policies", "delivery#delivery-defaults"),
            (
                "what is the difference between Solo and Team?",
                "workspace#add-a-project",
            ),
            ("Linux pilot", "workspace#try-next-on-two-small-projects"),
            ("Markdown", "workspace#md-converter"),
            (
                "get started",
                "workspace#start-the-server-and-connect-an-account",
            ),
            (
                "keep the reviewer separate",
                "models#subagents-and-independent-review",
            ),
            ("presets", "models#set-up-the-four-workloads"),
            ("How do I change the model?", "models#choose-a-lead"),
            (
                "cross-provider switch",
                "models#history-and-provider-changes",
            ),
            (
                "cross-provider helpers",
                "models#consult-other-models-during-a-build",
            ),
            ("proof expired", "delivery#keep-a-finished-output"),
            (
                "consolidate a feature",
                "delivery#keep-roadmap-streams-specific",
            ),
            ("GitHub", "delivery#check-a-github-pull-request"),
            ("ntfy", "delivery#get-a-private-ntfy-alert"),
            (
                "sync security alerts",
                "delivery#maintain-dependencies-across-projects",
            ),
        ] {
            assert_eq!(search(query).unwrap().section, expected, "{query}");
        }
        assert!(
            lookup("Quality or mixed helpers")
                .unwrap()
                .contains(&url("help/models.html"))
        );
        assert!(lookup("review").unwrap().contains("Also see"));
    }

    #[test]
    fn invalid_or_missing_never_falls_through_to_a_similar_topic() {
        for input in [
            "",
            " ",
            "not-a-feature-zzzz",
            "tailscale#missing",
            "unknown#live-drive",
            "models/../admin",
            "https://example.test/help/admin.html#live-drive",
            "/help/admin.html#live-drive?x",
            &format!("{}?private#live-drive", url("help/admin.html")),
            &format!("{}?private", help_url("admin", "live-drive")),
            &help_url("admin", "missing"),
            &format!(
                "{}../{}",
                site_url(),
                url("help/admin.html").strip_prefix(site_url()).unwrap()
            ),
            "#live-drive",
            "delivery\nquality",
            &"é".repeat(129),
        ] {
            assert!(lookup(input).is_err(), "{input}");
        }
    }
}
