use std::path::Path;

use anyhow::{Context, Result, bail};
use image::RgbaImage;

pub struct LoadedImage {
    pub rgba: RgbaImage,
    pub width: u32,
    pub height: u32,
}

impl LoadedImage {
    pub fn from_rgba(rgba: RgbaImage) -> Result<Self> {
        let (width, height) = rgba.dimensions();
        if width == 0 || height == 0 {
            bail!("image dimensions must be non-zero (got {width}x{height})");
        }
        Ok(Self {
            rgba,
            width,
            height,
        })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let rgba = image::ImageReader::open(path)
            .with_context(|| format!("failed to open image file: {}", path.display()))?
            .with_guessed_format()
            .with_context(|| format!("failed to determine image format: {}", path.display()))?
            .decode()
            .with_context(|| format!("failed to decode image: {}", path.display()))?
            .to_rgba8();

        Self::from_rgba(rgba)
    }

    pub fn as_raw(&self) -> &[u8] {
        self.rgba.as_raw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_rgba_valid() {
        let width = 100;
        let height = 50;
        let img = RgbaImage::new(width, height);
        let loaded = LoadedImage::from_rgba(img).expect("should succeed for non-zero dimensions");
        assert_eq!(loaded.width, width);
        assert_eq!(loaded.height, height);
        assert_eq!(loaded.as_raw().len(), (width * height * 4) as usize);
    }

    #[test]
    fn test_from_rgba_zero_dimensions() {
        assert!(LoadedImage::from_rgba(RgbaImage::new(0, 0)).is_err());
        assert!(LoadedImage::from_rgba(RgbaImage::new(0, 10)).is_err());
        assert!(LoadedImage::from_rgba(RgbaImage::new(10, 0)).is_err());
    }

    #[test]
    fn test_load_nonexistent_path() {
        let result = LoadedImage::load(Path::new("nonexistent_path_that_does_not_exist.png"));
        assert!(result.is_err());
    }
}
