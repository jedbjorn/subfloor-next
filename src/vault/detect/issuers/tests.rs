//! Every secret-shaped sample is assembled at run time: this file is public.
use super::{API_KEY, AWS, GITHUB, GOOGLE, JWT, SLACK, checksum_of, real};

/// Made-up keys that pass their issuer's exact format.
pub(crate) mod samples {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};

    /// `n` characters of `alphabet`, different for each `seed`.
    pub(crate) fn random(seed: &str, alphabet: &str, n: usize) -> String {
        let letters: Vec<char> = alphabet.chars().collect();
        (0..n)
            .map(|i| {
                let hash = Sha256::digest(format!("{seed}/{i}").as_bytes());
                letters[usize::from(u16::from_be_bytes([hash[0], hash[1]])) % letters.len()]
            })
            .collect()
    }

    pub(super) const ALNUM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    pub(super) const HEX: &str = "0123456789abcdef";

    pub(super) fn summed(prefix: &str, seed: &str) -> String {
        let value = random(seed, ALNUM, 30);
        let sum = String::from_utf8(super::checksum_of(&value).to_vec()).unwrap();
        [prefix, "_", &value, &sum].concat()
    }

    pub(crate) fn github() -> String {
        summed("ghp", "github")
    }

    pub(super) fn part(value: &serde_json::Value) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
    }

    pub(super) fn jwt(body: serde_json::Value) -> String {
        [
            part(&serde_json::json!({"alg":"HS256","typ":"JWT"})),
            part(&body),
            random("signature", ALNUM, 43),
        ]
        .join(".")
    }

    /// A PEM block around `data`, in lines of 64.
    pub(super) fn pem(label: &str, data: &[u8]) -> String {
        let body = base64::engine::general_purpose::STANDARD.encode(data);
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----",
            lines.join("\n")
        )
    }

    pub(crate) fn private_key() -> String {
        let mut der = vec![0x30, 0x82, 0x01, 0x00];
        der.extend(random("der", ALNUM, 256).bytes());
        pem(&["PRIVATE", "KEY"].join(" "), &der)
    }
}
use samples::*;
use serde_json::json;

fn found(text: &str) -> Vec<&'static str> {
    real(text, "").into_iter().map(|(kind, _)| kind).collect()
}

/// Real-looking keys of the kinds that are written most.
fn keys() -> Vec<(String, &'static str)> {
    let a = |n| random("value", ALNUM, n);
    let soon = crate::attention::now() + 3600;
    let openai = ["sk-proj-", &a(40), "T3Blbk", "FJ", &random("b", ALNUM, 40)].concat();
    let anthropic = ["sk-ant-", "api03-", &a(93), "AA"].concat();
    vec![
        (github(), GITHUB),
        (summed("gho", "x"), GITHUB),
        (summed("npm", "y"), "npm token"),
        (
            ["github_", "pat_", &a(22), "_", &random("c", ALNUM, 59)].concat(),
            GITHUB,
        ),
        (
            [
                "AKIA",
                &random("aws", "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 16),
            ]
            .concat(),
            AWS,
        ),
        (openai, API_KEY),
        (["sk-", &random("d", HEX, 32)].concat(), API_KEY),
        (anthropic, "Anthropic key"),
        (
            ["sk-or-", "v1-", &random("e", HEX, 64)].concat(),
            "OpenRouter key",
        ),
        (
            [
                "xoxb-",
                &random("f", "123456789", 12),
                "-",
                &random("g", "123456789", 13),
                "-",
                &a(24),
            ]
            .concat(),
            SLACK,
        ),
        (
            ["hooks.slack.com/", "services/T0AB12CD3/B0AB12CD3/", &a(24)].concat(),
            "Slack webhook",
        ),
        (["AIza", &a(35)].concat(), GOOGLE),
        (["sk_", "live_", &a(24)].concat(), "Stripe key"),
        (["glpat-", &a(20)].concat(), "GitLab token"),
        (
            ["SG.", &a(22), ".", &random("h", ALNUM, 43)].concat(),
            "SendGrid key",
        ),
        (
            ["tskey-", "auth-", &a(16), "-", &random("i", ALNUM, 32)].concat(),
            "Tailscale key",
        ),
        (
            ["dop_", "v1_", &random("j", HEX, 64)].concat(),
            "DigitalOcean token",
        ),
        (jwt(json!({"sub":"u1","exp":soon})), JWT),
        (jwt(json!({"role":"service_role","ref":"abcdefghij"})), JWT),
        (private_key(), super::super::PRIVATE_KEY),
        (
            pem(
                &["OPENSSH", "PRIVATE", "KEY"].join(" "),
                &[b"openssh-key-v1\0".as_slice(), a(200).as_bytes()].concat(),
            ),
            super::super::PRIVATE_KEY,
        ),
    ]
}

#[test]
fn real_keys_are_found_in_the_places_they_turn_up() {
    for (value, kind) in &keys() {
        for (before, after) in [
            ("", ""),
            ("KEY=", "\n"),
            ("const k = \"", "\";"),
            ("Authorization: Bearer ", " # note"),
            ("see `", "`."),
            ("https://user:", "@example.com/x"),
            ("\"a\\n", "\\n\""),
        ] {
            let text = [before, value, after].concat();
            let hits = real(&text, "src/app.ts");
            assert_eq!(hits.len(), 1, "{kind} after {before:?}");
            assert_eq!(hits[0].0, *kind);
            assert_eq!(&text[hits[0].1.clone()], value, "{kind}");
        }
    }
    // A key inside a JSON string has its line breaks escaped.
    let service = json!({"private_key": private_key() + "\n"}).to_string();
    assert_eq!(found(&service), [super::super::PRIVATE_KEY]);
}

/// Someone who knows the form for made-up keys and writes it into a real one.
#[test]
fn example_written_into_a_real_key_hides_nothing() {
    for (value, kind) in &keys() {
        let block = *kind == super::super::PRIVATE_KEY;
        let middle = value.len() / 2;
        let after = super::ISSUERS
            .iter()
            .filter_map(|i| value.starts_with(i.prefix).then_some(i.prefix.len()))
            .max();
        for word in [
            "example",
            "EXAMPLE-",
            "-example",
            "_Example_",
            "example0000",
            "examplepassword",
        ] {
            let mut texts = vec![
                [word, "\n", value].concat(),
                [value, " ", word].concat(),
                [value, word].concat(),
                [&value[..middle], word, &value[middle..]].concat(),
                ["https://", word, ":", value, word, "@server.example/a"].concat(),
            ];
            if !block {
                texts.push([word, value].concat());
                texts.push([word, value, word].concat());
                texts.push([&value[..2], word, &value[2..]].concat());
                texts.push([&value[..after.unwrap()], word, &value[after.unwrap()..]].concat());
            } else {
                texts.push(value.replace('\n', &["\n", word, "\n"].concat()));
            }
            for text in texts {
                let hits = found(&["KEY=\"", &text, "\" # example"].concat());
                assert_eq!(hits, [*kind], "{word:?} in {text}");
            }
        }
    }
}

#[test]
fn a_key_cut_off_before_its_end_counts_whatever_line_follows() {
    let whole = private_key();
    let cut = whole.split("\n-----END").next().unwrap();
    for line in [
        "DB_HOST=server.example",
        "MAIL_HOST=example.com",
        "your-key-here",
        "example",
        "a b",
    ] {
        let hits = found(&[cut, line, ""].join("\n"));
        assert_eq!(hits, [super::super::PRIVATE_KEY], "{line}");
    }
}

#[test]
fn a_long_word_full_of_examples_is_read_in_seconds() {
    let filler = "0".repeat(16);
    let text = [&filler, "example", &filler, "aB3dE5"]
        .concat()
        .repeat(90_000);
    let started = crate::github::boundary::private::tests::busy();
    assert!(found(&text).is_empty());
    let key = [
        "-----BEGIN ",
        &["PRIVATE", "KEY"].join(" "),
        "-----\n",
        &text,
    ]
    .concat();
    assert!(found(&key).is_empty());
    let took = crate::github::boundary::private::tests::busy() - started;
    assert!(took.as_secs() < 5, "{took:?}");
}

#[test]
fn the_form_a_refusal_names_passes_everywhere() {
    for issuer in super::ISSUERS {
        let form = super::form(issuer.name);
        assert!(form.ends_with("example0000") && form.len() > 11, "{form}");
        let text = format!("token = \"{form}\"\npassword={form}{}", "0".repeat(60));
        assert!(real(&text, "").is_empty(), "{form}");
        assert!(super::super::shapes(&text).is_empty(), "{form}");
    }
}

#[test]
fn placeholders_public_values_and_ordinary_text_pass() {
    let a = |n| random("value", ALNUM, n);
    let past = crate::attention::now() - 3600;
    let mut bad_sum = github();
    let last = if bad_sum.ends_with('0') { "1" } else { "0" };
    bad_sum.replace_range(bad_sum.len() - 1.., last);
    let label = |kind: &str| [kind, "KEY"].join(" ");
    let mut lock = String::new();
    for n in 0..40 {
        use base64::Engine as _;
        let raw = random(&format!("lock{n}"), ALNUM, 64);
        lock += &format!(
            "\"integrity\": \"sha512-{}\",\n",
            base64::engine::general_purpose::STANDARD.encode(raw)
        );
        lock += &format!("checksum = \"{}\"\n", random(&format!("c{n}"), HEX, 64));
    }
    let image = {
        use base64::Engine as _;
        let raw: Vec<u8> = (0..60_000u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        format!(
            "<img src=\"data:image/png;base64,{}\">",
            base64::engine::general_purpose::STANDARD.encode(raw)
        )
    };
    let web = format!(
        "const firebaseConfig = {{\n  apiKey: \"AIza{}\",\n  authDomain: \"app.example.com\",\n}};",
        a(35)
    );
    let cases: Vec<(&str, String)> = vec![
        ("template", ["ghp", "_", &"x".repeat(36)].concat()),
        ("example words", ["ghp", "_your_token_here"].concat()),
        ("made-up checksum", bad_sum),
        ("repeated piece", ["ghp", "_", &"Ab3".repeat(12)].concat()),
        (
            "documentation AWS key",
            ["AKIA", "IOSFODNN7", "EXAMPLE"].concat(),
        ),
        (
            "AWS key with impossible digits",
            ["AKIA", "QWERTY0123456789"].concat(),
        ),
        ("dots", ["sk-", "ant-api03-..."].concat()),
        ("stars", ["sk-", &"*".repeat(32)].concat()),
        (
            "test name",
            ["sk-", "test-aaaa1111bbbbcccc2222dddd"].concat(),
        ),
        (
            "css class",
            ["sk-", "folding-cube-container-animation-2"].concat(),
        ),
        (
            "counted hex",
            ["sk-", "0123456789abcdef0123456789abcdef"].concat(),
        ),
        ("Stripe test key", ["sk_", "test_", &a(24)].concat()),
        ("Stripe publishable key", ["pk_", "live_", &a(24)].concat()),
        ("Slack placeholder", ["xoxb-", "your-token-here"].concat()),
        (
            "Slack short sample",
            ["xoxb-", "1234567890-abcdef"].concat(),
        ),
        (
            "Slack webhook sample",
            [
                "hooks.slack.com/services/T00000000/B00000000/",
                &"X".repeat(24),
            ]
            .concat(),
        ),
        ("Firebase web config", web),
        (
            "jwt.io sample",
            jwt(json!({"sub":"1234567890","name":"John Doe","iat":1516239022})),
        ),
        ("ended token", jwt(json!({"sub":"u1","exp":past}))),
        (
            "anon key",
            jwt(json!({"role":"anon","exp":crate::attention::now() + 99_999_999})),
        ),
        ("certificate", pem("CERTIFICATE", a(300).as_bytes())),
        ("public key", pem(&label("PUBLIC"), a(300).as_bytes())),
        (
            "private key header in code",
            format!(
                "if text.contains(\"-----BEGIN {}-----\") {{",
                label("PRIVATE")
            ),
        ),
        (
            "shortened private key",
            format!(
                "-----BEGIN {0}-----\nMIIEvQ...\n-----END {0}-----",
                label("RSA PRIVATE")
            ),
        ),
        (
            "private key that is words",
            format!(
                "-----BEGIN {0}-----\nnot a key\n-----END {0}-----",
                label("PRIVATE")
            ),
        ),
        (
            "private key of filler",
            pem(&label("PRIVATE"), &[b'a'; 300]),
        ),
        (
            "private key of no format",
            pem(&label("PRIVATE"), a(300).as_bytes()),
        ),
        (
            "ssh public key",
            format!(
                "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{} tester@example.com",
                a(43)
            ),
        ),
        ("lockfile", lock),
        ("image", image),
        (
            "commit ids",
            (0..20)
                .map(|n| random(&format!("g{n}"), HEX, 40) + "\n")
                .collect(),
        ),
        ("uuid", "7c9e6679-7425-40de-944b-e07fc1f90ae7".into()),
        (
            "environment",
            "TOKEN=${GITHUB_TOKEN}\nPASSWORD=changeme123\npassword: Hunter2Hunter2x".into(),
        ),
        ("fingerprint", format!("SHA256:{}", a(43))),
        (
            "words after the prefix",
            "glpat-example_token_for_docs_only sk_live_example0000 hf_exampleTokenForTheDocsPagesAndTestsOnly".into(),
        ),
    ];
    for (name, text) in &cases {
        assert!(
            real(text, "README.md").is_empty(),
            "{name}: {:?}",
            found(text)
        );
    }
    // The file a browser key comes in says it is public.
    let key = ["AIza", &a(35)].concat();
    assert!(real(&key, "app/google-services.json").is_empty());
    assert_eq!(real(&key, "server/geocode.py").len(), 1);
    // A key-shaped run inside a longer word is not a key.
    assert!(found(&["x", &github()].concat()).is_empty());
    assert!(found(&[&github(), "x"].concat()).is_empty());
}
