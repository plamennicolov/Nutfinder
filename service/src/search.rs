//! Ranking: what the picture shows, what the name means and what the name literally contains, added together.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

use crate::library::{File, Kind, Library, Vector};
use crate::shapes;
use crate::words::{key, query_words, terms, tidy, words, TERMS};

/// What the meaning of a name counts, compared with 1 for the picture
const NAME_WEIGHT: f32 = 0.3;
/// A file whose name contains every word of the search beats any picture
const TEXT_WEIGHT: f32 = 6.0;
/// The score of a file without a picture: below average, but not out of reach
const MISSING: f32 = -1.0;
// What a word counts by the place where it is found
const NAME: f32 = 1.0;
const INSIDE: f32 = 0.7;
const CONTENT: f32 = 0.6;
const FOLDER: f32 = 0.4;
// What another word counts that was found instead
const SAME: f32 = 0.8;
const BROADER: f32 = 0.5;
const LONGER: f32 = 0.8;
const CORRECTED: f32 = 0.7;
/// Texts whose words are remembered
const REMEMBERED: usize = 50_000;

/// (folder, name) of a path as it is written on any system
fn split(path: &str) -> (&str, &str) {
    path.rfind(['/', '\\']).map_or(("", path), |at| (&path[..at], &path[at + 1..]))
}

fn stem(name: &str) -> &str {
    name.rfind('.').filter(|at| *at > 0).map_or(name, |at| &name[..at])
}

/// What a search model reads about a file: its name without separators, and the folder it is in
pub fn readable_name(path: &str) -> String {
    let (folder, name) = split(path);
    let tidied = tidy(stem(name));
    let name = if tidied.is_empty() { stem(name).to_string() } else { tidied };
    let parent = tidy(split(folder).1);
    if parent.is_empty() { name } else { format!("{name} ({parent})") }
}

type Keys = Arc<[Box<str>]>;

/// The words of a text in the form for comparing
fn keys_of(text: &str) -> Keys {
    static KNOWN: LazyLock<Mutex<HashMap<Box<str>, Keys>>> = LazyLock::new(Mutex::default);
    if let Some(found) = KNOWN.lock().unwrap().get(text) {
        return found.clone();
    }
    let keys: HashSet<Box<str>> = words(text).iter().map(|w| key(w).into()).collect();
    let keys: Keys = keys.into_iter().collect();
    let mut known = KNOWN.lock().unwrap();
    if known.len() >= REMEMBERED {
        known.clear();
    }
    known.insert(text.into(), keys.clone());
    keys
}

/// Each word of the files, with the numbers of the files that hold it and what its best place counts for
struct Places {
    found: HashMap<Box<str>, HashMap<usize, f32>>,
    files: usize,
}

/// A file as the search without AI sees it
pub struct Entry<'a> {
    pub file: &'a File,
    /// What its owner wrote about it
    pub notes: String,
}

impl Places {
    fn new(entries: &[Entry]) -> Self {
        let mut found: HashMap<Box<str>, HashMap<usize, f32>> = HashMap::new();
        for (row, entry) in entries.iter().enumerate() {
            let mut add = |text: &str, worth: f32| for word in keys_of(text).iter() {
                let rows = match found.get_mut(word) {
                    Some(rows) => rows,
                    None => found.entry(word.clone()).or_default(),
                };
                let best = rows.entry(row).or_default();
                *best = worth.max(*best);
            };
            let (folder, name) = split(entry.file.shown());
            add(name, NAME);
            add(folder, FOLDER);
            add(&entry.notes, NAME);
            if let Some(names) = entry.file.facts.get("names").and_then(|n| n.as_array()) {
                add(&names.iter().filter_map(|n| n.as_str()).collect::<Vec<_>>().join(" "), INSIDE);
            }
            if let Some(text) = entry.file.facts.get("text").and_then(|t| t.as_str()) {
                add(text, CONTENT);
            }
        }
        Self { found, files: entries.len() }
    }

    fn has(&self, word: &str) -> bool {
        self.found.contains_key(word)
    }

    /// Words that begin with this one or, if the rest is a word too, end with it: gearknob for gear and for knob, but not
    /// spring for ring. A number is never part of a longer number
    fn longer<'a>(&'a self, word: &'a str) -> impl Iterator<Item = &'a str> {
        let letters = word.chars().count();
        let begins = word.starts_with(|c: char| c.is_numeric());
        let ends = word.ends_with(|c: char| c.is_numeric());
        self.found.keys().map(|w| &**w).filter(move |w| letters >= 3 && w.len() > word.len() && (
            w.strip_prefix(word).is_some_and(|rest| !(ends && rest.starts_with(|c: char| c.is_numeric())))
            || !begins && w.strip_suffix(word).is_some_and(|rest| letters >= 6 || TERMS.known.contains(rest))))
    }

    /// Raise the scores of the files that hold all these words. Returns whether there are any
    fn raise(&self, scores: &mut [f32], keys: &[String], worth: f32, longer: bool) -> bool {
        let mut total = vec![worth; self.files];
        for word in keys {
            let mut one = vec![0f32; self.files];
            let more = longer.then(|| self.longer(word)).into_iter().flatten().map(|w| (w, LONGER));
            for (w, part) in std::iter::once((word.as_str(), 1.0)).chain(more) {
                for (row, place) in self.found.get(w).into_iter().flatten() {
                    one[*row] = one[*row].max(place * part);
                }
            }
            total.iter_mut().zip(one).for_each(|(t, o)| *t *= o);
        }
        scores.iter_mut().zip(&total).for_each(|(s, t)| *s = s.max(*t));
        total.iter().any(|t| *t > 0.0)
    }

    /// 0 to 1 for each file: how well it matches one term of the search
    fn scores(&self, term: &[String]) -> Vec<f32> {
        let mut scores = vec![0f32; self.files];
        let keys: Vec<_> = term.iter().map(|w| key(w)).collect();
        self.raise(&mut scores, &keys, 1.0, true);
        for other in TERMS.same.get(&keys).into_iter().flatten() {
            self.raise(&mut scores, other, SAME, other.iter().all(|w| w.chars().count() >= 5));
        }
        for other in TERMS.includes.get(&keys).into_iter().flatten() {
            self.raise(&mut scores, other, BROADER, false);
        }
        let [word] = keys.as_slice() else { return scores };
        let letters: Vec<char> = word.chars().collect();
        if scores.iter().any(|s| *s > 0.0) || letters.len() < 4 || !letters.iter().all(|c| c.is_alphabetic()) || TERMS.same.contains_key(&keys) {
            return scores;
        }
        for (cut, _) in word.char_indices().skip(3).take(letters.len().saturating_sub(5)) { // wheelhub for wheel hub
            let parts = [word[..cut].to_string(), word[cut..].to_string()];
            if parts.iter().all(|p| self.has(p)) && self.raise(&mut scores, &parts, LONGER, false) {
                return scores;
            }
        }
        if let Some(close) = self.close(&letters) {
            let close = vec![close];
            self.raise(&mut scores, &close, CORRECTED, true);
            for other in TERMS.same.get(&close).into_iter().flatten() {
                self.raise(&mut scores, other, CORRECTED * SAME, true);
            }
        }
        scores
    }

    /// The known word that is nearly the same, for one with a mistake in it
    fn close(&self, word: &[char]) -> Option<String> {
        let near = self.found.keys().map(|w| &**w).chain(TERMS.known.iter().map(String::as_str)).filter_map(|w| {
            let letters: Vec<char> = w.chars().collect();
            let fits = letters.first() == word.first() && letters.len().abs_diff(word.len()) <= 2 && letters.iter().all(|c| c.is_alphabetic());
            let alike = if fits { likeness(&letters, word) } else { 0.0 };
            (alike >= 0.8).then_some((alike, w))
        });
        near.max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1))).map(|(_, w)| w.to_string())
    }
}

/// 0 to 1: twice the letters in common, in the same order, divided by all letters (Ratcliff and Obershelp)
pub fn likeness(a: &[char], b: &[char]) -> f64 {
    fn common(a: &[char], b: &[char]) -> usize {
        let (mut best, mut at) = (0, (0, 0));
        let mut before = vec![0; b.len() + 1];
        for (i, x) in a.iter().enumerate() {
            let mut now = vec![0; b.len() + 1];
            for (j, y) in b.iter().enumerate() {
                if x == y {
                    now[j + 1] = before[j] + 1;
                    if now[j + 1] > best {
                        best = now[j + 1];
                        at = (i + 1 - best, j + 1 - best);
                    }
                }
            }
            before = now;
        }
        if best == 0 {
            return 0;
        }
        best + common(&a[..at.0], &b[..at.1]) + common(&a[at.0 + best..], &b[at.1 + best..])
    }
    if a.is_empty() && b.is_empty() { 1.0 } else { 2.0 * common(a, b) as f64 / (a.len() + b.len()) as f64 }
}

/// 0 to 1 for each file: how much of the search appears in its name or its notes, or for less credit in the names of the
/// parts inside, in its text or in its folders. Words that few files have count for more
pub fn text_scores(query: &str, entries: &[Entry]) -> Vec<f32> {
    let mut total = vec![0f32; entries.len()];
    let wanted = query_words(query);
    if wanted.is_empty() || entries.is_empty() {
        return total;
    }
    let (places, mut weights) = (Places::new(entries), 0.0);
    for term in terms(&wanted) {
        let scores = places.scores(term);
        let holding = scores.iter().filter(|s| **s > 0.0).count();
        let weight = (1.0 + entries.len() as f32 / (1 + holding) as f32).ln();
        total.iter_mut().zip(scores).for_each(|(t, s)| *t += weight * s);
        weights += weight;
    }
    total.iter_mut().for_each(|t| *t /= weights);
    total
}

fn product(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// How alike each file is to a vector, with mean 0 and spread 1, so that picture and name can be added
fn standard(vectors: &[Option<Vector>], vector: &[f32]) -> Vec<f32> {
    // If another model was chosen during the search, the vectors have another length
    let alike: Vec<Option<f32>> = vectors.iter().map(|v| v.as_ref().filter(|v| v.len() == vector.len()).map(|v| product(v, vector))).collect();
    let known: Vec<f32> = alike.iter().flatten().copied().collect();
    let mean = known.iter().sum::<f32>() / known.len().max(1) as f32;
    let spread = (known.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / known.len().max(1) as f32).sqrt();
    alike.into_iter().map(|v| match v {
        None => MISSING,
        Some(v) if spread > 1e-6 => (v - mean) / spread,
        Some(_) => 0.0,
    }).collect()
}

/// The files with these scores, best first. Equal ones keep their order
fn sorted(files: &[Arc<File>], scores: &[f32]) -> Vec<Arc<File>> {
    let mut order: Vec<_> = (0..files.len()).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    order.into_iter().map(|n| files[n].clone()).collect()
}

/// The files for a search, best first. `notes`: what the owner wrote about a file. Without a vector (no model is ready)
/// only words are compared, and files that match nothing are left out
pub fn rank(library: &Library, files: &[Arc<File>], query: &str, vector: Option<&[f32]>, notes: impl Fn(&File) -> String) -> Vec<Arc<File>> {
    let entries: Vec<_> = files.iter().map(|file| Entry { file, notes: notes(file) }).collect();
    let text = text_scores(query, &entries);
    let Some(vector) = vector else {
        // Equal matches: the file with fewer other words in its name first, then the newest
        let mut order: Vec<_> = files.iter().zip(&text).filter(|(_, t)| **t > 0.0)
            .map(|(f, t)| ((-(t * 100.0).round_ties_even() as i64, words(&f.name()).len(), -f.mtime_ns), f)).collect();
        order.sort_by_key(|(place, _)| *place);
        return order.into_iter().map(|(_, f)| f.clone()).collect();
    };
    let picture = standard(&library.vectors(Kind::Picture, files), vector);
    let name = standard(&library.vectors(Kind::Name, files), vector);
    let total: Vec<_> = (0..files.len()).map(|n| picture[n] + NAME_WEIGHT * name[n] + TEXT_WEIGHT * text[n] * text[n]).collect();
    sorted(files, &total)
}

/// Files that look like this one, best first. None if nothing is known about its looks yet
pub fn similar(library: &Library, files: &[Arc<File>], file: &File) -> Option<Vec<Arc<File>>> {
    let (kind, vector) = [Kind::Picture, Kind::Shape].into_iter().find_map(|k| Some((k, library.vector(k, file.id)?)))?;
    let known = files.iter().cloned().zip(library.vectors(kind, files));
    let (files, mut scores): (Vec<_>, Vec<_>) = known.filter(|(f, _)| f.id != file.id)
        .filter_map(|(f, v)| Some((f, product(&v?, &vector)))).unzip();
    if kind == Kind::Shape {
        let name = tidy(stem(&file.name()));
        let entries: Vec<_> = files.iter().map(|file| Entry { file, notes: String::new() }).collect();
        for ((score, other), named) in scores.iter_mut().zip(&files).zip(text_scores(&name, &entries)) {
            *score += shapes::MEASURED * shapes::measured(file, other) + shapes::NAMED * named;
        }
    }
    Some(sorted(&files, &scores))
}

/// The notes that most likely belong to this file first: in the same folder, of the same type, with a similar name
pub fn by_likeness<T>(file: &File, notes: &mut [(String, T)]) {
    let letters = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase().chars().collect::<Vec<_>>();
    let name = letters(Path::new(file.shown()));
    notes.sort_by_cached_key(|(path, _)| {
        let path = Path::new(path);
        let alike = likeness(&letters(path), &name);
        (path.parent() != Some(file.folder()), crate::kinds::ending(&path.to_string_lossy()) != file.ending(), (-1e6 * alike) as i64)
    });
}
