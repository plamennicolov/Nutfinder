//! Conditions in a search: "bracket under 100 mm", "stl from last month", "assembly with more than 20 parts".
//!
//! `read` takes them out of the text. What is left is searched for as words. Text in quotation marks stays as it is.

use std::sync::LazyLock;

use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use fancy_regex::Regex;

use crate::kinds::endings;
use crate::library::File;

const MM: [(&str, f64); 11] = [("mm", 1.0), ("мм", 1.0), ("cm", 10.0), ("см", 10.0), ("m", 1000.0), ("м", 1000.0),
    ("in", 25.4), ("inch", 25.4), ("inches", 25.4), ("ft", 304.8), ("", 1.0)];
const BYTES: [(&str, f64); 6] = [("kb", 1024.0), ("кб", 1024.0), ("mb", 1048576.0), ("мб", 1048576.0), ("gb", 1073741824.0),
    ("гб", 1073741824.0)];
/// What someone may call a kind of file. The words marked with false are parts of many names, so alone they are only words
const KINDS: [(&str, &str, bool); 32] = [
    ("step", "step", false), ("stp", "step", true), ("stl", "stl", true), ("3mf", "3mf", true), ("obj", "obj", true),
    ("ply", "ply", true), ("solidworks", "solidworks", false), ("sldprt", "solidworks", true), ("sldasm", "solidworks", true),
    ("slddrw", "solidworks", true), ("fusion", "fusion", false), ("f3d", "fusion", true), ("f3z", "fusion", true),
    ("solidcraft", "solidcraft", true), ("scprt", "solidcraft", true), ("scasm", "solidcraft", true),
    ("blender", "blend", false), ("blend", "blend", false), ("dxf", "dxf", true), ("pdf", "pdf", true), ("iges", "iges", true),
    ("igs", "iges", true), ("brep", "brep", true), ("freecad", "freecad", true), ("fcstd", "freecad", true),
    ("inventor", "inventor", false), ("ipt", "inventor", true), ("iam", "inventor", true),
    ("rhino", "rhino", false), ("3dm", "rhino", true), ("revo", "revo", false), ("scan", "revo", false),
];
const MONTHS: [&str; 12] = ["january jan януари", "february feb февруари", "march mar март", "april apr април", "may май",
    "june jun юни", "july jul юли", "august aug август", "september sep sept септември", "october oct октомври",
    "november nov ноември", "december dec декември"];
const PERIODS: [(&str, u64); 16] = [("day", 1), ("days", 1), ("ден", 1), ("дни", 1), ("week", 7), ("weeks", 7), ("седмица", 7),
    ("седмици", 7), ("month", 30), ("months", 30), ("месец", 30), ("месеца", 30), ("year", 365), ("years", 365),
    ("година", 365), ("години", 365)];
const LESS: &str = "(?:smaller than|less than|shorter than|fewer than|under|below|up to|at most|max|<=?|под|до|по-малк[ио] от|по-къс[иа]? от|най-много)";
const MORE: &str = "(?:larger than|bigger than|longer than|greater than|more than|over|above|at least|min|>=?|над|по-голем[иа] от|по-голям от|по-дълъг от|повече от|поне)";
const ABOUT: &str = "(?:about|around|approximately|approx\\.?|circa|~|около|приблизително|примерно)";
const NUMBER: &str = r"([0-9]+(?:[.,][0-9]+)?)";
const FROM: &str = r"(?:(?:from|in|during|since|modified|changed|made|от|през|в|във)\s+)*";
const QUOTED: &str = "[\"„“”]([^\"„“”]*)[\"„“”]";

fn value_of<'a, V>(all: impl IntoIterator<Item = &'a (&'a str, V)>, name: &str) -> Option<V> where V: Copy + 'a {
    all.into_iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    /// The longest side in millimetres
    Length,
    Bytes,
    Parts,
    /// When the file was changed, in seconds since 1970
    Date,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    /// Lowest and highest value
    Between(Measure, Option<f64>, Option<f64>),
    /// One of these kinds of files
    Kinds(Vec<&'static str>),
}

impl Condition {
    pub fn fits(&self, file: &File) -> bool {
        match self {
            Self::Kinds(kinds) => kinds.iter().any(|k| endings(k).contains(&file.ending().as_str())),
            Self::Between(measure, low, high) => {
                let value = match measure {
                    Measure::Length => longest(file),
                    Measure::Bytes => Some(file.size as f64),
                    Measure::Parts => file.number("parts"),
                    Measure::Date => Some(file.mtime_ns as f64 / 1e9),
                };
                value.is_some_and(|v| low.is_none_or(|low| v >= low) && high.is_none_or(|high| v <= high))
            }
        }
    }
}

/// Files that store no unit count as millimetres, as slicers read them
fn longest(file: &File) -> Option<f64> {
    let sides = file.facts.get("size")?.as_array()?;
    let unit = file.facts.get("unit").and_then(|u| u.as_str()).unwrap_or_default();
    Some(sides.iter().filter_map(|v| v.as_f64()).reduce(f64::max)? * value_of(&MM, unit)?)
}

type Captures<'t> = fancy_regex::Captures<'t, str>;
/// A condition and how to write it
type Made = Option<(Condition, String)>;
type Make = Box<dyn Fn(&Captures, NaiveDate) -> Made + Send + Sync>;

fn group<'a>(m: &'a Captures, n: usize) -> &'a str {
    m.get(n).map_or("", |g| g.as_str())
}

fn last<'a>(m: &'a Captures) -> &'a str {
    (1..m.len()).rev().find_map(|n| m.get(n)).map_or("", |g| g.as_str())
}

fn number(text: &str) -> f64 {
    text.replace(',', ".").parse().unwrap_or(0.0)
}

fn seconds(day: NaiveDate) -> f64 {
    let midnight = day.and_hms_opt(0, 0, 0).expect("every day begins");
    // Where clocks are changed at midnight, the day begins later
    let local = Local.from_local_datetime(&midnight).earliest().map(|t| t.timestamp());
    local.unwrap_or_else(|| midnight.and_utc().timestamp()) as f64
}

/// From the first day until the day before `end`
fn dates(first: Option<NaiveDate>, end: Option<NaiveDate>, label: String) -> Made {
    Some((Condition::Between(Measure::Date, first.map(seconds), end.map(|d| seconds(d) - 1.0)), label))
}

/// First day of a month; month 13 is January of the next year, and month 0 December of the last one
fn month(year: i32, month: i32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year + (month - 1).div_euclid(12), (month - 1).rem_euclid(12) as u32 + 1, 1)
}

/// The first day, the day after the last one, and how to write it: "2024", "march 2024", "march", "2024-03-15" or
/// "15.03.2024". A month without a year is the last one that has begun
fn period(text: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate, String)> {
    let digits: Vec<i32> = text.split(['-', '.']).map_while(|n| n.parse().ok()).collect();
    if let [a, b, c] = digits[..] {
        let (year, day) = if text.contains('-') { (a, c) } else { (c, a) };
        let date = NaiveDate::from_ymd_opt(year, b as u32, day as u32).filter(|d| (1..=2100).contains(&d.year()))?;
        return Some((date, date + Days::new(1), date.format("%-d %B %Y").to_string()));
    }
    if let [year] = digits[..] {
        return Some((month(year, 1)?, month(year, 13)?, text.to_string()));
    }
    let mut words = text.split_whitespace();
    let name = words.next()?;
    let number = MONTHS.iter().position(|m| m.split(' ').any(|n| n == name))? as i32 + 1;
    let year = match words.next() {
        Some(year) => year.parse().ok().filter(|y| (1900..=2100).contains(y))?,
        None => today.year() - i32::from(number > today.month() as i32),
    };
    let first = month(year, number)?;
    Some((first, month(year, number + 1)?, first.format("%B %Y").to_string()))
}

/// The same for "last month", "this week", "yesterday", in English and Bulgarian
fn spoken(text: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate, String)> {
    let is_past = ["last", "previous", "минал", "предишн", "yesterday", "вчера"].iter().any(|w| text.starts_with(w));
    let back = i32::from(is_past);
    let (year, this_month) = (today.year(), today.month() as i32);
    let days = |first: NaiveDate, length: u64| {
        let first = first - Days::new(if is_past { length } else { 0 });
        (first, first + Days::new(length))
    };
    let ((first, end), name) = match text.split_whitespace().last()? {
        "week" | "седмица" => (days(today - Days::new(today.weekday().num_days_from_monday().into()), 7), "week"),
        "month" | "месец" => ((month(year, this_month - back)?, month(year, this_month - back + 1)?), "month"),
        "year" | "година" => ((month(year - back, 1)?, month(year - back, 13)?), "year"),
        _ => return Some((days(today, 1).0, days(today, 1).1, if is_past { "yesterday" } else { "today" }.into())),
    };
    Some((first, end, format!("{} {name}", if is_past { "last" } else { "this" })))
}

/// How the units of a measure are read and written
#[derive(Clone, Copy)]
struct Units {
    measure: Measure,
    factor: fn(&str) -> Option<f64>,
    name: fn(&str) -> String,
}

fn limits(units: Units) -> [Make; 4] {
    let Units { measure, factor, name } = units;
    let unit = move |m: &Captures| factor(last(m)).unwrap_or(1.0);
    let short = |n: f64| n.to_string();
    [
        Box::new(move |m, _| {
            let label = format!("up to {} {}", group(m, 1), name(last(m)));
            Some((Condition::Between(measure, None, Some(number(group(m, 1)) * unit(m))), label))
        }),
        Box::new(move |m, _| {
            let label = format!("{} {} or more", group(m, 1), name(last(m)));
            Some((Condition::Between(measure, Some(number(group(m, 1)) * unit(m)), None), label))
        }),
        Box::new(move |m, _| {
            let (first, second) = (number(group(m, 1)), number(group(m, 3)));
            let between = |a: f64, b: f64| Condition::Between(measure, Some(a.min(b)), Some(a.max(b)));
            if let Some(other) = factor(group(m, 2)).filter(|f| !group(m, 2).is_empty() && *f != unit(m)) { // between 1 cm and 50 mm
                let label = format!("{} {} to {} {}", group(m, 1), group(m, 2), group(m, 3), name(last(m)));
                return Some((between(first * other, second * unit(m)), label));
            }
            let label = format!("{} to {} {}", short(first.min(second)), short(first.max(second)), name(last(m)));
            Some((between(first * unit(m), second * unit(m)), label))
        }),
        Box::new(move |m, _| {
            let value = number(group(m, 1)) * unit(m);
            let label = format!("about {} {}", group(m, 1), name(last(m)));
            Some((Condition::Between(measure, Some(value * 0.9), Some(value * 1.1)), label))
        }),
    ]
}

/// The kind of file that a word of the search means
fn kind(m: &Captures) -> Made {
    let (_, kind, _) = KINDS.iter().find(|(word, ..)| *word == group(m, 1))?;
    Some((Condition::Kinds(vec![kind]), String::new()))
}

static RULES: LazyLock<Vec<(Regex, Make)>> = LazyLock::new(|| {
    let mut rules: Vec<(String, Make)> = Vec::new();
    let mut add = |pattern: String, make: Make| rules.push((pattern, make));
    let long = r"(?:\s+(?:long|wide|high|tall|in size|дълъг|дълга|дълго|дължина))?";
    let parts = r"\s*(?:parts?|bodies|components?|pieces|части|части|детайла|детайли|тела)\b";
    let units = [
        (format!(r"\s*(mm|cm|m|inch(?:es)?|in|ft|мм|см|м)\b{long}"),
            Units { measure: Measure::Length, factor: |u| value_of(&MM, u), name: |u| u.to_string() }),
        (r"\s*(kb|mb|gb|кб|мб|гб)\b".to_string(),
            Units { measure: Measure::Bytes, factor: |u| value_of(&BYTES, u), name: |u| u.to_uppercase() }),
        (parts.to_string(), Units { measure: Measure::Parts, factor: |_| None, name: |_| "parts".to_string() }),
    ];
    for (unit, about) in units {
        let [less, more, between, near] = limits(about);
        add(format!(r"(?:between|from|между|от)\s+{NUMBER}(?:\s*([a-zа-я]+))?\s*(?:and|to|-|и|до)\s*{NUMBER}{unit}"), between);
        add(format!(r"{LESS}\s*{NUMBER}{unit}"), less);
        add(format!(r"{MORE}\s*{NUMBER}{unit}"), more);
        add(format!(r"{ABOUT}\s*{NUMBER}{unit}"), near);
    }
    let exactly = |n: f64| Condition::Between(Measure::Parts, Some(n), Some(n));
    add(r"(?:single|one|една|1)[\s-]+(?:part|body|част)".into(), Box::new(move |_, _| Some((exactly(1.0), "1 part".into()))));
    add(format!(r"(?:with|of|с|със|от)\s+([0-9]+){parts}"),
        Box::new(move |m, _| Some((exactly(number(group(m, 1))), format!("{} parts", group(m, 1))))));
    let named = "(?:this|last|previous|тази|този|миналата|миналия|минал[аи]?я?т?|предишн(?:ата|ия))\\s+(?:week|month|year|седмица|месец|година)";
    add(format!("{FROM}({named}|today|yesterday|днес|вчера)"), Box::new(|m, today| {
        let (first, end, label) = spoken(group(m, 1), today)?;
        dates(Some(first), Some(end), label)
    }));
    let ago = format!(r"([0-9]+|a|an|one|една|един)\s+({})", PERIODS.map(|(name, _)| name).join("|"));
    fn since(m: &Captures, today: NaiveDate) -> Option<(NaiveDate, String)> {
        let count: u64 = group(m, 1).parse().unwrap_or(1);
        let days = count.saturating_mul(value_of(&PERIODS, group(m, 2))?).min(20_000);
        Some((today.checked_sub_days(Days::new(days))?, format!("{count} {}", group(m, 2))))
    }
    add(format!(r"(?:older than|по-стар[иа]? от|преди повече от)\s+{ago}"), Box::new(|m, today| {
        let (day, label) = since(m, today)?;
        dates(None, Some(day), format!("older than {label}"))
    }));
    add(format!(r"(?:newer than|{FROM}(?:the\s+)?(?:last|past)|{FROM}последните)\s+{ago}"), Box::new(|m, today| {
        let (day, label) = since(m, today)?;
        dates(Some(day), None, format!("last {label}"))
    }));
    let months = MONTHS.join(" ").replace(' ', "|");
    let when = format!(r"([0-9]{{4}}-[0-9][0-9]?-[0-9][0-9]?|[0-9][0-9]?\.[0-9][0-9]?\.[0-9]{{4}}|(?:{months})(?:\s+[0-9]{{4}})?|(?:19|20)[0-9][0-9])");
    let around = |make: fn(NaiveDate, NaiveDate, String) -> Made| -> Make {
        Box::new(move |m, today| {
            let (first, end, label) = period(group(m, 1), today)?;
            make(first, end, label)
        })
    };
    add(format!(r"(?:before|older than|преди|до)\s+{when}"), around(|first, _, name| dates(None, Some(first), format!("before {name}"))));
    add(format!(r"(?:after|newer than|след)\s+{when}"), around(|_, end, name| dates(Some(end), None, format!("after {name}"))));
    add(format!(r"(?:since|от началото на)\s+{when}"), around(|first, _, name| dates(Some(first), None, format!("since {name}"))));
    add(format!(r"(?:from|in|during|modified|changed|made|от|през|в|във)\s+{when}"), around(|first, end, name| dates(Some(first), Some(end), name)));
    add(format!(r"((?:{months})\s+(?:19|20)[0-9][0-9]|[0-9]{{4}}-[0-9][0-9]-[0-9][0-9])"), around(|first, end, name| dates(Some(first), Some(end), name)));
    let all = KINDS.map(|(word, ..)| word).join("|");
    add(format!(r"\*?\.({all})"), Box::new(|m, _| kind(m)));
    add(format!(r"(?:only\s+)?({all})\s+(?:files?|format|файл(?:а|ове)?|формат)"), Box::new(|m, _| kind(m)));
    let clear: Vec<_> = KINDS.iter().filter(|(.., clear)| *clear).map(|(word, ..)| *word).collect();
    add(format!("({})", clear.join("|")), Box::new(|m, _| kind(m)));
    rules.into_iter().map(|(pattern, make)| {
        (Regex::new(&format!(r"(?<![\w.,-])(?:{pattern})(?![\w-])")).expect("a rule for the search"), make)
    }).collect()
});

/// A search, taken apart
#[derive(Debug, Default, PartialEq)]
pub struct Read {
    /// What is left to search for
    pub rest: String,
    pub conditions: Vec<Condition>,
    /// The conditions as they are shown
    pub labels: Vec<String>,
    /// The label of each condition, and the words of the search that it stands for
    pub taken: Vec<(String, String)>,
}

pub fn read(text: &str) -> Read {
    read_on(text, Local::now().date_naive())
}

fn read_on(text: &str, today: NaiveDate) -> Read {
    static QUOTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(QUOTED).expect("quotation marks"));
    let quoted: Vec<_> = QUOTES.captures_iter(text).flatten().map(|m| group(&m, 1).to_string()).collect();
    let mut rest = QUOTES.replace_all(text, " ").to_lowercase();
    let mut found = Read::default();
    let mut kinds = Vec::new();
    for (pattern, make) in RULES.iter() {
        rest = pattern.replace_all(&rest, |m: &Captures| match make(m, today) {
            None => group(m, 0).to_string(),
            Some((Condition::Kinds(more), _)) => {
                found.taken.push((more.join(", "), group(m, 0).trim().to_string()));
                kinds.extend(more.into_iter().filter(|k| !kinds.contains(k)).collect::<Vec<_>>());
                " ".into()
            }
            Some((condition, label)) => {
                found.conditions.push(condition);
                found.taken.push((label.clone(), group(m, 0).trim().to_string()));
                found.labels.push(label);
                " ".into()
            }
        }).into_owned();
    }
    if !kinds.is_empty() {
        found.labels.extend(kinds.iter().map(|k| k.to_string()));
        found.conditions.push(Condition::Kinds(kinds));
    }
    if found.conditions.is_empty() {
        return Read { rest: text.to_string(), ..found };
    }
    found.rest = rest.split_whitespace().map(str::to_string).chain(quoted).collect::<Vec<_>>().join(" ");
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Status;
    use serde_json::json;

    /// A Tuesday
    const TODAY: NaiveDate = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();

    fn read(text: &str) -> Read {
        read_on(text, TODAY)
    }

    #[test]
    fn conditions_are_taken_out() {
        for (text, rest, labels) in [
            ("bracket under 100 mm", "bracket", &["up to 100 mm"][..]),
            ("скоба под 10 см", "скоба", &["up to 10 см"]),
            ("spacer between 50 and 80 mm", "spacer", &["50 to 80 mm"]),
            ("between 1 cm and 50 mm", "", &["1 cm to 50 mm"]),
            ("about 1.5 m long pipe", "pipe", &["about 1.5 m"]),
            ("more than 20 parts", "", &["20 parts or more"]),
            ("lid with 4 parts", "lid", &["4 parts"]),
            ("pdf over 10 MB", "", &["10 MB or more", "pdf"]),
            ("stl from last month", "", &["last month", "stl"]),
            ("чертеж от миналия месец", "чертеж", &["last month"]),
            ("cover march 2024", "cover", &["March 2024"]),
            ("housing in May", "housing", &["May 2026"]),
            ("older than a year", "", &["older than 1 year"]),
            ("step files since 2024-03-15", "", &["since 15 March 2024", "step"]),
            ("before 01.02.2025", "", &["before 1 February 2025"]),
            ("dxf or pdf", "or", &["dxf", "pdf"]),
            ("\"last month\" cover stl", "cover last month", &["stl"]),
            ("revo files", "", &["revo"]),
        ] {
            let found = read(text);
            assert_eq!((found.rest.as_str(), found.labels), (rest, labels.iter().map(|l| l.to_string()).collect()), "{text}");
        }
    }

    #[test]
    fn each_condition_knows_its_words() {
        let taken = |text| read(text).taken.into_iter().map(|(label, words)| format!("{label} = {words}")).collect::<Vec<_>>();
        assert_eq!(taken("Bracket under 100 mm STL"), ["up to 100 mm = under 100 mm", "stl = stl"]);
        assert_eq!(taken("dxf or pdf"), ["dxf = dxf", "pdf = pdf"]);
        // Put behind the other words again, they mean the same
        for text in ["bracket under 100 mm stl", "pdf over 10 MB", "older than a year lid with 4 parts"] {
            let first = read(text);
            let again = first.taken.iter().fold(first.rest.clone(), |all, (_, words)| format!("{all} {words}"));
            assert_eq!(read(&again).labels.len(), first.labels.len(), "{again}");
        }
    }

    #[test]
    fn plain_words_stay() {
        for text in ["Wheel hub", "step drill", "bearing 8 mm", "M8x20 bolt", "Wing 1.3mf", "plate with small holes for laser cutting",
            "over center latch", "may 5 test", "max-power", "before 45.45.2024", "bracket 9999-12-31", "bracket december 9999", "march 0000"] {
            assert_eq!(read(text), Read { rest: text.into(), ..Read::default() });
        }
    }

    #[test]
    fn dates_out_of_reach_are_no_problem() {
        for text in ["last 99999999999999999999 months", "older than 9000 years", "from 1950", "before 1901-01-01"] {
            let found = read(text);
            assert!(found.rest.is_empty() && found.conditions.len() == 1, "{text}");
        }
        assert!(matches!(read("before 1965").conditions[0], Condition::Between(_, None, Some(high)) if high < -157_000_000.0));
    }

    #[test]
    fn files_that_fit() {
        let file = |name: &str, days: i64, facts: serde_json::Value| File {
            id: 1, path: format!("/c/{name}"), size: 1000,
            mtime_ns: (seconds(TODAY) as i64 + 43_200 - days * 86_400) * 1_000_000_000,
            status: Status::Ready, error: None, facts: facts.as_object().unwrap().clone(), revision: 0, label: None,
        };
        let fits = |text: &str, f: &File| read(text).conditions.iter().all(|c| c.fits(f));
        let none = || json!({});
        let small = file("a.stl", 0, json!({"size": [10, 99, 5], "unit": "mm"}));
        let inch = file("a.stl", 0, json!({"size": [1, 4, 1], "unit": "in"}));
        let plain = file("a.stl", 0, none());
        assert!(fits("under 100 mm", &small) && !fits("under 100 mm", &inch) && fits("over 10 cm", &inch));
        assert!(!fits("under 100 mm", &plain)); // not measured yet
        assert!(fits("today", &plain) && !fits("yesterday", &plain) && fits("yesterday", &file("a.stl", 1, none())));
        let week = file("a.stl", 7, none());
        assert!(fits("last week", &week) && !fits("this week", &week) && fits("in 2026", &file("a.stl", 100, none())));
        assert!(fits("last month", &file("a.stl", 35, none())) && !fits("last month", &file("a.stl", 3, none())));
        assert!(fits("step files", &file("a.STP", 0, none())) && !fits("step files", &plain) && fits("stl or pdf", &file("a.pdf", 0, none())));
        assert!(fits("single part", &file("a.stl", 0, json!({"parts": 1}))) && !fits("single part", &file("a.stl", 0, json!({"parts": 2}))));
    }
}
