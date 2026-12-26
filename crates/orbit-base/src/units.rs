//! Work package: foundation (day-0 track "Units", 15.2). Implements the length literals of 2.2 and 9.1 and the unit
//! formats of 13.9 with the rounding rule of 13.7. The tie-safe integer conversions of 2.2 are here
//! too: `eval/funcs.rs` calls them for `floor`, `ceil`, `round` and `mod` of 9.3.

use std::f64::consts::FRAC_PI_2;

use serde::{Deserialize, Serialize};

use crate::num::T_ON;

/// Exact metres as a rational
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct LenLit {
    pub num: i64,
    pub den: i64,
    pub spelling: Spelling,
}

/// Kept so text round-trips
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum Spelling {
    M,
    Cm,
    Mm,
    Ft,
    In,
    FtIn,
    Marks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitSystem {
    Metric,
    Imperial,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LengthFormat {
    pub system: UnitSystem,
    /// metres with three decimals instead of integer millimetres
    pub metric_m: bool,
    /// metric rounding: 1, 5 or 10
    pub round_mm: f64,
    /// imperial denominator: a power of two up to 64
    pub inch_den: u32,
    /// print 0'-6" rather than 6"
    pub feet_zero: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlopeFormat {
    Ratio12,
    Degrees,
    Percent,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitPolicy {
    pub primary: LengthFormat,
    pub secondary: Option<LengthFormat>,
    pub slope: SlopeFormat,
}

/// 1 in = 0.0254 m = 127/5000 m, exactly.
const INCH: (i64, i64) = (127, 5000);

impl LenLit {
    /// Zero metres.
    pub const ZERO: LenLit = LenLit {
        num: 0,
        den: 1,
        spelling: Spelling::M,
    };

    /// The literal `num / den` metres in lowest terms, with a positive denominator. `den` is not zero.
    pub const fn new(num: i64, den: i64, spelling: Spelling) -> LenLit {
        let (mut a, mut b) = (num.unsigned_abs(), den.unsigned_abs());
        while b != 0 {
            (a, b) = (b, a % b);
        }
        // In i128, where neither the divisor nor a sign change can overflow.
        let g = if a == 0 { 1 } else { a as i128 };
        let g = if den < 0 { -g } else { g };
        LenLit {
            num: saturate(num as i128 / g),
            den: saturate(den as i128 / g),
            spelling,
        }
    }

    /// The value in metres: the one conversion of a literal to `f64` (2.2), rounded once, to the nearest.
    pub fn metres(&self) -> f64 {
        /// Up to here every whole number is an `f64`, so the division below is the only rounding.
        const EXACT: u64 = 1 << 53;
        let (num, den) = (self.num.unsigned_abs(), self.den.unsigned_abs());
        if den == 0 || (num <= EXACT && den <= EXACT) {
            return self.num as f64 / self.den as f64;
        }
        if num == 0 {
            return 0.0;
        }
        // With the numerator moved to the top of 128 bits, the quotient has at least 64. Its lowest bit, far below the
        // 53 that are kept, stands for the remainder, so the cast rounds as the exact quotient would.
        let shift = u128::from(num).leading_zeros();
        let (top, den) = (u128::from(num) << shift, u128::from(den));
        let quotient = (top / den) | u128::from(top % den != 0);
        let size = quotient as f64 / (1u128 << shift) as f64;
        if (self.num < 0) != (self.den < 0) {
            -size
        } else {
            size
        }
    }

    pub(crate) const fn mm(n: i64) -> LenLit {
        LenLit::new(n, 1000, Spelling::Mm)
    }

    /// `num / den` inches.
    pub(crate) const fn inches(num: i64, den: i64) -> LenLit {
        LenLit::new(num * INCH.0, den * INCH.1, Spelling::In)
    }

    pub(crate) const fn feet_inches(feet: i64, inches: i64) -> LenLit {
        LenLit::new((feet * 12 + inches) * INCH.0, INCH.1, Spelling::FtIn)
    }
}

/// Only 2^63, the negated `i64::MIN`, is ever out of range here.
const fn saturate(x: i128) -> i64 {
    if x > i64::MAX as i128 {
        i64::MAX
    } else {
        x as i64
    }
}

/// Why a text is not a length literal (9.1). The language layer turns each into the diagnostic named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitError {
    /// `E-UNIT-MISSING`: a bare number where a length is expected.
    Missing,
    /// `E-UNIT-SPACE`: a space between the number and its unit, as in `6 in`.
    Space,
    /// `E-PARSE`: not a length in any spelling of 9.1, or one beyond the range of `LenLit` (9.2e18 m).
    Syntax,
}

/// Reads one length literal in any spelling of 9.1 (`3.5m`, `12ft 6in`, `6 1/2in`, `12'-6 1/2"`), exactly, keeping its
/// spelling. "Lengths have no default unit": a bare number is `UnitError::Missing`, except `0`. Sections 2.2 and 9.1.
///
/// The digits are not limited. A literal whose exact rational does not fit two `i64`s, as most decimals of sixteen
/// places in inches or feet, becomes the nearest fraction that does; the difference is far below what an `f64` holds.
///
/// One leading minus is read too, so that every text `format_length` prints in imperial units reads back; in a source
/// file the minus is the grammar's unary operator and never reaches this function. The text is the literal alone, with
/// no white space around it.
pub fn parse_length(text: &str) -> Result<LenLit, UnitError> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let first = quantity(body)?;
    // The digits decide, not the value, which may have been rounded to zero.
    if first.rest.is_empty() && !body.contains(|c| matches!(c, '1'..='9')) {
        return Ok(LenLit::ZERO);
    }
    let (unit, rest) = unit_after(first.rest)?;
    if first.mixed && !matches!(unit, Unit::In | Unit::InchMark) {
        return Err(UnitError::Syntax);
    }
    let mut total = first.value.times(unit.metres());
    let mut spelling = unit.spelling();
    if !rest.is_empty() {
        // Feet and inches: a whole number of feet, then the inches in the same style, joined by a hyphen or by spaces.
        // Only marks may stand side by side.
        let inch_unit = match unit {
            Unit::Ft if rest.starts_with([' ', '-']) => Unit::In,
            Unit::FootMark => Unit::InchMark,
            _ => return Err(UnitError::Syntax),
        };
        let inches = rest
            .strip_prefix('-')
            .unwrap_or_else(|| rest.trim_start_matches(' '));
        if !first.whole {
            return Err(UnitError::Syntax);
        }
        let second = quantity(inches)?;
        let (unit, rest) = unit_after(second.rest)?;
        if unit != inch_unit || !rest.is_empty() {
            return Err(UnitError::Syntax);
        }
        // The sum is exact unless it leaves an `i128`; then the inches are brought into range first.
        total = total.and_then(|feet| {
            let inches = second.value.times(unit.metres())?;
            let near = || feet.plus(inches.nearest()?.into());
            feet.plus(inches).or_else(near)
        });
        if unit == Unit::In {
            spelling = Spelling::FtIn;
        }
    }
    let (num, den) = total.and_then(Frac::nearest).ok_or(UnitError::Syntax)?;
    Ok(LenLit::new(
        if negative { -num } else { num },
        den,
        spelling,
    ))
}

/// Writes a length literal in its own spelling (2.2, 10.4), as [`parse_length`] reads it back: the same literal. Marks are
/// written `12'-6 1/2"` however they were typed, and a value no decimal ends for as a fraction of its unit.
pub fn length_text(l: &LenLit) -> String {
    let value = Frac {
        num: i128::from(l.num).abs(),
        den: i128::from(l.den).abs().max(1),
    };
    // How many units of `num / den` metres it is. Nothing here comes near the range of an `i128`.
    let per = |(num, den): (i64, i64)| value.times((den, num)).unwrap_or(value);
    let plain = |f: Frac| {
        f.decimal_text()
            .unwrap_or_else(|| format!("{}/{}", f.num, f.den))
    };
    let inches = |f: Frac| match f.den {
        1 | 2 | 4 | 8 | 16 | 32 | 64 => f.mixed_text(),
        _ => f.decimal_text().unwrap_or_else(|| f.mixed_text()),
    };
    let all = per(INCH);
    let foot = 12 * all.den;
    let feet = all.num / foot;
    let rest = Frac::new(all.num % foot, all.den).unwrap_or(all);
    let text = match l.spelling {
        Spelling::M => plain(value) + "m",
        Spelling::Cm => plain(per(Unit::Cm.metres())) + "cm",
        Spelling::Mm => plain(per(Unit::Mm.metres())) + "mm",
        Spelling::Ft => plain(per(Unit::Ft.metres())) + "ft",
        Spelling::In => inches(all) + "in",
        Spelling::FtIn => format!("{feet}ft {}in", inches(rest)),
        Spelling::Marks if feet == 0 => inches(rest) + "\"",
        Spelling::Marks if rest.num == 0 => format!("{feet}'"),
        // The whole inches are always written behind feet: `12'-1/2"` reads as a subtraction.
        Spelling::Marks if rest.num < rest.den && inches(rest).contains('/') => {
            format!("{feet}'-0 {}\"", inches(rest))
        }
        Spelling::Marks => format!("{feet}'-{}\"", inches(rest)),
    };
    if l.num < 0 {
        format!("-{text}")
    } else {
        text
    }
}

/// A non-negative exact fraction in lowest terms, wide enough for the intermediate products of a literal.
#[derive(Clone, Copy)]
struct Frac {
    num: i128,
    den: i128,
}

impl Frac {
    /// None when `den` is zero.
    fn new(num: i128, den: i128) -> Option<Frac> {
        let (mut a, mut b) = (num, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        (den != 0).then(|| Frac {
            num: num / a,
            den: den / a,
        })
    }

    fn times(self, (num, den): (i64, i64)) -> Option<Frac> {
        Frac::new(
            self.num.checked_mul(i128::from(num))?,
            self.den.checked_mul(i128::from(den))?,
        )
    }

    fn plus(self, o: Frac) -> Option<Frac> {
        let num = self
            .num
            .checked_mul(o.den)?
            .checked_add(o.num.checked_mul(self.den)?)?;
        Frac::new(num, self.den.checked_mul(o.den)?)
    }

    /// As a decimal, when it has one that ends within 18 places and is read back exactly (`decimal_value`).
    fn decimal_text(self) -> Option<String> {
        let mut scale: i128 = 1;
        let mut places = 0;
        while scale % self.den != 0 {
            scale = scale.checked_mul(10)?;
            places += 1;
            if places > 18 {
                return None;
            }
        }
        let digits = self.num.checked_mul(scale / self.den)?.to_string();
        if digits.len() > 34 {
            return None;
        }
        if places == 0 {
            return Some(digits);
        }
        let digits = format!("{digits:0>width$}", width = places + 1);
        let (whole, frac) = digits.split_at_checked(digits.len() - places)?;
        Some(format!("{whole}.{frac}"))
    }

    /// `6`, `1/2` or `6 1/2`.
    fn mixed_text(self) -> String {
        match (self.num / self.den, self.num % self.den) {
            (whole, 0) => whole.to_string(),
            (0, rest) => format!("{rest}/{}", self.den),
            (whole, rest) => format!("{whole} {rest}/{}", self.den),
        }
    }

    /// The nearest fraction whose two parts fit an `i64`: this one when it fits. None when the value itself is too large.
    fn nearest(self) -> Option<(i64, i64)> {
        let near = self.nearest_within(i128::from(i64::MAX))?;
        Some((i64::try_from(near.num).ok()?, i64::try_from(near.den).ok()?))
    }

    /// The nearest fraction with neither part above `max`; of two as near, the simpler one.
    ///
    /// The convergents of the continued fraction are followed while they fit. The best fraction is then the last of
    /// them, or the last one on the way to the next (its two neighbours in the Stern-Brocot tree; every fraction between
    /// those has larger parts than both).
    fn nearest_within(self, max: i128) -> Option<Frac> {
        if self.num / self.den > max {
            return None;
        }
        // Euclid's remainders, and the convergents they belong to. Always `r.0 * c.den + r.1 * before.den == self.den`.
        let mut r = (self.num, self.den);
        let (mut before, mut c) = (Frac { num: 0, den: 1 }, Frac { num: 1, den: 0 });
        while r.1 != 0 {
            let whole = r.0 / r.1;
            // How many times `c` can be added to `before`; a part of `c` that is zero sets no limit.
            let room = |last: i128, step: i128| (max - last).checked_div(step).unwrap_or(whole);
            let times = whole
                .min(room(before.num, c.num))
                .min(room(before.den, c.den));
            let next = Frac {
                num: times * c.num + before.num,
                den: times * c.den + before.den,
            };
            if times < whole {
                // The two distances from `self`, times `self.den * c.den * next.den`: by the invariant neither product
                // is larger than `self.den`.
                if (r.0 - times * r.1) * c.den < next.den * r.1 {
                    c = next;
                }
                break;
            }
            r = (r.1, r.0 % r.1);
            (before, c) = (c, next);
        }
        Some(c)
    }
}

impl From<(i64, i64)> for Frac {
    fn from((num, den): (i64, i64)) -> Frac {
        Frac {
            num: num.into(),
            den: den.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    M,
    Cm,
    Mm,
    Ft,
    In,
    FootMark,
    InchMark,
}

impl Unit {
    /// The unit `s` starts with, and what follows it.
    fn read(s: &str) -> Option<(Unit, &str)> {
        [
            ("mm", Unit::Mm),
            ("cm", Unit::Cm),
            ("m", Unit::M),
            ("ft", Unit::Ft),
            ("in", Unit::In),
            ("'", Unit::FootMark),
            ("\"", Unit::InchMark),
        ]
        .into_iter()
        .find_map(|(name, unit)| Some((unit, s.strip_prefix(name)?)))
    }

    fn metres(self) -> (i64, i64) {
        match self {
            Unit::M => (1, 1),
            Unit::Cm => (1, 100),
            Unit::Mm => (1, 1000),
            Unit::Ft | Unit::FootMark => (12 * INCH.0, INCH.1),
            Unit::In | Unit::InchMark => INCH,
        }
    }

    fn spelling(self) -> Spelling {
        match self {
            Unit::M => Spelling::M,
            Unit::Cm => Spelling::Cm,
            Unit::Mm => Spelling::Mm,
            Unit::Ft => Spelling::Ft,
            Unit::In => Spelling::In,
            Unit::FootMark | Unit::InchMark => Spelling::Marks,
        }
    }
}

/// A number as written before a unit: `12`, `3.5`, `1/16` or `6 1/2`.
struct Quantity<'a> {
    value: Frac,
    /// plain digits: the only form feet may have when inches follow
    whole: bool,
    /// a whole number and a fraction: the form of inches alone
    mixed: bool,
    rest: &'a str,
}

/// The digits `s` starts with, and what follows them. None when there are none.
fn digits(s: &str) -> Option<(&str, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

fn integer(digits: &str) -> Result<i128, UnitError> {
    digits.parse().map_err(|_| UnitError::Syntax)
}

/// The fraction `s` starts with, as numerator and denominator, and what follows it.
fn fraction(s: &str) -> Option<(&str, &str, &str)> {
    let (num, rest) = digits(s)?;
    let (den, rest) = digits(rest.strip_prefix('/')?)?;
    Some((num, den, rest))
}

/// `int.decimals`, exactly up to 34 digits, which leaves room in an `i128` for the unit; decimals beyond those are
/// rounded off.
fn decimal_value(int: &str, decimals: &str) -> Option<Frac> {
    let int = int.trim_start_matches('0');
    let kept = decimals.len().min(34usize.saturating_sub(int.len()));
    let (decimals, dropped) = decimals.split_at(kept);
    let up = i128::from(dropped.starts_with(|c| c >= '5'));
    // A leading zero, for a number that has no other digit left.
    let num = format!("0{int}{decimals}").parse::<i128>().ok()?;
    Frac::new(
        num.checked_add(up)?,
        10i128.checked_pow(u32::try_from(kept).ok()?)?,
    )
}

fn quantity(s: &str) -> Result<Quantity<'_>, UnitError> {
    if let Some((num, den, rest)) = fraction(s) {
        return Ok(Quantity {
            value: Frac::new(integer(num)?, integer(den)?).ok_or(UnitError::Syntax)?,
            whole: false,
            mixed: false,
            rest,
        });
    }
    let (int, rest) = digits(s).ok_or(UnitError::Syntax)?;
    if let Some((decimals, rest)) = rest.strip_prefix('.').and_then(digits) {
        return Ok(Quantity {
            value: decimal_value(int, decimals).ok_or(UnitError::Syntax)?,
            whole: false,
            mixed: false,
            rest,
        });
    }
    let whole = Frac {
        num: integer(int)?,
        den: 1,
    };
    let after = rest.trim_start_matches(' ');
    if let Some((num, den, end)) = fraction(after).filter(|_| after.len() < rest.len()) {
        let (num, den) = (integer(num)?, integer(den)?);
        // `6 3/2in` is a slip, not a way to write seven and a half.
        if num >= den {
            return Err(UnitError::Syntax);
        }
        return Ok(Quantity {
            value: Frac::new(num, den)
                .and_then(|f| f.plus(whole))
                .ok_or(UnitError::Syntax)?,
            whole: false,
            mixed: true,
            rest: end,
        });
    }
    Ok(Quantity {
        value: whole,
        whole: true,
        mixed: false,
        rest,
    })
}

/// The unit directly after a number, and what follows it; otherwise why there is none.
fn unit_after(s: &str) -> Result<(Unit, &str), UnitError> {
    if s.is_empty() {
        return Err(UnitError::Missing);
    }
    if let Some(found) = Unit::read(s) {
        return Ok(found);
    }
    let word = s.trim_start();
    match Unit::read(word) {
        Some((_, rest))
            if word.len() < s.len() && !rest.starts_with(|c: char| c.is_alphanumeric()) =>
        {
            Err(UnitError::Space)
        }
        _ => Err(UnitError::Syntax),
    }
}

/// Values this large (or not finite) are no size of a building: they print as plain numbers, not as a dimension.
const PRINT_MAX: f64 = 1.0e12;

fn printable(x: f64) -> bool {
    x.abs() < PRINT_MAX
}

impl LengthFormat {
    /// `round_mm` as whole millimetres; a value that is no rounding step counts as 1.
    fn step_mm(&self) -> u32 {
        if self.round_mm.is_finite() && self.round_mm >= 1.0 {
            self.round_mm.round().min(1.0e6) as u32
        } else {
            1
        }
    }

    /// `inch_den`; a value that is not a power of two up to 64 counts as 16, the default of 8.1.
    fn den(&self) -> u32 {
        if self.inch_den.is_power_of_two() && self.inch_den <= 64 {
            self.inch_den
        } else {
            16
        }
    }

    /// The display quantum `q` in metres (13.7): what one step of `quanta` is worth.
    pub fn quantum(&self) -> f64 {
        match self.system {
            UnitSystem::Metric => f64::from(self.step_mm()) / 1000.0,
            UnitSystem::Imperial => 0.0254 / f64::from(self.den()),
        }
    }

    /// The length as a whole number of quanta, `floor((|L| + T_ON) / q + 1/2)` with the sign of `L`. Section 13.7.
    pub fn quanta(&self, metres: f64) -> i64 {
        let n = ((metres.abs() + T_ON) / self.quantum() + 0.5).floor() as i64;
        if metres < 0.0 {
            -n
        } else {
            n
        }
    }

    /// The text of `n` quanta: what `format_length` prints for a length that rounds to `n`. A dimension chain closes by
    /// moving whole quanta (13.7) and prints the result with this.
    pub fn print_quanta(&self, n: i64) -> String {
        let minus = if n < 0 { "-" } else { "" };
        let size = match self.system {
            UnitSystem::Metric if self.metric_m => self.metres_text(n),
            UnitSystem::Metric => self.millimetres(n).to_string(),
            UnitSystem::Imperial => self.feet_text(n, self.feet_zero && n != 0),
        };
        format!("{minus}{size}")
    }

    fn millimetres(&self, n: i64) -> u128 {
        u128::from(n.unsigned_abs()) * u128::from(self.step_mm())
    }

    /// The magnitude of `n` metric quanta in metres with three decimals.
    fn metres_text(&self, n: i64) -> String {
        let mm = self.millimetres(n);
        format!("{}.{:03}", mm / 1000, mm % 1000)
    }

    /// The magnitude of `n` imperial quanta. Feet are printed when there are any, or when `zero_feet` asks for `0'-`.
    fn feet_text(&self, n: i64, zero_feet: bool) -> String {
        let (n, den) = (n.unsigned_abs(), u64::from(self.den()));
        let (feet, rest) = (n / (12 * den), n % (12 * den));
        let (inches, part) = (rest / den, rest % den);
        // `den` is a power of two and `part` is below it, so the common factor is the lowest set bit of `part`.
        let shift = if part == 0 { 0 } else { part.trailing_zeros() };
        let part_text = format!("{}/{}", part >> shift, den >> shift);
        let show_feet = feet > 0 || zero_feet;
        let inch_text = match (part > 0, inches > 0 || show_feet) {
            (false, _) => inches.to_string(),
            (true, true) => format!("{inches} {part_text}"),
            (true, false) => part_text,
        };
        if show_feet {
            format!("{feet}'-{inch_text}\"")
        } else {
            format!("{inch_text}\"")
        }
    }

    fn length_text(&self, metres: f64) -> String {
        if printable(metres) {
            self.print_quanta(self.quanta(metres))
        } else {
            metres.to_string()
        }
    }

    fn elev_text(&self, metres: f64) -> String {
        if !printable(metres) {
            return metres.to_string();
        }
        let n = self.quanta(metres);
        let (zero, size) = match self.system {
            UnitSystem::Metric => ("±", self.metres_text(n)),
            UnitSystem::Imperial => ("", self.feet_text(n, true)),
        };
        let sign = match n {
            0 => zero,
            1.. => "+",
            _ => "-",
        };
        format!("{sign}{size}")
    }

    fn area_text(&self, square_metres: f64) -> String {
        match self.system {
            UnitSystem::Metric => format!("{} m²", decimal(square_metres, 2, false)),
            UnitSystem::Imperial => {
                format!("{} sq ft", decimal(square_metres / SQUARE_FOOT, 1, false))
            }
        }
    }
}

/// 1 ft² = 0.3048² m², exactly.
const SQUARE_FOOT: f64 = 0.09290304;

/// `x` with `places` decimals, its magnitude rounded half up with the allowance of 2.2. `trim` drops trailing zeros.
fn decimal(x: f64, places: u32, trim: bool) -> String {
    if !printable(x) {
        return x.to_string();
    }
    let unit = 10u64.pow(places);
    let scaled = x.abs() * unit as f64;
    let n = round_tie(scaled) as u64;
    let minus = if x < 0.0 && n > 0 { "-" } else { "" };
    let width = places as usize;
    let text = format!("{minus}{}.{:0width$}", n / unit, n % unit);
    if trim {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// The text in the primary format, then the secondary one in brackets when there is one.
fn dual(units: &UnitPolicy, text: impl Fn(&LengthFormat) -> String) -> String {
    let primary = text(&units.primary);
    match &units.secondary {
        Some(second) => format!("{primary} [{}]", text(second)),
        None => primary,
    }
}

/// Prints a length in metres for a unit policy, rounded by `N = floor((|L| + T_ON) / q + 1/2)`: integer millimetres or
/// metres with three decimals, or `12'-6 1/2"`; with a secondary format, that value follows in brackets. The imperial
/// forms are exactly what the lexer reads back. Sections 13.7 and 13.9.
pub fn format_length(metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| f.length_text(metres))
}

/// A length in the message of a diagnostic, in metres with its unit: `2.90 m` with two places. A message is not a
/// drawing, whose lengths `format_length` prints by its unit policy: it names one length with the unit beside it (7.3).
pub fn message_metres(metres: f64, places: u32) -> String {
    format!("{} m", decimal(metres, places, false))
}

/// A small length in the message of a diagnostic, in millimetres with one decimal: `168.8 mm`.
pub fn message_millimetres(metres: f64) -> String {
    format!("{} mm", decimal(metres * 1000.0, 1, false))
}

/// Prints an area in square metres: metric areas in square metres with two decimals, imperial areas in square feet with
/// one decimal (`12.35 m²`, `132.9 sq ft`). The unit is part of the text, because only the formatter knows which one a
/// sheet uses. Section 13.9.
pub fn format_area(square_metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| f.area_text(square_metres))
}

/// Prints an elevation in metres above the project datum: metric elevations in metres with a sign and three decimals
/// (`+2.700`, `±0.000`), imperial ones as signed lengths with feet always printed (`+9'-6"`, zero is `0'-0"`).
/// Section 13.9.
pub fn format_elev(metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| f.elev_text(metres))
}

/// Prints a slope given as rise over run: `9:12` (rise in 12, up to two decimals), degrees with one decimal (`36.9°`),
/// or percent (up to one decimal, `8.3%`), as `UnitPolicy.slope` says. Section 13.9.
pub fn format_slope(rise_over_run: f64, units: &UnitPolicy) -> String {
    match units.slope {
        SlopeFormat::Ratio12 => format!("{}:12", decimal(rise_over_run * 12.0, 2, true)),
        SlopeFormat::Degrees => {
            let angle = atan(rise_over_run.abs()).copysign(rise_over_run);
            format!("{}°", decimal(angle.to_degrees(), 1, false))
        }
        SlopeFormat::Percent => format!("{}%", decimal(rise_over_run * 100.0, 1, true)),
    }
}

/// The arc tangent of `x >= 0`. This crate depends on `serde` alone (15.1), so `libm` is out of reach, and the `atan` of
/// the standard library differs between platforms. This one uses only operations IEEE 754 rounds exactly.
fn atan(x: f64) -> f64 {
    if x > 1.0 {
        return FRAC_PI_2 - atan(1.0 / x);
    }
    // atan x = 2 atan(x / (1 + √(1 + x²))): three times brings the argument below 0.0985.
    let mut t = x;
    for _ in 0..3 {
        t /= 1.0 + (1.0 + t * t).sqrt();
    }
    // t − t³/3 + t⁵/5 − …, by Horner's rule; the first term left out is below 1e-19.
    let series = (0..9)
        .rev()
        .fold(0.0, |sum, k| 1.0 / f64::from(2 * k + 1) - t * t * sum);
    8.0 * t * series
}

// ---- Tie-safe integer conversions (2.2) ----
//
// In each, `e = 1e-9 · max(1, |x|)`, so that a quotient that is a whole number in exact arithmetic counts as that whole
// number however the two lengths were typed: `floor(60cm / 20cm)` is 3.
//
// `e` stops growing at a quarter (`|x|` of 2.5e8). Left to grow, it would reach a half at 5e8, where `round` of a whole
// number would give the next one.
//
// `x` is split into a whole number and a fraction first, both exact, so that no sum is rounded to a neighbouring whole
// number when `x` is large.

fn allowance(x: f64) -> f64 {
    (1.0e-9 * x.abs().max(1.0)).min(0.25)
}

/// `x` rounded down, plus one when `up(fraction, e)` says so.
fn whole(x: f64, up: fn(f64, f64) -> bool) -> f64 {
    let below = x.floor();
    if up(x - below, allowance(x)) {
        below + 1.0
    } else {
        below
    }
}

fn floor_tie(x: f64) -> f64 {
    whole(x, |fraction, e| fraction + e >= 1.0)
}

fn ceil_tie(x: f64) -> f64 {
    whole(x, |fraction, e| fraction - e > 0.0)
}

fn round_tie(x: f64) -> f64 {
    whole(x, |fraction, e| fraction + e >= 0.5)
}

/// `count(x / |step|)` steps; adding zero turns −0 into 0.
fn whole_steps(x: f64, step: f64, count: fn(f64) -> f64) -> f64 {
    let step = step.abs();
    count(x / step) * step + 0.0
}

/// `floor(x)`: the floor of `x + e`. Section 2.2. Out of the range of `i64` this and its two siblings give the nearest
/// end of it, and 0 for NaN; a caller that divides checks the divisor first.
pub fn floor_int(x: f64) -> i64 {
    floor_tie(x) as i64
}

/// `ceil(x)`: the ceiling of `x − e`. Section 2.2.
pub fn ceil_int(x: f64) -> i64 {
    ceil_tie(x) as i64
}

/// `round(x)`: rounds half up after adding `e`. Section 2.2.
pub fn round_int(x: f64) -> i64 {
    round_tie(x) as i64
}

/// `floor(x, step)`: `x` rounded down to a multiple of `step`, with the allowance applied to `x / step`. Sections 2.2
/// and 9.3. The sign of `step` does not matter; a zero step has no multiples and gives NaN, here and in the next three.
pub fn floor_step(x: f64, step: f64) -> f64 {
    whole_steps(x, step, floor_tie)
}

/// `ceil(x, step)`: `x` rounded up to a multiple of `step`, with the allowance applied to `x / step`. Sections 2.2 and
/// 9.3.
pub fn ceil_step(x: f64, step: f64) -> f64 {
    whole_steps(x, step, ceil_tie)
}

/// `round(x, step)`: `x` rounded to the nearest multiple of `step`, with the allowance applied to `x / step`. Sections
/// 2.2 and 9.3.
pub fn round_step(x: f64, step: f64) -> f64 {
    whole_steps(x, step, round_tie)
}

/// `mod(a, b)`, with the allowance applied to `a / b`: exactly 0 when the quotient counts as whole, and otherwise what
/// is left above the multiple of `b` below, with the sign of `b`. Sections 2.2 and 9.3.
pub fn mod_step(a: f64, b: f64) -> f64 {
    let q = a / b;
    if (q - q.round()).abs() <= allowance(q) {
        0.0
    } else {
        a - b * q.floor()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_are_exact_rationals() {
        assert_eq!(
            LenLit::inches(1, 1),
            LenLit {
                num: 127,
                den: 5000,
                spelling: Spelling::In
            }
        );
        assert_eq!(LenLit::inches(1, 1).metres(), 0.0254);
        assert_eq!(LenLit::feet_inches(12, 6).metres(), 3.81);
        assert_eq!(
            LenLit::mm(50),
            LenLit {
                num: 1,
                den: 20,
                spelling: Spelling::Mm
            }
        );
        assert_eq!(
            LenLit::new(1, -2, Spelling::M),
            LenLit {
                num: -1,
                den: 2,
                spelling: Spelling::M
            }
        );
        assert_eq!(LenLit::new(0, 5, Spelling::M), LenLit::ZERO);
    }

    /// `LenLit`'s fields are public, so `metres` must take whatever they hold.
    #[test]
    fn metres_takes_any_fields() {
        let metres = |num, den| {
            LenLit {
                num,
                den,
                spelling: Spelling::M,
            }
            .metres()
        };
        let big = (1i64 << 53) + 1;
        assert_eq!(metres(i64::MIN, 1), -(2f64.powi(63)));
        assert_eq!(metres(i64::MIN, i64::MIN), 1.0);
        assert_eq!(metres(i64::MAX, i64::MIN), -1.0);
        assert_eq!(metres(1, i64::MIN), -(0.5f64.powi(63)));
        assert_eq!(metres(big, -big), -1.0);
        assert_eq!(metres(0, i64::MAX), 0.0);
        assert_eq!(metres(big, 0), f64::INFINITY);
        assert_eq!(metres(-big, 0), f64::NEG_INFINITY);
        assert!(metres(0, 0).is_nan());
        // Halfway between two `f64`s goes to the even one, and a hair above halfway goes up.
        assert_eq!(metres(big, 1), 2f64.powi(53));
        assert_eq!(metres(big + 2, 1), 2f64.powi(53) + 4.0);
        assert_eq!(metres(2 * big + 1, 2), 2f64.powi(53) + 2.0);
    }

    #[test]
    fn literals_at_the_ends_of_i64_do_not_overflow() {
        let min = LenLit::new(i64::MIN, 1, Spelling::M);
        assert_eq!((min.num, min.den), (i64::MIN, 1));
        let flipped = LenLit::new(i64::MIN, -1, Spelling::M);
        assert_eq!((flipped.num, flipped.den), (i64::MAX, 1));
        let one = LenLit::new(i64::MIN, i64::MIN, Spelling::M);
        assert_eq!((one.num, one.den), (1, 1));
    }

    /// The host's own `atan` is good to a unit or so in the last place, which is all this needs.
    #[test]
    fn atan_agrees_with_the_standard_library() {
        for i in 0..=4000 {
            let x = f64::from(i) * 0.0025;
            assert!((atan(x) - x.atan()).abs() < 1e-15, "atan({x})");
        }
        assert_eq!(atan(0.0), 0.0);
        assert_eq!(atan(f64::INFINITY), FRAC_PI_2);
        assert!(atan(f64::NAN).is_nan());
    }

    #[test]
    fn the_allowance_follows_2_2_and_stops_at_a_quarter() {
        assert_eq!(allowance(0.0), 1e-9);
        assert_eq!(allowance(-1.0), 1e-9);
        assert_eq!(allowance(1000.0), 1e-9 * 1000.0);
        assert_eq!(allowance(2e6), 1e-9 * 2e6);
        assert_eq!(allowance(-2e8), 1e-9 * 2e8);
        for x in [2.5e8, 5e8, 1e15, f64::INFINITY] {
            assert_eq!(allowance(x), 0.25);
        }
    }

    /// Every fraction up to 60/60 under every small limit, against a search through all fractions that fit.
    #[test]
    fn nearest_is_the_best_of_all_that_fit() {
        for max in 1..=12i128 {
            for (num, den) in (0..=60).flat_map(|n| (1..=60).map(move |d| (n, d))) {
                let got = Frac::new(num, den).unwrap().nearest_within(max);
                if num / den > max {
                    assert!(got.is_none(), "{num}/{den} within {max}");
                    continue;
                }
                let got = got.unwrap();
                assert!((0..=max).contains(&got.num) && (1..=max).contains(&got.den));
                // |num/den - p/q| over the common `den`, as a numerator and a denominator.
                let apart = |p: i128, q: i128| ((num * q - p * den).abs(), q);
                let best = apart(got.num, got.den);
                for (p, q) in (0..=max).flat_map(|p| (1..=max).map(move |q| (p, q))) {
                    let other = apart(p, q);
                    assert!(
                        best.0 * other.1 <= other.0 * best.1,
                        "{num}/{den} within {max}: {p}/{q} beats {}/{}",
                        got.num,
                        got.den
                    );
                }
            }
        }
    }

    #[test]
    fn nearest_at_its_limits() {
        const MAX: i128 = i64::MAX as i128;
        for (num, den, want) in [
            (0, 1, Some((0, 1))),
            (MAX, 1, Some((i64::MAX, 1))),
            (1, MAX, Some((1, i64::MAX))),
            // half a metre beyond the last whole number still rounds to it; one metre does not
            (2 * MAX + 1, 2, Some((i64::MAX, 1))),
            (MAX + 1, 1, None),
            (1, 0, None),
            // the smallest fraction is 1/MAX, and half of it is the border to zero
            (3, 4 * MAX, Some((1, i64::MAX))),
            (1, 4 * MAX, Some((0, 1))),
            // just under and just over one half
            (5 * MAX, 10 * MAX + 1, Some((1, 2))),
        ] {
            let got = Frac::new(num, den).and_then(Frac::nearest);
            assert_eq!(got, want, "{num}/{den}");
        }
    }
}
