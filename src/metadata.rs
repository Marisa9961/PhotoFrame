use std::collections::BTreeMap;

/// Read bounded TIFF IFDs from a decoder's EXIF block. Unsupported fields are ignored.
pub fn parse(bytes: &[u8]) -> BTreeMap<String, String> {
    let bytes = bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes);
    let mut result = BTreeMap::new();
    if bytes.len() < 8 {
        return result;
    }
    let little = match &bytes[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return result,
    };
    let reader = Tiff { bytes, little };
    if reader.u16(2) != Some(42) {
        return result;
    }
    if let Some(offset) = reader.u32(4) {
        reader.ifd(offset as usize, 0, &mut result);
    }
    result
}
struct Tiff<'a> {
    bytes: &'a [u8],
    little: bool,
}
impl Tiff<'_> {
    fn u16(&self, n: usize) -> Option<u16> {
        let a = self.bytes.get(n..n.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    }
    fn u32(&self, n: usize) -> Option<u32> {
        let a = self.bytes.get(n..n.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    }
    fn i32(&self, n: usize) -> Option<i32> {
        self.u32(n).map(|v| v as i32)
    }
    fn ifd(&self, offset: usize, depth: u8, out: &mut BTreeMap<String, String>) {
        if depth > 2 {
            return;
        }
        let Some(count) = self.u16(offset) else {
            return;
        };
        for i in 0..usize::from(count).min(1024) {
            let Some(at) = offset.checked_add(2 + i * 12) else {
                break;
            };
            let (Some(tag), Some(kind), Some(count), Some(value)) = (
                self.u16(at),
                self.u16(at + 2),
                self.u32(at + 4),
                self.u32(at + 8),
            ) else {
                break;
            };
            if tag == 0x8769 {
                self.ifd(value as usize, depth + 1, out);
                continue;
            }
            let unit = match kind {
                1 | 2 | 7 => 1,
                3 => 2,
                4 | 9 => 4,
                5 | 10 => 8,
                _ => continue,
            };
            let Some(len) = (count as usize).checked_mul(unit) else {
                continue;
            };
            let pos = if len <= 4 { at + 8 } else { value as usize };
            let Some(end) = pos.checked_add(len) else {
                continue;
            };
            let Some(data) = self.bytes.get(pos..end) else {
                continue;
            };
            let key = match tag {
                0x010f => "make",
                0x0110 => "model",
                0xa434 => "lens",
                0x9003 => "date",
                0x829a => "shutter",
                0x829d => "aperture",
                0x8827 => "iso",
                0x920a => "focal",
                0xa405 => "focal35",
                0x013b => "artist",
                0x8298 => "copyright",
                _ => continue,
            };
            let text = if kind == 2 {
                String::from_utf8_lossy(data)
                    .trim_matches('\0')
                    .trim()
                    .to_owned()
            } else if kind == 5 && count > 0 {
                let (Some(n), Some(d)) = (self.u32(pos), self.u32(pos + 4)) else {
                    continue;
                };
                if d == 0 {
                    continue;
                }
                format_rational(key, f64::from(n) / f64::from(d))
            } else if kind == 10 && count > 0 {
                let (Some(n), Some(d)) = (self.i32(pos), self.i32(pos + 4)) else {
                    continue;
                };
                if d == 0 {
                    continue;
                }
                format_rational(key, f64::from(n) / f64::from(d))
            } else if kind == 3 && count > 0 {
                let Some(v) = self.u16(pos) else {
                    continue;
                };
                format_integer(key, i64::from(v))
            } else if kind == 4 && count > 0 {
                let Some(v) = self.u32(pos) else {
                    continue;
                };
                format_integer(key, i64::from(v))
            } else if kind == 9 && count > 0 {
                let Some(v) = self.i32(pos) else {
                    continue;
                };
                format_integer(key, i64::from(v))
            } else {
                continue;
            };
            if !text.is_empty() {
                out.insert(key.to_owned(), text);
            }
        }
    }
}

fn format_shutter(v: f64) -> String {
    if v > 0.0 && v <= 0.5 {
        format!("1/{:.0}s", 1.0 / v)
    } else {
        let rounded = v.round();
        if (v - rounded).abs() < 0.05 {
            let whole = if rounded == 0.0 { 0.0 } else { rounded };
            format!("{whole:.0}s")
        } else {
            format!("{v:.1}s")
        }
    }
}

fn format_rational(key: &str, v: f64) -> String {
    match key {
        "shutter" => format_shutter(v),
        "aperture" => format!("f/{v:.1}"),
        "focal" | "focal35" => format!("{v:.0}mm"),
        _ => format!("{v:.1}"),
    }
}

fn format_integer(key: &str, v: i64) -> String {
    match key {
        "focal" | "focal35" => format!("{v}mm"),
        _ => v.to_string(),
    }
}

pub fn expand(
    template: &str,
    metadata: &BTreeMap<String, String>,
    custom: &BTreeMap<String, String>,
    force_custom: bool,
    uppercase: bool,
) -> String {
    let mut fields = metadata.clone();
    for (key, value) in custom {
        if force_custom || fields.get(key).is_none_or(String::is_empty) {
            fields.insert(key.clone(), value.clone());
        }
    }
    // EXIF's legal manufacturer name is not a useful camera caption.
    if let Some(make) = fields.get_mut("make")
        && ["NIKON CORPORATION", "NIKON COPERATION", "NIKON"]
            .iter()
            .any(|v| make.trim().eq_ignore_ascii_case(v))
    {
        *make = "Nikon".into();
    }
    let make = fields.get("make").cloned().unwrap_or_default();
    let model = fields.get("model").cloned().unwrap_or_default();
    let short_model = model
        .get(..make.len())
        .filter(|prefix| !make.is_empty() && prefix.eq_ignore_ascii_case(&make))
        .and_then(|_| model.get(make.len()..))
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim)
        .unwrap_or(&model);
    let camera = match (make.is_empty(), short_model.is_empty()) {
        (false, false) => format!("{make} {short_model}"),
        (false, true) => make.clone(),
        (true, false) => model.clone(),
        _ => "—".into(),
    };
    // Preserve explicitly provided custom camera values.
    fields.entry("camera".into()).or_insert(camera);
    if template.contains("{make}") && template.contains("{model}") {
        fields.insert("model".into(), short_model.to_owned());
    }
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let key = &rest[start + 1..start + end];
        out.push_str(fields.get(key).map(String::as_str).unwrap_or("—"));
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    if uppercase { out.to_uppercase() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::StyleSettings;
    #[test]
    fn malformed_exif_is_safe() {
        for len in 0..64 {
            assert!(parse(&vec![255; len]).is_empty());
        }
        assert!(parse(b"II*\0\xff\xff\xff\xff").is_empty());
    }
    #[test]
    fn endian_ascii() {
        let data = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x06\0\0\0\x1a\0\0\0\0\0\0\0Canon\0";
        assert_eq!(parse(data).get("make").unwrap(), "Canon");
        let big = b"MM\0*\0\0\0\x08\0\x01\x01\x0f\0\x02\0\0\0\x06\0\0\0\x1a\0\0\0\0Canon\0";
        assert_eq!(parse(big).get("make").unwrap(), "Canon");
    }
    #[test]
    fn custom_fallback_and_override() {
        let fields = BTreeMap::from([("model".into(), "Camera".into())]);
        let mut s = StyleSettings::default();
        s.custom.insert("model".into(), "My camera".into());
        assert_eq!(
            expand(
                "{model} {unknown}",
                &fields,
                &s.custom,
                s.force_custom,
                s.uppercase
            ),
            "Camera —"
        );
        s.force_custom = true;
        assert_eq!(
            expand("{model}", &fields, &s.custom, s.force_custom, s.uppercase),
            "My camera"
        );
        assert_eq!(
            expand(
                "中文 {unfinished",
                &fields,
                &s.custom,
                s.force_custom,
                s.uppercase
            ),
            "中文 {unfinished"
        );
    }
    #[test]
    fn nikon_captions_remove_corporation_and_duplicate_brand() {
        let settings = StyleSettings::default();
        for make in ["NIKON CORPORATION", "nikon coperation", "NIKON", "Nikon"] {
            let fields = BTreeMap::from([
                ("make".into(), make.into()),
                ("model".into(), "NIKON D7200".into()),
            ]);
            assert_eq!(
                expand(
                    "{camera}",
                    &fields,
                    &settings.custom,
                    settings.force_custom,
                    settings.uppercase
                ),
                "Nikon D7200"
            );
            assert_eq!(
                expand(
                    "{make} {model}",
                    &fields,
                    &settings.custom,
                    settings.force_custom,
                    settings.uppercase
                ),
                "Nikon D7200"
            );
            assert_eq!(
                expand(
                    "{model}",
                    &fields,
                    &settings.custom,
                    settings.force_custom,
                    settings.uppercase
                ),
                "NIKON D7200"
            );
        }
        let fields = BTreeMap::from([("model".into(), "NIKON D7200".into())]);
        assert_eq!(
            expand(
                "{camera}",
                &fields,
                &settings.custom,
                settings.force_custom,
                settings.uppercase
            ),
            "NIKON D7200"
        );
        assert_eq!(
            expand(
                "{camera}",
                &BTreeMap::new(),
                &settings.custom,
                settings.force_custom,
                settings.uppercase
            ),
            "—"
        );
    }

    fn build_tiff(little: bool, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let write_u16 = |buf: &mut Vec<u8>, v: u16| {
            buf.extend_from_slice(&if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            });
        };
        let write_u32 = |buf: &mut Vec<u8>, v: u32| {
            buf.extend_from_slice(&if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            });
        };
        let mut out = Vec::new();
        out.extend_from_slice(if little { b"II" } else { b"MM" });
        write_u16(&mut out, 42);
        write_u32(&mut out, 8);
        write_u16(&mut out, entries.len() as u16);
        let mut extra = Vec::new();
        let data_base = 8 + 2 + entries.len() * 12 + 4;
        for (tag, kind, count, payload) in entries {
            write_u16(&mut out, *tag);
            write_u16(&mut out, *kind);
            write_u32(&mut out, *count);
            if payload.len() <= 4 {
                out.extend_from_slice(payload);
                out.resize(out.len() + (4 - payload.len()), 0);
            } else {
                let offset = (data_base + extra.len()) as u32;
                write_u32(&mut out, offset);
                extra.extend_from_slice(payload);
            }
        }
        write_u32(&mut out, 0);
        out.extend_from_slice(&extra);
        out
    }

    fn encode_u16(little: bool, v: u16) -> Vec<u8> {
        if little {
            v.to_le_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    }

    fn encode_u32(little: bool, v: u32) -> Vec<u8> {
        if little {
            v.to_le_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    }

    fn encode_i32(little: bool, v: i32) -> Vec<u8> {
        if little {
            v.to_le_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    }

    #[test]
    fn long_reads_value_at_offset_for_multi_value_fields() {
        for little in [true, false] {
            let mut iso_values = encode_u32(little, 800);
            iso_values.extend_from_slice(&encode_u32(little, 1600));
            let single_focal = encode_u32(little, 35);
            let data = build_tiff(
                little,
                &[(0x8827, 4, 2, iso_values), (0xa405, 4, 1, single_focal)],
            );
            let parsed = parse(&data);
            assert_eq!(parsed.get("iso").map(String::as_str), Some("800"));
            assert_eq!(parsed.get("focal35").map(String::as_str), Some("35mm"));
        }
    }

    #[test]
    fn slong_and_srational_parse_in_both_endiannesses() {
        for little in [true, false] {
            let mut srational_aperture = encode_i32(little, 28);
            srational_aperture.extend_from_slice(&encode_i32(little, 10));

            let mut srational_negative = encode_i32(little, -15);
            srational_negative.extend_from_slice(&encode_i32(little, 10));

            let mut srational_zero_denom = encode_i32(little, 50);
            srational_zero_denom.extend_from_slice(&encode_i32(little, 0));

            let mut slong_multi = encode_i32(little, -42);
            slong_multi.extend_from_slice(&encode_i32(little, 99));

            let data = build_tiff(
                little,
                &[
                    (0x829d, 10, 1, srational_aperture),
                    (0x920a, 10, 1, srational_zero_denom),
                    (0xa405, 9, 1, encode_i32(little, 50)),
                    (0x8827, 9, 2, slong_multi),
                ],
            );
            let parsed = parse(&data);
            assert_eq!(parsed.get("aperture").map(String::as_str), Some("f/2.8"));
            assert!(!parsed.contains_key("focal"));
            assert_eq!(parsed.get("focal35").map(String::as_str), Some("50mm"));
            assert_eq!(parsed.get("iso").map(String::as_str), Some("-42"));

            let neg = build_tiff(little, &[(0x8827, 10, 1, srational_negative)]);
            assert_eq!(parse(&neg).get("iso").map(String::as_str), Some("-1.5"));
        }
    }

    #[test]
    fn shutter_speeds_format_fractions_and_seconds_cleanly() {
        let cases = [
            ((1u32, 125u32), "1/125s"),
            ((1, 2), "1/2s"),
            ((3, 5), "0.6s"),
            ((4, 5), "0.8s"),
            ((1, 1), "1s"),
            ((99, 100), "1s"),
            ((3, 2), "1.5s"),
            ((2, 1), "2s"),
        ];
        for little in [true, false] {
            for ((num, den), expected) in cases {
                let mut payload = encode_u32(little, num);
                payload.extend_from_slice(&encode_u32(little, den));
                let data = build_tiff(little, &[(0x829a, 5, 1, payload)]);
                assert_eq!(
                    parse(&data).get("shutter").map(String::as_str),
                    Some(expected),
                    "little={little} {num}/{den}"
                );
            }
        }
    }

    #[test]
    fn focal35_includes_mm_suffix() {
        for little in [true, false] {
            let data = build_tiff(little, &[(0xa405, 3, 1, encode_u16(little, 50))]);
            assert_eq!(
                parse(&data).get("focal35").map(String::as_str),
                Some("50mm")
            );
        }
    }
}
