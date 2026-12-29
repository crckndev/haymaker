//! Saves single pictures.

use crate::record::Shot;
use gpu::{Error, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{FilterType, resize};
use image::{ExtendedColorType, ImageEncoder, RgbImage};
use link::ClipInfo;
use std::path::Path;

fn write(file: &Path, picture: &RgbImage, quality: u8) -> Result<()> {
    const DRIVE: Error = Error::Unsupported("writing to the clip folder");
    let mut out = std::io::BufWriter::new(std::fs::File::create(file).map_err(|_| DRIVE)?);
    let encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .write_image(
            picture,
            picture.width(),
            picture.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|_| DRIVE)
}

/// Writes a picture with its description, and a small one for the list.
pub fn save(shot: &Shot, file: &Path, mut info: ClipInfo) -> Result<ClipInfo> {
    const DRIVE: Error = Error::Unsupported("writing to the clip folder");
    let colors: Vec<u8> = shot
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[b, g, r, _]| [r, g, b])
        .collect();
    let picture = RgbImage::from_raw(shot.width, shot.height, colors)
        .ok_or(Error::Unsupported("this picture"))?;
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(""))).map_err(|_| DRIVE)?;
    write(file, &picture, 95)?;
    let height = 640 * shot.height / shot.width.max(1);
    let small = resize(&picture, 640, height.max(1), FilterType::Triangle);
    write(&media::Preview::for_clip(file).poster, &small, 85)?;
    info.size = (shot.width, shot.height);
    info.save(file).map_err(|_| DRIVE)?;
    Ok(info)
}
