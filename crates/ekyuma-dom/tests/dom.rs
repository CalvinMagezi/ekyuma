use ekyuma_dom::{Document, MAX_DEPTH, NodeKind, ParseError};

fn parse_html(s: &str) -> Document {
    ekyuma_dom::parse_html(s).unwrap()
}

#[test]
fn broken_markup_is_repaired_like_a_browser_does() {
    let doc = parse_html("<p>one<p>two<b>bold<i>both</b>after</i>");
    assert_eq!(doc.elements_by_tag("p").len(), 2);
    assert_eq!(doc.text_content(doc.root()), "onetwoboldbothafter");
    assert_eq!(doc.elements_by_tag("html").len(), 1);
    assert_eq!(doc.elements_by_tag("body").len(), 1);
}

#[test]
fn attributes_ids_and_titles() {
    let doc = parse_html(
        r#"<!doctype html><title>  Hello
        world </title><a id=go href="/x?y=1" class="a b" data-k=v>go</a>"#,
    );
    assert!(!doc.quirks_mode());
    assert_eq!(doc.title().as_deref(), Some("Hello world"));
    let a = doc.element_by_id("go").unwrap();
    assert_eq!(doc.attr(a, "href"), Some("/x?y=1"));
    assert_eq!(doc.attr(a, "data-k"), Some("v"));
    assert_eq!(doc.attr(a, "missing"), None);
    assert!(matches!(
        doc.kind(doc.first_child(doc.root()).unwrap()),
        NodeKind::Doctype { .. }
    ));
}

#[test]
fn no_doctype_means_quirks() {
    assert!(parse_html("<p>x").quirks_mode());
}

#[test]
fn script_style_and_comments_are_not_text() {
    let doc = parse_html(
        "<body>a<script>var secret=1</script><style>.x{}</style><!-- c -->b<noscript>n</noscript>c</body>",
    );
    let body = doc.elements_by_tag("body")[0];
    assert_eq!(doc.text_content(body), "abc");
}

#[test]
fn tables_and_foster_parenting_come_out_in_browser_order() {
    let doc = parse_html("<table>stray<tr><td>cell</table>");
    let body = doc.elements_by_tag("body")[0];
    let first = doc.children(body).next().unwrap();
    assert!(matches!(doc.kind(first), NodeKind::Text(t) if t == "stray"));
    assert_eq!(doc.elements_by_tag("td").len(), 1);
    assert_eq!(doc.elements_by_tag("tbody").len(), 1);
}

#[test]
fn forms_keep_their_controls_even_when_markup_is_wrong() {
    let doc = parse_html(
        "<form action=/s method=post><input name=a value=1><div><input name=b></div></form><input name=c>",
    );
    assert_eq!(doc.elements_by_tag("input").len(), 3);
}

#[test]
fn templates_hold_their_content_apart_from_the_page() {
    let doc = parse_html("<body><template><p>hidden</p></template>shown");
    let body = doc.elements_by_tag("body")[0];
    assert_eq!(doc.text_content(body), "shown");
}

#[test]
fn entities_decode() {
    let doc = parse_html("<p>a &amp; b &lt; c &#x41; &copy;</p>");
    assert_eq!(
        doc.text_content(doc.elements_by_tag("p")[0]),
        "a & b < c A ©"
    );
}

#[test]
fn svg_elements_are_not_html_elements() {
    let doc = parse_html("<svg><a href=x>t</a></svg><a href=y>u</a>");
    assert_eq!(doc.elements_by_tag("a").len(), 1);
}

#[test]
fn nesting_up_to_the_limit_parses_and_walks_without_overflow() {
    let html = "<div>".repeat(MAX_DEPTH - 10) + "x";
    let doc = parse_html(&html);
    assert!(doc.len() > MAX_DEPTH - 10);
    assert_eq!(doc.text_content(doc.root()), "x");
    assert!(!doc.descendants(doc.root()).is_empty());
}

#[test]
fn absurd_nesting_is_refused_quickly_not_parsed_for_hours() {
    let start = std::time::Instant::now();
    for html in [
        "<div>".repeat(500_000),
        "<span><b>".repeat(500_000),
        "<a href=x>".repeat(500_000),
    ] {
        assert_eq!(
            ekyuma_dom::parse_html(&html).unwrap_err(),
            ParseError::TooDeep
        );
    }
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn unclosed_list_items_and_paragraphs_are_not_deep() {
    let html = "<ul>".to_owned() + &"<li>item".repeat(20_000) + "</ul>" + &"<p>para".repeat(20_000);
    assert!(ekyuma_dom::parse_html(&html).is_ok());
}

#[test]
fn garbage_bytes_still_parse() {
    let junk =
        String::from_utf8_lossy(&[0, 1, 2, 255, 254, b'<', b'<', b'>', b'&', b'#']).into_owned();
    let doc = parse_html(&junk);
    assert!(!doc.is_empty());
}

#[test]
fn markup_in_an_attribute_is_escaped_when_written_out() {
    let doc = parse_html(r#"<p title="</p><img src=x>">x</p>"#);
    let p = doc.elements_by_tag("p")[0];
    assert_eq!(
        doc.outer_html(p),
        r#"<p title="&lt;/p&gt;&lt;img src=x&gt;">x</p>"#
    );
}

#[test]
fn annotation_xml_that_says_it_holds_html_is_read_as_html() {
    let doc = parse_html(
        r#"<math><annotation-xml encoding="text/html"><p>x</p></annotation-xml></math>"#,
    );
    let p = doc.elements_by_tag("p")[0];
    let holder = doc.parent(p).unwrap();
    assert_eq!(doc.tag(holder), Some("annotation-xml"));
}

#[test]
fn a_document_read_beside_the_page_is_never_put_into_it() {
    let mut doc = parse_html("<p>x</p>");
    let other = doc
        .parse_document_beside("<noscript><b>n</b></noscript>")
        .unwrap();
    assert!(!doc.is_fragment(other));
    assert!(
        doc.append_child(doc.elements_by_tag("p")[0], other)
            .is_err()
    );
    // With scripting off, `noscript` holds elements.
    assert!(
        doc.descendants(other)
            .iter()
            .any(|n| doc.tag(*n) == Some("b"))
    );
}
