//! A small, conservative HTML-to-text pass. Its output is untrusted text for
//! a model, never markup for a browser, so it aims to be readable and
//! linear-time rather than exact: script/style/template and navigation-like
//! blocks are dropped, tags stripped, common entities decoded, whitespace
//! collapsed, and link targets kept as `text (url)`.
use reqwest::Url;
use std::borrow::Cow;

/// Elements whose content is raw text up to the matching end tag.
const RAW: &[&str] = &[
    "script",
    "style",
    "noscript",
    "template",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
];
/// Navigation-like blocks dropped in the first pass.
const NOISE: &[&str] = &[
    "nav", "aside", "footer", "form", "button", "select", "svg", "menu", "dialog", "math",
];
/// Elements that never have content or an end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr", "param",
];
/// Elements that start a new line.
const BLOCK: &[&str] = &[
    "address",
    "article",
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "header",
    "hr",
    "main",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tbody",
    "thead",
    "tr",
    "ul",
    "details",
    "summary",
    "caption",
];
const MAX_LINK: usize = 500;

/// Readable text of an HTML page. When dropping navigation-like blocks
/// leaves almost nothing (for example an unclosed `<form>` around the whole
/// page), the page is extracted again without dropping them.
pub(super) fn html(src: &str, base: &Url) -> String {
    let quiet = extract(src, base, true);
    if quiet.len() < 200 {
        let all = extract(src, base, false);
        if all.len() > quiet.len().saturating_mul(4) {
            return all;
        }
    }
    quiet
}

#[derive(Default)]
struct Out {
    s: String,
    space: bool,
}

impl Out {
    fn text(&mut self, t: &str) {
        for ch in t.chars() {
            if ch.is_whitespace() {
                if !self.s.is_empty() && !self.s.ends_with('\n') {
                    self.space = true;
                }
            } else if !ch.is_control() {
                if self.space {
                    self.s.push(' ');
                    self.space = false;
                }
                self.s.push(ch);
            }
        }
    }

    /// End the current line; `n` = 2 leaves one blank line.
    fn line(&mut self, n: usize) {
        self.space = false;
        while self.s.ends_with(' ') {
            self.s.pop();
        }
        if self.s.is_empty() {
            return;
        }
        let have = self.s.len() - self.s.trim_end_matches('\n').len();
        for _ in have..n {
            self.s.push('\n');
        }
    }
}

fn find(hay: &str, needle: &str, from: usize) -> Option<usize> {
    hay.get(from..)?.find(needle).map(|p| p + from)
}

/// The end of a tag starting at `j` (just after its name): the index of
/// its `>` and the index after it. Quoted attribute values may hold `>`.
fn scan_tag(b: &[u8], mut k: usize) -> (usize, usize) {
    while k < b.len() {
        match b[k] {
            q @ (b'"' | b'\'') => {
                k += 1;
                while k < b.len() && b[k] != q {
                    k += 1;
                }
                k += 1;
            }
            b'>' => return (k, k + 1),
            _ => k += 1,
        }
    }
    (b.len(), b.len())
}

/// One attribute's decoded value.
fn attr(attrs: &str, want: &str) -> Option<String> {
    let b = attrs.as_bytes();
    let mut k = 0;
    while k < b.len() {
        while k < b.len() && (b[k].is_ascii_whitespace() || b[k] == b'/') {
            k += 1;
        }
        let start = k;
        while k < b.len() && !b[k].is_ascii_whitespace() && b[k] != b'=' && b[k] != b'/' {
            k += 1;
        }
        let name = &attrs[start..k];
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        let mut value = None;
        if k < b.len() && b[k] == b'=' {
            k += 1;
            while k < b.len() && b[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
                let q = b[k];
                let v0 = k + 1;
                k = v0;
                while k < b.len() && b[k] != q {
                    k += 1;
                }
                value = Some(&attrs[v0..k.min(b.len())]);
                k += 1;
            } else {
                let v0 = k;
                while k < b.len() && !b[k].is_ascii_whitespace() {
                    k += 1;
                }
                value = Some(&attrs[v0..k]);
            }
        }
        if name.eq_ignore_ascii_case(want) {
            return value.map(|v| decode(v).into_owned());
        }
        if start == k {
            k += 1;
        }
    }
    None
}

fn extract(src: &str, base: &Url, skip_noise: bool) -> String {
    let b = src.as_bytes();
    // ASCII lowercasing keeps byte offsets, so finds in `lower` index `src`.
    let lower = src.to_ascii_lowercase();
    let mut out = Out::default();
    let mut title = String::new();
    let mut noise = 0usize;
    let mut link: Option<(usize, String)> = None;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            let end = find(src, "<", i).unwrap_or(b.len());
            if noise == 0 {
                out.text(&decode(&src[i..end]));
            }
            i = end;
            continue;
        }
        if lower[i..].starts_with("<!--") {
            i = find(&lower, "-->", i + 4).map_or(b.len(), |p| p + 3);
            continue;
        }
        if matches!(b.get(i + 1), Some(b'!' | b'?')) {
            i = find(&lower, ">", i).map_or(b.len(), |p| p + 1);
            continue;
        }
        let closing = b.get(i + 1) == Some(&b'/');
        let name_start = i + 1 + usize::from(closing);
        if !b.get(name_start).is_some_and(u8::is_ascii_alphabetic) {
            if noise == 0 {
                out.text("<");
            }
            i += 1;
            continue;
        }
        let mut j = name_start;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b':') {
            j += 1;
        }
        let name = &lower[name_start..j];
        let (attrs_end, tag_end) = scan_tag(b, j);
        let attrs = &src[j..attrs_end];
        let self_closing = attrs.trim_end().ends_with('/');
        i = tag_end;
        if !closing && RAW.contains(&name) {
            let end = find(&lower, &format!("</{name}"), i).unwrap_or(b.len());
            if name == "title" && title.is_empty() {
                let mut t = Out::default();
                t.text(&decode(&src[i..end]));
                title = t.s;
            }
            i = find(&lower, ">", end).map_or(b.len(), |p| p + 1);
            continue;
        }
        if NOISE.contains(&name) {
            if skip_noise && !self_closing {
                if closing {
                    noise = noise.saturating_sub(1);
                } else {
                    noise += 1;
                }
            }
            continue;
        }
        if noise > 0 {
            continue;
        }
        match name {
            "br" => out.line(1),
            "li" if !closing => {
                out.line(1);
                out.text("- ");
            }
            "li" => out.line(1),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                out.line(2);
                if !closing {
                    let level = usize::from(name.as_bytes()[1] - b'0');
                    out.text(&format!("{} ", "#".repeat(level)));
                }
            }
            "p" | "blockquote" | "pre" | "table" | "section" | "article" | "main" | "figure" => {
                out.line(2)
            }
            "td" | "th" if closing => out.text(" "),
            "a" if !closing => {
                link = attr(attrs, "href")
                    .and_then(|h| base.join(h.trim()).ok())
                    .filter(|u| matches!(u.scheme(), "http" | "https"))
                    .map(|u| u.to_string())
                    .filter(|u| u.len() <= MAX_LINK)
                    .map(|u| (out.s.len(), u));
            }
            "a" => {
                if let Some((at, href)) = link.take() {
                    let shown = out.s.get(at..).unwrap_or("").trim();
                    if !shown.is_empty() && shown != href {
                        out.text(" ");
                        out.text(&format!("({href})"));
                    }
                }
            }
            n if BLOCK.contains(&n) => out.line(1),
            n if VOID.contains(&n) => {}
            _ => {}
        }
    }
    out.line(0);
    let body = out.s.trim_end().to_owned();
    if title.is_empty() {
        body
    } else {
        format!("Title: {title}\n\n{body}")
    }
}

/// Decode character references: numeric ones and a set of common names.
/// Anything unknown is left as written.
pub(super) fn decode(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let semi = rest.as_bytes()[1..]
            .iter()
            .take(12)
            .position(|c| *c == b';');
        if let Some(k) = semi
            && let Some(ch) = entity(&rest[1..1 + k])
        {
            out.push(ch);
            rest = &rest[k + 2..];
            continue;
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn entity(e: &str) -> Option<char> {
    if let Some(num) = e.strip_prefix('#') {
        let v = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        return Some(
            char::from_u32(v)
                .filter(|c| *c != '\0')
                .unwrap_or('\u{FFFD}'),
        );
    }
    Some(match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "middot" => '·',
        "bull" => '•',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "times" => '×',
        "divide" => '÷',
        "plusmn" => '±',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        _ => return None,
    })
}

/// Plain text, JSON, XML and Markdown: line endings normalised and control
/// characters other than newline and tab removed.
pub(super) fn plain(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

/// A one-line snippet from a provider: tags stripped, entities decoded,
/// whitespace collapsed.
pub(super) fn inline(s: &str) -> String {
    let mut bare = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => bare.push(c),
            _ => {}
        }
    }
    let mut out = Out::default();
    out.text(&decode(&bare));
    out.s
}

/// The longest prefix of `s` of at most `max` bytes that ends on a char
/// boundary.
pub(super) fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://example.com/dir/page.html").unwrap()
    }

    #[test]
    fn drops_scripts_styles_and_navigation() {
        let page = r#"<!doctype html><html><head><title>The &amp; Title</title>
            <style>body{color:red}</style><script>alert("<p>x</p>")</script></head>
            <body><nav><a href="/">Home</a> | <a href="/about">About</a></nav>
            <!-- a comment <p>hidden</p> -->
            <h1>Heading</h1><p>First   paragraph
            with  <b>bold</b> text.</p><p>Second&nbsp;one &lt;tag&gt; &#8212; &#x2014; &bogus; AT&T</p>
            <ul><li>one</li><li>two</li></ul>
            <footer>Copyright</footer><SCRIPT type="x">bad()</SCRIPT></body></html>"#;
        let t = html(page, &base());
        assert!(
            t.starts_with("Title: The & Title\n\n# Heading\n\nFirst paragraph with bold text."),
            "{t}"
        );
        assert!(t.contains("Second one <tag> — — &bogus; AT&T"), "{t}");
        assert!(t.contains("- one\n- two"), "{t}");
        for gone in [
            "color:red",
            "alert",
            "Home",
            "About",
            "hidden",
            "Copyright",
            "bad()",
        ] {
            assert!(!t.contains(gone), "{gone} in {t}");
        }
    }

    #[test]
    fn keeps_link_targets_resolved_against_the_page() {
        let t = html(
            r#"<p>See <a href="../other.html#x">the other page</a>, <a href='https://a.example/'>https://a.example/</a>
            and <a href="javascript:alert(1)">this</a> or <a href=mailto:x@y.z>mail</a> <a href="/img"><img src=x></a>.</p>"#,
            &base(),
        );
        assert!(
            t.contains("the other page (https://example.com/other.html#x)"),
            "{t}"
        );
        assert!(t.contains("https://a.example/ and this or mail ."), "{t}");
        assert!(!t.contains("javascript"), "{t}");
    }

    #[test]
    fn an_unclosed_noise_block_does_not_eat_the_page() {
        let body = "Real article text. ".repeat(20);
        let t = html(&format!("<form><p>{body}</p>"), &base());
        assert!(t.contains("Real article text."), "{t}");
    }

    #[test]
    fn hostile_markup_stays_linear_and_valid() {
        for page in [
            "<",
            "<<<<",
            "<a",
            "<a href='",
            "</",
            "<!--",
            "<!",
            "&",
            "&#",
            "&#xD800;",
            "&#0;",
            "&#99999999999;",
            "<p title=\">\">x</p>",
            "<scr<script>ipt>x",
            "<script>",
            "é<b>ü</b>€",
            "<a href=\"\u{0}\">x</a>",
        ] {
            let _ = html(page, &base());
        }
        assert_eq!(decode("&#xD800;&#0;&#65;"), "\u{FFFD}\u{FFFD}A");
        let deep = "<div>".repeat(50_000) + "x" + &"</div>".repeat(50_000);
        assert_eq!(html(&deep, &base()), "x");
    }

    #[test]
    fn helpers() {
        assert_eq!(
            inline("<strong>Rust</strong> &amp;  more\n text"),
            "Rust & more text"
        );
        assert_eq!(plain("a\r\nb\u{0}c\u{1b}[0m\td"), "a\nbc[0m\td");
        assert_eq!(clip("aé", 2), "a");
        assert_eq!(clip("abc", 5), "abc");
    }
}
