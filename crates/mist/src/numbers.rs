//! Number literals as the game reads them (research/OPTIMIZER-RESEARCH.md C1).
//!
//! The game reads a decimal literal with Arc's `Strings.parseDouble`, which
//! is not correctly rounded: it computes `(whole·10^k + dec) / 10^k` with
//! longs and ignores fractional digits past the 18th. About one in six of the
//! shortest round-trip decimals reads back one ulp off. So the compiler reads
//! literals the way the game does ([`game_value`], a reimplementation of
//! Arc's `Strings.parseDouble` and `parseLong`; Arc is Apache-2.0,
//! <https://github.com/Anuken/Arc>) and writes each number with a spelling
//! the game reads back exactly ([`spell`]); a value no spelling reaches is
//! not folded to ([`representable`]).
//!
//! A number past the integers that the game reads in digits is written as a
//! whole number and a power of ten, `1e300`, which the game multiplies.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

/// MLOG's `equal` holds for numbers less than this apart (`LogicOp`).
pub const EQUAL_TOLERANCE: f64 = 1e-6;

/// The largest magnitude up to which every integer is a double.
pub const EXACT_INT: f64 = 9_007_199_254_740_992.0;

/// The largest number that a plain decimal gives: `i64::MAX`, as a double.
const LARGEST_LITERAL: f64 = 9_223_372_036_854_775_808.0;

/// A number that keeps its kind: an int stays an int, and prints as one.
/// Equal numbers of either kind are equal, and hash alike.
#[derive(Clone, Copy, Debug)]
pub enum Number {
    Int(i128),
    Float(f64),
}

impl Number {
    pub fn to_f64(self) -> f64 {
        match self {
            #[expect(clippy::cast_precision_loss, reason = "rounds to nearest, as wanted")]
            Number::Int(n) => n as f64,
            Number::Float(x) => x,
        }
    }

    /// The number nearest to it that a literal of MLOG gives: itself up to 2^53.
    pub fn literal(self) -> Number {
        let x = self.to_f64();
        let near = nearest_literal(x);
        if near.to_bits() == x.to_bits() {
            self
        } else {
            Number::Float(near)
        }
    }

    /// `trunc`, for a number known to be finite.
    pub fn trunc(self) -> i128 {
        match self {
            Number::Int(n) => n,
            Number::Float(x) => x as i128,
        }
    }

    pub fn is_integer(self) -> bool {
        match self {
            Number::Int(_) => true,
            Number::Float(x) => is_integer(x),
        }
    }
}

impl std::ops::Neg for Number {
    type Output = Number;

    fn neg(self) -> Number {
        match self {
            Number::Int(n) => Number::Int(-n),
            Number::Float(x) => Number::Float(-x),
        }
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Number::Int(a), Number::Int(b)) => a == b,
            (Number::Float(a), Number::Float(b)) => a == b,
            (Number::Int(n), Number::Float(x)) | (Number::Float(x), Number::Int(n)) => {
                is_integer(x) && x.abs() < 1e38 && x as i128 == n
            }
        }
    }
}

// A NaN is never made: a result that isn't finite is never folded.
impl Eq for Number {}

impl Hash for Number {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // `+ 0.0` makes one zero of the two.
        (self.to_f64() + 0.0).to_bits().hash(state);
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) => Some(a.cmp(b)),
            _ => self.to_f64().partial_cmp(&other.to_f64()),
        }
    }
}

/// An int plain, and a float so that it reads back as one: `1.0`, `1e-07`.
impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Number::Int(n) => write!(f, "{n}"),
            Number::Float(x) => f.write_str(&float_text(*x)),
        }
    }
}

pub fn is_integer(x: f64) -> bool {
    x.is_finite() && x.fract() == 0.0
}

/// The shortest text that reads back as `x`: with an exponent where the
/// first digit is past the 16th place or the 4th after the dot, and with a
/// dot otherwise (`1.0`, `1e+16`, `1.5e-07`).
pub fn float_text(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let size = x.abs();
    if size != 0.0 && !(1e-4..1e16).contains(&size) {
        return with_exponent(&shortest(x));
    }
    let text = shortest_plain(x);
    if text.contains('.') {
        text
    } else {
        text + ".0"
    }
}

/// The fewest digits that read back as `x`, such as `1.5e-7`, and of those the
/// nearest to it: the even one of two as near.
fn shortest(x: f64) -> String {
    // The standard library rounds two as near up.
    let text = format!("{x:e}");
    let (mantissa, _) = text.split_once('e').expect("an exponent");
    let places = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let even = format!("{x:.places$e}");
    if even.parse() == Ok(x) { even } else { text }
}

/// [`shortest`] without an exponent.
fn shortest_plain(x: f64) -> String {
    let text = shortest(x);
    let (mantissa, power) = text.split_once('e').expect("an exponent");
    let power: i64 = power.parse().expect("an exponent");
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let places = i64::try_from(fraction.len()).expect("a short text") - power;
    format!(
        "{sign}{}",
        plain_digits(&format!("{whole}{fraction}"), places)
    )
}

/// `1.5e-7` as `1.5e-07`: a sign, and two digits at least.
fn with_exponent(text: &str) -> String {
    let (mantissa, power) = text.split_once('e').expect("an exponent");
    let (sign, digits) = match power.strip_prefix('-') {
        Some(digits) => ('-', digits),
        None => ('+', power),
    };
    format!("{mantissa}e{sign}{digits:0>2}")
}

/// `x` to six significant digits, trailing zeros left out: `0.5`, `1e+06`.
pub fn short_text(x: f64) -> String {
    if !x.is_finite() {
        return float_text(x);
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let rounded = format!("{x:.5e}");
    let (mantissa, power) = rounded.split_once('e').expect("an exponent");
    let power: i32 = power.parse().expect("an exponent");
    let trim = |s: &str| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s.to_owned()
        }
    };
    if (-4..6).contains(&power) {
        let places = usize::try_from(5 - power).expect("at most five");
        trim(&format!("{x:.places$}"))
    } else {
        with_exponent(&format!("{}e{power}", trim(mantissa)))
    }
}

/// Whether two estimates are the same but for rounding.
pub fn is_close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// `x` rounded to `places` decimal places, exactly halfway going to even.
pub fn round_to(x: f64, places: usize) -> f64 {
    if x.is_finite() {
        format!("{x:.places$}").parse().expect("a number")
    } else {
        x
    }
}

/// The sum of `items`, with the rounding errors carried along (Neumaier), so
/// that it depends less on their order.
pub fn sum(items: impl IntoIterator<Item = f64>) -> f64 {
    let (mut total, mut lost) = (0.0_f64, 0.0_f64);
    for x in items {
        let t = total + x;
        if total.abs() >= x.abs() {
            lost += (total - t) + x;
        } else {
            lost += (x - t) + total;
        }
        total = t;
    }
    if lost != 0.0 && lost.is_finite() {
        total + lost
    } else {
        total
    }
}

/// Arc's `Strings.parseLong` in base 10, `None` for its default.
fn parse_long(s: &[u8]) -> Option<i64> {
    let (negative, digits) = match s {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, s),
    };
    if digits.is_empty() {
        return None;
    }
    let mut result: i64 = 0;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        // Down from zero: the most negative long has no positive twin.
        result = result.checked_mul(10)?.checked_sub(i64::from(c - b'0'))?;
    }
    if negative {
        Some(result)
    } else {
        result.checked_neg()
    }
}

/// The number the game reads for the plain decimal literal `text`
/// (`LAssembler.parseDouble` → `Strings.parseDouble`), or `None` if it isn't
/// one.
#[expect(clippy::cast_precision_loss, reason = "Java's long to double")]
pub fn game_value(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.iter().any(|c| matches!(c, b'e' | b'E')) {
        return None;
    }
    let mut end = bytes.len();
    if matches!(bytes[end - 1], b'F' | b'f' | b'.') {
        end -= 1;
    }
    let (start, sign) = match bytes[0] {
        b'+' => (1, 1.0),
        b'-' => (1, -1.0),
        _ => (0, 1.0),
    };
    if start >= end {
        return None;
    }
    let body = &bytes[start..end];
    let Some(dot) = body.iter().position(|&c| c == b'.') else {
        return parse_long(body).map(|n| n as f64 * sign);
    };
    let (whole, fraction) = (&body[..dot], &body[dot + 1..]);
    if fraction.contains(&b'.') {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        parse_long(whole).filter(|&n| n >= 0)?
    };
    if fraction.is_empty() {
        return Some(whole as f64 * sign);
    }
    let used = fraction.len().min(18);
    let dec = parse_long(&fraction[..used]).filter(|&n| n >= 0)?;
    if !fraction[used..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let p = 10_i64.pow(u32::try_from(used).expect("at most 18"));
    let mantissa = if whole <= (i64::MAX - dec) / p {
        (whole * p + dec) as f64 / p as f64
    } else {
        whole as f64 + dec as f64 / p as f64
    };
    Some(mantissa * sign)
}

/// A color as MLOG holds it: the double whose low 32 bits are its channels,
/// 0 to 255 (Arc's `Color.toDoubleBits`).
pub fn packed_color(r: u8, g: u8, b: u8, a: u8) -> f64 {
    f64::from_bits(u64::from(u32::from_be_bytes([r, g, b, a])))
}

/// What `packcolor` gives for channels from 0 to 1, which are clamped
/// (`LExecutor.PackColorI`).
pub fn pack_color(channels: [f64; 4]) -> f64 {
    let [r, g, b, a] = channels.map(|x| (x.clamp(0.0, 1.0) as f32 * 255.0) as u8);
    packed_color(r, g, b, a)
}

/// What `unpackcolor` gives: the channels, from 0 to 1.
pub fn unpack_color(color: f64) -> [f64; 4] {
    let bits = color.to_bits();
    [24, 16, 8, 0].map(|shift| f64::from((bits >> shift & 255) as f32 / 255.0))
}

/// `LAssembler.parseHexOrBin`: 64 bits, read as a `long`.
#[expect(clippy::cast_precision_loss, reason = "Java's long to double")]
fn unsigned(digits: &str, base: u32) -> Option<f64> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    u64::from_str_radix(digits, base)
        .ok()
        .map(|n| n.cast_signed() as f64)
}

/// The number an MLOG operand reads as (`LAssembler.parseDouble`), or `None`
/// if it names a variable. Beyond [`game_value`]: hexadecimal, binary, colors
/// and exponents. Not the named colors, `%[red]`.
pub fn assembler_value(text: &str) -> Option<f64> {
    let first = text.chars().next()?;
    if !matches!(first, '0'..='9' | '.' | '-' | '+' | '%') {
        return None;
    }
    let sign = if first == '-' { -1.0 } else { 1.0 };
    let bare = text.strip_prefix(['+', '-']).unwrap_or(text);
    if let Some(digits) = bare.strip_prefix("0b") {
        return unsigned(digits, 2).map(|x| x * sign);
    }
    if let Some(digits) = bare.strip_prefix("0x") {
        return unsigned(digits, 16).map(|x| x * sign);
    }
    if let Some(color) = text.strip_prefix('%') {
        assert!(
            !color.starts_with('['),
            "named colors aren't modelled: {text}"
        );
        if !color.is_ascii() || !matches!(color.len(), 6 | 8) {
            return None;
        }
        let channel = |k: usize| {
            color
                .get(k * 2..k * 2 + 2)
                .map_or(255, |pair| u8::from_str_radix(pair, 16).unwrap_or(0))
        };
        return Some(packed_color(channel(0), channel(1), channel(2), channel(3)));
    }
    let value = match text.split_once(['e', 'E']) {
        Some((mantissa, power)) => {
            // `1.e5` and `1.5fe5`: the marks after a number end all of it.
            if mantissa.ends_with(['f', 'F']) {
                return None;
            }
            let power = power.strip_suffix(['f', 'F', '.']).unwrap_or(power);
            let exponent = parse_long(power.as_bytes())?;
            let value = game_value(mantissa)?;
            // Java's `Math.pow(10, n)`, which gives the double nearest to each power.
            let scale = match exponent {
                ..-400 => 0.0,
                309.. => f64::INFINITY,
                _ => format!("1e{exponent}").parse().expect("a number"),
            };
            value * scale
        }
        None => game_value(text)?,
    };
    Some(if value.is_finite() { value } else { 0.0 })
}

fn same(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| a.to_bits() == b.to_bits())
}

/// Whether `x` may be what the game reads for a plain decimal. It surely isn't past the
/// integers that the game reads, nor between two multiples of 10^-18: with up to 18 digits
/// after the dot, a literal is one of them, but for rounding.
fn is_near_a_literal(x: f64) -> bool {
    let units = x.abs() * 1e18;
    let rounding = units * f64::EPSILON * 8.0;
    x.abs() <= LARGEST_LITERAL && (units - units.round()).abs() <= rounding
}

/// A spelling the game reads back as exactly `x`, the shortest that is found, or
/// `None` if there is none: plain decimal up to 2^63, and with an exponent past it. A
/// packed color is spelled as one, `%ff0000ff`.
pub fn spell(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    // Decimals that small are hundreds of digits long.
    if let Ok(bits @ 1..) = u32::try_from(x.to_bits()) {
        return Some(format!("%{bits:08x}"));
    }
    if x.abs() > LARGEST_LITERAL {
        return spell_large(x);
    }
    if !is_near_a_literal(x) {
        return None;
    }
    let mut first = shortest_plain(x);
    if !first.contains('.') && (x == 0.0 || x.abs() < 1e16) {
        first.push_str(".0");
    }
    if same(game_value(&first), x) {
        return Some(first);
    }
    let exact = Decimal::exact(x.abs());
    let sign = if x < 0.0 { "-" } else { "" };
    // Away from zero is up for a positive number, and down for a negative.
    let (ceiling, floor) = if x > 0.0 {
        (Rounding::Up, Rounding::Down)
    } else {
        (Rounding::Down, Rounding::Up)
    };
    for digits in 1..=40 {
        for rounding in [Rounding::HalfEven, ceiling, floor] {
            let text = format!("{sign}{}", exact.rounded(digits, rounding).plain());
            if same(game_value(&text), x) {
                return Some(text);
            }
        }
    }
    None
}

/// [`spell`] for a number too large for digits: `1e300`, `25e18`. Whole digits before
/// the exponent are read alike by every version of the game since build 160.
fn spell_large(x: f64) -> Option<String> {
    let whole = |text: &str| {
        let (mantissa, power) = text.split_once('e').expect("an exponent");
        let places = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
        let power: usize = power.parse().expect("a large number");
        let power = power.checked_sub(places)?;
        Some(format!("{}e{power}", mantissa.replace('.', "")))
    };
    // The game rounds twice, so more digits than the shortest may be needed.
    let longer = (0..18).map(|places| format!("{x:.places$e}"));
    std::iter::once(shortest(x))
        .chain(longer)
        .filter_map(|text| whole(&text))
        .find(|text| same(assembler_value(text), x))
}

/// Whether some literal makes the game read exactly `x`.
pub fn representable(x: f64) -> bool {
    spell(x).is_some()
}

/// The number nearest to `x` that a literal gives: `x` itself for most. One
/// that no literal is near stays as it is.
pub fn nearest_literal(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let (mut above, mut below) = (x, x);
    for _ in 0..16 {
        for near in [above, below] {
            if representable(near) {
                return near;
            }
        }
        (above, below) = (above.next_up(), below.next_down());
    }
    x
}

/// The value of a Mist number literal with a fraction or an exponent: the
/// number the game reads for its plain decimal form, so that what the
/// compiler computes with is what the processor holds. Where the game can't read
/// that form, as past 2^63, the double nearest to it that a literal gives.
pub fn literal_value(text: &str) -> f64 {
    let nearest = || nearest_literal(text.parse().expect("the lexer takes only numbers"));
    let (mantissa, power) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let Ok(power) = power.parse::<i64>() else {
        return nearest();
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let places = i64::try_from(fraction.len()).expect("a short text") - power;
    let digits = digits.trim_start_matches('0');
    let count = i64::try_from(digits.len().max(1)).expect("a short text");
    // The place of the first digit: far ones have no plain form worth making.
    if (count - 1 - places).abs() >= 400 {
        return nearest();
    }
    game_value(&plain_digits(digits, places)).unwrap_or_else(nearest)
}

/// `digits` with the last `places` of them after the dot, or with zeros
/// after them where `places` is negative.
fn plain_digits(digits: &str, places: i64) -> String {
    match usize::try_from(places) {
        Ok(0) if digits.is_empty() => "0".to_owned(),
        Ok(0) => digits.to_owned(),
        Ok(places) => {
            let padded = format!("{digits:0>width$}", width = places + 1);
            let (whole, fraction) = padded.split_at(padded.len() - places);
            format!("{whole}.{fraction}")
        }
        Err(_) if digits.is_empty() => "0".to_owned(),
        Err(_) => {
            let zeros = usize::try_from(-places).expect("positive");
            format!("{digits}{}", "0".repeat(zeros))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rounding {
    HalfEven,
    Up,
    Down,
}

/// A positive decimal number: its digits, the first not zero, and how many
/// of them come after the dot.
struct Decimal {
    digits: Vec<u8>,
    places: i64,
}

impl Decimal {
    /// The exact value of a double, which has at most 1,074 decimal places.
    fn exact(x: f64) -> Decimal {
        let text = format!("{x:.1074}");
        let digits: Vec<u8> = text
            .bytes()
            .filter(|&c| c != b'.')
            .map(|c| c - b'0')
            .skip_while(|&d| d == 0)
            .collect();
        Decimal {
            digits,
            places: 1074,
        }
    }

    /// The number to `count` significant digits.
    fn rounded(&self, count: usize, rounding: Rounding) -> Decimal {
        if count >= self.digits.len() {
            return Decimal {
                digits: self.digits.clone(),
                places: self.places,
            };
        }
        let (kept, rest) = self.digits.split_at(count);
        let mut digits = kept.to_vec();
        let away = match rounding {
            Rounding::Down => false,
            Rounding::Up => rest.iter().any(|&d| d != 0),
            Rounding::HalfEven => match rest[0].cmp(&5) {
                Ordering::Less => false,
                Ordering::Greater => true,
                Ordering::Equal => rest[1..].iter().any(|&d| d != 0) || kept[count - 1] % 2 == 1,
            },
        };
        if away {
            let mut k = count;
            loop {
                if k == 0 {
                    digits.insert(0, 1);
                    break;
                }
                k -= 1;
                if digits[k] < 9 {
                    digits[k] += 1;
                    break;
                }
                digits[k] = 0;
            }
        }
        let dropped = i64::try_from(rest.len()).expect("few digits");
        Decimal {
            digits,
            places: self.places - dropped,
        }
    }

    /// Without an exponent, nor zeros at the end of a fraction.
    fn plain(&self) -> String {
        let digits: String = self.digits.iter().map(|&d| char::from(b'0' + d)).collect();
        let text = plain_digits(&digits, self.places);
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers in [0, 1) and scaled, the same each run (SplitMix64).
    fn randoms(seed: u64, count: usize) -> Vec<f64> {
        let mut state = seed;
        let mut next = move || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        (0..count)
            .map(|_| (next() >> 11) as f64 / EXACT_INT)
            .collect()
    }

    #[test]
    fn game_values() {
        for (text, value) in [
            ("0.1", 0.1),
            ("0.30000000000000004", 0.1 + 0.2),
            ("0.3333333333333333", 1.0 / 3.0), // these three were confirmed in game
            ("-2.5", -2.5),
            ("7", 7.0),
            ("3.", 3.0),
            // Not correctly rounded: the numerator passes 2^53 before dividing.
            ("0.9452706955539223", 0.945_270_695_553_922_4),
            // Fractional digits past the 18th are ignored.
            ("0.1234567890123456789999", 0.123_456_789_012_345_68),
        ] {
            assert_eq!(game_value(text), Some(value), "{text}");
        }
    }

    #[test]
    fn not_a_plain_decimal() {
        for text in ["", "-", "1.2.3", "1e5", "x", "1.5x"] {
            assert_eq!(game_value(text), None, "{text}");
        }
    }

    #[test]
    fn every_spelling_reads_back_exactly() {
        let mut spelled = 0;
        for (n, x) in randoms(3, 3000).into_iter().enumerate() {
            let x = x * 10_f64.powi(i32::try_from(n % 19).unwrap() - 6);
            if let Some(text) = spell(x) {
                spelled += 1;
                assert_eq!(game_value(&text), Some(x));
                assert!(!text.contains('e'));
            }
        }
        assert!(spelled > 2000, "most values have an exact spelling");
    }

    #[test]
    fn a_value_without_a_spelling_is_not_representable() {
        let missing: Vec<f64> = randoms(5, 2000)
            .into_iter()
            .filter(|&x| spell(x).is_none())
            .collect();
        assert!(!missing.is_empty());
        assert!(!missing.into_iter().any(representable));
    }

    /// The game reads integers up to `i64::MAX`, and 18 digits after the dot.
    #[test]
    fn literals_end_somewhere() {
        let largest = LARGEST_LITERAL;
        for x in [largest, largest.next_down(), 1e-18, 3e-18, 1.5e-17, 1e-6] {
            for x in [x, -x] {
                assert!(representable(x), "{x}");
                assert_eq!(nearest_literal(x), x);
            }
        }
        for x in [1.5e-18, 1e-19, 1e-300, f64::INFINITY] {
            assert!(!representable(x) && !representable(-x), "{x}");
        }
        assert_eq!(nearest_literal(1e200), 1e200);
        assert_eq!(nearest_literal(-1e-300), -1e-300);
        // A packed color is a very small number.
        assert_eq!(spell(f64::from_bits(0xff)).as_deref(), Some("%000000ff"));
        assert_eq!(spell(-0.0).as_deref(), Some("-0.0"));
    }

    #[test]
    fn large_numbers_have_an_exponent() {
        for (x, text) in [
            (1e19, "1e19"),
            (-2.5e19, "-25e18"),
            (1e200, "1e200"),
            (1e300, "1e300"),
        ] {
            assert_eq!(spell(x).as_deref(), Some(text));
        }
        for (n, x) in randoms(7, 2000).into_iter().enumerate() {
            let x = (x + 1.0) * 10_f64.powi(20 + i32::try_from(n % 288).unwrap());
            // Whatever a program writes, it gets a number that a literal gives.
            let held = nearest_literal(x);
            assert_eq!(assembler_value(&spell(held).unwrap()), Some(held));
            assert!((held / x - 1.0).abs() < 1e-14, "{x}");
        }
        assert!(literal_value("1.7976931348623157e308").is_finite());
    }

    #[test]
    fn literals_are_what_the_game_reads() {
        for (text, value) in [
            ("0.9452706955539223", 0.945_270_695_553_922_4),
            ("1.5e3", 1500.0),
            ("1e400", f64::INFINITY), // unreadable: the nearest double
            ("0e5", 0.0),
            ("0.00", 0.0),
            ("007.5", 7.5),
            ("1e-7", 1e-7),
            ("1.5e22", 1.5e22),
            ("1e99999999999999999999", f64::INFINITY),
        ] {
            assert_eq!(literal_value(text), value, "{text}");
        }
    }

    #[test]
    fn float_texts() {
        for (x, long, short) in [
            (1.0, "1.0", "1"),
            (0.1 + 0.2, "0.30000000000000004", "0.3"),
            (1e16, "1e+16", "1e+16"),
            (1.5e-7, "1.5e-07", "1.5e-07"),
            (1e300, "1e+300", "1e+300"),
            (123_456.0, "123456.0", "123456"),
            (1_234_567.0, "1234567.0", "1.23457e+06"),
            (999_999.5, "999999.5", "1e+06"),
            (0.0001, "0.0001", "0.0001"),
            (-0.0, "-0.0", "-0"),
            (5e-324, "5e-324", "4.94066e-324"),
        ] {
            assert_eq!(float_text(x), long);
            assert_eq!(short_text(x), short);
        }
    }

    #[test]
    fn numbers_of_either_kind_are_equal() {
        assert_eq!(Number::Int(1), Number::Float(1.0));
        assert_ne!(Number::Int(1), Number::Float(1.5));
        assert_eq!(Number::Int(3).to_string(), "3");
        assert_eq!(Number::Float(3.0).to_string(), "3.0");
        // Exactly between two spellings of the fewest digits.
        assert_eq!(
            float_text(3_491_222_394_708_541.0 / 4.0),
            "872805598677135.2"
        );
        assert_eq!(float_text(-0.0), "-0.0");
    }

    #[test]
    fn sums_carry_what_rounding_loses() {
        assert_eq!(sum([0.1; 10]), 1.0);
        assert_eq!(sum([1e100, 1.0, -1e100]), 1.0);
        assert_eq!(sum([]), 0.0);
        assert_eq!(round_to(2.675, 2), 2.67);
        assert_eq!(round_to(0.5, 0), 0.0);
    }

    #[test]
    fn assembler_values() {
        for (text, value) in [
            ("0xff", Some(255.0)),
            ("-0b11", Some(-3.0)),
            ("0xffffffffffffffff", Some(-1.0)),
            ("1e3", Some(1000.0)),
            ("1e999", Some(0.0)),
            ("x", None),
            ("%ff0000", Some(packed_color(255, 0, 0, 255))),
            ("%ff00", None),
            ("1.5fe5", None),
        ] {
            assert_eq!(assembler_value(text), value, "{text}");
        }
    }
}
