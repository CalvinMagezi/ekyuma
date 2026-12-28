use super::*;
use ekyuma_dom::Window;

const BASE: &str = "http://example.com/page";

fn page(html: &str) -> Document {
    ekyuma_dom::parse_html(html).expect("parses")
}

fn shot(html: &str, options: Options) -> Shot {
    screenshot(&page(html), BASE, options, &mut |_| None).expect("draws")
}

fn pixels(shot: &Shot) -> Vec<u8> {
    let decoder = png::Decoder::new(std::io::Cursor::new(&shot.png));
    let mut reader = decoder.read_info().expect("a png");
    let mut buf = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut buf).expect("a frame");
    buf
}

fn at(shot: &Shot, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * shot.width + x) * 4) as usize;
    let p = pixels(shot);
    [p[i], p[i + 1], p[i + 2]]
}

fn small() -> Options {
    Options {
        width: 200,
        height: 200,
        full_page: false,
    }
}

#[test]
fn styles_are_applied_and_the_paper_is_white() {
    let s = shot(
        "<style>body{margin:0}div{width:100px;height:100px;background:#f00}</style><div></div>",
        small(),
    );
    assert_eq!((s.width, s.height, s.missing, s.cut), (200, 200, 0, false));
    assert_eq!(at(&s, 50, 50), [255, 0, 0]);
    assert_eq!(at(&s, 150, 150), [255, 255, 255]);
}

#[test]
fn text_is_drawn_with_the_fonts_compiled_in() {
    // Named fonts that do not exist, generic ones and no font at all must all leave ink.
    for family in [
        "",
        "font-family:sans-serif",
        "font-family:monospace",
        "font-family:Nope",
    ] {
        let s = shot(
            &format!("<body style='margin:0;{family}'><p style='font-size:40px'>WWWW</p>"),
            small(),
        );
        assert!(
            pixels(&s).chunks(4).any(|p| p[0] < 128),
            "nothing drawn for {family:?}"
        );
    }
}

#[test]
fn common_font_names_get_a_face_of_the_same_widths() {
    // The width of one line of text, from the right-most ink.
    let width = |family: &str| {
        let s = shot(
            &format!(
                "<body style=\"margin:0;font-size:20px;font-family:{family}\">mmmmmmiiiiii</body>"
            ),
            Options {
                width: 600,
                height: 100,
                full_page: false,
            },
        );
        let pixels = pixels(&s);
        (0..600usize)
            .rev()
            .find(|x| (0..100usize).any(|y| pixels[(y * 600 + x) * 4] < 128))
            .expect("ink")
    };
    // Arial and Helvetica share widths, and so do Times and its names: 6 of m and 6 of i.
    let sans = width("Arial");
    assert_eq!(sans, width("Helvetica"));
    assert_eq!(sans, width("sans-serif"));
    assert!((124..=128).contains(&sans), "{sans}");
    let serif = width("'Times New Roman'");
    assert_eq!(serif, width("serif"));
    assert_eq!(serif, width("Nope"));
    assert!((124..=128).contains(&serif), "{serif}");
    assert_ne!(width("monospace"), sans);
    assert_eq!(width("monospace"), width("'Courier New'"));
}

#[test]
fn text_the_main_face_lacks_is_still_on_the_picture() {
    // A symbol comes from the face behind, and a script with no face at all leaves boxes.
    for text in [
        "\u{2713}\u{2717}\u{2605}",
        "\u{4e2d}\u{6587}",
        "\u{12a0}\u{121b}",
    ] {
        for family in ["serif", "sans-serif", "monospace"] {
            let s = shot(
                &format!("<body style='margin:0;font-size:40px;font-family:{family}'>{text}"),
                small(),
            );
            assert!(
                pixels(&s).chunks(4).any(|p| p[0] < 128),
                "nothing drawn for {text:?} in {family}"
            );
        }
    }
}

#[test]
fn the_same_page_draws_the_same_bytes() {
    let html = "<h1>Stock</h1><ul><li>Sugar</li><li>Soap</li></ul><input value='12'>";
    assert_eq!(shot(html, small()).png, shot(html, small()).png);
}

#[test]
fn a_full_page_picture_reaches_the_bottom_and_stops_at_the_limit() {
    let tall = Options {
        full_page: true,
        ..small()
    };
    let s = shot(
        "<body style='margin:0'><div style='height:900px'></div>",
        tall,
    );
    assert_eq!((s.height, s.cut), (900, false));
    let s = shot(
        "<body style='margin:0'><div style='height:90000px'></div>",
        tall,
    );
    assert_eq!((s.height, s.cut), (MAX_HEIGHT, true));
}

#[test]
fn every_resource_is_asked_for_through_the_caller() {
    let mut asked = Vec::new();
    let s = screenshot(
        &page(
            "<link rel=stylesheet href='/a.css'><body style='margin:0'><div></div>\
         <img src='https://elsewhere.example.net/x.png'><img src='file:///etc/hostname'>",
        ),
        BASE,
        small(),
        &mut |url| {
            asked.push(url.to_owned());
            match url {
                "http://example.com/a.css" => Some(b"@import '/b.css';".to_vec()),
                "http://example.com/b.css" => {
                    Some(b"div{width:200px;height:50px;background:#00f}".to_vec())
                }
                _ => None,
            }
        },
    )
    .expect("draws");
    asked.sort();
    assert_eq!(
        asked,
        [
            "http://example.com/a.css",
            "http://example.com/b.css",
            "https://elsewhere.example.net/x.png"
        ]
    );
    assert_eq!(at(&s, 100, 10), [0, 0, 255]);
    // The refused picture and the file address.
    assert_eq!(s.missing, 2);
}

#[test]
fn a_data_url_needs_no_fetch() {
    let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='100'%3E%3Crect width='100' height='100' fill='%2300ff00'/%3E%3C/svg%3E";
    let s = screenshot(
        &page(&format!("<body style='margin:0'><img src=\"{svg}\">")),
        BASE,
        small(),
        &mut |url| panic!("asked for {url}"),
    )
    .expect("draws");
    assert_eq!(at(&s, 50, 50), [0, 255, 0]);
}

#[test]
fn hints_and_the_chosen_option_are_visible() {
    let inked = |html: &str| {
        let s = shot(html, small());
        pixels(&s)
            .chunks(4)
            .filter(|p| p[0] < 200 && p[1] < 200)
            .count()
    };
    let field = "<body style='margin:0'><input style='border:0;width:190px;font-size:30px'";
    assert!(inked(&format!("{field} placeholder='Item name'>")) > inked(&format!("{field}>")));
    let select = "<body style='margin:0'><select style='border:0;width:190px;font-size:30px'>";
    assert!(inked(&format!("{select}<option>MMMM</option></select>")) > 0);
    assert!(
        inked(&format!(
            "{select}<option>.</option><option selected>MMMM</option></select>"
        )) > inked(&format!("{select}<option>.</option></select>"))
    );
}

#[test]
fn a_select_shows_the_option_a_browser_would() {
    let draw = |options: &str| {
        shot(
            &format!(
                "<body style='margin:0'><select style='border:0;width:190px;font-size:30px'>{options}</select>"
            ),
            small(),
        )
        .png
    };
    let plain = draw("<option>MMMM</option>");
    assert_eq!(
        draw("<optgroup label=g><option>a</option><option selected>MMMM</option></optgroup>"),
        plain
    );
    assert_eq!(
        draw("<option selected>a</option><option selected>MMMM</option>"),
        plain
    );
}

#[test]
fn noscript_is_never_read_as_markup() {
    let s = shot("<p>a</p><noscript>&#115;een <b>b</b></noscript>", small());
    assert!(!s.text[0].contains("seen"), "{:?}", s.text);
}

#[test]
fn hidden_words_are_told_apart() {
    let s = shot(
        "<b>one</b><span hidden>two</span><b>three</b><input value=four>",
        small(),
    );
    assert!(s.text[0].contains("onetwothree"), "{:?}", s.text);
    assert!(s.text[1].contains("onethreefour"), "{:?}", s.text);
}

#[test]
fn a_page_built_to_exhaust_memory_is_refused_or_drawn_and_the_process_lives() {
    let huge = "<div style='width:1e9px;border-top:1px dashed'>x</div>";
    assert_eq!(
        screenshot(&page(huge), BASE, small(), &mut |_| None).unwrap_err(),
        RenderError::Failed
    );
    let fine_line = "<div style='width:999999px;border-top:0.001px dotted'>x</div>";
    let dashes = "<svg width=100 height=100><path d='M0 0H1e9' stroke=red stroke-dasharray='1' style='stroke-dasharray:1'/></svg>";
    for html in [fine_line, dashes] {
        let _ = screenshot(&page(html), BASE, small(), &mut |_| None);
    }
}

#[test]
fn sizes_outside_the_limits_are_refused() {
    for (width, height) in [
        (99, 200),
        (200, 99),
        (MAX_WIDTH + 1, 200),
        (200, MAX_HEIGHT + 1),
    ] {
        let options = Options {
            width,
            height,
            full_page: false,
        };
        assert_eq!(
            screenshot(&page("<p>x"), BASE, options, &mut |_| None).unwrap_err(),
            RenderError::Size
        );
    }
}

#[test]
fn hostile_nesting_does_not_take_the_process_down() {
    // The deepest page `ekyuma-dom` accepts.
    let depth = 1_990;
    let html = format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth));
    let _ = screenshot(&page(&html), BASE, small(), &mut |_| None);
}

fn unseen(page: &str, sheet: &str) -> (Unseen, Vec<String>, ekyuma_dom::Document) {
    let doc = ekyuma_dom::parse_html(page).expect("parses");
    let mut asked = Vec::new();
    let unseen = unseen_by_style(
        &doc,
        "https://example.com/x",
        Window::default(),
        &mut |url| {
            asked.push(url.to_owned());
            (!url.ends_with("lost.css")).then(|| sheet.as_bytes().to_vec())
        },
    )
    .unwrap()
    .unwrap();
    (unseen, asked, doc)
}

fn hidden(unseen: &Unseen, doc: &ekyuma_dom::Document, name: &str) -> bool {
    unseen.hidden.contains(&doc.element_by_id(name).unwrap())
}

#[test]
fn stylesheets_say_what_cannot_be_seen() {
    let page = r#"<html><head>
      <link rel="stylesheet" href="/app.css">
      <style>
        @layer base, utilities;
        @layer utilities { .hidden { display: none } .invisible { visibility: hidden } }
        @media (width >= 48rem) { .wide\:flex { display: flex } }
        .menu { .item { display: none } }
      </style></head><body>
      <div id="a" class="hidden"><p id="inside">a</p></div>
      <div id="b" class="hidden wide:flex">b</div>
      <div id="c" class="invisible"><span id="d" style="visibility: visible">d</span></div>
      <div class="menu"><p id="e" class="item">e</p></div>
      <div id="f" class="from-file">f</div>
      <div id="g" popover>g</div>
      <dialog id="h">h</dialog>
      <img src="/never.css"><div id="i" style="background: url(/never-either.css)">i</div>
    </body></html>"#;
    let (unseen, asked, doc) = unseen(page, ".from-file { display: none }");
    for name in ["a", "inside", "c", "e", "f", "h"] {
        assert!(hidden(&unseen, &doc, name), "{name} should be hidden");
    }
    for name in ["b", "d", "g", "i"] {
        assert!(!hidden(&unseen, &doc, name), "{name} should show");
    }
    assert_eq!(asked, ["https://example.com/app.css"]);
    assert_eq!(unseen.missing, 0);
}

#[test]
fn only_sheets_that_apply_to_a_screen_count() {
    let page = r#"<link rel="stylesheet" media="print" href="/print.css">
      <link rel="stylesheet" media="(min-width: 600px)" href="/wide.css">
      <link rel="alternate stylesheet" href="/other.css">
      <link rel="stylesheet" disabled href="/off.css">
      <link rel="stylesheet" href="">
      <link rel="stylesheet" href="/lost.css">
      <style media="print">#b { display: none }</style>
      <style type="text/less">#b { display: none }</style>
      <template><style>#b { display: none }</style></template>
      <style>@import "/more.css"; @import url(/print-too.css) print;</style>
      <p id="a">a</p><p id="b">b</p>"#;
    let (unseen, asked, doc) = unseen(page, "#a { display: none }");
    // The sheet every address answers with hides `a`: from the wide one and the import.
    assert!(hidden(&unseen, &doc, "a"));
    assert!(!hidden(&unseen, &doc, "b"));
    assert!(asked.iter().any(|u| u.ends_with("/wide.css")), "{asked:?}");
    assert!(asked.iter().any(|u| u.ends_with("/more.css")), "{asked:?}");
    for never in ["other.css", "off.css", "/x"] {
        assert!(!asked.iter().any(|u| u.ends_with(never)), "{asked:?}");
    }
    assert_eq!(unseen.missing, 1);
}

#[test]
fn a_print_sheet_hides_nothing_and_a_page_without_styles_is_not_styled() {
    let page = r#"<link rel="stylesheet" media="print" href="/print.css"><p id="a">a</p>"#;
    let (unseen, _, doc) = unseen(page, "#a { display: none }");
    assert!(!hidden(&unseen, &doc, "a"));
    let plain = ekyuma_dom::parse_html("<p>a</p>").expect("parses");
    assert_eq!(
        unseen_by_style(
            &plain,
            "https://example.com/",
            Window::default(),
            &mut |_| None
        ),
        Ok(None)
    );
}

#[test]
fn what_pages_really_do_to_their_styles() {
    let page = r#"<style>:not(:defined) { visibility: hidden }</style>
      <link rel="stylesheet" media="print" onload="this.media='all'" href="/late.css">
      <link rel="preload" as="style" onload="this.onload=null;this.rel='stylesheet'" href="/pre.css">
      <link rel="stylesheet" media="print" onload="if (this.media === 'x') {}" href="/print.css">
      <ul id="l"><template><li>t</li></template><li id="first">1</li><li id="second">2</li></ul>
      <style media="(min-width: 600px)">@import url(/in.css); #wide { display: none }</style>
      <style media="print">} #a { display: none }</style>
      <my-thing id="custom">c</my-thing><p id="a">a</p><p id="wide">w</p>"#;
    let (unseen, asked, doc) = unseen(page, "#l > :nth-child(3) { display: none }");
    // The template keeps its place, so the third child is the second item.
    assert!(hidden(&unseen, &doc, "second"));
    for name in ["first", "custom", "a"] {
        assert!(!hidden(&unseen, &doc, name), "{name} should show");
    }
    assert!(hidden(&unseen, &doc, "wide"));
    for sheet in ["late.css", "pre.css", "in.css"] {
        assert!(asked.iter().any(|u| u.ends_with(sheet)), "{asked:?}");
    }
}

#[test]
fn a_sheet_built_to_run_for_ever_is_not_run() {
    let bomb = format!("p{{{}display:none", "& &{".repeat(30));
    let page = format!("<style>{bomb}</style><link rel=stylesheet href=/bomb.css><p id=a>a</p>");
    let started = std::time::Instant::now();
    let (unseen, _, doc) = unseen(&page, &bomb);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    assert!(!hidden(&unseen, &doc, "a"));
    assert_eq!(unseen.missing, 1);
}

#[test]
fn an_app_that_lays_itself_out_by_its_container_keeps_its_sidebar() {
    let sheet = ".rail { display: none } .bar { display: flex }\
        @container app (min-width: 768px) { .rail { display: flex } .bar { display: none } }";
    let page = r#"<link rel="stylesheet" href="/a.css"><nav id="rail" class="rail">r</nav>
      <nav id="bar" class="bar">b</nav>"#;
    let (unseen, _, doc) = unseen(page, sheet);
    assert!(!hidden(&unseen, &doc, "rail"));
    assert!(hidden(&unseen, &doc, "bar"));
}

#[test]
fn elements_are_where_a_browser_would_put_them() {
    let html = r#"<!doctype html><style>
        body { margin: 0 } #row { display: flex } #side { width: 240px; height: 100px }
        #main { flex: 1 } #pad { width: 100px; height: 20px; padding: 10px; border: 5px solid }
        #gone { display: none } #faint { visibility: hidden; width: 10px; height: 10px }
        #tall { overflow: auto; height: 50px; width: 200px } #tall > div { height: 500px }
        </style><div id=row><div id=side></div><div id=main><div id=pad></div></div></div>
        <div id=gone><p id=inside>x</p></div><div id=faint></div><p><span id=word>hello</span></p>
        <div id=tall><div></div></div>"#;
    let doc = ekyuma_dom::parse_html(html).unwrap();
    let boxes = crate::element_boxes(&doc, "http://example.com/", Window::default(), &mut |_| {
        None
    })
    .unwrap();
    let of = |id: &str| {
        let node = doc
            .descendants(doc.root())
            .into_iter()
            .find(|n| doc.attr(*n, "id") == Some(id))
            .unwrap();
        boxes[&node].clone()
    };
    assert_eq!(of("side").rect, [0.0, 0.0, 240.0, 100.0]);
    assert_eq!(of("main").rect[0], 240.0);
    assert_eq!(of("main").rect[2], 1040.0);
    assert_eq!(of("pad").offset[2..], [130.0, 50.0]);
    assert_eq!(of("pad").client, [120.0, 40.0]);
    assert_eq!(of("tall").client[1], 50.0);
    assert_eq!(of("tall").scroll[1], 500.0);
    let gone = of("inside");
    assert!(!gone.shown);
    // The engine styles nothing under a hidden element, where a browser would say `block`.
    assert_eq!(gone.display, "none");
    assert_eq!(gone.rect, [0.0; 4]);
    assert_eq!(of("gone").display, "none");
    assert!(of("faint").shown && !of("faint").visible);
    let word = of("word");
    assert!(word.rect[2] > 20.0 && word.rect[2] < 80.0, "{word:?}");
    assert!(word.rect[3] > 10.0 && word.rect[3] < 30.0, "{word:?}");
    let html = doc
        .descendants(doc.root())
        .into_iter()
        .find(|n| doc.tag(*n) == Some("html"))
        .unwrap();
    assert_eq!(boxes[&html].client, [1280.0, 800.0]);
}

#[test]
fn fields_and_boxless_elements_measure_as_in_a_browser() {
    let doc = page(
        "<select id=s><option>Alpha<option>Beta</select><div id=c style='display:contents'><p id=in>x</p></div>\
         <button id=b style='width:100px;height:40px'>Go</button>",
    );
    let boxes = crate::element_boxes(&doc, BASE, Window::default(), &mut |_| None).unwrap();
    let of = |id: &str| {
        let node = doc
            .descendants(doc.root())
            .into_iter()
            .find(|n| doc.attr(*n, "id") == Some(id))
            .unwrap();
        boxes[&node].clone()
    };
    assert!(of("s").rect[2] > 20.0, "{:?}", of("s"));
    assert!(!of("c").shown && of("in").shown);
    assert_eq!(of("b").rect[2..], [100.0, 40.0]);
}

/// The picture's width in which ink of a colour was found: its first and last column.
fn columns(s: &Shot, is: impl Fn(&[u8]) -> bool) -> Option<(u32, u32)> {
    let pixels = pixels(s);
    let width = s.width as usize;
    let found: Vec<usize> = pixels
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, p)| is(p))
        .map(|(i, _)| i % width)
        .collect();
    Some((*found.iter().min()? as u32, *found.iter().max()? as u32))
}

fn wide() -> Options {
    Options {
        width: 400,
        height: 100,
        full_page: false,
    }
}

fn red(p: &[u8]) -> bool {
    p[0] > 180 && p[1] < 100 && p[2] < 100
}

#[test]
fn an_inline_element_keeps_its_space_to_the_sides() {
    let s = shot(
        "<body style='margin:0'><a style='margin-left:100px;padding:0 20px;background:#f00'>\
         go</a>",
        wide(),
    );
    let (first, last) = columns(&s, red).expect("a red label");
    assert_eq!(first, 100);
    assert!(last >= 150, "{last}");
}

#[test]
fn text_filled_with_a_gradient_is_not_lost() {
    let s = shot(
        "<h1>One <span style='background:linear-gradient(#f00,#f00);-webkit-background-clip:text;\
         background-clip:text;color:transparent'>two</span></h1>",
        wide(),
    );
    assert!(columns(&s, red).is_some());
}

#[test]
fn clamped_text_stops_after_its_lines() {
    let words = "word ".repeat(60);
    let s = shot(
        &format!(
            "<style>body{{margin:0;font:16px/20px sans-serif}}div{{width:120px;overflow:hidden;\
             display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2}}</style>\
             <div>{words}</div><p style='margin:0;width:50px;height:10px;background:#f00'></p>"
        ),
        wide(),
    );
    // The block after the text starts under its second line.
    assert_eq!(at(&s, 10, 39), [255, 255, 255]);
    assert_eq!(at(&s, 10, 45), [255, 0, 0]);
}

#[test]
fn a_control_the_page_draws_itself_gets_no_tick_of_ours() {
    let styled = "<body style='margin:0'><input type=checkbox checked \
                  style='appearance:none;margin:0;width:40px;height:40px;background:#f00'>";
    let s = shot(styled, wide());
    for (x, y) in [(5, 5), (20, 20), (30, 12)] {
        assert_eq!(at(&s, x, y), [255, 0, 0]);
    }
    let ours = shot(
        "<body style='margin:0'><input type=checkbox checked style='margin:0;width:40px;height:40px'>",
        wide(),
    );
    assert!(columns(&ours, |p| p[2] > 200 && p[0] < 60).is_some());
}

#[test]
fn a_parent_is_styled_by_what_it_holds() {
    let s = shot(
        "<style>body{margin:0}div{height:50px}div:has(.on){background:#f00}</style>\
         <div><i class=on></i></div>",
        small(),
    );
    assert_eq!(at(&s, 100, 25), [255, 0, 0]);
}

fn blue(p: &[u8]) -> bool {
    p[2] > 180 && p[0] < 100 && p[1] < 180
}

#[test]
fn an_icon_from_a_sprite_elsewhere_on_the_page_is_drawn() {
    for href in ["href", "xlink:href"] {
        let s = shot(
            &format!(
                "<body style='margin:0'><svg style='display:none'><symbol id='box' \
                 viewBox='0 0 10 10'><rect width='10' height='10' fill='#f00'/></symbol></svg>\
                 <svg width='40' height='40' style='display:block'><use {href}='#box'/></svg>"
            ),
            small(),
        );
        assert_eq!(at(&s, 20, 20), [255, 0, 0], "{href}");
    }
}

#[test]
fn symbols_that_name_each_other_do_not_grow_the_page_without_end() {
    let s = shot(
        "<svg style='display:none'><symbol id='a'><use href='#b'/></symbol>\
         <symbol id='b'><use href='#a'/><use href='#a'/></symbol></svg><svg><use href='#a'/></svg>",
        small(),
    );
    assert_eq!(s.width, 200);
}

#[test]
fn progress_and_range_are_filled_as_far_as_their_value() {
    for field in [
        "<progress value='0.5'>half</progress>",
        "<input type='range' value='50'>",
    ] {
        let s = shot(&format!("<body style='margin:0'>{field}"), wide());
        let (first, last) = columns(&s, blue).expect("a filled part");
        let filled = last - first;
        assert!((55..=85).contains(&filled), "{field}: {first}..{last}");
    }
}

#[test]
fn a_text_field_is_as_wide_as_a_browser_makes_it_unless_the_page_says() {
    let width = |html: &str| {
        let s = shot(
            &format!(
                "<style>body{{margin:0}}input{{background:#f00;border:0;padding:0}}</style>{html}"
            ),
            wide(),
        );
        let (first, last) = columns(&s, red).expect("a red field");
        last + 1 - first
    };
    assert_eq!(width("<input>"), 177);
    assert_eq!(width("<input style='width:50px'>"), 50);
    assert_eq!(
        width("<div style='display:flex;flex-direction:column;width:300px'><input></div>"),
        300
    );
}

#[test]
fn a_colour_field_shows_its_colour() {
    let s = shot(
        "<body style='margin:0'><input type='color' value='#ff0000'>",
        wide(),
    );
    let (first, last) = columns(&s, red).expect("a swatch");
    assert!(last - first >= 30, "{first}..{last}");
}

#[test]
fn a_select_has_one_arrow_and_none_where_the_page_draws_its_own() {
    let dark = |style: &str| {
        let s = shot(
            &format!(
                "<body style='margin:0'><select style='width:100px;height:30px;border:0;{style}'>\
                 <option></option></select>"
            ),
            wide(),
        );
        columns(&s, |p| p[0] < 100)
    };
    let (first, _) = dark("").expect("an arrow");
    assert!(first >= 80, "{first}");
    assert_eq!(dark("appearance:none"), None);
}

#[test]
fn a_blurred_shape_fades_out_rather_than_showing_its_edge() {
    let s = shot(
        "<body style='margin:0'><div style='width:100px;height:100px;border-radius:50px;\
         background-color:#f00;filter:blur(40px)'></div>",
        small(),
    );
    let [_, green, _] = at(&s, 8, 50);
    assert!(green > 200, "the edge is still hard: {green}");
    assert!(at(&s, 50, 50)[1] < 60);
}

/// Draw `html` where the only file that can be had is `red.png`, a red square.
fn with_a_red_file(html: &str) -> Shot {
    let square = encode(&[255, 0, 0, 255].repeat(400), 20, 20).expect("encodes");
    screenshot(&page(html), BASE, wide(), &mut |url| {
        url.ends_with("/red.png").then(|| square.clone())
    })
    .expect("draws")
}

#[test]
fn a_picture_named_only_by_srcset_or_a_source_or_a_poster_is_drawn() {
    for named in [
        "<img srcset='red.png 1x, other.png 2x'>",
        "<img src='other.png' srcset='red.png 20w, other.png 4000w' sizes='20px'>",
        "<picture><source type='image/avif' srcset='other.avif'>\
         <source media='(min-width: 300px)' srcset='red.png'><img src='other.png'></picture>",
        "<video poster='red.png' style='display:block;width:20px;height:20px'></video>",
    ] {
        let s = with_a_red_file(&format!("<body style='margin:0'>{named}"));
        assert_eq!(at(&s, 10, 10), [255, 0, 0], "{named}");
    }
}

#[test]
fn a_picture_that_cannot_be_had_is_named_by_its_alt_text() {
    let s = with_a_red_file("<body style='margin:0'><img src='gone.png' alt='Map of the market'>");
    assert!(columns(&s, |p| p[0] < 100).is_some(), "nothing was written");
    assert!(s.text[1].contains("Map of the market"), "{:?}", s.text);
    let drawn = with_a_red_file("<body style='margin:0'><img src='red.png' alt='Map'>");
    assert!(!drawn.text[1].contains("Map"));
}

/// A cover that slides away, text that fades in: a browser has played both by the time anyone
/// looks.
#[test]
fn a_page_is_drawn_as_it_stands_once_its_animations_are_over() {
    let covered = "<style>body{margin:0}
        .cover{position:fixed;inset:0;background:#000;animation:lift .45s ease 1s both}
        @keyframes lift{to{transform:translateY(-100%);visibility:hidden}}
        .box{width:100px;height:100px;background:#f00;opacity:0;animation:in .5s 2s forwards}
        @keyframes in{to{opacity:1}}
        .held{width:100px;height:100px;background:#00f;animation:go 1s paused both}
        @keyframes go{from{margin-left:0}to{margin-left:300px}}</style>
        <div class=box></div><div class=held></div><div class=cover></div>";
    let s = shot(covered, small());
    assert_eq!(at(&s, 50, 50), [255, 0, 0]);
    assert_eq!(at(&s, 50, 150), [0, 0, 255], "a paused one has not moved");
    assert_eq!(shot(covered, small()).png, s.png);

    // One tied to scrolling has not begun on a page at its top, whatever it would end as.
    let scrolled = "<style>body{margin:0}
        div{width:100px;height:100px;background:#f00;animation:out linear both;
            animation-timeline:scroll()}
        @keyframes out{to{visibility:hidden}}</style><div></div>";
    assert_eq!(at(&shot(scrolled, small()), 50, 50), [255, 0, 0]);
}

#[test]
fn chinese_japanese_korean_and_emoji_are_drawn_and_not_boxed() {
    let drawn = |text: &str| {
        shot(
            &format!("<body style='margin:0;font:40px sans-serif'>{text}"),
            small(),
        )
        .png
    };
    let boxed = drawn("\u{25a1}");
    for c in ["\u{4e2d}", "\u{3042}", "\u{d55c}", "\u{1f680}"] {
        assert!(drawn(c) != boxed, "{c} is drawn as a box");
        assert!(drawn(c) != drawn(""), "{c} is not drawn at all");
    }
    // A character the packed subset leaves out still says something is there.
    assert_eq!(drawn("\u{2000b}"), boxed);
}
