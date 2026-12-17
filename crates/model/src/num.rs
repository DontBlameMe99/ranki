const EXP_MASK: u32 = 0x7f80_0000;
const MANTISSA_MASK: u32 = 0x007f_ffff;
const IMPLICIT_BIT: u32 = 0x0080_0000;
const DOUBLE_MANTISSA_MASK: u64 = 0x000f_ffff_ffff_ffff;
const DOUBLE_IMPLICIT_BIT: u32 = 0x0100_0000;
const SIGN_BIT: u32 = 0x8000_0000;

pub const SECONDS_PER_DAY: u32 = 86_400;

const fn f32_bits_from_u32(value: u32) -> u32 {
    if value == 0 {
        return 0;
    }
    let msb = 31_u32.saturating_sub(value.leading_zeros());
    let mut exponent = 127_u32.saturating_add(msb);
    let mantissa = if msb <= 23 {
        value.wrapping_shl(23_u32.saturating_sub(msb)) & MANTISSA_MASK
    } else {
        let shift = msb.saturating_sub(23);
        let half = 1_u32.wrapping_shl(shift.saturating_sub(1));
        let discarded = value & 1_u32.wrapping_shl(shift).saturating_sub(1);
        let mut mantissa = value >> shift;
        if discarded > half || (discarded == half && (mantissa & 1) == 1) {
            mantissa = mantissa.saturating_add(1);
        }
        if mantissa == DOUBLE_IMPLICIT_BIT {
            mantissa >>= 1;
            exponent = exponent.saturating_add(1);
        }
        mantissa & MANTISSA_MASK
    };
    exponent.wrapping_shl(23) | mantissa
}

#[must_use]
pub const fn f32_from_u32(value: u32) -> f32 {
    f32::from_bits(f32_bits_from_u32(value))
}

fn f32_bits_from_u64(value: u64) -> u32 {
    if value == 0 {
        return 0;
    }
    let msb = 63_u32.saturating_sub(value.leading_zeros());
    let mut exponent = 127_u32.saturating_add(msb);
    let mantissa = if msb <= 23 {
        let narrowed = u32::try_from(value).unwrap_or(u32::MAX);
        narrowed.wrapping_shl(23_u32.saturating_sub(msb)) & MANTISSA_MASK
    } else {
        let shift = msb.saturating_sub(23);
        let half = 1_u64.wrapping_shl(shift.saturating_sub(1));
        let discarded = value & 1_u64.wrapping_shl(shift).saturating_sub(1);
        let mut mantissa = u32::try_from(value >> shift).unwrap_or(u32::MAX);
        if discarded > half || (discarded == half && (mantissa & 1) == 1) {
            mantissa = mantissa.saturating_add(1);
        }
        if mantissa == DOUBLE_IMPLICIT_BIT {
            mantissa >>= 1;
            exponent = exponent.saturating_add(1);
        }
        mantissa & MANTISSA_MASK
    };
    exponent.wrapping_shl(23) | mantissa
}

#[must_use]
pub fn f32_from_u64(value: u64) -> f32 {
    f32::from_bits(f32_bits_from_u64(value))
}

#[must_use]
pub fn f32_from_usize(value: usize) -> f32 {
    let widened = u64::try_from(value).unwrap_or(u64::MAX);
    f32::from_bits(f32_bits_from_u64(widened))
}

fn f64_bits_from_u64(value: u64) -> u64 {
    if value == 0 {
        return 0;
    }
    let msb = 63_u32.saturating_sub(value.leading_zeros());
    let exponent = 1023_u64.saturating_add(u64::from(msb));
    let mantissa = if msb <= 52 {
        let shift = 52_u32.saturating_sub(msb);
        value.wrapping_shl(shift) & DOUBLE_MANTISSA_MASK
    } else {
        let shift = msb.saturating_sub(52);
        let half = 1_u64.wrapping_shl(shift.saturating_sub(1));
        let discarded = value & 1_u64.wrapping_shl(shift).saturating_sub(1);
        let mut mantissa = value >> shift;
        if discarded > half || (discarded == half && (mantissa & 1) == 1) {
            mantissa = mantissa.saturating_add(1);
        }
        if mantissa == 1_u64.wrapping_shl(53) {
            return exponent.saturating_add(1).wrapping_shl(52);
        }
        mantissa & DOUBLE_MANTISSA_MASK
    };
    exponent.wrapping_shl(52) | mantissa
}

#[must_use]
pub fn f64_from_usize(value: usize) -> f64 {
    let widened = u64::try_from(value).unwrap_or(u64::MAX);
    f64::from_bits(f64_bits_from_u64(widened))
}

#[must_use]
pub fn f32_from_i64(value: i64) -> f32 {
    let bits = f32_bits_from_u64(value.unsigned_abs());
    if value < 0 {
        f32::from_bits(bits | SIGN_BIT)
    } else {
        f32::from_bits(bits)
    }
}

#[must_use]
pub const fn f32_from_i32(value: i32) -> f32 {
    let bits = f32_bits_from_u32(value.unsigned_abs());
    if value < 0 {
        f32::from_bits(bits | SIGN_BIT)
    } else {
        f32::from_bits(bits)
    }
}

fn f32_from_f64_subnormal(sign: u32, unbiased: i32, fraction: u64) -> f32 {
    let shift_left = unbiased.saturating_add(97);
    if shift_left <= -64 {
        return f32::from_bits(sign);
    }
    let right = u32::try_from(shift_left.saturating_neg()).unwrap_or(64);
    if right >= 64 {
        return f32::from_bits(sign);
    }
    let significand = 1_u64.wrapping_shl(52) | fraction;
    let mask = 1_u64.wrapping_shl(right).saturating_sub(1);
    let discarded = significand & mask;
    let half = 1_u64.wrapping_shl(right.saturating_sub(1));
    let mut mantissa = significand >> right;
    if discarded > half || (discarded == half && (mantissa & 1) == 1) {
        mantissa = mantissa.saturating_add(1);
    }
    let encoded = u32::try_from(mantissa).unwrap_or(MANTISSA_MASK);
    if encoded >= IMPLICIT_BIT {
        return f32::from_bits(sign | IMPLICIT_BIT);
    }
    f32::from_bits(sign | encoded)
}

#[must_use]
pub fn f32_from_f64(value: f64) -> f32 {
    let bits = value.to_bits();
    let sign = if bits >> 63 == 0 { 0 } else { SIGN_BIT };
    let raw_exponent = u32::try_from((bits >> 52) & 0x7ff).unwrap_or_default();
    let fraction = bits & DOUBLE_MANTISSA_MASK;
    if raw_exponent == 0x7ff {
        if fraction == 0 {
            return f32::from_bits(sign | EXP_MASK);
        }
        let payload = u32::try_from(fraction >> 29).unwrap_or_default();
        return f32::from_bits(sign | EXP_MASK | payload | 0x0040_0000);
    }
    if raw_exponent == 0 {
        return f32::from_bits(sign);
    }
    let unbiased = i32::try_from(raw_exponent)
        .unwrap_or(0)
        .saturating_sub(1023);
    let field = unbiased.saturating_add(127);
    if field >= 255 {
        return f32::from_bits(sign | EXP_MASK);
    }
    if field <= 0 {
        return f32_from_f64_subnormal(sign, unbiased, fraction);
    }
    let mut exponent = u32::try_from(field).unwrap_or(255);
    let discarded = fraction & 1_u64.wrapping_shl(29).saturating_sub(1);
    let half = 1_u64.wrapping_shl(28);
    let mut mantissa = u32::try_from(fraction >> 29).unwrap_or(0);
    let round_up =
        discarded > half || (discarded == half && (mantissa & 1) == 1);
    mantissa = mantissa.saturating_add(u32::from(round_up));
    if mantissa == IMPLICIT_BIT {
        mantissa = 0;
        exponent = exponent.saturating_add(1);
    }
    if exponent >= 255 {
        return f32::from_bits(sign | EXP_MASK);
    }
    f32::from_bits(
        sign | exponent.wrapping_shl(23) | (mantissa & MANTISSA_MASK),
    )
}

#[must_use]
pub fn f32_from_f64_finite(value: f64) -> Option<f32> {
    value.is_finite().then(|| f32_from_f64(value))
}

#[must_use]
pub fn i32_from_f32(value: f32) -> i32 {
    let bits = value.to_bits();
    let negative = bits >> 31 != 0;
    let exponent = (bits >> 23) & 0xff;
    let fraction = bits & MANTISSA_MASK;
    if exponent == 0xff {
        if fraction != 0 {
            return 0;
        }
        return if negative { i32::MIN } else { i32::MAX };
    }
    if exponent == 0 {
        return 0;
    }
    let unbiased = i32::try_from(exponent).unwrap_or(0).saturating_sub(127);
    if unbiased < 0 {
        return 0;
    }
    if unbiased >= 31 {
        return if negative { i32::MIN } else { i32::MAX };
    }
    let significand = IMPLICIT_BIT.saturating_add(fraction);
    let magnitude = if unbiased >= 23 {
        let shift = u32::try_from(unbiased.saturating_sub(23)).unwrap_or(31);
        significand.checked_shl(shift).unwrap_or(u32::MAX)
    } else {
        let shift = 23_u32.saturating_sub(u32::try_from(unbiased).unwrap_or(0));
        significand >> shift
    };
    if negative {
        if magnitude >= SIGN_BIT {
            i32::MIN
        } else {
            0_i32.saturating_sub(i32::try_from(magnitude).unwrap_or(i32::MAX))
        }
    } else {
        i32::try_from(magnitude.min(0x7fff_ffff)).unwrap_or(i32::MAX)
    }
}

#[must_use]
pub fn u32_from_f32_saturating(value: f32) -> u32 {
    let bits = value.to_bits();
    let negative = bits >> 31 != 0;
    let exponent = (bits >> 23) & 0xff;
    let fraction = bits & MANTISSA_MASK;
    if exponent == 0xff {
        if fraction != 0 || negative {
            return 0;
        }
        return u32::MAX;
    }
    if exponent == 0 || negative {
        return 0;
    }
    let unbiased = i32::try_from(exponent).unwrap_or(0).saturating_sub(127);
    if unbiased < 0 {
        return 0;
    }
    if unbiased >= 32 {
        return u32::MAX;
    }
    let significand = IMPLICIT_BIT.saturating_add(fraction);
    if unbiased >= 23 {
        let shift = u32::try_from(unbiased.saturating_sub(23)).unwrap_or(32);
        significand.checked_shl(shift).unwrap_or(u32::MAX)
    } else {
        let shift = 23_u32.saturating_sub(u32::try_from(unbiased).unwrap_or(0));
        significand >> shift
    }
}

#[must_use]
pub fn u16_from_f32_saturating(value: f32) -> u16 {
    u16::try_from(u32_from_f32_saturating(value)).unwrap_or(u16::MAX)
}

#[must_use]
pub fn wrapped_u32(value: i64) -> u32 {
    let mask = i64::from(u32::MAX);
    u32::try_from(value & mask).unwrap_or(0)
}

#[must_use]
pub fn i64_from_f64_integral(value: f64) -> Option<i64> {
    let bits = value.to_bits();
    if bits >> 63 != 0 {
        return None;
    }
    let raw_exponent = u32::try_from((bits >> 52) & 0x7ff).ok()?;
    let fraction = bits & DOUBLE_MANTISSA_MASK;
    if raw_exponent == 0 {
        return if fraction == 0 { Some(0) } else { None };
    }
    if raw_exponent == 0x7ff {
        return None;
    }
    let unbiased = i32::try_from(raw_exponent).ok()?.saturating_sub(1023);
    if unbiased < 0 {
        return None;
    }
    if unbiased >= 63 {
        return None;
    }
    let significand = 1_u64.wrapping_shl(52) | fraction;
    let shift = unbiased.saturating_sub(52);
    let magnitude = if shift >= 0 {
        let left = u32::try_from(shift).ok()?;
        significand.checked_shl(left)?
    } else {
        let right = u32::try_from(shift.saturating_neg()).ok()?;
        if right >= 64 {
            return None;
        }
        let mask = 1_u64.wrapping_shl(right).saturating_sub(1);
        if significand & mask != 0 {
            return None;
        }
        significand >> right
    };
    i64::try_from(magnitude).ok()
}

#[must_use]
pub fn i64_from_f64_saturating(value: f64) -> i64 {
    if value.is_nan() {
        return 0;
    }
    if !value.is_finite() {
        return if value.is_sign_negative() {
            i64::MIN
        } else {
            i64::MAX
        };
    }
    if value >= 9_223_372_036_854_775_808.0 {
        return i64::MAX;
    }
    if value <= -9_223_372_036_854_775_808.0 {
        return i64::MIN;
    }
    let positive = value.abs().to_bits();
    let raw_exponent = u32::try_from((positive >> 52) & 0x7ff).unwrap_or(0);
    let fraction = positive & DOUBLE_MANTISSA_MASK;
    if raw_exponent == 0 {
        return 0;
    }
    let unbiased = i32::try_from(raw_exponent)
        .unwrap_or(0)
        .saturating_sub(1023);
    if unbiased < 0 {
        return 0;
    }
    let significand = 1_u64.wrapping_shl(52) | fraction;
    let shift = unbiased.saturating_sub(52);
    let magnitude = if shift >= 0 {
        let left = u32::try_from(shift).unwrap_or(63);
        significand.checked_shl(left).unwrap_or(u64::MAX)
    } else {
        let right = u32::try_from(shift.saturating_neg()).unwrap_or(64);
        if right >= 64 { 0 } else { significand >> right }
    };
    let rounded = i64::try_from(magnitude).unwrap_or(i64::MAX);
    if value.is_sign_negative() {
        rounded.saturating_neg()
    } else {
        rounded
    }
}

#[must_use]
pub fn u64_from_f64_saturating(value: f64) -> u64 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    if !value.is_finite() || value >= 18_446_744_073_709_551_616.0 {
        return u64::MAX;
    }
    let bits = value.to_bits();
    let raw_exponent = u32::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
    let fraction = bits & DOUBLE_MANTISSA_MASK;
    if raw_exponent == 0 {
        return 0;
    }
    let unbiased = i32::try_from(raw_exponent)
        .unwrap_or(0)
        .saturating_sub(1023);
    if unbiased < 0 {
        return 0;
    }
    let significand = 1_u64.wrapping_shl(52) | fraction;
    let shift = unbiased.saturating_sub(52);
    if shift >= 0 {
        let left = u32::try_from(shift).unwrap_or(64);
        significand.checked_shl(left).unwrap_or(u64::MAX)
    } else {
        let right = u32::try_from(shift.saturating_neg()).unwrap_or(64);
        if right >= 64 { 0 } else { significand >> right }
    }
}

#[must_use]
pub fn u32_from_f64_saturating(value: f64) -> u32 {
    if value.is_nan() || value < 0.0 {
        return 0;
    }
    u32::try_from(i64_from_f64_saturating(value)).unwrap_or(u32::MAX)
}

#[must_use]
pub fn usize_from_f64_saturating(value: f64) -> usize {
    if value.is_nan() || value < 0.0 {
        return 0;
    }
    usize::try_from(u64_from_f64_saturating(value)).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::{
        f32_from_f64, f32_from_f64_finite, f32_from_u32, i64_from_f64_integral,
        i64_from_f64_saturating, u16_from_f32_saturating,
        u32_from_f32_saturating, u64_from_f64_saturating,
        usize_from_f64_saturating,
    };

    #[test]
    fn integers_round_to_nearest_even_float() {
        assert_eq!(f32_from_u32(0).to_bits(), 0);
        assert_eq!(f32_from_u32(16_777_216).to_bits(), 0x4b80_0000);
        assert_eq!(f32_from_u32(16_777_217).to_bits(), 0x4b80_0000);
        assert_eq!(f32_from_u32(16_777_219).to_bits(), 0x4b80_0002);
    }

    #[test]
    fn float_conversions_clamp_nonfinite_and_out_of_range() {
        assert_eq!(i64_from_f64_saturating(f64::NAN), 0);
        assert_eq!(i64_from_f64_saturating(f64::INFINITY), i64::MAX);
        assert_eq!(u32_from_f32_saturating(-1.0), 0);
        assert_eq!(u16_from_f32_saturating(70_000.0), u16::MAX);
        assert!(f32_from_f64(f64::INFINITY).is_infinite());
        assert_eq!(f32_from_f64_finite(f64::NAN), None);
        assert_eq!(
            u64_from_f64_saturating(9_223_372_036_854_775_808.0),
            9_223_372_036_854_775_808
        );
        assert_eq!(
            u64_from_f64_saturating(18_446_744_073_709_551_616.0),
            u64::MAX
        );
        assert_eq!(u64_from_f64_saturating(f64::NAN), 0);
        assert_eq!(u64_from_f64_saturating(f64::NEG_INFINITY), 0);
        assert_eq!(u64_from_f64_saturating(f64::INFINITY), u64::MAX);
        assert_eq!(u64_from_f64_saturating(-0.0), 0);
        assert_eq!(u64_from_f64_saturating(f64::from_bits(1)), 0);
        assert_eq!(i64_from_f64_integral(18_446_744_073_709_551_616.0), None);
        assert_eq!(usize_from_f64_saturating(f64::INFINITY), usize::MAX);
        assert_eq!(
            usize_from_f64_saturating(9_223_372_036_854_775_808.0),
            usize::try_from(9_223_372_036_854_775_808_u64)
                .unwrap_or(usize::MAX)
        );
    }
}
