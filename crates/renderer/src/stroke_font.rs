//! KiCad default stroke font glyphs for 2D PCB text.
//!
//! The glyph outlines are a subset of KiCad's `newstroke_font.cpp`
//! (GPL-2.0-or-later, Copyright 2010 Vladimir Uryvaev and the KiCad
//! developers). The decoder mirrors KiCad's `STROKE_FONT` layout: each glyph
//! string is a sequence of coordinate pairs offset by `'R'`, and a pair
//! `" R"` lifts the pen.

use std::sync::OnceLock;

/// Scale factor from the font's reduced coordinates to glyph height.
const SCALE: f64 = 1.0 / 21.0;
/// Vertical offset that moves the origin onto the baseline.
const FONT_OFFSET: f64 = -8.0;

/// Basic Latin glyphs from U+0020 (space) through U+007E (tilde).
const GLYPHS: [&str; 95] = [
    "JZ",
    "MWRYSZR[QZRYR[ RRSQGRFSGRSRF",
    "JZNFNJ RVFVJ",
    "H]LM[M RRDL_ RYVJV RS_YD",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RRCR^",
    "F^J[ZF RMFOGPIOKMLKKJIKGMF RYZZXYVWUUVTXUZW[YZ",
    "E_[[Z[XZUWPQNNMKMINGPFQFSGTITJSLRMLQKRJTJWKYLZN[Q[SZTYWUXRXP",
    "MWSFQJ",
    "KYVcUbS_R]QZPUPQQLRISGUDVC",
    "KYNcObQ_R]SZTUTQSLRIQGODNC",
    "JZRFRK RMIRKWI ROORKUO",
    "E_JSZS RR[RK",
    "MWSZS[R]Q^",
    "E_JSZS",
    "MWRYSZR[QZRYR[",
    "G][EI`",
    "H\\QFSFUGVHWJXNXSWWVYUZS[Q[OZNYMWLSLNMJNHOGQF",
    "H\\X[L[ RR[RFPINKLL",
    "H\\LHMGOFTFVGWHXJXLWOK[X[",
    "H\\KFXFQNTNVOWPXRXWWYVZT[N[LZKY",
    "H\\VMV[ RQELTYT",
    "H\\WFMFLPMOONTNVOWPXRXWWYVZT[O[MZLY",
    "H\\VFRFPGOHMKLOLWMYNZP[T[VZWYXWXRWPVOTNPNNOMPLR",
    "H\\KFYFP[",
    "H\\PONNMMLKLJMHNGPFTFVGWHXJXKWMVNTOPONPMQLSLWMYNZP[T[VZWYXWXSWQVPTO",
    "H\\N[R[TZUYWVXRXJWHVGTFPFNGMHLJLOMQNRPSTSVRWQXO",
    "MWRYSZR[QZRYR[ RRNSORPQORNRP",
    "MWSZS[R]Q^ RRNSORPQORNRP",
    "E_ZMJSZY",
    "E_JPZP RZVJV",
    "E_JMZSJY",
    "I[QYRZQ[PZQYQ[ RMGOFTFVGWIWKVMUNSORPQRQS",
    "D_VQUPSOQOOPNQMSMUNWOXQYSYUXVW RVOVWWXXXZW[U[PYMVKRJNKKMIPHTIXK[N]R^V]Y[",
    "I[MUWU RK[RFY[",
    "G\\SPVQWRXTXWWYVZT[L[LFSFUGVHWJWLVNUOSPLP",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[",
    "H[MPTP RW[M[MFWF",
    "HZTPMP RM[MFWF",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR",
    "G]L[LF RLPXP RX[XF",
    "MWR[RF",
    "JZUFUUTXRZO[M[",
    "G\\L[LF RX[OO RXFLR",
    "HYW[M[MF",
    "F^K[KFRUYFY[",
    "G]L[LFX[XF",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "G\\L[LFTFVGWHXJXMWOVPTQLQ",
    "G]Z]X\\VZSWQVOV RP[NZLXKTKMLINGPFTFVGXIYMYTXXVZT[P[",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG",
    "JZLFXF RR[RF",
    "G]LFLWMYNZP[T[VZWYXWXF",
    "I[KFR[YF",
    "F^IFN[RLV[[F",
    "H\\KFY[ RYFK[",
    "I[RQR[ RKFRQYF",
    "H\\KFYFK[Y[",
    "KYVbQbQDVD",
    "KYID[_",
    "KYNbSbSDND",
    "LXNHREVH",
    "JZJ]Z]",
    "NVPESH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR",
    "H[M[MF RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "HZVZT[P[NZMYLWLQMONNPMTMVN",
    "I\\W[WF RWZU[Q[OZNYMWMQNOONQMUMWN",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT",
    "MYOMWM RR[RISGUFWF",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN",
    "H[M[MF RV[VPUNSMPMNNMO",
    "MWR[RM RRFQGRHSGRFRH",
    "MWRMR_QaObNb RRFQGRHSGRFRH",
    "IZN[NF RPSV[ RVMNU",
    "MXU[SZRXRF",
    "D`I[IM RIOJNLMOMQNRPR[ RRPSNUMXMZN[P[[",
    "I\\NMN[ RNOONQMTMVNWPW[",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "H[MMMb RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "I\\WMWb RWZU[Q[OZNYMWMQNOONQMUMWN",
    "KXP[PM RPQQORNTMVM",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN",
    "MYOMWM RRFRXSZU[W[",
    "H[VMV[ RMMMXNZP[S[UZVY",
    "JZMMR[WM",
    "G]JMN[RQV[ZM",
    "IZL[WM RLMW[",
    "JZMMR[ RWMR[P`OaMb",
    "IZLMWML[W[",
    "KYVcUcSbR`RVQTOSQRRPRFSDUCVC",
    "H\\RbRD",
    "KYNcOcQbR`RVSTUSSRRPRFQDOCNC",
    "KZMSNRPQTSVRWQ",
];

/// Decoded stroke outlines for one character.
#[derive(Debug, Clone)]
pub(crate) struct Glyph {
    /// Advance width in glyph-height units.
    pub width: f64,
    /// Pen-up separated polylines in glyph units. Positive Y is down.
    pub strokes: Vec<Vec<(f64, f64)>>,
}

impl Glyph {
    fn decode(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut strokes = Vec::new();
        let mut current: Vec<(f64, f64)> = Vec::new();
        let mut width = 0.0;
        let mut start_x = 0.0;
        let mut index = 0;
        while index + 1 < bytes.len() {
            let x = bytes[index] as f64 - b'R' as f64;
            let y = bytes[index + 1] as f64 - b'R' as f64;
            if index < 2 {
                start_x = x * SCALE;
                width = (y * SCALE) - start_x;
            } else if bytes[index] == b' ' && bytes[index + 1] == b'R' {
                if !current.is_empty() {
                    strokes.push(std::mem::take(&mut current));
                }
            } else {
                current.push((x * SCALE - start_x, (y + FONT_OFFSET) * SCALE));
            }
            index += 2;
        }
        if !current.is_empty() {
            strokes.push(current);
        }
        Self { width, strokes }
    }
}

fn glyphs() -> &'static [Glyph; 95] {
    static DECODED: OnceLock<[Glyph; 95]> = OnceLock::new();
    DECODED.get_or_init(|| std::array::from_fn(|index| Glyph::decode(GLYPHS[index])))
}

/// Return the glyph for `character`, falling back to `?` for missing glyphs.
pub(crate) fn glyph(character: char) -> &'static Glyph {
    let code = character as u32;
    let index = if (0x20..=0x7E).contains(&code) {
        (code - 0x20) as usize
    } else {
        ('?' as u32 - 0x20) as usize
    };
    &glyphs()[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_space_and_capital_a() {
        let space = glyph(' ');
        assert!(space.strokes.is_empty());
        assert!(space.width > 0.0);

        let a = glyph('A');
        assert!(a.strokes.len() >= 2, "A should have several strokes");
        let min_y = a.strokes.iter().flatten().map(|point| point.1).fold(f64::INFINITY, f64::min);
        let max_y =
            a.strokes.iter().flatten().map(|point| point.1).fold(f64::NEG_INFINITY, f64::max);
        assert!(min_y < -0.5 && max_y < 0.5, "A should sit above the baseline");
        assert!(a.width > 0.5 && a.width < 1.2);
    }

    #[test]
    fn missing_glyphs_fall_back_to_question_mark() {
        let question = glyph('?');
        let fallback = glyph('\u{1F600}');
        assert_eq!(question.width, fallback.width);
        assert_eq!(question.strokes.len(), fallback.strokes.len());
    }
}
