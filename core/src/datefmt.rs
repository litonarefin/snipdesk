//! A small formatter for Unicode (LDML) date patterns such as `EEEE, MMM d` or `yyyy-MM-dd HH:mm`.
//!
//! Supported fields: y, M, d, E, H, h, m, s, a, and `o` (English ordinal suffix of the day: st/nd/rd/th). Text inside single quotes is literal and `''` is a quote.
//! Other ASCII letters are passed through unchanged.

use chrono::{Datelike, NaiveDateTime, Timelike};

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

pub fn format(dt: &NaiveDateTime, pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i = push_quoted(&chars, i, &mut out);
            continue;
        }
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        if c.is_ascii_alphabetic() {
            out.push_str(&field(dt, c, run));
        } else {
            out.extend(std::iter::repeat_n(c, run));
        }
        i += run;
    }
    out
}

/// Handles `'literal'` and `''`; returns the index after the quoted section.
fn push_quoted(chars: &[char], start: usize, out: &mut String) -> usize {
    if chars.get(start + 1) == Some(&'\'') {
        out.push('\'');
        return start + 2;
    }
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            return i + 1;
        }
        out.push(chars[i]);
        i += 1;
    }
    i
}

fn field(dt: &NaiveDateTime, c: char, n: usize) -> String {
    match c {
        'y' if n == 2 => format!("{:02}", dt.year().rem_euclid(100)),
        'y' => format!("{:0width$}", dt.year(), width = n),
        'M' | 'L' => month(dt.month0() as usize, dt.month(), n),
        'd' => pad(dt.day(), n),
        'E' | 'e' | 'c' => weekday(dt.weekday().num_days_from_monday() as usize, n),
        'H' => pad(dt.hour(), n),
        'h' => pad(dt.hour12().1, n),
        'm' => pad(dt.minute(), n),
        's' => pad(dt.second(), n),
        'a' => (if dt.hour12().0 { "PM" } else { "AM" }).into(),
        'o' => ordinal_suffix(dt.day()).into(),
        other => std::iter::repeat_n(other, n).collect(),
    }
}

fn ordinal_suffix(day: u32) -> &'static str {
    match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

fn pad(v: u32, n: usize) -> String {
    format!("{:0width$}", v, width = n.min(2))
}

fn month(index: usize, number: u32, n: usize) -> String {
    match n {
        1 | 2 => pad(number, n),
        3 => MONTHS[index][..3].into(),
        5 => MONTHS[index][..1].into(),
        _ => MONTHS[index].into(),
    }
}

fn weekday(index: usize, n: usize) -> String {
    match n {
        4 => WEEKDAYS[index].into(),
        5 => WEEKDAYS[index][..1].into(),
        6 => WEEKDAYS[index][..2].into(),
        _ => WEEKDAYS[index][..3].into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn sample() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 3, 5).unwrap().and_hms_opt(14, 7, 9).unwrap()
    }

    #[test]
    fn formats_numeric_date_and_time() {
        assert_eq!(format(&sample(), "yyyy-MM-dd HH:mm:ss"), "2026-03-05 14:07:09");
        assert_eq!(format(&sample(), "d/M/yy"), "5/3/26");
    }

    #[test]
    fn formats_month_and_weekday_names() {
        assert_eq!(format(&sample(), "EEEE, MMMM d"), "Thursday, March 5");
        assert_eq!(format(&sample(), "EEE MMM"), "Thu Mar");
    }

    #[test]
    fn formats_ordinal_day() {
        assert_eq!(format(&sample(), "MMMM do"), "March 5th");
        let d = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap().and_hms_opt(0, 0, 0).unwrap();
        let got: Vec<String> = [1, 2, 3, 11, 12, 13, 21, 22, 23].iter().map(|&n| format(&d(n), "do")).collect();
        assert_eq!(got, ["1st", "2nd", "3rd", "11th", "12th", "13th", "21st", "22nd", "23rd"]);
    }

    #[test]
    fn formats_twelve_hour_clock() {
        assert_eq!(format(&sample(), "h:mm a"), "2:07 PM");
    }

    #[test]
    fn keeps_quoted_literals() {
        assert_eq!(format(&sample(), "'Week of' MMM d, 'it''s' yyyy"), "Week of Mar 5, it's 2026");
    }
}
