//! The fonts the browser draws with.
//!
//! On the desktop the app draws with the system's fonts. In the browser
//! GPUI's text system starts with none at all, and it panics on the first
//! family it can't find a face for, even after trying its fallbacks. So the
//! browser build embeds the faces of [`sans`] and [`mono`] and adds them
//! before anything is laid out.
//!
//! GPUI's own default family, `.SystemUIFont`, stands for IBM Plex Sans in
//! the browser, and GPUI's fallbacks for a missing family are all families
//! the browser doesn't have either. Rather than download another family
//! for those, every Inter face is added with IBM Plex Sans as a second
//! family name: text in the default family draws in Inter, and a family
//! that isn't there at all falls back to Inter rather than panicking.
//!
//! [`sans`]: crate::theme::sans
//! [`mono`]: crate::theme::mono

use std::borrow::Cow;

/// The family GPUI's browser text system draws `.SystemUIFont` with, and
/// one of its fallbacks for a family it can't find.
pub const SYSTEM_FAMILY: &str = "IBM Plex Sans";

/// Inter, the interface font: the weights and the style the app uses.
const INTER: &[&[u8]] = &[
    include_bytes!("../fonts/Inter-Regular.otf"),
    include_bytes!("../fonts/Inter-Medium.otf"),
    include_bytes!("../fonts/Inter-SemiBold.otf"),
    include_bytes!("../fonts/Inter-Bold.otf"),
    include_bytes!("../fonts/Inter-Italic.otf"),
];

/// DejaVu Sans Mono, for paths, shortcuts and code. Its bold is left out to
/// keep the download small: bold code draws in the regular weight.
const MONO: &[&[u8]] = &[include_bytes!("../fonts/DejaVuSansMono.ttf")];

/// The faces the browser build adds to its text system: Inter, answering
/// to [`SYSTEM_FAMILY`] as well, and DejaVu Sans Mono.
pub fn embedded() -> Vec<Cow<'static, [u8]>> {
    let inter = INTER.iter().map(|face| match with_family(face, SYSTEM_FAMILY) {
        Some(renamed) => Cow::Owned(renamed),
        None => Cow::Borrowed(*face),
    });
    inter.chain(MONO.iter().map(|face| Cow::Borrowed(*face))).collect()
}

/// Adds the embedded fonts to the app's text system. Call it before
/// `gpui_kit::init`, which looks for the monospace font, and before the
/// first window opens.
pub fn register(cx: &gpui_kit::App) {
    if let Err(error) = cx.text_system().add_fonts(embedded()) {
        log::error!("couldn't add the app's fonts: {error:#}");
    }
}

/// `font` with `family` as another name for its family, beside the names
/// it has, or `None` if it isn't a font this can rename.
///
/// It adds one record to the font's `name` table, in British English, so
/// the font's own US English name stays the one it goes by. The family
/// goes under the same name id the font's family already has (16, the
/// typographic family, if it has one, else 1), since font databases read
/// the one and ignore the other. The new `name` table goes at the end of
/// the file; every other table stays where it was.
pub fn with_family(font: &[u8], family: &str) -> Option<Vec<u8>> {
    const NAME: &[u8; 4] = b"name";
    /// Windows, Unicode BMP: the encoding font databases read first.
    const WINDOWS: u16 = 3;
    const UNICODE_BMP: u16 = 1;
    const ENGLISH_UK: u16 = 0x0809;
    const FAMILY: u16 = 1;
    const TYPOGRAPHIC_FAMILY: u16 = 16;

    let u16_at = |data: &[u8], at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let u32_at = |data: &[u8], at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };

    // The table directory: which record is `name`, and where its table is.
    let tables = usize::from(u16_at(font, 4)?);
    let record = (0..tables)
        .map(|i| 12 + 16 * i)
        .find(|&at| font.get(at..at + 4) == Some(NAME.as_slice()))?;
    let offset = usize::try_from(u32_at(font, record + 8)?).ok()?;
    let length = usize::try_from(u32_at(font, record + 12)?).ok()?;
    let table = font.get(offset..offset.checked_add(length)?)?;

    // Only format 0: format 1 keeps language tags between the records and
    // the strings.
    if u16_at(table, 0)? != 0 {
        return None;
    }
    let count = usize::from(u16_at(table, 2)?);
    let storage = table.get(usize::from(u16_at(table, 4)?)..)?;
    let records = table.get(6..6 + 12 * count)?;
    let typographic = records.as_chunks::<12>().0.iter().any(|r| {
        let platform = u16_at(r, 0).unwrap_or(0);
        let encoding = u16_at(r, 2).unwrap_or(0);
        let unicode = platform == 0 || (platform == WINDOWS && encoding <= UNICODE_BMP);
        u16_at(r, 6) == Some(TYPOGRAPHIC_FAMILY) && unicode
    });

    let name: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let new_count = u16::try_from(count + 1).ok()?;
    let new_storage_at = u16::try_from(6 + 12 * (count + 1)).ok()?;
    let name_at = u16::try_from(storage.len()).ok()?;
    let name_length = u16::try_from(name.len()).ok()?;
    let mut new_table = Vec::with_capacity(6 + 12 * (count + 1) + storage.len() + name.len());
    for field in [0, new_count, new_storage_at] {
        new_table.extend_from_slice(&field.to_be_bytes());
    }
    // The records keep their offsets: the strings stay as they were, and
    // the new one goes after them.
    new_table.extend_from_slice(records);
    let id = if typographic { TYPOGRAPHIC_FAMILY } else { FAMILY };
    for field in [WINDOWS, UNICODE_BMP, ENGLISH_UK, id, name_length, name_at] {
        new_table.extend_from_slice(&field.to_be_bytes());
    }
    new_table.extend_from_slice(storage);
    new_table.extend_from_slice(&name);

    let mut out = font.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let new_offset = u32::try_from(out.len()).ok()?;
    let new_length = u32::try_from(new_table.len()).ok()?;
    out.extend_from_slice(&new_table);
    out.resize(out.len().next_multiple_of(4), 0);
    out[record + 4..record + 8].copy_from_slice(&checksum(&new_table).to_be_bytes());
    out[record + 8..record + 12].copy_from_slice(&new_offset.to_be_bytes());
    out[record + 12..record + 16].copy_from_slice(&new_length.to_be_bytes());
    Some(out)
}

/// A table's checksum: its big-endian words summed, the last padded with
/// zeros.
fn checksum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0u32, |sum, word| {
        let mut padded = [0; 4];
        padded[..word.len()].copy_from_slice(word);
        sum.wrapping_add(u32::from_be_bytes(padded))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_inter_face_takes_the_second_name() {
        for face in INTER {
            let renamed = with_family(face, SYSTEM_FAMILY).expect("a font it can rename");
            assert!(renamed.len() > face.len());
            // Everything before the table directory's `name` record, and
            // every table, is where it was.
            assert_eq!(renamed[..12], face[..12]);
        }
    }

    #[test]
    fn what_isnt_a_font_is_left_alone() {
        assert_eq!(with_family(b"", SYSTEM_FAMILY), None);
        assert_eq!(with_family(&[0; 64], SYSTEM_FAMILY), None);
        let face = INTER[0];
        assert_eq!(with_family(&face[..200], SYSTEM_FAMILY), None);
    }
}
