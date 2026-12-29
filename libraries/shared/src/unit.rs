use core::fmt::{self, Display};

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
}
