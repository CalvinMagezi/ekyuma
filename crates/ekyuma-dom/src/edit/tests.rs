use crate::{Document, EditError, MAX_DEPTH, NodeId, parse_html};

fn doc(html: &str) -> Document {
    parse_html(html).unwrap()
}

fn body(d: &Document) -> NodeId {
    d.elements_by_tag("body")[0]
}

#[test]
fn create_and_append_builds_the_tree() {
    let mut d = doc("<body></body>");
    let b = body(&d);
    let p = d.create_element("P").unwrap();
    let t = d.create_text("a < b").unwrap();
    d.append_child(p, t).unwrap();
    d.append_child(b, p).unwrap();
    assert_eq!(d.inner_html(b), "<p>a &lt; b</p>");
    assert_eq!(d.tag(p), Some("p"));
}

#[test]
fn insert_before_and_move() {
    let mut d = doc("<body><i id=a></i><b id=b></b></body>");
    let b = body(&d);
    let a = d.element_by_id("a").unwrap();
    let bb = d.element_by_id("b").unwrap();
    d.insert_before(b, bb, Some(a)).unwrap();
    assert_eq!(d.inner_html(b), "<b id=\"b\"></b><i id=\"a\"></i>");
    d.append_child(b, bb).unwrap();
    assert_eq!(d.inner_html(b), "<i id=\"a\"></i><b id=\"b\"></b>");
    let other = d.create_element("div").unwrap();
    assert_eq!(
        d.insert_before(b, bb, Some(other)),
        Err(EditError::NotAChild)
    );
}

#[test]
fn cycles_and_leaf_parents_are_refused() {
    let mut d = doc("<body><div id=a><p id=b></p></div></body>");
    let a = d.element_by_id("a").unwrap();
    let p = d.element_by_id("b").unwrap();
    assert_eq!(d.append_child(p, a), Err(EditError::Cycle));
    assert_eq!(d.append_child(a, a), Err(EditError::Cycle));
    let t = d.create_text("x").unwrap();
    let u = d.create_text("y").unwrap();
    assert_eq!(d.append_child(t, u), Err(EditError::BadParent));
    assert_eq!(d.append_child(a, d.root()), Err(EditError::BadParent));
}

#[test]
fn detach_removes_and_keeps_the_subtree() {
    let mut d = doc("<body><div id=a><p>hi</p></div></body>");
    let a = d.element_by_id("a").unwrap();
    d.detach(a);
    assert_eq!(d.inner_html(body(&d)), "");
    assert_eq!(d.inner_html(a), "<p>hi</p>");
    assert!(d.parent(a).is_none());
}

#[test]
fn attrs_set_replace_remove() {
    let mut d = doc("<body><a id=x href=/one></a></body>");
    let a = d.element_by_id("x").unwrap();
    d.set_attr(a, "HREF", "/two");
    d.set_attr(a, "title", "t\"q");
    assert_eq!(d.attr(a, "href"), Some("/two"));
    assert_eq!(
        d.outer_html(a),
        "<a id=\"x\" href=\"/two\" title=\"t&quot;q\"></a>"
    );
    d.remove_attr(a, "title");
    assert_eq!(d.attr(a, "title"), None);
}

#[test]
fn text_content_replaces_children() {
    let mut d = doc("<body><div id=a><b>x</b>y</div></body>");
    let a = d.element_by_id("a").unwrap();
    d.set_text_content(a, "<new>").unwrap();
    assert_eq!(d.inner_html(a), "&lt;new&gt;");
    d.set_text_content(a, "").unwrap();
    assert_eq!(d.children(a).count(), 0);
}

#[test]
fn inner_html_parses_in_context() {
    let mut d = doc("<body><div id=a>old</div><table id=t></table></body>");
    let a = d.element_by_id("a").unwrap();
    d.set_inner_html(a, "<p>one<p>two <b>bold</b>").unwrap();
    assert_eq!(d.inner_html(a), "<p>one</p><p>two <b>bold</b></p>");
    let t = d.element_by_id("t").unwrap();
    d.set_inner_html(t, "<tr><td>c</td></tr>").unwrap();
    assert_eq!(d.inner_html(t), "<tbody><tr><td>c</td></tr></tbody>");
}

#[test]
fn raw_text_elements_serialize_unescaped() {
    let mut d = doc("<body></body>");
    let s = d.create_element("script").unwrap();
    let t = d.create_text("if (a < b && c) {}").unwrap();
    d.append_child(s, t).unwrap();
    assert_eq!(d.outer_html(s), "<script>if (a < b && c) {}</script>");
}

#[test]
fn void_elements_have_no_end_tag() {
    let d = doc("<body><br><img src=a.png><input value=x></body>");
    assert_eq!(
        d.inner_html(body(&d)),
        "<br><img src=\"a.png\"><input value=\"x\">"
    );
}

#[test]
fn clone_node_deep_and_shallow() {
    let mut d = doc("<body><div id=a class=c><p>hi</p></div></body>");
    let a = d.element_by_id("a").unwrap();
    let shallow = d.clone_node(a, false).unwrap();
    assert_eq!(d.outer_html(shallow), "<div id=\"a\" class=\"c\"></div>");
    let deep = d.clone_node(a, true).unwrap();
    assert_eq!(d.outer_html(deep), d.outer_html(a));
    assert!(d.parent(deep).is_none());
}

#[test]
fn node_and_depth_caps_hold() {
    let mut d = doc("<body></body>");
    let mut at = body(&d);
    let mut refused = None;
    for _ in 0..MAX_DEPTH + 10 {
        let e = d.create_element("div").unwrap();
        match d.append_child(at, e) {
            Ok(()) => at = e,
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    assert_eq!(refused, Some(EditError::TooDeep));
    let deep_html = "<div>".repeat(MAX_DEPTH + 5);
    let b = body(&d);
    assert_eq!(d.set_inner_html(b, &deep_html), Err(EditError::TooDeep));
}

#[test]
fn parse_still_matches_after_the_refactor() {
    let d = doc("<!doctype html><title>T</title><p>a<p>b");
    assert_eq!(d.title().as_deref(), Some("T"));
    assert_eq!(d.elements_by_tag("p").len(), 2);
}
