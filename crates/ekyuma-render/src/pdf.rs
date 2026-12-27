//! A picture of a page as a PDF of A4 sheets, one image to a sheet. There is no text to select in
//! it: it is the picture, cut into sheets and wrapped.

use std::io::{Cursor, Write as _};

use crate::RenderError;

/// An A4 sheet in points.
const SHEET: (f64, f64) = (595.28, 841.89);

pub struct Pdf {
    pub bytes: Vec<u8>,
    pub pages: usize,
}

/// How many rows of a picture `width` wide fill one sheet.
pub fn sheet_rows(width: u32) -> u32 {
    (f64::from(width) * SHEET.1 / SHEET.0) as u32
}

/// Cut `png`, a picture as [`crate::screenshot`] returns it, into sheets. A cut is moved up to the
/// nearest plain row when there is one close by, so that it does not go through a line of text.
pub fn from_png(png: &[u8]) -> Result<Pdf, RenderError> {
    let mut reader = png::Decoder::new(Cursor::new(png))
        .read_info()
        .map_err(|_| RenderError::Failed)?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or(RenderError::Failed)?];
    let info = reader
        .next_frame(&mut pixels)
        .map_err(|_| RenderError::Failed)?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(RenderError::Failed);
    }
    let width = info.width as usize;
    let height = info.height as usize;
    let rgb: Vec<u8> = pixels[..info.buffer_size()]
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();

    let full = (sheet_rows(info.width) as usize).max(1);
    let row = width * 3;
    let mut sheets = Vec::new();
    let mut top = 0;
    while top < height {
        let mut end = (top + full).min(height);
        if end < height {
            end = gap(&rgb, row, (end - full / 8).max(top + 1), end).unwrap_or(end);
        }
        sheets.push((end - top, compressed(&rgb[top * row..end * row], width)?));
        top = end;
    }
    Ok(Pdf {
        pages: sheets.len(),
        bytes: write(width, &sheets),
    })
}

/// Where to cut between the rows `lowest` and `end`, so as to miss the text. A row of one colour is
/// a gap. A page with a sidebar or a border down its side has none, so there a stretch of rows that
/// are all alike will do.
fn gap(rgb: &[u8], row: usize, lowest: usize, end: usize) -> Option<usize> {
    /// Fewer rows alike than this may be the straight strokes of letters.
    const ALIKE: usize = 6;
    let line = |y: usize| &rgb[(y - 1) * row..y * row];
    let plain = |y: &usize| line(*y).chunks_exact(3).all(|p| p == &line(*y)[..3]);
    if let Some(below) = (lowest..=end).rev().find(plain) {
        // Up into the gap a little, so the next sheet does not start against its text.
        let rows = (lowest..=below).rev().take_while(plain).count();
        return Some(below - (rows / 2).min(8));
    }
    let mut alike = 1;
    for y in (lowest.max(2)..=end).rev() {
        alike = if line(y) == line(y - 1) { alike + 1 } else { 1 };
        if alike == ALIKE {
            return Some(y - 1 + ALIKE / 2);
        }
    }
    None
}

/// The rows as a PDF reads them: the data of a PNG of them, which a PDF can unpack by itself.
fn compressed(rgb: &[u8], width: usize) -> Result<Vec<u8>, RenderError> {
    let height = rgb.len() / (width * 3);
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(rgb))
        .map_err(|_| RenderError::Failed)?;
    // After the eight bytes of signature: length, name, data and a check, over and over.
    let mut data = Vec::new();
    let mut rest = png.get(8..).ok_or(RenderError::Failed)?;
    while rest.len() >= 12 {
        let length = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        let chunk = rest.get(8..8 + length).ok_or(RenderError::Failed)?;
        if &rest[4..8] == b"IDAT" {
            data.extend_from_slice(chunk);
        }
        rest = rest.get(12 + length..).ok_or(RenderError::Failed)?;
    }
    Ok(data)
}

/// The file: a catalogue, the list of pages, then a page, what it draws and its picture for each
/// sheet, and the table of where each of those starts.
fn write(width: usize, sheets: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut starts = Vec::new();
    let mut object = |out: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        starts.push(out.len());
        // Writing to a `Vec` does not fail.
        let _ = write!(out, "{} 0 obj\n{head}\n", starts.len());
        if let Some(stream) = stream {
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(stream);
            out.extend_from_slice(b"\nendstream\n");
        }
        out.extend_from_slice(b"endobj\n");
    };
    let kids: String = (0..sheets.len())
        .map(|i| format!("{} 0 R ", 3 + i * 3))
        .collect();
    object(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into(), None);
    object(
        &mut out,
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", sheets.len()),
        None,
    );
    for (i, (height, data)) in sheets.iter().enumerate() {
        let (contents, picture) = (4 + i * 3, 5 + i * 3);
        object(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {contents} 0 R \
                 /Resources << /XObject << /P {picture} 0 R >> >> >>",
                SHEET.0, SHEET.1
            ),
            None,
        );
        // As wide as the sheet and hung from its top: a PDF counts up from the bottom.
        let tall = *height as f64 * SHEET.0 / width as f64;
        let draw = format!(
            "q {} 0 0 {tall:.2} 0 {:.2} cm /P Do Q",
            SHEET.0,
            SHEET.1 - tall
        );
        object(
            &mut out,
            format!("<< /Length {} >>", draw.len()),
            Some(draw.as_bytes()),
        );
        object(
            &mut out,
            format!(
                "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
                 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode \
                 /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {width} >> \
                 /Length {} >>",
                data.len()
            ),
            Some(data),
        );
    }
    let table = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", starts.len() + 1);
    for start in &starts {
        let _ = writeln!(out, "{start:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
        starts.len() + 1
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white picture with one black row in it at `ink`.
    fn picture(width: u32, height: u32, ink: std::ops::Range<u32>) -> Vec<u8> {
        let mut pixels = vec![255; (width * height * 4) as usize];
        for y in ink {
            // Half the row, so the row is not plain.
            let at = (y * width * 4) as usize;
            for p in pixels[at..at + (width * 2) as usize].chunks_exact_mut(4) {
                p[..3].fill(0);
            }
        }
        crate::encode(&pixels, width, height).unwrap()
    }

    fn heights(pdf: &Pdf) -> Vec<usize> {
        let text = String::from_utf8_lossy(&pdf.bytes);
        text.split("/Height ")
            .skip(1)
            .map(|s| s.split(' ').next().unwrap().parse().unwrap())
            .collect()
    }

    #[test]
    fn a_tall_picture_is_cut_into_sheets_above_the_ink() {
        // A sheet of a 100 wide picture holds 141 rows; rows 135 to 149 are a line of text.
        let pdf = from_png(&picture(100, 300, 135..150)).unwrap();
        assert_eq!(heights(&pdf), [129, 133, 38]);
        assert_eq!(pdf.pages, 3);
        assert!(pdf.bytes.starts_with(b"%PDF-1.5"));
        assert!(pdf.bytes.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn a_line_down_the_side_does_not_hide_the_gaps() {
        // Text in twelve rows of every twenty, no two rows of it alike, and a border down the left.
        let (width, height) = (100u32, 300u32);
        let mut pixels = vec![255; (width * height * 4) as usize];
        for y in 0..height {
            let at = (y * width * 4) as usize;
            pixels[at..at + 3].fill(0);
            if y % 20 < 12 {
                let x = 4 * (10 + y % 20) as usize;
                pixels[at + x..at + x + 3].fill(0);
            }
        }
        let pdf = from_png(&crate::encode(&pixels, width, height).unwrap()).unwrap();
        let mut top = 0;
        for tall in &heights(&pdf)[..pdf.pages - 1] {
            top += tall;
            assert!(top % 20 >= 12, "cut through a line at row {top}");
        }
    }

    #[test]
    fn every_entry_of_the_table_points_at_its_object() {
        let pdf = from_png(&picture(100, 300, 0..300)).unwrap();
        assert_eq!(heights(&pdf), [139, 139, 22]);
        let find = |needle: &[u8]| {
            pdf.bytes
                .windows(needle.len())
                .rposition(|w| w == needle)
                .unwrap()
        };
        let table = find(b"xref\n0 ");
        let text = String::from_utf8_lossy(&pdf.bytes[table..]).into_owned();
        let starts: Vec<usize> = text
            .lines()
            .filter(|l| l.ends_with(" 00000 n "))
            .map(|l| l[..10].parse().unwrap())
            .collect();
        assert_eq!(starts.len(), 2 + 3 * 3);
        for (i, start) in starts.iter().enumerate() {
            let head = format!("{} 0 obj\n", i + 1);
            assert!(pdf.bytes[*start..].starts_with(head.as_bytes()), "{i}");
        }
        assert!(text.contains(&format!("startxref\n{table}\n")));
    }
}
