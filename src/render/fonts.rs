//! Web fonts for Rover's painter.
//!
//! The page script reports the `@font-face` rules it can read, and the address
//! of every style sheet it cannot. Rover fetches the sheets it needs and the
//! font files for the families a page actually uses, decodes WOFF and WOFF2
//! into plain fonts, and gives the painter a font database that has them under
//! the names the page's CSS uses. Pages whose fonts are not available fall
//! back to system fonts exactly as before.

use super::scene::{Item, Scene};
use resvg::usvg::fontdb::{Database, Language, Source, Style, Weight};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Most font bytes kept in memory at once.
const BUDGET: usize = 96 * 1024 * 1024;
/// Most style sheets fetched for one page.
const MAX_SHEETS: usize = 24;

/// One `@font-face` rule.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FontRule {
    /// The family name pages use in `font-family`.
    pub family: String,
    /// Lightest weight the face covers.
    #[serde(default = "regular")]
    pub lo: u16,
    /// Heaviest weight the face covers. A variable font spans a range.
    #[serde(default = "regular")]
    pub hi: u16,
    /// Italic or oblique.
    #[serde(default)]
    pub it: bool,
    /// Sources in order: absolute address and the `format()` hint.
    #[serde(default)]
    pub src: Vec<(String, String)>,
    /// The face covers basic Latin. Subsets for other scripts are skipped.
    #[serde(default = "yes")]
    pub latin: bool,
}

fn regular() -> u16 {
    400
}

fn yes() -> bool {
    true
}

impl FontRule {
    /// The first source Rover can decode.
    fn source(&self) -> Option<&str> {
        self.src
            .iter()
            .find(|(url, format)| {
                let format = format.to_ascii_lowercase();
                let known = matches!(
                    format.as_str(),
                    "" | "woff2" | "woff" | "truetype" | "opentype" | "ttf" | "otf"
                );
                known && !url.is_empty() && !url.to_ascii_lowercase().ends_with(".eot")
            })
            .map(|(url, _)| url.as_str())
    }

    /// How far the rule is from the weight and slant a piece of text wants.
    fn distance(&self, weight: u16, italic: bool) -> u32 {
        let gap = if weight < self.lo {
            self.lo - weight
        } else {
            weight.saturating_sub(self.hi)
        };
        u32::from(gap) + if self.it == italic { 0 } else { 400 }
    }
}

/// What to fetch next.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Style sheets the page script could not read.
    pub sheets: Vec<String>,
    /// Font files for families the page uses.
    pub fonts: Vec<String>,
}

/// Fonts fetched for pages, and the database built from them.
#[derive(Default)]
pub struct FontBook {
    sheets: HashMap<String, Vec<FontRule>>,
    files: HashMap<String, Arc<Vec<u8>>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    bytes: usize,
    built: Option<(String, Arc<Database>)>,
}

/// Families a scene's text uses, with the weights and slants asked for.
fn uses(scene: &Scene) -> HashMap<String, BTreeSet<(u16, bool)>> {
    let mut out: HashMap<String, BTreeSet<(u16, bool)>> = HashMap::new();
    for item in &scene.items {
        let Item::Text { ff, fw, it, .. } = item else {
            continue;
        };
        for name in ff.split(',') {
            let name = name
                .trim()
                .trim_matches(|ch| ch == '"' || ch == '\'')
                .to_lowercase();
            if !name.is_empty() {
                out.entry(name)
                    .or_default()
                    .insert(((*fw).min(1000) as u16, *it));
            }
        }
    }
    out
}

impl FontBook {
    /// Every rule that applies to `scene`: its own and those in fetched sheets.
    fn rules<'a>(&'a self, scene: &'a Scene) -> impl Iterator<Item = &'a FontRule> {
        scene.fonts.iter().chain(
            scene
                .sheets
                .iter()
                .filter_map(|sheet| self.sheets.get(sheet))
                .flatten(),
        )
    }

    /// The best rule for each family, weight and slant the page's text asks for.
    fn chosen(&self, scene: &Scene) -> Vec<(String, u16, bool, FontRule)> {
        let used = uses(scene);
        let rules: Vec<&FontRule> = self.rules(scene).filter(|rule| rule.latin).collect();
        let mut out = Vec::new();
        for (family, wanted) in &used {
            let ours: Vec<&&FontRule> = rules
                .iter()
                .filter(|rule| rule.family.to_lowercase() == *family)
                .collect();
            if ours.is_empty() {
                continue;
            }
            for (weight, italic) in wanted {
                // Among equally good rules the page's later one wins, as in CSS.
                let Some(best) = ours
                    .iter()
                    .rev()
                    .filter(|rule| rule.source().is_some())
                    .min_by_key(|rule| rule.distance(*weight, *italic))
                else {
                    continue;
                };
                out.push((best.family.clone(), *weight, *italic, (***best).clone()));
            }
        }
        out
    }

    /// Work still to do for `scene`. Marks it pending so it is asked for once.
    pub fn plan(&mut self, scene: &Scene) -> Plan {
        let mut plan = Plan::default();
        for sheet in &scene.sheets {
            if self.sheets.contains_key(sheet)
                || self.pending.contains(sheet)
                || self.failed.contains(sheet)
                || plan.sheets.len() + self.sheets.len() >= MAX_SHEETS
            {
                continue;
            }
            plan.sheets.push(sheet.clone());
        }
        for (_, _, _, rule) in self.chosen(scene) {
            let Some(url) = rule.source() else {
                continue;
            };
            if self.files.contains_key(url)
                || self.pending.contains(url)
                || self.failed.contains(url)
                || plan.fonts.iter().any(|known| known == url)
            {
                continue;
            }
            plan.fonts.push(url.to_string());
        }
        for url in plan.sheets.iter().chain(&plan.fonts) {
            self.pending.insert(url.clone());
        }
        plan
    }

    /// Record a fetched style sheet. Returns whether it changed anything.
    pub fn insert_sheet(&mut self, url: &str, css: Option<&str>) -> bool {
        self.pending.remove(url);
        match css {
            Some(css) => {
                let rules = parse_sheet(css, url);
                let any = !rules.is_empty();
                self.sheets.insert(url.to_string(), rules);
                any
            }
            None => {
                self.failed.insert(url.to_string());
                false
            }
        }
    }

    /// Record a decoded font file. Returns whether it is usable.
    pub fn insert_font(&mut self, url: &str, data: Option<Vec<u8>>) -> bool {
        self.pending.remove(url);
        // Variable-component fonts (VARC) build glyphs from parts the painter's
        // font engine cannot assemble, so their letters would be missing.
        let Some(data) = data.filter(|data| !has_table(data, b"VARC")) else {
            self.failed.insert(url.to_string());
            return false;
        };
        if self.bytes + data.len() > BUDGET {
            self.files.clear();
            self.bytes = 0;
            self.built = None;
        }
        self.bytes += data.len();
        self.files.insert(url.to_string(), Arc::new(data));
        true
    }

    /// The font database for `scene`: system fonts plus the page's loaded web
    /// fonts. `None` when the page has none loaded yet.
    pub fn database(&mut self, scene: &Scene, base: &Arc<Database>) -> Option<Arc<Database>> {
        let chosen: Vec<_> = self
            .chosen(scene)
            .into_iter()
            .filter(|(_, _, _, rule)| {
                rule.source()
                    .is_some_and(|url| self.files.contains_key(url))
            })
            .collect();
        if chosen.is_empty() {
            return None;
        }
        let mut key = String::new();
        for (family, weight, italic, rule) in &chosen {
            key.push_str(&format!(
                "{family}|{weight}|{italic}|{}\n",
                rule.source().unwrap_or_default()
            ));
        }
        if let Some((known, db)) = &self.built {
            if *known == key {
                return Some(db.clone());
            }
        }
        let mut db = (**base).clone();
        let mut added: HashSet<(String, u16, bool)> = HashSet::new();
        for (family, weight, _, rule) in &chosen {
            let Some(data) = rule.source().and_then(|url| self.files.get(url)) else {
                continue;
            };
            // A static face keeps its own weight. A variable face is entered
            // once for each weight the page asks of it.
            let at = if rule.lo == rule.hi {
                rule.lo
            } else {
                (*weight).clamp(rule.lo, rule.hi)
            };
            if !added.insert((family.to_lowercase(), at, rule.it)) {
                continue;
            }
            let source = Source::Binary(data.clone());
            for id in db.load_font_source(source) {
                let Some(mut info) = db.face(id).cloned() else {
                    continue;
                };
                db.remove_face(id);
                info.families = vec![(family.clone(), Language::English_UnitedStates)];
                info.weight = Weight(at);
                info.style = if rule.it {
                    Style::Italic
                } else {
                    Style::Normal
                };
                db.push_face_info(info);
            }
        }
        let db = Arc::new(db);
        self.built = Some((key, db.clone()));
        Some(db)
    }
}

/// True when the font has a table with this tag.
pub fn has_table(sfnt: &[u8], tag: &[u8; 4]) -> bool {
    let Some(count) = sfnt
        .get(4..6)
        .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    else {
        return false;
    };
    (0..count).any(|n| sfnt.get(12 + n * 16..16 + n * 16) == Some(&tag[..]))
}

/// A font file as plain TrueType or OpenType bytes, whatever it was wrapped in.
pub fn to_sfnt(bytes: &[u8]) -> Option<Vec<u8>> {
    match bytes.get(..4)? {
        b"wOF2" => wuff::decompress_woff2(bytes).ok(),
        b"wOFF" => wuff::decompress_woff1(bytes).ok(),
        b"OTTO" | b"true" | b"ttcf" | [0, 1, 0, 0] => Some(bytes.to_vec()),
        _ => None,
    }
}

/// The `@font-face` rules in a style sheet, with addresses resolved against
/// the sheet's own address.
pub fn parse_sheet(css: &str, base: &str) -> Vec<FontRule> {
    let css = strip_comments(css);
    let base = url::Url::parse(base).ok();
    let mut rules = Vec::new();
    let mut rest = css.as_str();
    while let Some(at) = rest.find("@font-face") {
        rest = &rest[at + "@font-face".len()..];
        let Some(open) = rest.find('{') else {
            break;
        };
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let body = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        let mut rule = FontRule {
            family: String::new(),
            lo: 400,
            hi: 400,
            it: false,
            src: Vec::new(),
            latin: true,
        };
        for declaration in split_top(body, ';') {
            let Some((name, value)) = declaration.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "font-family" => {
                    rule.family = value
                        .trim_matches(|ch| ch == '"' || ch == '\'')
                        .trim()
                        .to_string();
                }
                "font-weight" => (rule.lo, rule.hi) = weights(value),
                "font-style" => {
                    rule.it = value.starts_with("italic") || value.starts_with("oblique")
                }
                "unicode-range" => rule.latin = covers_latin(value),
                "src" => rule.src = sources(value, base.as_ref()),
                _ => {}
            }
        }
        if !rule.family.is_empty() && !rule.src.is_empty() {
            rules.push(rule);
        }
    }
    rules
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Split on `separator` outside parentheses and quotes.
fn split_top(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    for (index, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn weights(value: &str) -> (u16, u16) {
    let one = |word: &str| match word {
        "normal" => 400,
        "bold" => 700,
        number => number
            .parse::<f32>()
            .map_or(400, |n| n.clamp(1.0, 1000.0) as u16),
    };
    let mut words = value.split_whitespace();
    let lo = words.next().map_or(400, one);
    let hi = words.next().map_or(lo, one);
    (lo.min(hi), lo.max(hi))
}

/// True when a `unicode-range` list includes basic Latin, or is absent.
fn covers_latin(value: &str) -> bool {
    value.split(',').any(|range| {
        let range = range
            .trim()
            .trim_start_matches("U+")
            .trim_start_matches("u+");
        let (lo, hi) = match range.split_once('-') {
            Some((lo, hi)) => (lo, hi),
            None => (range, range),
        };
        let (Ok(lo), Ok(hi)) = (
            u32::from_str_radix(&lo.replace('?', "0"), 16),
            u32::from_str_radix(&hi.replace('?', "F"), 16),
        ) else {
            return false;
        };
        lo <= 0x41 && hi >= 0x41
    })
}

fn sources(value: &str, base: Option<&url::Url>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in split_top(value, ',') {
        let entry = entry.trim();
        let Some(start) = entry.find("url(") else {
            continue;
        };
        let inner = &entry[start + 4..];
        let Some(end) = inner.find(')') else {
            continue;
        };
        let raw = inner[..end]
            .trim()
            .trim_matches(|ch| ch == '"' || ch == '\'');
        let after = &inner[end + 1..];
        let format = after
            .find("format(")
            .and_then(|at| {
                let tail = &after[at + 7..];
                tail.find(')').map(|close| {
                    tail[..close]
                        .trim()
                        .trim_matches(|ch| ch == '"' || ch == '\'')
                        .to_string()
                })
            })
            .unwrap_or_default();
        let address = if raw.starts_with("data:") {
            raw.to_string()
        } else {
            match base {
                Some(base) => match base.join(raw) {
                    Ok(joined) => joined.to_string(),
                    Err(_) => continue,
                },
                None => raw.to_string(),
            }
        };
        out.push((address, format));
    }
    out
}

/// The database every page starts from. Kept here so the painter and the font
/// book agree on it.
pub fn base_database(options: &resvg::usvg::Options<'_>) -> Arc<Database> {
    options.fontdb.clone()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const CSS: &str = r#"
      /* comment */
      @font-face { font-family: "Inter"; font-style: normal; font-weight: 100 900;
        src: url(/fonts/inter.woff2) format("woff2"), url(/fonts/inter.woff) format("woff"); }
      @font-face { font-family: Brand; font-weight: bold; font-style: italic;
        src: local("Brand"), url("brand-bold.ttf") format("truetype"); }
      @media (min-width: 1px) { @font-face { font-family: 'Cyr'; src: url(c.woff2);
        unicode-range: U+0400-045F, U+0490-0491; } }
      @font-face { font-family: Old; src: url(old.eot); }
    "#;

    #[test]
    fn reads_font_face_rules_with_resolved_addresses() {
        let rules = parse_sheet(CSS, "https://example.com/css/site.css");
        assert_eq!(rules.len(), 4);
        let inter = &rules[0];
        assert_eq!(
            (inter.family.as_str(), inter.lo, inter.hi),
            ("Inter", 100, 900)
        );
        assert_eq!(inter.src[0].0, "https://example.com/fonts/inter.woff2");
        assert_eq!(inter.src[0].1, "woff2");
        let brand = &rules[1];
        assert!(brand.it);
        assert_eq!((brand.lo, brand.hi), (700, 700));
        assert_eq!(brand.src[0].0, "https://example.com/css/brand-bold.ttf");
        assert!(rules[0].latin);
        assert!(!rules[2].latin, "a Cyrillic subset is not Latin");
        assert!(rules[3].source().is_none(), "legacy EOT cannot be decoded");
    }

    #[test]
    fn picks_the_closest_weight_and_slant() {
        let rule = |lo, hi, it| FontRule {
            family: "F".into(),
            lo,
            hi,
            it,
            src: vec![("a.woff2".into(), "woff2".into())],
            latin: true,
        };
        assert!(
            rule(400, 400, false).distance(400, false) < rule(700, 700, false).distance(400, false)
        );
        assert_eq!(rule(100, 900, false).distance(650, false), 0);
        assert!(rule(400, 400, true).distance(400, false) >= 400);
    }

    #[test]
    fn fonts_the_painter_cannot_draw_are_refused() {
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        font.extend_from_slice(b"VARC");
        font.extend_from_slice(&[0; 12]);
        assert!(has_table(&font, b"VARC"));
        assert!(!has_table(&font, b"glyf"));
        let mut book = FontBook::default();
        assert!(!book.insert_font("https://x/v.woff2", Some(font)));
        assert!(book.insert_font("https://x/ok.woff2", Some(vec![0, 1, 0, 0, 0, 0, 0, 0])));
    }

    #[test]
    fn a_later_rule_for_the_same_face_wins() {
        let scene = Scene::parse(
            r#"{"width":100,"height":50,"fonts":[
              {"family":"Dup","src":[["https://x/first.woff2","woff2"]]},
              {"family":"Dup","src":[["https://x/second.woff2","woff2"]]}],
              "items":[{"t":"text","x":0,"y":0,"w":50,"h":10,"s":"hi","fs":12,"fw":400,
                        "ff":"Dup, serif","c":[0,0,0,255]}]}"#,
        )
        .unwrap();
        let plan = FontBook::default().plan(&scene);
        assert_eq!(plan.fonts, vec!["https://x/second.woff2".to_string()]);
    }

    #[test]
    fn decodes_plain_fonts_and_rejects_other_data() {
        assert!(to_sfnt(&[0, 1, 0, 0, 9, 9]).is_some());
        assert!(to_sfnt(b"<html>").is_none());
        assert!(
            to_sfnt(b"wOF2junk").is_none(),
            "a damaged WOFF2 file is refused"
        );
    }

    #[test]
    fn plans_only_fonts_the_text_uses() {
        let scene = Scene::parse(
            r#"{"width":100,"height":50,"fonts":[
              {"family":"Inter","lo":100,"hi":900,"src":[["https://x/inter.woff2","woff2"]]},
              {"family":"Unused","src":[["https://x/unused.woff2","woff2"]]}],
              "sheets":["https://x/more.css"],
              "items":[{"t":"text","x":0,"y":0,"w":50,"h":10,"s":"hi","fs":12,"fw":700,
                        "ff":"\"Inter\", sans-serif","c":[0,0,0,255]}]}"#,
        )
        .unwrap();
        let mut book = FontBook::default();
        let plan = book.plan(&scene);
        assert_eq!(plan.fonts, vec!["https://x/inter.woff2".to_string()]);
        assert_eq!(plan.sheets, vec!["https://x/more.css".to_string()]);
        assert_eq!(
            book.plan(&scene),
            Plan::default(),
            "each file is asked for once"
        );
        assert!(book.insert_sheet(
            "https://x/more.css",
            Some("@font-face{font-family:Inter;src:url(i2.woff2)}")
        ));
    }

    /// Bytes of an installed TrueType or OpenType font, if this machine has one.
    fn installed_font() -> Option<Vec<u8>> {
        let db = crate::render::paint::system_fonts();
        db.faces().find_map(|face| match &face.source {
            Source::File(path)
                if face.index == 0
                    && path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")
                    }) =>
            {
                std::fs::read(path)
                    .ok()
                    .filter(|bytes| bytes.len() < 4_000_000)
            }
            _ => None,
        })
    }

    /// Wrap a font as WOFF 1 with its tables stored uncompressed.
    fn as_woff(sfnt: &[u8]) -> Vec<u8> {
        let count = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
        let mut tables = Vec::new();
        for n in 0..count {
            let at = 12 + n * 16;
            let word = |o: usize| u32::from_be_bytes(sfnt[at + o..at + o + 4].try_into().unwrap());
            let (tag, sum, offset, length) =
                (word(0), word(4), word(8) as usize, word(12) as usize);
            tables.push((tag, sum, sfnt[offset..offset + length].to_vec()));
        }
        let total = 12
            + 16 * count
            + tables
                .iter()
                .map(|t| t.2.len().div_ceil(4) * 4)
                .sum::<usize>();
        let mut out = b"wOFF".to_vec();
        out.extend_from_slice(&sfnt[..4]);
        let put32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_be_bytes());
        let length_at = out.len();
        put32(&mut out, 0);
        out.extend_from_slice(&(count as u16).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        put32(&mut out, total as u32);
        out.extend_from_slice(&[0, 1, 0, 0]);
        for _ in 0..5 {
            put32(&mut out, 0);
        }
        let mut offset = 44 + 20 * count;
        for (tag, sum, data) in &tables {
            put32(&mut out, *tag);
            put32(&mut out, offset as u32);
            put32(&mut out, data.len() as u32);
            put32(&mut out, data.len() as u32);
            put32(&mut out, *sum);
            offset += data.len().div_ceil(4) * 4;
        }
        for (_, _, data) in &tables {
            out.extend_from_slice(data);
            out.resize(out.len().div_ceil(4) * 4, 0);
        }
        let size = out.len() as u32;
        out[length_at..length_at + 4].copy_from_slice(&size.to_be_bytes());
        out
    }

    #[test]
    fn a_woff_file_decodes_to_a_font_the_database_can_use() {
        let Some(sfnt) = installed_font() else {
            eprintln!("skipping: no TrueType font file is installed");
            return;
        };
        let decoded = to_sfnt(&as_woff(&sfnt)).expect("WOFF decodes");
        let mut db = Database::new();
        db.load_font_data(decoded);
        assert_eq!(db.faces().count(), 1);
    }

    #[test]
    fn a_loaded_font_is_registered_under_the_css_name_and_weight() {
        let Some(sfnt) = installed_font() else {
            eprintln!("skipping: no TrueType font file is installed");
            return;
        };
        let scene = Scene::parse(
            r#"{"width":100,"height":50,"fonts":[
              {"family":"Rover Face","lo":300,"hi":800,"src":[["https://x/f.woff2","woff2"]]}],
              "items":[{"t":"text","x":0,"y":0,"w":50,"h":10,"s":"hi","fs":12,"fw":700,
                        "ff":"'Rover Face', serif","c":[0,0,0,255]}]}"#,
        )
        .unwrap();
        let base = Arc::new(Database::new());
        let mut book = FontBook::default();
        assert!(book.database(&scene, &base).is_none(), "nothing loaded yet");
        book.plan(&scene);
        assert!(book.insert_font("https://x/f.woff2", Some(sfnt)));
        let db = book.database(&scene, &base).expect("database");
        let face = db.faces().next().expect("face");
        assert_eq!(face.families[0].0, "Rover Face");
        assert_eq!(
            face.weight.0, 700,
            "a variable face is entered at the weight asked for"
        );
        assert!(
            Arc::ptr_eq(&db, &book.database(&scene, &base).unwrap()),
            "kept until something changes"
        );
    }
}
