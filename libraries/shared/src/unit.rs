use core::fmt::{self, Debug, Display};

/// Unit suffix with a long name and a short symbol, for example `bytes` and `B`.
pub struct Suffix {
    /// Long name of the unit, in lowercase.
    pub name: &'static str,
    /// Short symbol of the unit.
    pub symbol: &'static str,
}

/// SI prefix as `(exponent, name, symbol)`. The prefix multiplies the unit by 10 to the power of
/// `exponent`.
pub type PrefixTuple = (i32, &'static str, &'static str);

/// Suffix of the byte unit. The name is `bytes` and the symbol is `B`.
pub const BYTES_SUFFIX: Suffix = Suffix {
    name: "bytes",
    symbol: "B",
};

/// SI prefixes that are powers of 1,000, largest first. The prefixes between two powers of
/// 1,000 (deca, hecto, deci, centi) are not listed, so a size below 1,000 bytes prints in
/// plain bytes.
const PREFIXES: &[PrefixTuple] = &[
    (30, "quetta", "Q"),
    (27, "ronna", "R"),
    (24, "yotta", "Y"),
    (21, "zetta", "Z"),
    (18, "exa", "E"),
    (15, "peta", "P"),
    (12, "tera", "T"),
    (9, "giga", "G"),
    (6, "mega", "M"),
    (3, "kilo", "k"),
    (0, "", ""),
    (-3, "milli", "m"),
    (-6, "micro", "µ"),
    (-9, "nano", "n"),
    (-12, "pico", "p"),
    (-15, "femto", "f"),
    (-18, "atto", "a"),
    (-21, "zepto", "z"),
    (-24, "yocto", "y"),
    (-27, "ronto", "r"),
    (-30, "quecto", "q"),
];

/// Value with an SI prefix and a unit suffix, ready to display.
///
/// The [`core::fmt::Display`] implementation prints the value scaled by the prefix, followed by the
/// prefix symbol and the suffix.
pub struct Unit<'a, T> {
    /// Unscaled value.
    pub value: T,
    /// SI prefix that the formatter uses.
    pub prefix: PrefixTuple,
    /// Unit suffix, for example `m` or `Hz`.
    pub suffix: &'a str,
}

/// Exact power of ten for prefix exponents. Multiplication is exact for the
/// prefix range, and one division rounds to the nearest double, unlike a
/// libm `powi`, which can shift a boundary comparison such as `0.001`.
fn power_of_ten(exponent: i32) -> f64 {
    let mut result = 1.0;

    for _ in 0..exponent.unsigned_abs() {
        result *= 10.0;
    }

    if exponent < 0 { 1.0 / result } else { result }
}

fn get_prefix<T>(value: T) -> PrefixTuple
where
    T: Copy + PartialOrd + TryInto<f64>,
{
    let target_value: f64 = value.try_into().ok().unwrap_or(0.0).abs();

    // Find the largest prefix where the value is >= prefix_value
    for &prefix @ (exponent, _, _) in PREFIXES {
        let prefix_value: f64 = power_of_ten(exponent);

        if target_value >= prefix_value {
            return prefix;
        }
    }

    // Default to base unit if no prefix matches
    (0, "", "")
}

impl<'a, T> Unit<'a, T>
where
    T: Copy + PartialOrd + TryInto<f64>,
{
    /// Create a value and select its prefix.
    ///
    /// The prefix is the largest SI prefix that is not larger than the absolute value. A value that
    /// cannot convert to `f64`, a value of zero and a value smaller than 1e-30 use no prefix.
    pub fn new(value: T, suffix: &'a str) -> Self {
        let prefix = get_prefix(value);
        Self {
            value,
            prefix,
            suffix,
        }
    }

    /// Create a value with a prefix that the caller chooses.
    pub fn with_custom_prefix(value: T, prefix: PrefixTuple, suffix: &'a str) -> Self {
        Self {
            value,
            prefix,
            suffix,
        }
    }

    /// Return the prefix.
    pub fn get_prefix(&self) -> PrefixTuple {
        self.prefix
    }

    /// Write the scaled value, the prefix symbol and the suffix to `fmt`.
    ///
    /// The output has no decimal digits if the scaled value is a whole number. Otherwise it has two
    /// decimal digits. A value that cannot convert to `f64` prints as 0.
    pub fn format(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (exponent, _, symbol) = self.prefix;

        let scaled_value: f64 = self.value.try_into().ok().unwrap_or(0.0) / power_of_ten(exponent);

        // Check if the value has a fractional part
        if scaled_value % 1.0 == 0.0 {
            write!(fmt, "{} {}{}", scaled_value, symbol, self.suffix)
        } else {
            write!(fmt, "{:.2} {}{}", scaled_value, symbol, self.suffix)
        }
    }

    /// Write the scaled value, the prefix name and the suffix to `fmt`.
    ///
    /// The rules for decimal digits are the same as for [`Unit::format`].
    pub fn format_full_name(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (exponent, name, _) = self.prefix;

        let scaled_value: f64 = self.value.try_into().ok().unwrap_or(0.0) / power_of_ten(exponent);

        // Check if the value has a fractional part
        if scaled_value % 1.0 == 0.0 {
            write!(fmt, "{} {}{}", scaled_value, name, self.suffix)
        } else {
            write!(fmt, "{:.2} {}{}", scaled_value, name, self.suffix)
        }
    }
}

impl<T> Debug for Unit<'_, T>
where
    T: Debug,
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Unit")
            .field("value", &self.value)
            .field("suffix", &self.suffix)
            .finish()
    }
}

impl<T> Display for Unit<'_, T>
where
    T: Display + Copy + PartialOrd + TryInto<f64>,
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.format(formatter)
    }
}

/// Unsigned value with an SI prefix and a unit suffix.
///
/// Display prints exact multiples without decimals. Other values round to two decimal
/// places, with ties rounded to even. Rounding does not change the selected prefix.
pub struct IntegerUnit<'a> {
    value: u64,
    divisor: u64,
    symbol: &'static str,
    suffix: &'a str,
}

impl<'a> IntegerUnit<'a> {
    /// Select the largest SI prefix that does not exceed the value.
    pub fn new(value: u64, suffix: &'a str) -> Self {
        Self::with_prefixes(value, PREFIXES, suffix)
    }

    /// Select the first prefix whose power of ten does not exceed the value.
    ///
    /// List prefixes from largest to smallest to choose the largest one that fits.
    /// Exponents outside 0 through 19 are skipped. If no prefix fits, use the base unit.
    pub fn with_prefixes(value: u64, prefixes: &[PrefixTuple], suffix: &'a str) -> Self {
        for &(exponent, _, symbol) in prefixes {
            if let Ok(exponent) = u32::try_from(exponent)
                && let Some(divisor) = 10_u64.checked_pow(exponent)
                && value >= divisor
            {
                return Self {
                    value,
                    divisor,
                    symbol,
                    suffix,
                };
            }
        }

        Self {
            value,
            divisor: 1,
            symbol: "",
            suffix,
        }
    }
}

impl Display for IntegerUnit<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            value,
            divisor,
            symbol,
            suffix,
        } = *self;
        let whole = value / divisor;
        let remainder = value % divisor;
        if remainder == 0 {
            return write!(formatter, "{whole} {symbol}{suffix}");
        }

        let hundredths = if divisor == 10 {
            remainder * 10
        } else {
            // Divide by the size of one hundredth to avoid overflowing remainder * 100.
            let hundredth = divisor / 100;
            let fraction = remainder / hundredth;
            let excess = (remainder % hundredth) * 2;
            fraction + u64::from(excess > hundredth || (excess == hundredth && fraction % 2 == 1))
        };
        let whole = whole + hundredths / 100;
        let hundredths = hundredths % 100;
        write!(formatter, "{whole}.{hundredths:02} {symbol}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::format;

    use super::*;

    #[test]
    fn integer_unit_formats_zero_and_the_largest_value() {
        assert_eq!(format!("{}", IntegerUnit::new(0, "B")), "0 B");
        assert_eq!(format!("{}", IntegerUnit::new(u64::MAX, "B")), "18.45 EB");
    }

    #[test]
    fn integer_unit_selects_prefixes_before_rounding() {
        for (threshold, below, at) in [
            (1_000, "999 B", "1 kB"),
            (1_000_000, "1000.00 kB", "1 MB"),
            (1_000_000_000, "1000.00 MB", "1 GB"),
            (1_000_000_000_000, "1000.00 GB", "1 TB"),
            (1_000_000_000_000_000, "1000.00 TB", "1 PB"),
            (1_000_000_000_000_000_000, "1000.00 PB", "1 EB"),
        ] {
            assert_eq!(format!("{}", IntegerUnit::new(threshold - 1, "B")), below);
            assert_eq!(format!("{}", IntegerUnit::new(threshold, "B")), at);
        }
    }

    #[test]
    fn integer_unit_rounds_to_nearest_even_at_a_tie() {
        for (value, expected) in [
            (1_000, "1 kB"),
            (1_001, "1.00 kB"),
            (1_014, "1.01 kB"),
            (1_015, "1.02 kB"),
            (1_025, "1.02 kB"),
            (1_026, "1.03 kB"),
            (1_995, "2.00 kB"),
        ] {
            assert_eq!(format!("{}", IntegerUnit::new(value, "B")), expected);
        }
    }

    #[test]
    fn byte_sizes_below_1000_print_in_plain_bytes() {
        for (value, expected) in [
            (0, "0 bytes"),
            (26, "26 bytes"),
            (999, "999 bytes"),
            (1_000, "1 kbytes"),
            (1_023, "1.02 kbytes"),
            (1_024, "1.02 kbytes"),
            (5_000_000_000_u64, "5 Gbytes"),
        ] {
            let unit = Unit::new(value as f32, BYTES_SUFFIX.name);
            assert_eq!(format!("{}", unit), expected);
        }
    }

    #[test]
    fn integer_byte_sizes_below_1000_print_in_plain_bytes() {
        for (value, expected) in [
            (0, "0 B"),
            (26, "26 B"),
            (999, "999 B"),
            (1_000, "1 kB"),
            (1_023, "1.02 kB"),
            (1_024, "1.02 kB"),
            (5_000_000_000_u64, "5 GB"),
        ] {
            assert_eq!(format!("{}", IntegerUnit::new(value, "B")), expected);
        }
    }

    #[test]
    fn integer_unit_can_restrict_prefix_selection() {
        const PREFIXES: &[PrefixTuple] = &[(6, "mega", "M"), (3, "kilo", "k")];

        assert_eq!(
            format!("{}", IntegerUnit::with_prefixes(999, PREFIXES, "B")),
            "999 B"
        );
        assert_eq!(
            format!(
                "{}",
                IntegerUnit::with_prefixes(1_000_000_000, PREFIXES, "B")
            ),
            "1000 MB"
        );
    }

    #[test]
    fn test_unit_new() {
        let unit = Unit::new(1000.0, "m");
        assert_eq!(unit.value, 1000.0);
        assert_eq!(unit.suffix, "m");
    }

    #[test]
    fn test_get_prefix_base() {
        let prefix = get_prefix(1.0);
        assert_eq!(prefix, (0, "", ""));
    }

    #[test]
    fn test_get_prefix_kilo() {
        let prefix = get_prefix(1000.0);
        assert_eq!(prefix, (3, "kilo", "k"));
    }

    #[test]
    fn test_get_prefix_mega() {
        let prefix = get_prefix(1_000_000.0);
        assert_eq!(prefix, (6, "mega", "M"));
    }

    #[test]
    fn test_get_prefix_giga() {
        let prefix = get_prefix(1_000_000_000.0);
        assert_eq!(prefix, (9, "giga", "G"));
    }

    #[test]
    fn test_get_prefix_milli() {
        let prefix = get_prefix(0.001);
        assert_eq!(prefix, (-3, "milli", "m"));
    }

    #[test]
    fn test_get_prefix_micro() {
        let prefix = get_prefix(0.000001);
        assert_eq!(prefix, (-6, "micro", "µ"));
    }

    #[test]
    fn test_get_prefix_nano() {
        let prefix = get_prefix(0.000000001);
        assert_eq!(prefix, (-9, "nano", "n"));
    }

    #[test]
    fn test_unit_format() {
        let unit = Unit::new(1500.0, "m");
        assert_eq!(format!("{}", unit), "1.50 km");
    }

    #[test]
    fn test_unit_format_base() {
        let unit = Unit::new(5.0, "g");
        assert_eq!(format!("{}", unit), "5 g");
    }

    #[test]
    fn test_unit_format_milli() {
        let unit = Unit::new(0.005, "A");
        assert_eq!(format!("{}", unit), "5 mA");
    }

    #[test]
    fn test_unit_format_mega() {
        let unit = Unit::new(2_500_000.0, "B");
        assert_eq!(format!("{}", unit), "2.50 MB");
    }

    #[test]
    fn test_unit_debug() {
        let unit = Unit::new(42.0, "Hz");
        let debug_str = format!("{:?}", unit);
        assert!(debug_str.contains("value"));
        assert!(debug_str.contains("suffix"));
    }

    #[test]
    fn test_get_prefix_tera() {
        let prefix = get_prefix(1_000_000_000_000.0);
        assert_eq!(prefix, (12, "tera", "T"));
    }

    #[test]
    fn test_get_prefix_pico() {
        let prefix = get_prefix(0.000000000001);
        assert_eq!(prefix, (-12, "pico", "p"));
    }

    #[test]
    fn test_unit_format_small_value() {
        let unit = Unit::new(0.0000025, "F");
        assert_eq!(format!("{}", unit), "2.50 µF");
    }

    #[test]
    fn test_unit_format_large_value() {
        let unit = Unit::new(5_000_000_000.0, "Hz");
        assert_eq!(format!("{}", unit), "5 GHz");
    }
}
