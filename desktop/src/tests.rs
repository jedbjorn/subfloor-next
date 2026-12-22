use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

fn pixel(icon: &Image<'_>, x: usize, y: usize) -> [u8; 4] {
    let start = (y * icon.width() as usize + x) * 4;
    icon.rgba()[start..start + 4].try_into().unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn windows_carry_the_launchers_name() {
    let script = include_str!("../../scripts/install-launcher");
    let profile = LAUNCHER.strip_prefix("dev.subfloor.next.").unwrap();
    assert!(script.contains(&format!("\nprofile={profile}\n")));
    assert!(script.contains("/dev.subfloor.next.$profile.desktop"));
}

#[test]
fn tray_preserves_the_packaged_mark_and_only_tints_the_trial_top_tile() {
    let mark = tauri::include_image!("icons/32x32.png");
    let regular = tray_icon::idle(&mark, false);
    let trial = tray_icon::idle(&mark, true);
    assert_eq!(regular.rgba(), mark.rgba());
    assert_eq!(pixel(&trial, 16, 9), [50, 225, 175, 255]);
    let (originals, _) = mark.rgba().as_chunks::<4>();
    let (tints, _) = trial.rgba().as_chunks::<4>();
    for (original, tinted) in originals.iter().zip(tints) {
        assert_eq!(original[3], tinted[3]);
        if original != tinted {
            assert!(original[3] > 0 && original[1] >= 180 && original[2] == 255);
        }
    }
    for idle in [regular, trial] {
        let alert = tray_icon::with_alert(&idle);
        assert_eq!(pixel(&alert, 25, 6), [255, 190, 42, 255]);
        assert_eq!(pixel(&alert, 31, 6), [16, 26, 43, 255]);
        assert_eq!(pixel(&alert, 16, 9), pixel(&idle, 16, 9));
        assert_eq!(alert.rgba()[32 * 16 * 4..], idle.rgba()[32 * 16 * 4..]);
    }
}

#[test]
fn tray_badge_scales_to_the_shorter_edge() {
    for (width, height) in [(0, 0), (1, 1), (16, 16), (64, 32), (32, 64), (128, 128)] {
        let idle = Image::new_owned(vec![0; width * height * 4], width as u32, height as u32);
        let alert = tray_icon::with_alert(&idle);
        assert_eq!(
            (alert.width(), alert.height()),
            (idle.width(), idle.height())
        );
        assert_eq!(alert.rgba().len(), idle.rgba().len());
        if width > 0 {
            let inset = width.min(height) / 5;
            assert_eq!(pixel(&alert, width - 1 - inset, inset), [255, 190, 42, 255]);
        }
    }
}

#[test]
fn accepts_loopback_and_trusted_https_origins_only() {
    for value in [
        DEFAULT_SERVER,
        "http://localhost:3000",
        "http://127.0.0.42",
        "http://[::1]:39170/",
        "https://subfloor.example:443",
    ] {
        assert!(server_url(value).is_some(), "{value}");
    }
    for value in [
        "http://localhost.example",
        "http://127.0.0.1@example.org",
        "http://0.0.0.0",
        "http://[::2]",
        "https://user:pass@example.org",
        "https://example.org/path",
        "https://example.org?token=a",
        "https://example.org#b",
        "https://tauri.localhost",
        "file:///tmp/client",
        "bad URL",
    ] {
        assert!(server_url(value).is_none(), "{value}");
    }
}

#[test]
fn only_the_bundled_page_can_request_reconnection() {
    let origin = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };
    for path in ["/", "/index.html", "/access.html"] {
        assert!(offline_page(
            &Url::parse(&format!("{origin}{path}")).unwrap()
        ));
    }
    for path in [
        ".example/",
        "/nested/index.html",
        "/index.html?query",
        "/access.html?query",
        "/access.html#fragment",
        "/servers/index.html",
    ] {
        assert!(!offline_page(
            &Url::parse(&format!("{origin}{path}")).unwrap()
        ));
    }
    assert!(!offline_page(&Url::parse(DEFAULT_SERVER).unwrap()));
}

#[test]
fn external_links_are_web_urls_without_credentials() {
    assert!(browser_url(
        &Url::parse("https://example.org/path#top").unwrap()
    ));
    for value in [
        "file:///tmp",
        "javascript:alert(1)",
        "mailto:user@example.org",
        "tauri://localhost/",
        "http://ipc.localhost/",
        "https://user@example.org/path",
    ] {
        assert!(!browser_url(&Url::parse(value).unwrap()), "{value}");
    }
}

#[test]
fn legacy_documentation_navigation_opens_only_published_reading_pages() {
    for (base, pages, rejected) in [
        (
            "https://docs.example/site/",
            [
                "help/tailscale.html#1-set-up-access-in-tailscale",
                "guide/index.html",
            ],
            [
                "help/tailscale.html?project=private",
                "guide/script.js",
                "help/unknown.html",
            ],
        ),
        (
            "https://github.com/example/project/blob/main/",
            [
                "docs/tailscale.md#1-set-up-access-in-tailscale",
                "docs/README.md",
            ],
            [
                "docs/tailscale.md?project=private",
                "docs/private.md",
                "help/tailscale.html",
            ],
        ),
    ] {
        for path in pages {
            assert!(documentation_page(
                &Url::parse(&format!("{base}{path}")).unwrap(),
                base
            ));
        }
        for path in rejected {
            assert!(!documentation_page(
                &Url::parse(&format!("{base}{path}")).unwrap(),
                base
            ));
        }
    }
    assert!(!documentation_url(
        &Url::parse("https://example.org/help/tailscale.html").unwrap()
    ));
}

#[test]
fn only_small_successful_status_responses_connect() {
    let valid = r#"{"running":2,"action_needed":1}"#;
    let responses = [
        ("200 OK", valid.to_string()),
        ("302 Found\r\nLocation: /redirect", valid.to_string()),
        ("200 OK", r#"{"running":1}"#.to_string()),
        ("200 OK", format!("{valid}{}", " ".repeat(4096))),
        ("401 Unauthorized", valid.to_string()),
        ("503 Service Unavailable", valid.to_string()),
        ("403 Forbidden", "access denied".to_string()),
        ("200 OK", valid.to_string()),
    ];
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/api/status",
        server.local_addr().unwrap()
    ))
    .unwrap();
    let worker = std::thread::spawn(move || {
        for (code, body) in responses {
            let (mut stream, _) = server.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
            assert_eq!(lines.next().as_deref(), Some("GET /api/status HTTP/1.1"));
            assert!(lines.any(|line| line.is_empty()));
            write!(
                stream,
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    tauri::async_runtime::block_on(async {
        let client = status_client().unwrap();
        let StatusProbe::Available(status) = read_status(&client, &url).await else {
            panic!("valid status should connect");
        };
        assert_eq!((status.running, status.action_needed), (2, 1));
        for _ in 0..5 {
            assert!(matches!(
                read_status(&client, &url).await,
                StatusProbe::Unavailable
            ));
        }
        assert!(matches!(
            read_status(&client, &url).await,
            StatusProbe::Forbidden
        ));
        assert!(matches!(
            read_status(&client, &url).await,
            StatusProbe::Available(_)
        ));
    });
    worker.join().unwrap();
}

#[test]
fn server_changes_only_from_the_bundled_picker() {
    let parsed = |s: &str| servers::picker_selection(&Url::parse(s).unwrap());
    assert_eq!(
        parsed(&format!(
            "{BUNDLED}/connect?server=https%3A%2F%2Fteam.example"
        )),
        server_url("https://team.example")
    );
    for bad in [
        "https://team.example/connect?server=https://elsewhere.test".to_owned(),
        format!("{BUNDLED}.example/connect?server=https://elsewhere.test"),
        format!("{BUNDLED}/connect?server=http://example.org"),
        format!("{BUNDLED}/connect?server=https://example.org/secret"),
        format!("{BUNDLED}/connect?server=https://me:password@example.org"),
        format!("{BUNDLED}/connect?server=https://team.example&extra=1"),
    ] {
        assert!(parsed(&bad).is_none());
    }
}

#[test]
fn the_owner_token_goes_only_to_this_computer_s_own_server() {
    let own = |s: &str| owner::own(&Url::parse(s).unwrap(), 39170);
    assert!(own("http://127.0.0.1:39170/") && own("http://localhost:39170/"));
    for other in [
        "http://127.0.0.1:39172/",
        "http://127.0.0.1:5173/",
        "http://127.0.0.2:39170/",
        "https://127.0.0.1:39170/",
        "https://subfloor.example.ts.net/",
        "https://subfloor.example.ts.net:39170/",
        "http://[::1]:39170/",
    ] {
        assert!(!own(other), "{other}");
    }
}
