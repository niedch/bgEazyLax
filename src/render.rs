use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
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

    pub fn render_to_canvas(
        &self,
        target_width: u32,
        target_height: u32,
        canvas: &mut [u8],
    ) -> Result<()> {
        if target_width == 0 || target_height == 0 {
            return Ok(());
        }

        let expected_len = (target_width as usize)
            .checked_mul(target_height as usize)
            .and_then(|px| px.checked_mul(4))
            .context("target buffer size overflow")?;

        ensure!(
            canvas.len() >= expected_len,
            "canvas buffer is too small: expected at least {} bytes, got {}",
            expected_len,
            canvas.len()
        );

        let canvas = &mut canvas[..expected_len];

        if self.width == target_width && self.height == target_height {
            swizzle_rgba_to_xrgb(self.rgba.as_raw(), canvas);
        } else {
            let src_ref =
                ImageRef::new(self.width, self.height, self.rgba.as_raw(), PixelType::U8x4)
                    .map_err(|e| anyhow::anyhow!("failed to create source image ref: {e:?}"))?;
            let mut dst_image = Image::new(target_width, target_height, PixelType::U8x4);
            let options =
                ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));

            Resizer::new()
                .resize(&src_ref, &mut dst_image, &options)
                .map_err(|e| anyhow::anyhow!("SIMD resize failed: {e:?}"))?;

            swizzle_rgba_to_xrgb(dst_image.buffer(), canvas);
        }

        Ok(())
    }
}

pub fn swizzle_rgba_to_xrgb(rgba: &[u8], xrgb: &mut [u8]) {
    let (src_chunks, _) = rgba.as_chunks::<4>();
    let (dst_chunks, _) = xrgb.as_chunks_mut::<4>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        *dst = [src[2], src[1], src[0], 0xFF];
    }
}
