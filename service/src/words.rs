//! What the search without AI knows about words: terms that mean the same in English and Bulgarian, word endings, Latin
//! and Cyrillic spelling, and part codes such as M8x20.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use unicode_normalization::UnicodeNormalization;

/// One line per meaning. All terms of a line find each other
const SAME: &str = include_str!("same.txt");
/// A term, and what it includes
const BROADER: &str = include_str!("broader.txt");
/// Words that say nothing about the file
const STOP: &str = include_str!("stop.txt");

/// Words of a term, each in the form of `key`
pub type Term = Vec<String>;

#[derive(Clone, Copy, PartialEq)]
enum Letter {
    Digit,
    Small,
    /// A capital letter, or one without capitals
    Other,
}

fn letter(c: char) -> Option<Letter> {
    match c {
        c if c.is_numeric() => Some(Letter::Digit),
        'a'..='z' | 'а'..='я' => Some(Letter::Small),
        c if c.is_alphabetic() => Some(Letter::Other),
        _ => None, // no part of a word
    }
}

fn is_capital(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'А'..='Я')
}

fn whole(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| letter(c).is_none()).filter(|w| !w.is_empty())
}

/// M8 x 20 and M8×20 are the same code, 8 mm and 8mm the same size
fn normal(text: &str) -> String {
    let all: Vec<char> = text.nfkc().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < all.len() {
        let after_digit = out.ends_with(|c: char| c.is_numeric());
        let next = (i..all.len()).find(|&n| !all[n].is_whitespace()).unwrap_or(all.len());
        if after_digit && next < all.len() {
            let then = (next + 1..all.len()).find(|&n| !all[n].is_whitespace()).unwrap_or(all.len());
            if matches!(all[next], 'x' | 'X' | '×' | 'х' | 'Х' | '*') && all.get(then).is_some_and(|c| c.is_numeric()) {
                out.push('x');
                i = then;
                continue;
            }
            let unit: String = all[next..].iter().take(2).flat_map(|c| c.to_lowercase()).collect();
            let ends = all.get(next + 2).is_none_or(|c| letter(*c).is_none() && *c != '_');
            if next > i && ends && matches!(unit.as_str(), "mm" | "cm" | "мм" | "см") {
                i = next;
                continue;
            }
        }
        out.push(all[i]);
        i += 1;
    }
    out
}

/// WheelHub, M8 -> Wheel, Hub, M, 8
fn pieces(word: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut last) = (0, None);
    for (at, c) in word.char_indices() {
        let now = letter(c).unwrap_or(Letter::Other);
        if let Some(before) = last {
            if (before == Letter::Digit) != (now == Letter::Digit) || before == Letter::Small && is_capital(c) {
                out.push(&word[start..at]);
                start = at;
            }
        }
        last = Some(now);
    }
    out.push(&word[start..]);
    out
}

/// Cyrillic letters that look like Latin ones, for codes typed with the wrong keyboard: М8х20
fn latin_twin(c: char) -> char {
    let twin = |c| "авекмнорстх".chars().zip("abekmhopctx".chars()).find(|(from, _)| *from == c).map(|(_, to)| to);
    match c.to_lowercase().next() {
        Some(small) if small != c => twin(small).map_or(c, |t| t.to_ascii_uppercase()),
        _ => twin(c).unwrap_or(c),
    }
}

fn small(word: &str) -> String {
    word.to_lowercase().replace('ß', "ss")
}

/// "WheelHub_M8x20-v2" -> wheelhub, wheel, hub, m8x20, m, 8, x, 20, m8, v2, v, 2
pub fn words(text: &str) -> IndexSet<String> {
    let mut out = IndexSet::new();
    for word in whole(&normal(text)) {
        let word = if word.contains(char::is_numeric) { word.chars().map(latin_twin).collect() } else { word.to_string() };
        out.insert(small(&word));
        let pieces = pieces(&word);
        out.extend(pieces.iter().map(|p| small(p)));
        if pieces.len() > 2 { // the thread in M8x20, the belt in 6PK150
            out.insert(small(&pieces[..2].concat()));
        }
    }
    out
}

/// The words of a search that say something
pub fn query_words(text: &str) -> Vec<String> {
    static SILENT: LazyLock<HashSet<&str>> = LazyLock::new(|| STOP.split_whitespace().collect());
    whole(&normal(text)).filter_map(|w| words(w).into_iter().next()).filter(|w| !SILENT.contains(w.as_str())).collect()
}

/// Words with spaces between them, the way people write
pub fn tidy(text: &str) -> String {
    let text: String = text.nfkc().collect();
    whole(&text).flat_map(pieces).collect::<Vec<_>>().join(" ")
}

fn is_cyrillic(c: char) -> bool {
    ('а'..='я').contains(&c)
}

fn has_cyrillic(text: &str) -> bool {
    text.to_lowercase().contains(is_cyrillic)
}

fn latin(c: char) -> &'static str {
    match c {
        'а' | 'ъ' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' | 'ё' | 'э' => "e", 'ж' => "zh", 'з' => "z",
        'и' | 'й' | 'ы' | 'y' | 'j' => "i", 'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p", 'р' => "r",
        'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "h", 'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "sht",
        'ь' => "", 'ю' => "iu", 'я' => "ia",
        _ => "?",
    }
}

/// The same for all forms of a word: bracket, Brackets; гайка, гайките, gaika. Only for comparing
pub fn key(word: &str) -> String {
    if word.contains(char::is_numeric) {
        return word.to_string();
    }
    let mut w: Vec<char> = word.chars().collect();
    let ends = |w: &[char], end: &str| w.ends_with(&end.chars().collect::<Vec<_>>());
    if word.contains(is_cyrillic) {
        let articles = ["овете", "ищата", "ите", "ът", "ят", "та", "то", "те"];
        if let Some(end) = articles.iter().find(|end| ends(&w, end) && w.len() - end.chars().count() >= 4) {
            w.truncate(w.len() - end.chars().count());
        }
        if ends(&w, "ове") && w.len() >= 6 {
            w.truncate(w.len() - 3);
        }
        while w.len() > 3 && "аъоеияюу".contains(w[w.len() - 1]) {
            w.pop();
        }
        if ends(&w, "ен") && w.len() >= 5 { // спирачен, спирачни
            w.truncate(w.len() - 2);
            w.push('н');
        }
    } else {
        if ends(&w, "ies") && w.len() > 4 {
            w.truncate(w.len() - 3);
            w.push('y');
        } else if ["ses", "xes", "ches", "shes"].iter().any(|end| ends(&w, end)) && w.len() > 5 {
            w.truncate(w.len() - 2);
        } else if ends(&w, "s") && !ends(&w, "ss") && w.len() > 3 {
            w.pop();
        }
        for end in ["ing", "ed"] {
            if ends(&w, end) && w.len() - end.len() >= 4 {
                w.truncate(w.len() - end.len());
            }
        }
        while w.len() > 4 && "aeio".contains(w[w.len() - 1]) {
            w.pop();
        }
    }
    let mut out = String::new();
    let mut last = None;
    for c in w {
        for c in match latin(c) { "?" => c.to_string(), found => found.to_string() }.chars() {
            if last == Some(c) { // double letters count once
                last = None;
            } else {
                out.push(c);
                last = Some(c);
            }
        }
    }
    out
}

fn term(text: &str) -> Term {
    text.split_whitespace().map(key).collect()
}

pub struct Terms {
    /// What means the same as a term
    pub same: HashMap<Term, IndexSet<Term>>,
    /// What a term includes
    pub includes: HashMap<Term, IndexSet<Term>>,
    english: HashMap<Term, &'static str>,
    /// Words of all terms
    pub known: IndexSet<String>,
    longest: usize,
}

pub static TERMS: LazyLock<Terms> = LazyLock::new(|| {
    let mut same: IndexMap<Term, IndexSet<Term>> = IndexMap::new();
    let mut english = HashMap::new();
    for line in SAME.lines() {
        let names: Vec<_> = line.split(", ").collect();
        for name in names.iter().filter(|n| n.starts_with(is_cyrillic)) {
            english.entry(term(name)).or_insert(names[0]);
        }
        let group: Vec<_> = names.iter().map(|n| term(n)).collect();
        for one in &group {
            same.entry(one.clone()).or_default().extend(group.iter().filter(|other| *other != one).cloned());
        }
    }
    let mut includes: HashMap<Term, IndexSet<Term>> = HashMap::new();
    for (left, right) in BROADER.lines().filter_map(|line| line.split_once(": ")) {
        let left = term(left);
        let others = same.get(&left).into_iter().flatten();
        for one in std::iter::once(&left).chain(others) {
            includes.entry(one.clone()).or_default().extend(right.split(", ").map(term));
        }
    }
    let known = same.keys().flatten().cloned().collect();
    let longest = same.keys().map(Vec::len).max().unwrap_or(1);
    Terms { same: same.into_iter().collect(), includes, english, known, longest }
});

/// Split the words of a search into terms: "snap ring for shaft" is snap ring and shaft
pub fn terms(wanted: &[String]) -> Vec<&[String]> {
    let keys: Vec<_> = wanted.iter().map(|w| key(w)).collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < keys.len() {
        let most = TERMS.longest.min(keys.len() - i);
        let n = (2..=most).rev().find(|n| TERMS.same.contains_key(&keys[i..i + n])).unwrap_or(1);
        out.push(&wanted[i..i + n]);
        i += n;
    }
    out
}

/// The Bulgarian terms in a search in English, because the AI models know those better: "голям лагер" -> "голям bearing".
/// Everything else stays as it is
pub fn in_english(text: &str) -> String {
    if !has_cyrillic(text) {
        return text.to_string();
    }
    let all: Vec<_> = whole(&normal(text)).map(small).collect();
    terms(&all).into_iter().map(|t| {
        let keys: Term = t.iter().map(|w| key(w)).collect();
        let english = TERMS.english.get(&keys).filter(|_| t.iter().any(|w| has_cyrillic(w)));
        english.map_or_else(|| t.join(" "), |e| e.to_string())
    }).collect::<Vec<_>>().join(" ")
}
