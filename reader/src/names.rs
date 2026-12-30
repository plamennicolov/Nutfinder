//! Names that the author of a CAD file gave to the parts inside it, for the search. Read from the file's own text, so it
//! is quick and needs no geometry.

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};

use crate::{fusion, solidcraft};

/// Names in one file
const MOST: usize = 1000;
/// Letters in one name
pub const LONGEST: usize = 200;
/// Bytes of one model in a 3MF file
const MOST_BYTES: u64 = 64 << 20;

type Bytes = LazyLock<regex::bytes::Regex>;
type Text = LazyLock<Regex>;

fn bytes(pattern: &str) -> regex::bytes::Regex {
    regex::bytes::RegexBuilder::new(pattern).unicode(false).build().unwrap()
}

fn text(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).case_insensitive(true).build().unwrap()
}

static PRODUCT: Bytes = LazyLock::new(|| bytes(r"\bPRODUCT\s*\(\s*'((?:[^']|'')*)'\s*,\s*'((?:[^']|'')*)'"));
static SOLID: Bytes = LazyLock::new(|| {
    bytes(r"\b(?:MANIFOLD_SOLID_BREP|BREP_WITH_VOIDS|SHELL_BASED_SURFACE_MODEL)\s*\(\s*'((?:[^']|'')*)'")
});
static OBJECT: Bytes = LazyLock::new(|| bytes(r#"<object\b[^>]*?\bname="([^"]+)""#));
static META: Bytes = LazyLock::new(|| {
    bytes(r#"<metadata\b[^>]*\b(?:name="(?:Title|Description)"[^>]*>([^<]+)<|key="name" value="([^"]+)")"#)
});
static CODES: Text = LazyLock::new(|| text(r"\\X2\\((?:[0-9A-F]{4})+)\\X0\\|\\X\\([0-9A-F]{2})"));
static INTERNAL: Text = LazyLock::new(|| text(r"[0-9a-f]{8}-[0-9a-f]{4}-|prism|physmat|^\d+_\d+$"));
/// What programs write when nobody chose a name
static NOBODYS: Text = LazyLock::new(|| {
    text(concat!(
        r"^(?:(?:body|solid(?: body)?|part|component|shell|surface|mesh|object|model|product|compound|",
        r"assembly|sketch|group|unnamed|untitled|none|default|design|root|shape|open cascade.*|",
        r"тяло|деталь|тело)",
        r"[\s_.:()-]*[\d.\s]*|",
        r"(?:boss|cut|extrude|revolve|loft|sweep|fillet|chamfer|mirror|stock|quicksurface|imported|split|",
        r"combine|[lc]pattern|surface|thin|knit|move|copy|delete|shell)[\w\s-]*[\d.\s]+)$"
    ))
});
static ENDING: Text =
    LazyLock::new(|| text(r"(?::\d+|\.(?:step|stp|stl|3mf|obj|f3d|sldprt|sldasm|ipt|iam|sc|scprt|scasm)|\s+v\d+)+$"));

static ENTITY: Text = LazyLock::new(|| text(r"&(?:(amp|lt|gt|quot|apos)|#x([0-9a-f]{1,6})|#(\d{1,7}));"));

/// STEP writes letters outside of English as codes: \X2\041A\X0\ is К. Some programs write them as they are.
fn step_text(raw: &[u8]) -> String {
    let text = match std::str::from_utf8(raw) {
        Ok(text) => text.to_string(),
        Err(_) => raw.iter().map(|&b| cyrillic(b)).collect(),
    };
    let text = text.replace(['\r', '\n'], "").replace("''", "'");
    CODES.replace_all(&text, |found: &regex::Captures| match (found.get(1), found.get(2)) {
        (Some(codes), _) => {
            let units = codes.as_str().as_bytes().chunks(4);
            let units: Vec<u16> =
                units.filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
            String::from_utf16_lossy(&units)
        }
        (_, Some(code)) => u8::from_str_radix(code.as_str(), 16).map(|b| char::from(b).to_string()).unwrap_or_default(),
        _ => String::new(),
    }).into_owned()
}

/// A letter in the code page of Windows for Cyrillic (1251)
fn cyrillic(byte: u8) -> char {
    const FIRST: [char; 64] = [
        'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', 'ђ', '‘', '’', '“', '”', '•', '–',
        '—', '\u{fffd}', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', '\u{a0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«',
        '¬', '\u{ad}', '®', 'Ї', '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї',
    ];
    match byte {
        0..=0x7F => char::from(byte),
        0x80..=0xBF => FIRST[usize::from(byte - 0x80)],
        _ => char::from_u32(0x410 + u32::from(byte - 0xC0)).unwrap(),
    }
}

fn in_step(data: &[u8]) -> Vec<String> {
    let products = PRODUCT.captures_iter(data).flat_map(|c| [step_text(&c[1]), step_text(&c[2])]);
    products.chain(SOLID.captures_iter(data).map(|c| step_text(&c[1]))).collect()
}

fn in_3mf(data: &[u8]) -> Result<Vec<String>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let Ok(name) = entry.name().map(|n| n.to_lowercase()) else { continue };
        if !name.ends_with(".model") && !name.ends_with("model_settings.config") {
            continue;
        }
        let mut text = Vec::new();
        if entry.take(MOST_BYTES).read_to_end(&mut text).is_err() {
            continue;
        }
        for pattern in [&OBJECT, &META] {
            for found in pattern.captures_iter(&text) {
                let found = found.iter().skip(1).flatten().next().map(|m| String::from_utf8_lossy(m.as_bytes()));
                out.extend(found.map(|t| unescaped(&t)));
            }
        }
    }
    Ok(out)
}

/// XML writes some letters as codes: &amp; or &#1082;
fn unescaped(text: &str) -> String {
    ENTITY.replace_all(text, |c: &regex::Captures| {
        let number = c.get(2).map(|m| (m, 16)).or(c.get(3).map(|m| (m, 10)));
        match number {
            Some((digits, base)) => u32::from_str_radix(digits.as_str(), base).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'),
            None => match c[1].to_lowercase().as_str() {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                _ => '\'',
            },
        }.to_string()
    }).into_owned()
}

/// The names in a file, each one once. A file that cannot be read has none: whoever shows it reports that
pub fn inside(data: &[u8], ext: &str) -> Vec<String> {
    let found = match ext {
        "step" | "stp" => Ok(in_step(data)),
        "3mf" => in_3mf(data),
        "f3d" | "f3z" => fusion::texts(data),
        "sc" | "scprt" | "scasm" | "solidcraft" => solidcraft::texts(data),
        _ => Ok(Vec::new()),
    };
    let mut seen = HashSet::new();
    let names = found.unwrap_or_default().into_iter().filter_map(|name| {
        let name: String = ENDING.replace(name.trim(), "").chars().take(LONGEST).collect();
        (name.chars().count() > 1 && !INTERNAL.is_match(&name) && !NOBODYS.is_match(&name)).then_some(name)
    });
    names.filter(|n| seen.insert(n.clone())).take(MOST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_a_step_file() {
        let data = r"#1=PRODUCT('Front lid v3','Front lid',$,(#2));
#2 = PRODUCT ( 'Hub:1',
 'It''s round', '', (#3));
#3=MANIFOLD_SOLID_BREP('\X2\041A0430043F0430043A\X0\',#4);#5=MANIFOLD_SOLID_BREP('Body12',#4);
#6=MANIFOLD_SOLID_BREP('Boss-Extrude2',#4);#7=PRODUCT_DEFINITION('design','x',#1,#2);";
        assert_eq!(inside(data.as_bytes(), "step"), ["Front lid", "Hub", "It's round", "Капак"]);
        assert_eq!(inside(b"PRODUCT('\xc3\xe0\xe9\xea\xe0','',$)", "stp"), ["Гайка"]);
        assert!(inside(b"nothing", "stp").is_empty() && inside(b"broken", "3mf").is_empty());
    }

    #[test]
    fn letters_written_as_codes() {
        assert_eq!(unescaped("Gear &amp; rack &#1082;&#x43A;"), "Gear & rack кк");
    }
}
