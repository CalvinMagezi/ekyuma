//! Dates, time zones and locales. The expected writings are what Node's ICU writes.

use ekyuma_dom::parse_html;
use url::Url;

use super::{no_net, run, text_of};
use crate::{Config, ScriptRuntime};

fn says_in(zone: &str, script: &str) -> String {
    let html = format!(
        "<body><pre id=o></pre><script>const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }};\
         const d = new Date('2026-03-05T14:07:09.045Z');\
         const f = (l, o) => new Intl.DateTimeFormat(l, {{timeZone: 'Africa/Kampala', ...o}}).format(d);\
         {script}</script>"
    );
    let mut rt = ScriptRuntime::new(
        parse_html(&html).unwrap(),
        Url::parse("https://app.example.com/").unwrap(),
        Config {
            time_zone: zone.to_owned(),
            ..Config::default()
        },
    )
    .unwrap();
    let r = rt.run_page_scripts(&mut no_net());
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

fn check(cases: &[(&str, &str, &str)]) {
    let script: String = cases
        .iter()
        .map(|(locale, options, _)| format!("say(f('{locale}', {options}));"))
        .collect();
    let said = says_in("UTC", &script);
    for (said, (locale, options, expected)) in said.split(';').zip(cases) {
        assert_eq!(said, *expected, "{locale} {options}");
    }
}

#[test]
fn american_writings_match() {
    check(&[
        ("en-US", "{}", "3/5/2026"),
        (
            "en-US",
            "{year:'numeric',month:'long',day:'numeric'}",
            "March 5, 2026",
        ),
        (
            "en-US",
            "{weekday:'short',month:'short',day:'numeric'}",
            "Thu, Mar 5",
        ),
        ("en-US", "{month:'long',year:'numeric'}", "March 2026"),
        (
            "en-US",
            "{year:'numeric',month:'2-digit',day:'2-digit'}",
            "03/05/2026",
        ),
        ("en-US", "{hour:'2-digit',minute:'2-digit'}", "05:07 PM"),
        (
            "en-US",
            "{hour:'numeric',minute:'2-digit',second:'2-digit'}",
            "5:07:09 PM",
        ),
        (
            "en-US",
            "{hour:'2-digit',minute:'2-digit',hour12:false}",
            "17:07",
        ),
        ("en-US", "{dateStyle:'full'}", "Thursday, March 5, 2026"),
        ("en-US", "{dateStyle:'short'}", "3/5/26"),
        ("en-US", "{timeStyle:'full'}", "5:07:09 PM East Africa Time"),
        ("en-US", "{timeStyle:'long'}", "5:07:09 PM GMT+3"),
        (
            "en-US",
            "{dateStyle:'medium',timeStyle:'short'}",
            "Mar 5, 2026, 5:07 PM",
        ),
        (
            "en-US",
            "{dateStyle:'long',timeStyle:'short'}",
            "March 5, 2026 at 5:07 PM",
        ),
        (
            "en-US",
            "{weekday:'short',hour:'numeric',minute:'2-digit'}",
            "Thu 5:07 PM",
        ),
        ("fr-FR", "{dateStyle:'medium'}", "Mar 5, 2026"),
    ]);
}

#[test]
fn day_first_writings_match() {
    check(&[
        ("en-GB", "{}", "05/03/2026"),
        (
            "en-UG",
            "{dateStyle:'medium',timeStyle:'short'}",
            "5 Mar 2026, 17:07",
        ),
        ("en-GB", "{dateStyle:'full'}", "Thursday, 5 March 2026"),
        (
            "en-GB",
            "{weekday:'short',month:'short',day:'numeric'}",
            "Thu 5 Mar",
        ),
        (
            "en-UG",
            "{weekday:'short',month:'short',day:'numeric'}",
            "Thu, 5 Mar",
        ),
        ("en-GB", "{month:'numeric',day:'numeric'}", "05/03"),
        (
            "en-GB",
            "{hour:'numeric',minute:'2-digit',hour12:true}",
            "5:07 pm",
        ),
        ("en-GB", "{dateStyle:'short'}", "05/03/2026"),
        ("en-UG", "{timeStyle:'long'}", "17:07:09 EAT"),
        (
            "en-GB",
            "{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'}",
            "5 Mar, 17:07",
        ),
        ("en-IN", "{timeStyle:'short'}", "5:07 pm"),
    ]);
}

#[test]
fn date_answers_in_the_zone_of_the_run() {
    let said = says_in(
        "Africa/Kampala",
        "say(d.getHours(), d.getTimezoneOffset(), new Date(2026, 0, 1).toISOString());\
         say(d.toLocaleString(), d.toLocaleTimeString('en-GB'));\
         say(Intl.DateTimeFormat().resolvedOptions().timeZone);",
    );
    assert_eq!(
        said,
        "17 -180 2025-12-31T21:00:00.000Z;3/5/2026, 5:07:09 PM 17:07:09;Africa/Kampala;"
    );
    assert_eq!(
        says_in("UTC", "say(d.getHours(), d.getTimezoneOffset());"),
        "14 0;"
    );
}

#[test]
fn summer_time_and_parts_are_right_for_a_date_library() {
    let said = says_in(
        "America/New_York",
        "say(new Date(2026, 0, 15).getTimezoneOffset(), new Date(2026, 6, 15).getTimezoneOffset());\
         const p = new Intl.DateTimeFormat('en-US', {timeZone: 'Europe/London', hour12: false, year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit'}).formatToParts(new Date('2026-07-01T00:00:05Z'));\
         say(p.filter((x) => x.type !== 'literal').map((x) => x.type + '=' + x.value).join());\
         try { new Intl.DateTimeFormat('en', {timeZone: 'Mars/Olympus'}) } catch (e) { say(e.name) }\
         say(['2026-03-05T00:00:00Z'].map((s) => new Date(s)).map(new Intl.DateTimeFormat('en-US').format)[0]);",
    );
    assert_eq!(
        said,
        "300 240;month=07,day=01,year=2026,hour=01,minute=00,second=05;RangeError;3/4/2026;"
    );
}

#[test]
fn written_dates_are_read() {
    let (rt, r) = run(
        "<body><pre id=o></pre><script>const iso = (s) => { const t = Date.parse(s); return Number.isNaN(t) ? 'NaN' : new Date(t).toISOString().slice(0, 16); };\
         document.getElementById('o').textContent = ['Mar 5, 2026', '2026/03/05', 'March 5 2026 14:00', '5 March 2026', '3/5/2026 2:07 PM', \
         '5-Mar-2026', 'Thursday, March 5, 2026', 'March 5, 2026 14:00 GMT+0300', '2026-03-05 14:07:09.123456', 'Marchy 5, 2026', 'soon'].map(iso).join(' ');</script>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "o"),
        "2026-03-05T00:00 2026-03-05T00:00 2026-03-05T14:00 2026-03-05T00:00 2026-03-05T14:07 \
         2026-03-05T00:00 2026-03-05T00:00 2026-03-05T11:00 2026-03-05T14:07 NaN NaN"
    );
}

#[test]
fn local_times_are_right_on_the_days_the_clocks_change() {
    // Hours after a change, an hour the clocks skip and one they pass twice. As Chrome.
    let said = says_in(
        "America/New_York",
        "for (const [m, d, h, min] of [[2,8,6,0],[10,1,5,0],[2,8,2,30],[10,1,1,30]]) { const t = new Date(2026, m, d, h, min); say(t.getHours(), t.getUTCHours()); }",
    );
    assert_eq!(said, "6 10;5 10;3 7;1 5;");
}

#[test]
fn canada_south_africa_and_australia_write_their_own_figures() {
    check(&[
        ("en-CA", "{}", "2026-03-05"),
        ("en-CA", "{month:'short',day:'numeric'}", "Mar 5"),
        ("en-CA", "{timeStyle:'short'}", "5:07 p.m."),
        ("en-ZA", "{}", "2026/03/05"),
        ("en-ZA", "{dateStyle:'medium'}", "05 Mar 2026"),
        ("en-AU", "{dateStyle:'short'}", "5/3/26"),
        ("en-u-hc-h23", "{hour:'2-digit',minute:'2-digit'}", "17:07"),
    ]);
}

#[test]
fn a_date_method_writes_a_date_and_refuses_what_it_cannot() {
    let said = says_in(
        "UTC",
        "say(d.toLocaleDateString('en-US', {hour: 'numeric'}));\
         for (const f of [() => d.toLocaleDateString('en-US', {dateStyle: 'short', timeStyle: 'short'}), () => d.toLocaleDateString('en_US'), () => d.toLocaleDateString(null)]) { try { f(); say('written'); } catch (e) { say(e.name); } }\
         say(new Date().constructor === Date);",
    );
    assert_eq!(said, "3/5/2026, 2 PM;TypeError;RangeError;TypeError;true;");
}

#[test]
fn written_forms_are_read_as_a_browser_reads_them() {
    let said = says_in(
        "Africa/Kampala",
        "for (const s of ['2026-3-5', '03-05-2026', '3/5/26', 'March 2026', '2026-03-05 2:07 PM', '2026-03-05 14:07:09 UTC', '2026-03-05T14:07:00+0300', 'Thu Mar 05 2026 14:07:09 GMT+0300 (East Africa Time)', 'March 5th, 2026', 'March 5, 2026 at 2:07 PM']) {\
           const t = Date.parse(s); say(Number.isNaN(t) ? 'NaN' : new Date(t).toISOString().slice(0, 16)); }",
    );
    assert_eq!(
        said,
        "2026-03-04T21:00;2026-03-04T21:00;2026-03-04T21:00;2026-02-28T21:00;2026-03-05T11:07;2026-03-05T14:07;2026-03-05T11:07;2026-03-05T11:07;NaN;NaN;"
    );
}
