//! Pure Start-menu fixtures for Windows. No native launch or installed apps required.
use deskdive::desktop::win32_plan::{StartApp, start_app};

fn check(query: &str, entries: &[(&str, &str)], expected: Option<&str>) {
    let mut apps: Vec<_> = entries
        .iter()
        .map(|&(name, id)| StartApp {
            name: name.into(),
            id: id.into(),
        })
        .collect();
    for _ in 0..2 {
        assert_eq!(
            start_app(query, &apps),
            expected,
            "{query:?} in {entries:?}"
        );
        apps.reverse();
    }
}

#[test]
fn full_display_name_beats_a_partial_match() {
    for name in ["Google Chrome", "Microsoft Edge"] {
        let beta = format!("{name} Beta");
        check(name, &[(name, "Stable"), (&beta, "Beta")], Some("Stable"));
    }
}

#[test]
fn a_second_row_for_the_same_id_is_not_a_second_app() {
    let entries = [("Google Chrome", "Chrome"), ("Google Chrome", "Chrome")];
    check("Google Chrome", &entries, Some("Chrome"));
}

#[test]
fn distinct_copilot_and_edge_matches_need_a_choice() {
    for (short, first, second) in [
        ("Copilot", "Microsoft Copilot", "GitHub Copilot"),
        ("Edge", "Microsoft Edge", "Microsoft Edge Dev"),
    ] {
        check(short, &[(first, "A"), (second, "B")], None);
    }
    check("Copilot", &[("Copilot", "A"), ("Copilot", "B")], None);
}

#[test]
fn a_browser_request_never_selects_an_unrelated_shortcut() {
    let mut wrong = Vec::new();
    for name in [
        "Search",
        "Archive Manager",
        "ArcGIS Pro",
        "Operations Center",
        "Microsoft Edge WebView2 Runtime",
    ] {
        let apps = [StartApp {
            name: name.into(),
            id: "Other".into(),
        }];
        for query in ["browser", "web browser"] {
            if start_app(query, &apps).is_some() {
                wrong.push((query, name));
            }
        }
    }
    assert!(wrong.is_empty(), "unrelated matches: {wrong:?}");
}

#[test]
fn two_distinct_browsers_need_a_choice() {
    for query in ["browser", "web browser"] {
        check(
            query,
            &[("Google Chrome", "Chrome"), ("Microsoft Edge", "Edge")],
            None,
        );
    }
}
