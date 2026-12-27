use ekyuma_dom::parse_html;
use ekyuma_snapshot::{Finding, audit};

fn found(body: &str) -> Vec<Finding> {
    let html = format!("<!doctype html><html lang=en><title>t</title><body>{body}");
    audit(&parse_html(&html).unwrap(), None, &str::to_owned)
}

fn rules(body: &str) -> Vec<&'static str> {
    found(body).into_iter().map(|f| f.rule).collect()
}

#[test]
fn what_is_named_in_any_of_the_usual_ways_is_let_pass() {
    let fine = [
        "<button>Save</button>",
        "<button aria-label=Close></button>",
        "<button title=Close></button>",
        "<button><img src=x.png alt=Close></button>",
        "<button><svg><title>Close</title></svg></button>",
        "<button><span aria-label=Close></span></button>",
        "<a href=/x>Home</a>",
        "<a>not a link, no address</a>",
        "<label for=a>Name</label><input id=a>",
        "<label>Name <input></label>",
        "<label>Size <select><option>S</option></select></label>",
        "<input placeholder=Search>",
        "<input type=hidden name=csrf>",
        "<input type=submit>",
        "<input type=button value=Go>",
        "<input type=image alt=Go>",
        "<h2 id=h>Cart</h2><div role=textbox aria-labelledby=h></div>",
        "<img src=a.png alt=''>",
        "<img src=a.png alt='A hen'>",
        "<img src=p.gif width=1 height=1>",
        "<div onclick=go()><a href=/x>Open</a></div>",
        "<div role=button tabindex=0 onclick=go()>Open</div>",
        "<div role=toolbar><div role=button tabindex=-1 onclick=go()>B</div></div>",
        "<div role=tab tabindex=-1 onclick=go()>Two</div>",
        "<div role=presentation onclick=close()></div>",
        "<a href=/x><span title=Home></span></a>",
        "<button><svg aria-labelledby=t1></svg></button><p id=t1>Close</p>",
        "<div hidden><button></button><img src=a.png></div>",
        "<button style='display:none'></button>",
    ];
    for body in fine {
        assert_eq!(rules(body), Vec::<&str>::new(), "{body}");
    }
}

#[test]
fn what_cannot_be_made_out_or_reached_is_found() {
    let faulty: &[(&str, &[&str])] = &[
        ("<button></button>", &["no-name"]),
        ("<button><svg></svg></button>", &["no-name"]),
        ("<button><span hidden>Close</span></button>", &["no-name"]),
        ("<a href=/x><img src=a.png></a>", &["no-name", "img-alt"]),
        ("<input name=q>", &["no-name"]),
        ("<select><option>S</option></select>", &["no-name"]),
        // The words around the box are its own choices, which name nothing.
        (
            "<label><select><option>S</option></select></label>",
            &["no-name"],
        ),
        ("<input type=button>", &["no-name"]),
        ("<div role=textbox>typed already</div>", &["no-name"]),
        ("<img src=a.png>", &["img-alt"]),
        ("<div onclick=go()>Open</div>", &["not-a-control"]),
        (
            "<div role=button onclick=go()>Open</div>",
            &["not-a-control"],
        ),
        (
            "<div tabindex=-1 onclick=go()>Open</div>",
            &["not-a-control"],
        ),
        // A label names only the first control in it.
        ("<label>Name <input><input></label>", &["no-name"]),
        ("<label for=gone>Name</label>", &["broken-reference"]),
        (
            "<button aria-labelledby=gone>x</button>",
            &["broken-reference"],
        ),
        (
            "<label for=a>Name</label><input id=a><input id=a aria-label=b>",
            &["duplicate-id"],
        ),
    ];
    for (body, want) in faulty {
        assert_eq!(rules(body), *want, "{body}");
    }
}

#[test]
fn a_page_with_no_title_or_language_says_so() {
    let doc = parse_html("<p>Hello").unwrap();
    let rules: Vec<&str> = audit(&doc, None, &str::to_owned)
        .iter()
        .map(|f| f.rule)
        .collect();
    assert_eq!(rules, ["page-title", "page-lang"]);
}

#[test]
fn an_element_is_told_apart_without_what_hides_in_its_addresses() {
    let found = found(
        "<form id=buy><a href='https://me:pw@example.com/p?token=abc#f'></a>
         <img src='data:image/png;base64,AAAA'><img src='/a.png?sig=xyz' class=thumb></form>",
    );
    let elements: Vec<&str> = found.iter().map(|f| f.element.as_str()).collect();
    assert_eq!(
        elements,
        [
            "<a href=\"https://example.com/p?token=[redacted]\"> in <form id=\"buy\">",
            "<img src=\"data:…\"> in <form id=\"buy\">",
            "<img class=\"thumb\" src=\"/a.png\"> in <form id=\"buy\">",
        ]
    );
}

#[test]
fn what_is_secret_is_blanked_before_an_address_is_cut() {
    let doc =
        parse_html("<html lang=en><title>t</title><a href='/t/Zebra#Canary' id=x></a>").unwrap();
    let found = audit(&doc, None, &|v| v.replace("Zebra#Canary", "[secret]"));
    assert_eq!(found[0].element, "<a id=\"x\" href=\"/t/[secret]\">");
}

#[test]
fn a_huge_page_is_judged_without_going_over_it_once_for_every_element() {
    let inputs = "<input>".repeat(5_000);
    let named = "<button aria-labelledby=big></button>".repeat(5_000);
    let words = "<i>word </i>".repeat(20_000);
    let body = format!("<label>{inputs}</label>{named}<div id=big>{words}</div>");
    let began = std::time::Instant::now();
    // The first box is in a label too big to look through, so it is taken to be named.
    assert_eq!(found(&body).len(), 4_999);
    assert!(began.elapsed().as_secs() < 60, "{:?}", began.elapsed());
}
