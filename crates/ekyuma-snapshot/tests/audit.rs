use ekyuma_dom::parse_html;
use ekyuma_snapshot::{Finding, audit};

fn found(body: &str) -> Vec<Finding> {
    let html = format!("<!doctype html><html lang=en><title>t</title><body>{body}");
    audit(&parse_html(&html).unwrap(), None)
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
    let rules: Vec<&str> = audit(&doc, None).iter().map(|f| f.rule).collect();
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
