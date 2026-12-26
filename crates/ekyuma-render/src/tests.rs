use super::*;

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
