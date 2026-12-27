//! Reading part of a long page: from a line on, by a search, and with long lists cut short.

use ekyuma_dom::parse_html;
use ekyuma_snapshot::{Overrides, View, full, snapshot, view};
use url::Url;

fn text(html: &str) -> String {
    let page = Url::parse("https://app.example.com/list").unwrap();
    full(&snapshot(
        &parse_html(html).unwrap(),
        &page,
        1,
        &Overrides::default(),
    ))
}

fn part(text: &str, max_chars: usize, from: usize, find: Option<&str>) -> String {
    view(
        text,
        &View {
            max_chars,
            from,
            find,
        },
    )
}

fn members() -> String {
    let rows: String = (1..=300)
        .map(|i| format!("<tr><td>{i}<td>Member {i}<td><button>Edit</button>"))
        .collect();
    text(&format!(
        "<h1>Members</h1><table>{rows}</table><a href=/next>Next</a>"
    ))
}

#[test]
fn a_cut_page_says_where_to_go_on_from_and_every_line_is_reached() {
    let whole = members();
    let mut from = 0;
    let mut seen = String::new();
    for _ in 0..100 {
        let got = part(&whole, 2_000, from, None);
        assert!(got.len() < 2_200, "{}", got.len());
        seen.push_str(&got);
        let Some(next) = got.split("with from=").nth(1) else {
            break;
        };
        from = next
            .split(',')
            .next()
            .unwrap()
            .parse()
            .expect("a line number");
    }
    for i in [1, 150, 300] {
        assert!(seen.contains(&format!("\"Member {i}\"")), "{i}");
    }
    assert!(seen.contains("link \"Next\""));
}

#[test]
fn a_search_brings_the_whole_row_and_what_it_sits_under() {
    let got = part(&members(), 2_000, 0, Some("member 257"));
    assert!(got.contains("1 lines match"), "{got}");
    assert!(got.contains("- table"), "{got}");
    assert!(got.contains("cell \"257\""), "{got}");
    assert!(got.contains("button \"Edit\""), "{got}");
    assert!(!got.contains("Member 256"), "{got}");

    let none = part(&members(), 2_000, 0, Some("Member 999"));
    assert!(none.contains("0 lines match"), "{none}");
    assert!(!none.contains("- "), "{none}");
}

#[test]
fn a_long_list_of_choices_is_cut_and_still_searched() {
    let options: String = (1..=200)
        .map(|i| {
            let chosen = if i == 120 { " selected" } else { "" };
            format!("<option{chosen}>District {i}")
        })
        .collect();
    let whole = text(&format!("<select aria-label=District>{options}</select>"));
    let got = part(&whole, 100_000, 0, None);
    assert!(got.contains("option \"District 1\""), "{got}");
    assert!(got.contains("option \"District 120\" checked"), "{got}");
    assert!(got.contains("more options"), "{got}");
    assert!(!got.contains("\"District 90\""), "{got}");
    assert!(part(&whole, 100_000, 0, Some("district 90")).contains("\"District 90\""));
}

#[test]
fn a_search_in_a_page_laid_out_in_one_table_still_shows_the_match() {
    let filler: String = (0..2000).map(|i| format!("<p>para {i}</p>")).collect();
    let whole = text(&format!(
        "<table><tr><td>{filler}<p>needle</p></td></tr></table>"
    ));
    let got = part(&whole, 2_000, 0, Some("needle"));
    assert!(got.contains("needle\""), "{got}");
    assert!(!got.contains("para 1\""), "{got}");
}

#[test]
fn options_a_page_built_itself_keep_their_references() {
    let options: String = (1..=40)
        .map(|i| format!("<div role=option tabindex=0>Choice {i}</div>"))
        .collect();
    let got = part(
        &text(&format!("<div role=listbox>{options}</div>")),
        100_000,
        0,
        None,
    );
    assert!(got.contains("\"Choice 33\""), "{got}");
    assert!(!got.contains("more options"), "{got}");

    // A name cannot pass for the mark of the chosen one.
    let forged: String = (1..=100)
        .map(|i| format!("<option>n{i}&quot; checked"))
        .collect();
    let got = part(
        &text(&format!("<select>{forged}</select>")),
        100_000,
        0,
        None,
    );
    assert!(got.contains("more options"), "{got}");
}
