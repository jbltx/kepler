//! Decodes the PNG and JPEG pictures of a GLB's materials, in pure Rust, natively and as wasm.

use crate::{Error, Image};
use std::io::Cursor;

/// Wider or higher than any graphics card draws.
const LARGEST: u32 = 16_384;

/// Four bytes for each pixel. Grey and colour without alpha get an opaque alpha.
pub fn decode(bytes: &[u8]) -> Result<Image, Error> {
    let image = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        jpeg(bytes)
    } else {
        Err("only PNG and JPEG pictures are supported".into())
    }
    .map_err(Error)?;
    Ok(image)
}

/// Runs on the header's size, before any buffer for the pixels exists.
fn fits(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width.max(height) > LARGEST {
        return Err(format!("a picture of {width} by {height} pixels"));
    }
    Ok(())
}

fn png(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| format!("a PNG: {e}"))?;
    fits(reader.info().width, reader.info().height)?;
    let size = reader.output_buffer_size().ok_or("a PNG too large")?;
    let mut buffer = vec![0; size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|e| format!("a PNG: {e}"))?;
    buffer.truncate(info.buffer_size());
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("a PNG with a palette left".into()),
    };
    // Rows have no padding at eight bits.
    Ok(Image {
        width: info.width,
        height: info.height,
        rgba: rgba(&buffer, channels).into(),
    })
}

fn jpeg(bytes: &[u8]) -> Result<Image, String> {
    use zune_jpeg::zune_core::{
        bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions,
    };
    // Our own size check, so both formats refuse alike.
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder
        .decode_headers()
        .map_err(|e| format!("a JPEG: {e:?}"))?;
    let info = decoder.info().ok_or("a JPEG without a size")?;
    fits(u32::from(info.width), u32::from(info.height))?;
    let pixels = decoder.decode().map_err(|e| format!("a JPEG: {e:?}"))?;
    let info = decoder.info().ok_or("a JPEG without a size")?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if pixels.len() != 4 * width as usize * height as usize {
        return Err("a JPEG with fewer pixels than its size".into());
    }
    Ok(Image {
        width,
        height,
        rgba: pixels.into(),
    })
}

fn rgba(pixels: &[u8], channels: usize) -> Vec<u8> {
    pixels
        .chunks_exact(channels)
        .flat_map(|p| match *p {
            [g] => [g, g, g, 255],
            [g, a] => [g, g, g, a],
            [r, g, b] => [r, g, b, 255],
            [r, g, b, a] => [r, g, b, a],
            _ => unreachable!("one to four channels"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_count_becomes_four() {
        assert_eq!(rgba(&[7, 9], 1), [7, 7, 7, 255, 9, 9, 9, 255]);
        assert_eq!(rgba(&[7, 9], 2), [7, 7, 7, 9]);
        assert_eq!(rgba(&[1, 2, 3], 3), [1, 2, 3, 255]);
        assert_eq!(rgba(&[1, 2, 3, 4], 4), [1, 2, 3, 4]);
    }

    #[test]
    fn huge_pictures_are_refused_from_the_header() {
        // A header that claims 100 000 by 100 000 pixels, with no pixels behind it.
        let mut png = Vec::new();
        {
            let mut writer = png::Encoder::new(&mut png, 100_000, 100_000)
                .write_header()
                .unwrap();
            writer.write_chunk(png::chunk::IDAT, &[]).unwrap();
        }
        assert_eq!(
            decode(&png).unwrap_err().0,
            "a picture of 100000 by 100000 pixels"
        );
        // A grey baseline frame of 60 000 by 60 000, its tables, and a scan with no data.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        jpeg.extend([1; 64]);
        jpeg.extend([0xFF, 0xC0, 0, 11, 8, 0xEA, 0x60, 0xEA, 0x60, 1, 1, 0x11, 0]);
        for class in [0x00, 0x10] {
            jpeg.extend([0xFF, 0xC4, 0, 20, class, 1]);
            jpeg.extend([0; 15]);
            jpeg.push(0);
        }
        jpeg.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0, 0xFF, 0xD9]);
        assert_eq!(
            decode(&jpeg).unwrap_err().0,
            "a picture of 60000 by 60000 pixels"
        );
    }

    #[test]
    fn other_pictures_are_refused() {
        assert_eq!(
            decode(b"GIF89a").unwrap_err().0,
            "only PNG and JPEG pictures are supported"
        );
        assert!(
            decode(b"\x89PNG\r\n\x1a\nbroken")
                .unwrap_err()
                .0
                .starts_with("a PNG")
        );
        assert!(
            decode(&[0xFF, 0xD8, 0xFF, 0])
                .unwrap_err()
                .0
                .starts_with("a JPEG")
        );
    }
}
