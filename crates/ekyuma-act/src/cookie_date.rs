//! The date in a cookie's `Expires`, read as browsers read it (RFC 6265, 5.1.1): the parts in any
//! order, whatever stands between them.

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Milliseconds since 1970, or `None` when it is not a date.
pub(crate) fn parse(text: &str) -> Option<i64> {
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    let number = |s: &str, digits: std::ops::RangeInclusive<usize>| {
        let n: String = s.chars().take_while(char::is_ascii_digit).collect();
        digits.contains(&n.len()).then(|| n.parse::<i64>().ok())?
    };
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == ':')) {
        if time.is_none() && token.matches(':').count() == 2 {
            let mut parts = token.split(':').map(|p| number(p, 1..=2));
            if let (Some(Some(h)), Some(Some(m)), Some(Some(s))) =
                (parts.next(), parts.next(), parts.next())
            {
                time = Some((h, m, s));
                continue;
            }
        }
        if day.is_none()
            && let Some(d) = number(token, 1..=2)
        {
            day = Some(d);
            continue;
        }
        if month.is_none()
            && let Some(start) = token.get(..3)
            && let Some(i) = MONTHS.iter().position(|m| start.eq_ignore_ascii_case(m))
        {
            month = Some(i as i64 + 1);
            continue;
        }
        if year.is_none() {
            year = number(token, 2..=4);
        }
    }
    let ((hour, minute, second), day, month, mut year) = (time?, day?, month?, year?);
    if (70..=99).contains(&year) {
        year += 1900;
    } else if year < 70 {
        year += 2000;
    }
    if !(1..=31).contains(&day) || year < 1601 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Days from 1970 to a date of the Gregorian calendar, counting years from March.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) * 1000)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn the_shapes_servers_and_libraries_write() {
        assert_eq!(parse("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse("Thursday, 01-Jan-70 00:00:01 GMT"), Some(1000));
        assert_eq!(
            parse("Thu, 01 Jan 2026 00:00:00 GMT"),
            Some(1_767_225_600_000)
        );
        assert_eq!(
            parse("Tue, 29 Feb 2028 12:30:00 GMT"),
            Some(1_835_440_200_000)
        );
        assert_eq!(parse("tomorrow"), None);
        assert_eq!(parse("Thu, 41 Jan 2026 00:00:00 GMT"), None);
    }
}
