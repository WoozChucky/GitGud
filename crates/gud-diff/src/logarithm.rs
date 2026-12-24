//! The natural logarithm to the last bit as V8 computes it. Scores of lines
//! are sums of logarithms, and when two sums are equal but for the rounding,
//! the rounding decides which lines match.
//!
//! From `e_log.c` of fdlibm, which V8 uses too. See LICENSE-fdlibm.txt.

/// The logarithm of a number that is at least 1.
// The constants are written as in the original.
#[allow(clippy::excessive_precision)]
pub(crate) fn ln(number: usize) -> f64 {
    const LN2_HI: f64 = 6.93147180369123816490e-01;
    const LN2_LO: f64 = 1.90821492927058770002e-10;
    const LG1: f64 = 6.666666666666735130e-01;
    const LG2: f64 = 3.999999999940941908e-01;
    const LG3: f64 = 2.857142874366239149e-01;
    const LG4: f64 = 2.222219843214978396e-01;
    const LG5: f64 = 1.818357216161805012e-01;
    const LG6: f64 = 1.531383769920937332e-01;
    const LG7: f64 = 1.479819860511658591e-01;

    // The number is 2^k * (1 + f), with 1 + f between sqrt(2)/2 and sqrt(2).
    let bits = (number.max(1) as f64).to_bits();
    let high = (bits >> 32) as i32;
    let fraction = high & 0x000f_ffff;
    let half = (fraction + 0x95f64) & 0x10_0000;
    let k = f64::from((high >> 20) - 1023 + (half >> 20));
    let f = f64::from_bits((((fraction | (half ^ 0x3ff0_0000)) as u64) << 32) | (bits & 0xffff_ffff)) - 1.0;
    if 0x000f_ffff & (2 + fraction) < 3 {
        if f == 0.0 {
            return k * LN2_HI + k * LN2_LO;
        }
        let r = f * f * (0.5 - 0.33333333333333333 * f);
        return if k == 0.0 { f - r } else { k * LN2_HI - ((r - k * LN2_LO) - f) };
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let r = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7))) + w * (LG2 + w * (LG4 + w * LG6));
    if ((fraction - 0x6147a) | (0x6b851 - fraction)) > 0 {
        let square = 0.5 * f * f;
        if k == 0.0 {
            f - (square - s * (square + r))
        } else {
            k * LN2_HI - ((square - (s * (square + r) + k * LN2_LO)) - f)
        }
    } else if k == 0.0 {
        f - s * (f - r)
    } else {
        k * LN2_HI - ((s * (f - r) - k * LN2_LO) - f)
    }
}
