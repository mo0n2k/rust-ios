/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Pair kerning from an OpenType `GPOS` table.
//!
//! RustType only reads the old `kern` table, but most OpenType (CFF) fonts,
//! like the ones games ship, keep their kerning in `GPOS`. iOS applies it, so
//! without it text comes out wider and wraps differently.

use std::collections::HashMap;

struct ClassPairs {
    coverage: HashMap<u16, u16>,
    class1: HashMap<u16, u16>,
    class2: HashMap<u16, u16>,
    class2_count: u16,
    /// x advance adjustment per (class1, class2), in font units
    values: Vec<i16>,
}

#[derive(Default)]
pub struct Kerning {
    pairs: HashMap<(u16, u16), i16>,
    classes: Vec<ClassPairs>,
}

impl Kerning {
    /// Adjustment between two glyphs, in font units.
    pub fn get(&self, left: u16, right: u16) -> i16 {
        if let Some(&v) = self.pairs.get(&(left, right)) {
            return v;
        }
        for sub in &self.classes {
            if !sub.coverage.contains_key(&left) {
                continue;
            }
            let c1 = sub.class1.get(&left).copied().unwrap_or(0);
            let c2 = sub.class2.get(&right).copied().unwrap_or(0);
            let idx = c1 as usize * sub.class2_count as usize + c2 as usize;
            if let Some(&v) = sub.values.get(idx) {
                if v != 0 {
                    return v;
                }
            }
        }
        0
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty() && self.classes.is_empty()
    }
}

struct R<'a>(&'a [u8]);
impl R<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes(self.0.get(at..at + 2)?.try_into().ok()?))
    }
    fn i16(&self, at: usize) -> Option<i16> {
        self.u16(at).map(|v| v as i16)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_be_bytes(self.0.get(at..at + 4)?.try_into().ok()?))
    }
}

fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let r = R(font);
    let count = r.u16(4)? as usize;
    for i in 0..count {
        let rec = 12 + 16 * i;
        if font.get(rec..rec + 4)? == tag {
            let offset = r.u32(rec + 8)? as usize;
            let len = r.u32(rec + 12)? as usize;
            return font.get(offset..offset + len);
        }
    }
    None
}

fn coverage(d: &[u8], at: usize) -> Option<HashMap<u16, u16>> {
    let r = R(d);
    let mut map = HashMap::new();
    match r.u16(at)? {
        1 => {
            let n = r.u16(at + 2)? as usize;
            for i in 0..n {
                map.insert(r.u16(at + 4 + 2 * i)?, i as u16);
            }
        }
        2 => {
            let n = r.u16(at + 2)? as usize;
            for i in 0..n {
                let rec = at + 4 + 6 * i;
                let (start, end, index) = (r.u16(rec)?, r.u16(rec + 2)?, r.u16(rec + 4)?);
                for g in start..=end {
                    map.insert(g, index + (g - start));
                }
            }
        }
        _ => return None,
    }
    Some(map)
}

fn class_def(d: &[u8], at: usize) -> Option<HashMap<u16, u16>> {
    let r = R(d);
    let mut map = HashMap::new();
    match r.u16(at)? {
        1 => {
            let start = r.u16(at + 2)?;
            let n = r.u16(at + 4)? as usize;
            for i in 0..n {
                map.insert(start + i as u16, r.u16(at + 6 + 2 * i)?);
            }
        }
        2 => {
            let n = r.u16(at + 2)? as usize;
            for i in 0..n {
                let rec = at + 4 + 6 * i;
                let (start, end, class) = (r.u16(rec)?, r.u16(rec + 2)?, r.u16(rec + 4)?);
                for g in start..=end {
                    map.insert(g, class);
                }
            }
        }
        _ => return None,
    }
    Some(map)
}

/// Size of a ValueRecord and the offset of its XAdvance field, if present.
fn value_layout(format: u16) -> (usize, Option<usize>) {
    let size = format.count_ones() as usize * 2;
    let x_advance = (format & 4 != 0).then(|| (format & 3).count_ones() as usize * 2);
    (size, x_advance)
}

fn pair_pos(d: &[u8], at: usize, out: &mut Kerning) -> Option<()> {
    let r = R(d);
    let format = r.u16(at)?;
    let cov = coverage(d, at + r.u16(at + 2)? as usize)?;
    let (size1, xadv1) = value_layout(r.u16(at + 4)?);
    let (size2, _) = value_layout(r.u16(at + 6)?);
    let Some(xadv1) = xadv1 else {
        return Some(()); // no x advance adjustment on the first glyph
    };
    match format {
        1 => {
            let set_count = r.u16(at + 8)? as usize;
            let mut by_index: Vec<u16> = vec![0; cov.len()];
            for (&g, &i) in &cov {
                if let Some(slot) = by_index.get_mut(i as usize) {
                    *slot = g;
                }
            }
            for s in 0..set_count {
                let set = at + r.u16(at + 10 + 2 * s)? as usize;
                let first = *by_index.get(s)?;
                let n = r.u16(set)? as usize;
                let rec_size = 2 + size1 + size2;
                for p in 0..n {
                    let rec = set + 2 + p * rec_size;
                    let second = r.u16(rec)?;
                    let v = r.i16(rec + 2 + xadv1)?;
                    out.pairs.entry((first, second)).or_insert(v);
                }
            }
        }
        2 => {
            let class1 = class_def(d, at + r.u16(at + 8)? as usize)?;
            let class2 = class_def(d, at + r.u16(at + 10)? as usize)?;
            let c1n = r.u16(at + 12)? as usize;
            let c2n = r.u16(at + 14)? as usize;
            let rec_size = size1 + size2;
            let mut values = Vec::with_capacity(c1n * c2n);
            for i in 0..c1n * c2n {
                values.push(r.i16(at + 16 + i * rec_size + xadv1)?);
            }
            out.classes.push(ClassPairs {
                coverage: cov,
                class1,
                class2,
                class2_count: c2n as u16,
                values,
            });
        }
        _ => {}
    }
    Some(())
}

/// Read every pair-adjustment lookup in the font's GPOS table.
pub fn read(font: &[u8]) -> Kerning {
    let mut out = Kerning::default();
    let Some(d) = table(font, b"GPOS") else {
        return out;
    };
    let _ = (|| -> Option<()> {
        let r = R(d);
        let lookups = r.u16(8)? as usize;
        let n = r.u16(lookups)? as usize;
        for i in 0..n {
            let lookup = lookups + r.u16(lookups + 2 + 2 * i)? as usize;
            let kind = r.u16(lookup)?;
            let subs = r.u16(lookup + 4)? as usize;
            for s in 0..subs {
                let mut sub = lookup + r.u16(lookup + 6 + 2 * s)? as usize;
                let mut sub_kind = kind;
                if kind == 9 {
                    // Extension: real type and 32-bit offset
                    sub_kind = r.u16(sub + 2)?;
                    sub += r.u32(sub + 4)? as usize;
                }
                if sub_kind == 2 {
                    let _ = pair_pos(d, sub, &mut out);
                }
            }
        }
        Some(())
    })();
    out
}
