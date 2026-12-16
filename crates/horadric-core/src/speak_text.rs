//! A sentence written out the way it is said, for the neural voice
//! (docs/plan/skydive.md step 9). Phonon reads what it is given: "$5" it
//! may read in the wrong currency, "voice.rs" as a word, "API" as one
//! syllable, a commit hash as a number in the billions. So numbers,
//! times, dates, amounts, units, domains, file names, code names,
//! acronyms and symbols are spelled out here first, and what is left of
//! markdown and emoji is dropped.
//!
//! It takes a sentence [`crate::speak_split`] has already cut and cleaned
//! (links read as their text, URLs as their host, paths as their file).
//! English only: a Danish sentence goes to Windows' voice, which has its
//! own rules.

/// The sentence as it should be said.
pub fn english(sentence: &str) -> String {
    let words: Vec<&str> = sentence.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let used = say(&words, i, &mut out);
        i += used.max(1);
    }
    let text = out
        .iter()
        .filter(|w| !w.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    tidy(&text)
}

/// Spaces before punctuation and runs of it, which the spelling out above
/// can leave, gone.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, ',' | '.' | '!' | '?' | ';' | ':') && out.ends_with(' ') {
            out.pop();
        }
        if c == ',' && out.ends_with([',', '.', '!', '?', ';', ':']) {
            continue;
        }
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    let out = out.trim().trim_start_matches([',', '.', ';', ':']).trim();
    out.to_string()
}

/// A word split into what opens it, its core and what closes it.
struct Word<'a> {
    lead: &'a str,
    core: &'a str,
    tail: &'a str,
}

fn peel(raw: &str) -> Word<'_> {
    let lead_len = raw.len()
        - raw
            .trim_start_matches(['(', '[', '"', '\'', '“', '‘', '¿', '¡'])
            .len();
    let rest = &raw[lead_len..];
    let core = rest.trim_end_matches([
        ')', ']', '"', '\'', '”', '’', ',', ';', ':', '!', '?', '.', '…',
    ]);
    Word {
        lead: &raw[..lead_len],
        core,
        tail: &rest[core.len()..],
    }
}

/// Speaks `words[i]`, perhaps with the words after it, into `out`: how
/// many words it used.
fn say(words: &[&str], i: usize, out: &mut Vec<String>) -> usize {
    let raw = words[i];
    let last = i + 1 == words.len();
    if let Some(n) = abbreviation(raw, last) {
        out.push(n);
        return 1;
    }
    let w = peel(raw);
    let next = words.get(i + 1).map(|n| peel(n));
    let tail = spoken_tail(w.tail);
    let lead = if w.lead.contains(['"', '“']) {
        "\""
    } else {
        ""
    };
    if let Some(s) = symbol(w.core) {
        out.push(format!("{s}{tail}"));
        return 1;
    }
    if w.core.is_empty() || matches!(w.core, "-" | "–" | "—" | "--") {
        // A dash between words is a pause; other punctuation alone is not
        // said.
        if let Some(prev) = out.last_mut() {
            if !w.core.is_empty() && !prev.ends_with([',', '.', '!', '?', ';', ':']) {
                prev.push(',');
            }
        }
        return 1;
    }
    let prev = out
        .last()
        .map(|p| p.trim_end_matches([',', '.']).to_lowercase());
    let after = words.get(i + 2).map(|n| peel(n));
    let (said, used) = core(w.core, next.as_ref(), after.as_ref(), prev.as_deref());
    // A word taken with the next one closes with that one's punctuation,
    // less the dot of "a.m." when the sentence goes on.
    let tail = if used > 1 {
        let t = spoken_tail(peel(words[i + used - 1]).tail);
        if i + used < words.len() {
            t.replace('.', "")
        } else {
            t
        }
    } else {
        tail
    };
    if said.is_empty() {
        if !tail.is_empty() {
            if let Some(prev) = out.last_mut() {
                prev.push_str(&tail);
            }
        }
        return used;
    }
    out.push(format!("{lead}{said}{tail}"));
    used
}

/// The punctuation after a word that is heard: pauses and the end.
fn spoken_tail(tail: &str) -> String {
    tail.chars()
        .filter(|c| matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | '"' | '”' | '…'))
        .map(|c| match c {
            '”' => '"',
            '…' => '.',
            c => c,
        })
        .collect()
}

/// Abbreviations read as their words, matched with their own dots.
fn abbreviation(raw: &str, last: bool) -> Option<String> {
    let t = raw.trim_start_matches(['(', '"', '“']);
    let body = t.trim_end_matches([',', ';', ':', '!', '?', ')', '"', '”']);
    let after = &t[body.len()..];
    let lower = body.to_lowercase();
    let said = match lower.as_str() {
        "e.g." | "e.g" | "eg." => "for example",
        "i.e." | "i.e" | "ie." => "that is",
        "etc." | "etc" => "et cetera",
        "vs." | "vs" => "versus",
        "approx." => "approximately",
        "dr." => "Doctor",
        "mr." => "Mister",
        "mrs." => "Missus",
        "ms." => "Miz",
        "w/" => "with",
        "w/o" => "without",
        "aka" | "a.k.a." => "also known as",
        "incl." => "including",
        "min." if !last => "minimum",
        "max." if !last => "maximum",
        _ => return None,
    };
    let end = if last && body.ends_with('.') && after.is_empty() {
        "."
    } else {
        ""
    };
    Some(format!("{said}{}{end}", spoken_tail(after)))
}

/// A symbol standing alone as a word.
fn symbol(raw: &str) -> Option<&'static str> {
    Some(match raw {
        "&" | "&&" => "and",
        "+" => "plus",
        "=" | "==" => "equals",
        "->" | "→" | "=>" | "⇒" => "to",
        "<-" | "←" => "from",
        "@" => "at",
        "%" => "percent",
        "±" => "plus or minus",
        "≈" | "~" => "about",
        "×" => "times",
        "/" | "|" | "||" => "or",
        _ => return None,
    })
}

/// A word's core as said, and how many words it took.
fn core(
    core: &str,
    next: Option<&Word>,
    after: Option<&Word>,
    prev: Option<&str>,
) -> (String, usize) {
    let one = |s: String| (s, 1);
    if let Some(s) = money(core) {
        return one(s);
    }
    if let Some(p) = core.strip_suffix('%') {
        if let Some(n) = number(p) {
            return one(format!("{n} percent"));
        }
    }
    if let Some(n) = core.strip_prefix('#').filter(|n| is_digits(n)) {
        return one(format!("number {}", cardinal_str(n)));
    }
    if let Some(s) = ordinal_word(core) {
        return one(s);
    }
    if let Some(s) = iso_date(core) {
        return one(s);
    }
    if let Some(s) = clock(core) {
        return with_meridiem(s, next);
    }
    if let Some(s) = glued_meridiem(core) {
        return one(s);
    }
    if let Some(month) = month(core) {
        if let Some(day) = next.and_then(|n| day_of(n.core)) {
            let year = after.and_then(|a| year_of(a.core));
            return match year {
                Some(y) => (format!("{month} {}, {y}", ordinal(day)), 3),
                None => (format!("{month} {}", ordinal(day)), 2),
            };
        }
    }
    if let Some(day) = day_of(core) {
        if let Some(month) = next.and_then(|n| month(n.core)) {
            let year = after.and_then(|a| year_of(a.core));
            return match year {
                Some(y) => (format!("the {} of {month}, {y}", ordinal(day)), 3),
                None => (format!("the {} of {month}", ordinal(day)), 2),
            };
        }
    }
    if let Some(s) = version(core) {
        return one(s);
    }
    if let Some(s) = range(core) {
        return one(s);
    }
    if let Some(s) = fraction(core) {
        return one(s);
    }
    if let Some(s) = by(core) {
        return one(s);
    }
    if let Some(s) = glued_unit(core) {
        return one(s);
    }
    if let Some(n) = number(core) {
        if let Some(next) = next {
            let plural = !is_one(core);
            if let Some(u) = unit(next.core, plural) {
                return (format!("{n} {u}"), 2);
            }
            if let Some(c) = currency_code(next.core, plural) {
                return (format!("{} {c}", amount(core).unwrap_or(n)), 2);
            }
        }
        if let Some(y) = year_of(core)
            .filter(|_| prev.is_some_and(|p| YEAR_CUES.contains(&p) || month(p).is_some()))
        {
            return one(y);
        }
        return one(n);
    }
    if hash_like(core) {
        return one(String::new());
    }
    if core.contains('@') {
        if let Some(s) = email(core) {
            return one(s);
        }
    }
    if let Some(rest) = core
        .strip_prefix("https://")
        .or_else(|| core.strip_prefix("http://"))
    {
        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        return one(dotted(host.strip_prefix("www.").unwrap_or(host)));
    }
    if core.contains(['/', '\\']) {
        return one(slashed(core));
    }
    if core.contains('.') && core.chars().any(char::is_alphabetic) {
        return one(dotted(core.strip_prefix("www.").unwrap_or(core)));
    }
    one(name(core))
}

/// Words that put a year after them: "in 2026", "since 1999".
const YEAR_CUES: &[&str] = &[
    "in", "since", "by", "from", "until", "till", "before", "after", "of", "year", "during",
    "around", "circa",
];

/// "PM" or "a.m." after a time, said as letters.
fn with_meridiem(time: String, next: Option<&Word>) -> (String, usize) {
    match next.and_then(|n| meridiem(n.core)) {
        Some(m) => (format!("{} {m}", time.trim_end_matches(" o'clock")), 2),
        None => (time, 1),
    }
}

fn meridiem(word: &str) -> Option<&'static str> {
    match word.to_lowercase().trim_end_matches('.') {
        "am" | "a.m" => Some("A M"),
        "pm" | "p.m" => Some("P M"),
        _ => None,
    }
}

/// "3pm", "11am".
fn glued_meridiem(core: &str) -> Option<String> {
    let digits = core.len() - core.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 || digits > 2 {
        return None;
    }
    let (n, rest) = core.split_at(digits);
    let m = meridiem(rest)?;
    let h: u64 = n.parse().ok()?;
    (1..=12)
        .contains(&h)
        .then(|| format!("{} {m}", cardinal(h)))
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_one(core: &str) -> bool {
    matches!(core.trim_start_matches(['+', '-']), "1" | "1.0")
}

/// "10:30", "9:05", "14:00", "10:30:15", with "am" or "pm" glued on.
fn clock(core: &str) -> Option<String> {
    let lower = core.to_lowercase();
    let (body, m) = match lower
        .strip_suffix("am")
        .or_else(|| lower.strip_suffix("a.m"))
    {
        Some(b) => (b.to_string(), Some("A M")),
        None => match lower
            .strip_suffix("pm")
            .or_else(|| lower.strip_suffix("p.m"))
        {
            Some(b) => (b.to_string(), Some("P M")),
            None => (lower.clone(), None),
        },
    };
    let parts: Vec<&str> = body.split(':').collect();
    if !(2..=3).contains(&parts.len()) || !parts.iter().all(|p| is_digits(p)) {
        return None;
    }
    if parts[0].len() > 2 || parts[1..].iter().any(|p| p.len() != 2) {
        return None;
    }
    let h: u64 = parts[0].parse().ok()?;
    let min: u64 = parts[1].parse().ok()?;
    if h > 24 || min > 59 {
        return None;
    }
    let mut s = cardinal(h);
    if min == 0 && parts.len() == 2 {
        if m.is_none() {
            // The 24 hour clock says "fourteen hundred", the 12 hour one
            // "two o'clock".
            s.push_str(if h > 12 || h == 0 {
                " hundred"
            } else {
                " o'clock"
            });
        }
    } else if min < 10 {
        s.push_str(&format!(" oh {}", cardinal(min)));
    } else {
        s.push_str(&format!(" {}", cardinal(min)));
    }
    if let Some(sec) = parts.get(2) {
        s.push_str(&format!(" and {} seconds", cardinal(sec.parse().ok()?)));
    }
    if let Some(m) = m {
        s.push_str(&format!(" {m}"));
    }
    Some(s)
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A month's name from its name or its short form.
fn month(word: &str) -> Option<&'static str> {
    let w = word.trim_end_matches('.').to_lowercase();
    if w.len() < 3 {
        return None;
    }
    MONTHS
        .iter()
        .find(|m| {
            let m = m.to_lowercase();
            m == w || (w.len() <= 4 && m.starts_with(&w) && w != "marc" && w != "ma")
        })
        .copied()
}

/// A day of the month, "15" or "15th".
fn day_of(word: &str) -> Option<u64> {
    let digits = word.trim_end_matches(|c: char| c.is_alphabetic());
    let suffix = &word[digits.len()..];
    if !is_digits(digits) || digits.len() > 2 || !matches!(suffix, "" | "st" | "nd" | "rd" | "th") {
        return None;
    }
    let d: u64 = digits.parse().ok()?;
    (1..=31).contains(&d).then_some(d)
}

/// A four digit year said as one: "twenty twenty six".
fn year_of(word: &str) -> Option<String> {
    if word.len() != 4 || !is_digits(word) {
        return None;
    }
    let y: u64 = word.parse().ok()?;
    (1100..=2099).contains(&y).then(|| year(y))
}

fn year(y: u64) -> String {
    let (hi, lo) = (y / 100, y % 100);
    if y % 1000 < 10 && y >= 2000 {
        // 2000 to 2009: "two thousand five".
        return cardinal(y);
    }
    if lo == 0 {
        return format!("{} hundred", cardinal(hi));
    }
    if lo < 10 {
        return format!("{} oh {}", cardinal(hi), cardinal(lo));
    }
    format!("{} {}", cardinal(hi), cardinal(lo))
}

/// "2026-12-15", as "December fifteenth, twenty twenty six".
fn iso_date(core: &str) -> Option<String> {
    let parts: Vec<&str> = core.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return None;
    }
    if !parts.iter().all(|p| is_digits(p)) {
        return None;
    }
    let m: usize = parts[1].parse().ok()?;
    let d: u64 = parts[2].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!(
        "{} {}, {}",
        MONTHS[m - 1],
        ordinal(d),
        year_of(parts[0])?
    ))
}

/// "1st", "22nd", "3rd", "11th".
fn ordinal_word(core: &str) -> Option<String> {
    let digits = core.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = core[digits.len()..].to_lowercase();
    if !is_digits(digits) || !matches!(suffix.as_str(), "st" | "nd" | "rd" | "th") {
        return None;
    }
    Some(ordinal(digits.parse().ok()?))
}

/// "v2", "v1.2.3", "1.2.3".
fn version(core: &str) -> Option<String> {
    let (said, body) = match core.strip_prefix(['v', 'V']) {
        Some(b) => ("version ", b),
        None => ("", core),
    };
    let parts: Vec<&str> = body.split('.').collect();
    let dotted = parts.len() >= 3 || (!said.is_empty() && !parts.is_empty());
    if !dotted || !parts.iter().all(|p| is_digits(p) && p.len() <= 4) {
        return None;
    }
    let spoken: Vec<String> = parts.iter().map(|p| cardinal_str(p)).collect();
    Some(format!("{said}{}", spoken.join(" point ")))
}

/// "10-20", "2020–2024": a span, "ten to twenty".
fn range(core: &str) -> Option<String> {
    let (a, b) = core.split_once(['-', '–'])?;
    if !is_digits(a) || !is_digits(b) {
        return None;
    }
    let say = |s: &str| {
        year_of(s)
            .filter(|_| a.len() == 4 && b.len() == 4)
            .unwrap_or_else(|| cardinal_str(s))
    };
    Some(format!("{} to {}", say(a), say(b)))
}

/// "3/4", "1/2", "3/5": quarters and halves by name, the rest "out of".
fn fraction(core: &str) -> Option<String> {
    let (a, b) = core.split_once('/')?;
    if !is_digits(a) || !is_digits(b) || a.len() > 6 || b.len() > 6 {
        return None;
    }
    let n: u64 = a.parse().ok()?;
    Some(match b {
        "2" if n == 1 => "one half".to_string(),
        "4" if n == 1 => "one quarter".to_string(),
        "4" if n == 3 => "three quarters".to_string(),
        "7" if n == 24 => "twenty four seven".to_string(),
        _ => format!("{} out of {}", cardinal(n), cardinal_str(b)),
    })
}

/// "1920x1080": a size, "by".
fn by(core: &str) -> Option<String> {
    let (a, b) = core.split_once(['x', '×'])?;
    (is_digits(a) && is_digits(b)).then(|| format!("{} by {}", cardinal_str(a), cardinal_str(b)))
}

/// A number with its unit or a multiplier on it: "5MB", "200ms", "3x",
/// "10k", "2.5M".
fn glued_unit(core: &str) -> Option<String> {
    let split = core.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))?;
    let (n, u) = core.split_at(split);
    if n.is_empty() || u.is_empty() {
        return None;
    }
    let spoken = number(n)?;
    let big = match u {
        "k" | "K" => Some("thousand"),
        "M" | "m" if !n.is_empty() && u == "M" => Some("million"),
        "B" | "bn" => Some("billion"),
        _ => None,
    };
    if let Some(big) = big {
        return Some(format!("{spoken} {big}"));
    }
    unit(u, !is_one(n)).map(|u| format!("{spoken} {u}"))
}

/// A unit after a number, singular or plural.
fn unit(word: &str, plural: bool) -> Option<String> {
    let (one, many): (&str, &str) = match word {
        "ms" => ("millisecond", "milliseconds"),
        "s" | "sec" | "secs" => ("second", "seconds"),
        "min" | "mins" => ("minute", "minutes"),
        "h" | "hr" | "hrs" => ("hour", "hours"),
        "B" => ("byte", "bytes"),
        "KB" | "kB" | "KiB" => ("kilobyte", "kilobytes"),
        "MB" | "MiB" => ("megabyte", "megabytes"),
        "GB" | "GiB" => ("gigabyte", "gigabytes"),
        "TB" | "TiB" => ("terabyte", "terabytes"),
        "Mbps" | "Mbit/s" => ("megabit per second", "megabits per second"),
        "Gbps" => ("gigabit per second", "gigabits per second"),
        "Hz" => ("hertz", "hertz"),
        "kHz" => ("kilohertz", "kilohertz"),
        "MHz" => ("megahertz", "megahertz"),
        "GHz" => ("gigahertz", "gigahertz"),
        "km" => ("kilometer", "kilometers"),
        "m" => ("meter", "meters"),
        "cm" => ("centimeter", "centimeters"),
        "mm" => ("millimeter", "millimeters"),
        "kg" => ("kilogram", "kilograms"),
        "g" => ("gram", "grams"),
        "lb" | "lbs" => ("pound", "pounds"),
        "px" => ("pixel", "pixels"),
        "pt" => ("point", "points"),
        "fps" => ("frame per second", "frames per second"),
        "W" => ("watt", "watts"),
        "kW" => ("kilowatt", "kilowatts"),
        "kWh" => ("kilowatt hour", "kilowatt hours"),
        "°C" => ("degree Celsius", "degrees Celsius"),
        "°F" => ("degree Fahrenheit", "degrees Fahrenheit"),
        "°" => ("degree", "degrees"),
        "x" | "×" => ("time", "times"),
        _ => return None,
    };
    Some(if plural { many } else { one }.to_string())
}

fn currency_code(word: &str, plural: bool) -> Option<&'static str> {
    Some(match (word.trim_end_matches('.'), plural) {
        ("USD", true) => "dollars",
        ("USD", false) => "dollar",
        ("EUR", true) => "euros",
        ("EUR", false) => "euro",
        ("GBP", true) => "pounds",
        ("GBP", false) => "pound",
        ("DKK" | "kr" | "NOK" | "SEK", true) => "kroner",
        ("DKK" | "kr" | "NOK" | "SEK", false) => "krone",
        _ => return None,
    })
}

/// "$5", "$1,234.56", "€5.50", "£3", "$5k", "$2.5M", "-$40".
fn money(core: &str) -> Option<String> {
    let (minus, body) = match core.strip_prefix('-') {
        Some(b) => ("minus ", b),
        None => ("", core),
    };
    let symbol = body.chars().next()?;
    let (one, many, cent, cents) = match symbol {
        '$' => ("dollar", "dollars", "cent", "cents"),
        '€' => ("euro", "euros", "cent", "cents"),
        '£' => ("pound", "pounds", "penny", "pence"),
        '¥' => ("yen", "yen", "", ""),
        _ => return None,
    };
    let rest = &body[symbol.len_utf8()..];
    let digits_end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(rest.len());
    let (n, scale) = rest.split_at(digits_end);
    let big = match scale {
        "" => None,
        "k" | "K" => Some("thousand"),
        "M" | "m" | "mn" => Some("million"),
        "B" | "bn" => Some("billion"),
        _ => return None,
    };
    if let Some(big) = big {
        return Some(format!("{minus}{} {big} {many}", number(n)?));
    }
    let (whole, frac) = split_amount(n)?;
    let mut s = format!(
        "{minus}{} {}",
        cardinal(whole),
        if whole == 1 { one } else { many }
    );
    if let Some(f) = frac.filter(|f| *f > 0 && !cent.is_empty()) {
        s.push_str(&format!(
            " and {} {}",
            cardinal(f),
            if f == 1 { cent } else { cents }
        ));
    }
    Some(s)
}

/// "1,234.56" as 1234 and 56; cents only when there are two digits.
fn split_amount(s: &str) -> Option<(u64, Option<u64>)> {
    let (w, f) = match s.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (s, None),
    };
    let whole = grouped(w)?;
    let frac = match f {
        Some(f) if f.len() == 2 && is_digits(f) => Some(f.parse().ok()?),
        Some(_) => return None,
        None => None,
    };
    Some((whole, frac))
}

/// An amount before its currency code: "5.50 EUR" as "five fifty".
fn amount(core: &str) -> Option<String> {
    let (whole, frac) = split_amount(core)?;
    Some(match frac {
        Some(f) if f > 0 => format!("{} {}", cardinal(whole), cardinal(f)),
        _ => cardinal(whole),
    })
}

/// "1,234" as 1234, or a plain run of digits; None for misplaced commas.
fn grouped(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let groups: Vec<&str> = s.split(',').collect();
    if groups.len() > 1
        && (groups[0].is_empty() || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3))
    {
        return None;
    }
    let digits: String = groups.concat();
    if !is_digits(&digits) || digits.len() > 15 {
        return None;
    }
    digits.parse().ok()
}

/// A number as words: "1,234", "-3.5", "+12", "007", ".5". None for what
/// is not one.
pub fn number(s: &str) -> Option<String> {
    let (sign, body) = match s.as_bytes().first()? {
        b'-' => ("minus ", &s[1..]),
        b'+' => ("plus ", &s[1..]),
        _ => ("", s),
    };
    let (w, f) = match body.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (body, None),
    };
    if let Some(f) = f {
        if !is_digits(f) {
            return None;
        }
    }
    let whole = if w.is_empty() && f.is_some() {
        "zero".to_string()
    } else if w.len() > 1 && w.starts_with('0') && !w.contains(',') {
        // "007", a code more than a count.
        if !is_digits(w) {
            return None;
        }
        digits(w)
    } else if is_digits(w) && w.len() > 15 {
        digits(w)
    } else {
        cardinal(grouped(w)?)
    };
    let mut out = format!("{sign}{whole}");
    if let Some(f) = f {
        out.push_str(" point ");
        out.push_str(&digits(f));
    }
    Some(out)
}

/// Digits one by one: "zero zero seven".
fn digits(s: &str) -> String {
    s.chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| ONES[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

fn cardinal_str(s: &str) -> String {
    number(s).unwrap_or_else(|| digits(s))
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const SCALES: [(u64, &str); 5] = [
    (1_000_000_000_000_000, "quadrillion"),
    (1_000_000_000_000, "trillion"),
    (1_000_000_000, "billion"),
    (1_000_000, "million"),
    (1_000, "thousand"),
];

/// A whole number as words, the American way without "and":
/// "one thousand two hundred thirty four".
pub fn cardinal(n: u64) -> String {
    if n < 20 {
        return ONES[n as usize].to_string();
    }
    if n < 100 {
        let t = TENS[(n / 10) as usize];
        return match n % 10 {
            0 => t.to_string(),
            o => format!("{t} {}", ONES[o as usize]),
        };
    }
    if n < 1000 {
        let h = format!("{} hundred", ONES[(n / 100) as usize]);
        return match n % 100 {
            0 => h,
            r => format!("{h} {}", cardinal(r)),
        };
    }
    for (scale, name) in SCALES {
        if n >= scale {
            let head = format!("{} {name}", cardinal(n / scale));
            return match n % scale {
                0 => head,
                r => format!("{head} {}", cardinal(r)),
            };
        }
    }
    unreachable!("every number of a thousand or more has a scale")
}

/// "first", "twenty second", "one hundredth".
pub fn ordinal(n: u64) -> String {
    let c = cardinal(n);
    let (head, last) = match c.rsplit_once(' ') {
        Some((h, l)) => (format!("{h} "), l.to_string()),
        None => (String::new(), c.clone()),
    };
    let last = match last.as_str() {
        "one" => "first".to_string(),
        "two" => "second".to_string(),
        "three" => "third".to_string(),
        "five" => "fifth".to_string(),
        "eight" => "eighth".to_string(),
        "nine" => "ninth".to_string(),
        "twelve" => "twelfth".to_string(),
        l if l.ends_with('y') => format!("{}ieth", &l[..l.len() - 1]),
        l => format!("{l}th"),
    };
    format!("{head}{last}")
}

/// A commit hash or an id: hex with digits and letters both, or a long
/// run of mixed letters and digits. Nothing a listener needs to hear.
fn hash_like(core: &str) -> bool {
    let alnum = core.chars().all(|c| c.is_ascii_alphanumeric());
    let has_digit = core.chars().any(|c| c.is_ascii_digit());
    let has_letter = core.chars().any(|c| c.is_ascii_alphabetic());
    if !alnum || !has_digit || !has_letter {
        return false;
    }
    let hex = core.chars().all(|c| c.is_ascii_hexdigit());
    (hex && core.len() >= 7) || core.len() >= 12
}

fn email(core: &str) -> Option<String> {
    let (user, host) = core.split_once('@')?;
    if user.is_empty() || !host.contains('.') {
        return None;
    }
    Some(format!(
        "{} at {}",
        name(&user.replace(['.', '_'], " ")),
        dotted(host)
    ))
}

/// A path's last part, or words on either side of a slash: "and/or".
fn slashed(core: &str) -> String {
    let parts: Vec<&str> = core.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let is_path = parts.len() >= 3
        || core.starts_with(['/', '\\', '.', '~'])
        || parts.last().is_some_and(|p| p.contains('.'));
    if is_path {
        return parts.last().map(|p| dotted(p)).unwrap_or_default();
    }
    if core.eq_ignore_ascii_case("and/or") {
        return "and or".to_string();
    }
    parts
        .iter()
        .map(|p| name(p))
        .collect::<Vec<_>>()
        .join(" or ")
}

/// Endings of names read as letters, or as people say them.
const DOMAINS: &[(&str, &str)] = &[
    ("com", "com"),
    ("org", "org"),
    ("net", "net"),
    ("dev", "dev"),
    ("app", "app"),
    ("info", "info"),
    ("gov", "gov"),
    ("edu", "edu"),
    ("io", "I O"),
    ("ai", "A I"),
    ("co", "co"),
    ("dk", "D K"),
    ("uk", "U K"),
    ("de", "D E"),
    ("se", "S E"),
    ("no", "N O"),
    ("eu", "E U"),
    ("us", "U S"),
    ("me", "me"),
    ("tv", "T V"),
    ("xyz", "X Y Z"),
    ("sh", "S H"),
];

const FILES: &[(&str, &str)] = &[
    ("rs", "R S"),
    ("py", "pie"),
    ("js", "J S"),
    ("mjs", "M J S"),
    ("ts", "T S"),
    ("tsx", "T S X"),
    ("jsx", "J S X"),
    ("json", "Jason"),
    ("jsonl", "Jason L"),
    ("toml", "toml"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("md", "markdown"),
    ("txt", "text"),
    ("html", "H T M L"),
    ("css", "C S S"),
    ("exe", "exe"),
    ("dll", "D L L"),
    ("ps1", "P S one"),
    ("bat", "bat"),
    ("lock", "lock"),
    ("log", "log"),
    ("csv", "C S V"),
    ("png", "P N G"),
    ("jpg", "J peg"),
    ("jpeg", "J peg"),
    ("svg", "S V G"),
    ("gif", "gif"),
    ("pdf", "P D F"),
    ("docx", "doc X"),
    ("xlsx", "X L S X"),
    ("pptx", "P P T X"),
    ("wav", "wave"),
    ("mp3", "M P three"),
    ("mp4", "M P four"),
    ("onnx", "O N N X"),
    ("zip", "zip"),
    ("c", "C"),
    ("h", "H"),
    ("cpp", "C P P"),
    ("cs", "C S"),
    ("go", "go"),
    ("java", "java"),
    ("kt", "K T"),
    ("swift", "swift"),
    ("rb", "R B"),
    ("php", "P H P"),
    ("sql", "S Q L"),
    ("xml", "X M L"),
    ("hlsl", "H L S L"),
    ("wasm", "wasm"),
    ("sln", "S L N"),
    ("csproj", "C S proj"),
    ("env", "env"),
];

/// "linkedin.com" as "linkedin dot com", "voice.rs" as "voice dot R S",
/// "api.github.com" as "api dot github dot com".
fn dotted(core: &str) -> String {
    let parts: Vec<&str> = core.split('.').filter(|p| !p.is_empty()).collect();
    let Some((last, head)) = parts.split_last() else {
        return String::new();
    };
    let lower = last.to_lowercase();
    let end = FILES
        .iter()
        .chain(DOMAINS)
        .find(|(e, _)| *e == lower)
        .map(|(_, s)| s.to_string())
        .unwrap_or_else(|| name(last));
    let mut said: Vec<String> = head.iter().map(|p| name(p)).collect();
    said.push(end);
    said.join(" dot ")
}

/// Acronyms read as their letters.
const SPELLED: &[&str] = &[
    "API", "APIs", "CLI", "URL", "URLs", "UI", "UX", "PR", "PRs", "CI", "CD", "CPU", "GPU", "PC",
    "OS", "DLL", "EXE", "PDF", "HTML", "CSS", "JS", "TS", "SDK", "IDE", "VM", "VPS", "SSH", "SSL",
    "TLS", "HTTP", "HTTPS", "DNS", "IP", "TCP", "UDP", "USB", "SSD", "HDD", "AI", "ML", "LLM",
    "LLMs", "TTS", "STT", "WER", "RTF", "ID", "IDs", "OCR", "MCP", "SQL", "CSV", "XML", "AWS",
    "GCP", "VS", "PWA", "FAQ", "ETA", "FYI", "CEO", "CTO", "HR", "QA", "UTC", "GMT", "EU", "US",
    "USA", "UK", "DK", "NPU", "WSL", "ONNX", "MB", "GB", "KB", "TB", "PM", "AM", "PS", "CV", "DM",
    "DMs", "TV", "VR", "AR", "IT", "BBC", "CNN", "NHS", "PIN", "RGB", "HDR", "DPI", "SMS", "MFA",
    "OTP", "JWT", "CRM", "ERP", "B2B", "MVP", "KPI", "ROI", "WWW", "RSS",
];

/// Acronyms said as words.
const SAID: &[(&str, &str)] = &[
    ("OK", "okay"),
    ("JSON", "Jason"),
    ("NASA", "nasa"),
    ("RAM", "ram"),
    ("ROM", "rom"),
    ("GIF", "gif"),
    ("LAN", "lan"),
    ("WAN", "wan"),
    ("ASAP", "A sap"),
    ("WASAPI", "wasapi"),
    ("SaaS", "sass"),
];

/// Short words written in capitals for weight, said as the word.
const SHOUTED: &[&str] = &[
    "NOT", "AND", "THE", "YOU", "ALL", "ANY", "OFF", "NEW", "BUT", "NOW", "OUT", "ONE", "TWO",
    "YES", "WAS", "ARE", "CAN", "ITS", "GET", "SET", "RUN", "NO", "DO", "GO", "ON", "OR", "TO",
    "IN", "IS", "OF", "BE", "BY", "AT", "SO", "UP", "WE", "HE", "MY", "ME", "IF", "AN", "AS", "A",
    "I", "ONLY", "NEVER", "MUST", "DONE", "STOP", "WHY", "HOW", "WHO", "FOR", "HAS", "HAD", "DID",
    "NOR", "YET", "TOO", "ADD", "END", "FIX", "BAD", "BIG", "OLD", "TRY", "USE",
];

/// A word or a code name as said: `snake_case` and `camelCase` as words,
/// acronyms as letters, a number in it as a number.
fn name(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    if let Some((_, s)) = SAID.iter().find(|(w, _)| *w == word) {
        return s.to_string();
    }
    if SPELLED.contains(&word) {
        return spell(word);
    }
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    let caps = word.chars().filter(|c| c.is_uppercase()).count();
    if word.chars().count() == 1 {
        if is_digits(word) {
            return cardinal_str(word);
        }
        return word.to_string();
    }
    if letters > 0 && caps == letters && word.chars().all(|c| c.is_alphanumeric()) {
        if SHOUTED.contains(&word) || letters >= 5 {
            return word.to_lowercase();
        }
        if letters >= 2 || word.chars().any(|c| c.is_ascii_digit()) {
            return spell(word);
        }
        return word.to_string();
    }
    if word.contains('_') || word.contains("::") {
        let parts: Vec<String> = word
            .split(['_', ':'])
            .filter(|p| !p.is_empty())
            .map(name)
            .collect();
        return parts.join(" ");
    }
    if word
        .chars()
        .all(|c| c.is_alphabetic() || c == '\'' || c == '-' || c == '’')
    {
        return camel(word);
    }
    if word.chars().all(|c| c.is_alphanumeric()) && word.chars().any(|c| c.is_ascii_digit()) {
        // "mp3", "h264", "3D": letters and numbers each as said.
        return runs(word);
    }
    // "24-hour", "COVID-19", "mp3's": each piece between the marks as
    // said, other symbols not said. Every piece is shorter than the word,
    // or this would call itself on the same word until the stack ran out
    // (it did, on the voice thread, in 0.46.0).
    let shorter = |piece: &str| {
        if piece.len() < word.len() {
            name(piece)
        } else {
            piece.to_string()
        }
    };
    let kept: String = word
        .chars()
        .map(|c| {
            if c.is_alphabetic() || c.is_ascii_digit() || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let parts: Vec<String> = kept
        .split_whitespace()
        .map(|piece| {
            if piece.contains('\'') && piece.chars().any(|c| c.is_ascii_digit()) {
                piece.split('\'').map(shorter).collect::<Vec<_>>().join("'")
            } else {
                shorter(piece)
            }
        })
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" ")
}

/// "SpeechSynthesizer" as "Speech Synthesizer", "useState" as "use
/// State", "GitHub" as "Git Hub"; plain words and "iOS" as they are.
fn camel(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let after_lower = i > 0 && chars[i - 1].is_lowercase();
        let ends_caps = i > 0
            && chars[i - 1].is_uppercase()
            && chars.get(i + 1).is_some_and(|n| n.is_lowercase())
            && i >= 2;
        if c.is_uppercase() && (after_lower || ends_caps) && i >= 2 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Letters and digits in turn: "h264" as "H two hundred sixty four".
fn runs(word: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut digit = None;
    for c in word.chars() {
        let d = c.is_ascii_digit();
        if digit.is_some_and(|was| was != d) {
            out.push(run(&cur, digit == Some(true)));
            cur.clear();
        }
        digit = Some(d);
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(run(&cur, digit == Some(true)));
    }
    out.join(" ")
}

fn run(s: &str, digits: bool) -> String {
    if digits {
        cardinal_str(s)
    } else if s.len() <= 2 {
        spell(s)
    } else {
        name(s)
    }
}

/// Letters one by one, in capitals: "A P I". A plural "s" stays on the
/// last: "A P Is".
fn spell(word: &str) -> String {
    let (body, plural) = match word.strip_suffix('s') {
        Some(b) if b.len() >= 2 && b.chars().all(|c| c.is_uppercase()) => (b, true),
        _ => (word, false),
    };
    let mut parts: Vec<String> = Vec::new();
    let mut digits = String::new();
    for c in body.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            parts.push(cardinal_str(&digits));
            digits.clear();
        }
        parts.push(c.to_uppercase().to_string());
    }
    if !digits.is_empty() {
        parts.push(cardinal_str(&digits));
    }
    if plural {
        if let Some(last) = parts.last_mut() {
            last.push('s');
        }
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(input: &str, expected: &str) {
        assert_eq!(english(input), expected, "for {input:?}");
    }

    #[test]
    fn plain_sentences_pass_through() {
        says("I opened the mail.", "I opened the mail.");
        says("Done!", "Done!");
        says("Shall I send it?", "Shall I send it?");
        says("Yes, and then some.", "Yes, and then some.");
    }

    #[test]
    fn cardinals_read_as_words() {
        assert_eq!(cardinal(0), "zero");
        assert_eq!(cardinal(7), "seven");
        assert_eq!(cardinal(15), "fifteen");
        assert_eq!(cardinal(40), "forty");
        assert_eq!(cardinal(42), "forty two");
        assert_eq!(cardinal(100), "one hundred");
        assert_eq!(cardinal(101), "one hundred one");
        assert_eq!(cardinal(999), "nine hundred ninety nine");
        assert_eq!(cardinal(1000), "one thousand");
        assert_eq!(cardinal(1234), "one thousand two hundred thirty four");
        assert_eq!(cardinal(1_000_000), "one million");
        assert_eq!(
            cardinal(2_500_017),
            "two million five hundred thousand seventeen"
        );
        assert_eq!(cardinal(3_000_000_000), "three billion");
    }

    #[test]
    fn ordinals_read_as_words() {
        assert_eq!(ordinal(1), "first");
        assert_eq!(ordinal(2), "second");
        assert_eq!(ordinal(3), "third");
        assert_eq!(ordinal(4), "fourth");
        assert_eq!(ordinal(5), "fifth");
        assert_eq!(ordinal(8), "eighth");
        assert_eq!(ordinal(9), "ninth");
        assert_eq!(ordinal(11), "eleventh");
        assert_eq!(ordinal(12), "twelfth");
        assert_eq!(ordinal(20), "twentieth");
        assert_eq!(ordinal(21), "twenty first");
        assert_eq!(ordinal(22), "twenty second");
        assert_eq!(ordinal(30), "thirtieth");
        assert_eq!(ordinal(100), "one hundredth");
        says("It is the 1st time.", "It is the first time.");
        says(
            "On the 22nd and the 3rd.",
            "On the twenty second and the third.",
        );
        says("The 11th try.", "The eleventh try.");
    }

    #[test]
    fn numbers_in_sentences() {
        says("I found 3 files.", "I found three files.");
        says(
            "There are 1,234 rows.",
            "There are one thousand two hundred thirty four rows.",
        );
        says("Version 3.5 is out.", "Version three point five is out.");
        says("It went -5 today.", "It went minus five today.");
        says("Code 007.", "Code zero zero seven.");
        says("About 0.25 of it.", "About zero point two five of it.");
        says("12345", "twelve thousand three hundred forty five");
    }

    #[test]
    fn misplaced_commas_are_not_thousands() {
        assert_eq!(number("1,23"), None);
        assert_eq!(
            number("12,345,678").as_deref(),
            Some("twelve million three hundred forty five thousand six hundred seventy eight")
        );
    }

    #[test]
    fn times_read_as_clocks() {
        says("Meet at 10:30.", "Meet at ten thirty.");
        says("Meet at 9:05.", "Meet at nine oh five.");
        says("At 14:00 sharp.", "At fourteen hundred sharp.");
        says("At 2:00 then.", "At two o'clock then.");
        says("At 3 PM.", "At three P M.");
        says("At 3pm.", "At three P M.");
        says("By 11am, please.", "By eleven A M, please.");
        says("At 10:30 a.m. today.", "At ten thirty A M today.");
        says("At 7:15pm.", "At seven fifteen P M.");
        says("It took 1:02:03.", "It took one oh two and three seconds.");
    }

    #[test]
    fn dates_read_as_dates() {
        says(
            "Due 2026-12-15.",
            "Due December fifteenth, twenty twenty six.",
        );
        says("On Dec 15 we ship.", "On December fifteenth we ship.");
        says(
            "On December 3, 2026 we ship.",
            "On December third, twenty twenty six we ship.",
        );
        says(
            "On 15 December it ends.",
            "On the fifteenth of December it ends.",
        );
        says(
            "Since 1999 it has run.",
            "Since nineteen ninety nine it has run.",
        );
        says(
            "In 2005 and in 2026.",
            "In two thousand five and in twenty twenty six.",
        );
        says("In 1900.", "In nineteen hundred.");
        says("In 1905.", "In nineteen oh five.");
        says(
            "It holds 2048 tokens.",
            "It holds two thousand forty eight tokens.",
        );
        says("May I send it?", "May I send it?");
    }

    #[test]
    fn money_reads_its_currency() {
        says("It costs $5.", "It costs five dollars.");
        says("It costs $1.", "It costs one dollar.");
        says(
            "Your balance is $1,234.56 today.",
            "Your balance is one thousand two hundred thirty four dollars and fifty six cents today.",
        );
        says("Only €5.50 now.", "Only five euros and fifty cents now.");
        says("About £3 each.", "About three pounds each.");
        says("A $5k budget.", "A five thousand dollars budget.");
        says(
            "Raised $2.5M so far.",
            "Raised two point five million dollars so far.",
        );
        says("It is 200 DKK.", "It is two hundred kroner.");
        says("It is 1 EUR.", "It is one euro.");
        says("It is 5.50 USD.", "It is five fifty dollars.");
        says("It costs 99 kr.", "It costs ninety nine kroner.");
        says("Down -$40 today.", "Down minus forty dollars today.");
    }

    #[test]
    fn percent_and_symbols() {
        says("Up 45% today.", "Up forty five percent today.");
        says("Down 4.5% today.", "Down four point five percent today.");
        says(
            "Gained +12% overall.",
            "Gained plus twelve percent overall.",
        );
        says("Tom & Jerry.", "Tom and Jerry.");
        says("A = B.", "A equals B.");
        says("Go A -> B.", "Go A to B.");
        says("See #42 for it.", "See number forty two for it.");
        says("Yes and/or no.", "Yes and or no.");
        says("This - that.", "This, that.");
        says("It is ~ 5.", "It is about five.");
    }

    #[test]
    fn units_after_numbers() {
        says("It took 200ms.", "It took two hundred milliseconds.");
        says("It took 200 ms.", "It took two hundred milliseconds.");
        says("It took 1 s.", "It took one second.");
        says("A 5MB file.", "A five megabytes file.");
        says("A 1.5 GB model.", "A one point five gigabytes model.");
        says("At 3x speed.", "At three times speed.");
        says("At 60 fps.", "At sixty frames per second.");
        says("It is 21°C out.", "It is twenty one degrees Celsius out.");
        says("Some 10k rows.", "Some ten thousand rows.");
        says(
            "A 1920x1080 screen.",
            "A one thousand nine hundred twenty by one thousand eighty screen.",
        );
        says("Weeks 10-20.", "Weeks ten to twenty.");
        says(
            "From 2020-2024.",
            "From twenty twenty to twenty twenty four.",
        );
        says("3/5 passed.", "three out of five passed.");
        says("Open 24/7.", "Open twenty four seven.");
        says("About 1/2 of it.", "About one half of it.");
    }

    #[test]
    fn domains_and_emails_are_spelled_out() {
        says("Open linkedin.com now.", "Open linkedin dot com now.");
        says("See www.github.com.", "See github dot com.");
        says("Try api.github.com.", "Try api dot github dot com.");
        says("It is on horadric.dev.", "It is on horadric dot dev.");
        says("Go to example.io!", "Go to example dot I O!");
        says(
            "Mail anna@acme.com today.",
            "Mail anna at acme dot com today.",
        );
        says("Open https://www.example.com/a/b.", "Open example dot com.");
        says("Check dr.dk.", "Check dr dot D K.");
    }

    #[test]
    fn file_and_code_names_are_said_sensibly() {
        says("I changed voice.rs.", "I changed voice dot R S.");
        says("See speak_split.rs now.", "See speak split dot R S now.");
        says("Open package.json.", "Open package dot Jason.");
        says("Read README.md first.", "Read readme dot markdown first.");
        says("Run main.py.", "Run main dot pie.");
        says(
            "It calls SpeechSynthesizer.",
            "It calls Speech Synthesizer.",
        );
        says("It uses useState.", "It uses use State.");
        says("Set max_tokens now.", "Set max tokens now.");
        says(
            "In crates/horadric-ui/src/voice.rs it is.",
            "In voice dot R S it is.",
        );
        says("It is on GitHub.", "It is on Git Hub.");
        says("Open the iPhone app.", "Open the iPhone app.");
    }

    #[test]
    fn acronyms_are_spelled_and_shouting_is_said() {
        says("The API is up.", "The A P I is up.");
        says("Two PRs are open.", "Two P Rs are open.");
        says("The CLI works.", "The C L I works.");
        says("Use the GPU.", "Use the G P U.");
        says("It is OK.", "It is okay.");
        says("It is JSON.", "It is Jason.");
        says("Do NOT send it.", "Do not send it.");
        says("This is IMPORTANT.", "This is important.");
        says("An MP3 file.", "An M P three file.");
        says("I am here.", "I am here.");
        says("A plan.", "A plan.");
    }

    #[test]
    fn abbreviations_are_said_in_full() {
        says("Fruit, e.g. apples.", "Fruit, for example apples.");
        says("One thing, i.e., this.", "One thing, that is, this.");
        says("Apples, pears, etc.", "Apples, pears, et cetera.");
        says("Cats vs. dogs.", "Cats versus dogs.");
        says("Ask Dr. Smith.", "Ask Doctor Smith.");
        says("Tea w/ milk.", "Tea with milk.");
    }

    #[test]
    fn hashes_versions_and_leftover_marks() {
        says("Committed 6380a148 to main.", "Committed to main.");
        says("Committed a3f9c2e.", "Committed.");
        says(
            "Now on v1.2.3 here.",
            "Now on version one point two point three here.",
        );
        says("Running v2.", "Running version two.");
        says(
            "Release 1.24.4 is in.",
            "Release one point twenty four point four is in.",
        );
        says("It said \"hi\" twice.", "It said \"hi\" twice.");
        says("All (most) done.", "All most done.");
    }

    #[test]
    fn digits_beside_hyphens_and_apostrophes_are_said() {
        says("A 24-hour day.", "A twenty four hour day.");
        says(
            "After COVID-19 it changed.",
            "After covid nineteen it changed.",
        );
        says("Set x-2 now.", "Set x two now.");
        says("The mp3's tags.", "The M P three's tags.");
        says("See a-b-c-1 here.", "See a b c one here.");
    }

    #[test]
    fn odd_marks_always_end() {
        let odd = [
            "-",
            "'",
            "--",
            "''",
            "-'-",
            "'-'",
            "a-",
            "-1",
            "1-",
            "1'",
            "'1",
            "1''2",
            "x-'-2",
            "a²b",
            "²",
            "x٣y",
            "٣-٣",
            "ab²-3",
            "Ⅻ-4",
            "3'-'4",
            "mp3's-x",
            "A-1'B",
            "_-_",
            "a::1-b",
            "1-a.b-2",
            "1-2-3-4-5-a",
            "COVID-19's",
            "24-hour's",
            "x-2/y-3",
        ];
        for w in odd {
            let said = english(w);
            assert!(said.len() < 200, "{w:?} as {said:?}");
            let said = english(&format!("Say {w} now."));
            assert!(
                said.starts_with("Say") && said.ends_with("now."),
                "{w:?} as {said:?}"
            );
        }
    }

    #[test]
    fn nothing_is_left_that_is_not_a_word_or_a_pause() {
        let tricky = "On 2026-12-15 at 10:30, $1,234.56 (45%) went to linkedin.com via voice.rs & the API; e.g. 3x faster, v1.2.3 [beta] #7 -> done!";
        let said = english(tricky);
        let allowed = |c: char| c.is_alphanumeric() || " ,.!?;:'\"-".contains(c);
        assert!(said.chars().all(allowed), "{said}");
        assert!(!said.chars().any(|c| c.is_ascii_digit()), "{said}");
    }
}
