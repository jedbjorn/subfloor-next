//! Files a page answers with that need opening: a compressed body and a PDF.
//! Strangers wrote them, so nothing here parses them inside the server. A
//! small program does, without network, files or credentials of the host, on
//! little memory and processor time, and its output is cut while it streams:
//! a tiny body that unpacks to gigabytes ends at the same limit as any page.
use crate::runner::process;
use base64::Engine;
use std::path::Path;

const PYTHON: &str = "/usr/bin/python3";
/// Poppler's text reader. Not every server has it.
const PDFTOTEXT: &str = "/usr/bin/pdftotext";

/// Its page painter, for a scanned PDF.
const PDFTOPPM: &str = "/usr/bin/pdftoppm";
/// Pages of a scan a model looks at in one go, and the time to paint them.
const SCANS: usize = 10;
const PAINT: std::time::Duration = std::time::Duration::from_secs(25);

const UNPACK: &str = "import sys, zlib
data = sys.stdin.buffer.read()
def run(bits):
    reader = zlib.decompressobj(bits)
    while data:
        out = reader.decompress(run.rest, 65536)
        run.rest = reader.unconsumed_tail
        if out:
            sys.stdout.buffer.write(out)
        elif reader.eof or not run.rest:
            return
run.rest = data
try:
    run(47)
except zlib.error:
    # Some servers send raw deflate under the same name.
    run.rest = data
    run(-15)
";

async fn read(program: &str, args: &[&str], body: &[u8], limit: usize) -> Option<(Vec<u8>, bool)> {
    let mut cmd = crate::runner::opencode::offline();
    process::reader_limits(&mut cmd);
    cmd.args(["--chdir", "/tmp", "--", program]).args(args);
    let (status, out, _) = process::execute(&mut cmd, body, |p| process::capture(p, limit))
        .await
        .inspect_err(|e| eprintln!("Research could not open a file: {e}"))
        .ok()?;
    // What was read before a damaged end still counts.
    (status.success() || !out.bytes.is_empty()).then_some((out.bytes, out.truncated))
}

/// A gzip or deflate body as it was before, at most `limit` bytes of it, and
/// whether that cut it.
pub(super) async fn unpack(body: &[u8], limit: usize) -> Option<(Vec<u8>, bool)> {
    read(PYTHON, &["-I", "-S", "-c", UNPACK], body, limit).await
}

pub(super) fn can_read_pdf() -> bool {
    Path::new(PDFTOTEXT).is_file()
}

/// The text of a PDF, at most `limit` bytes of it, and whether that cut it.
pub(super) async fn pdf(body: &[u8], limit: usize) -> Option<(String, bool)> {
    let args = ["-q", "-layout", "-enc", "UTF-8", "-", "-"];
    let (text, cut) = read(PDFTOTEXT, &args, body, limit).await?;
    Some((String::from_utf8_lossy(&text).into_owned(), cut))
}

/// The first pages of a PDF without text as JPEG pictures in base64, together
/// at most `limit` bytes. Empty when they cannot be painted.
pub(super) async fn scans(body: &[u8], limit: usize) -> Vec<String> {
    let mut pages = Vec::new();
    if !Path::new(PDFTOPPM).is_file() {
        return pages;
    }
    let mut left = limit;
    // What was painted in time is kept.
    let _ = tokio::time::timeout(PAINT, async {
        for page in 1..=SCANS {
            let n = page.to_string();
            // A fixed size, whatever size the page claims.
            let args = ["-q", "-jpeg", "-scale-to", "1568", "-f", &n, "-l", &n, "-"];
            let Some((jpeg, false)) = read(PDFTOPPM, &args, body, left).await else {
                return;
            };
            let data = base64::engine::general_purpose::STANDARD.encode(&jpeg);
            if crate::relay::picture(&data) != Some("image/jpeg") {
                return;
            }
            left -= jpeg.len();
            pages.push(data);
        }
    })
    .await;
    pages
}
