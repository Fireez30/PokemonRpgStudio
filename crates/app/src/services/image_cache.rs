//! PNG/JPEG/WebP decoding and an owned egui texture cache.
//!
//! Cache entries are keyed by the canonical file path and the requested decode
//! width. A width of zero keeps the source dimensions; a positive width scales
//! the image to that width while preserving its aspect ratio. Failures are
//! returned to the caller and cached as failures until [`ImageTextureCache::clear`]
//! is called, so a missing or broken image never brings down the UI.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{ImageFormat, ImageReader};

/// Default width used by callers that want a reasonably small sprite texture.
pub const DEFAULT_DECODE_WIDTH: u32 = 256;
/// Defensive upper bound for an explicitly requested decode width.
pub const MAX_DECODE_WIDTH: u32 = 16_384;

/// The complete identity of a cached texture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageCacheKey {
    pub canonical_path: PathBuf,
    pub decode_width: u32,
}

impl ImageCacheKey {
    pub fn new(canonical_path: PathBuf, decode_width: u32) -> Self {
        Self {
            canonical_path,
            decode_width,
        }
    }
}

/// Recoverable image loading failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageCacheError {
    InvalidDecodeWidth {
        width: u32,
        maximum: u32,
    },
    Canonicalize {
        path: PathBuf,
        message: String,
    },
    Read {
        path: PathBuf,
        message: String,
    },
    UnsupportedFormat {
        path: PathBuf,
        format: String,
    },
    Decode {
        path: PathBuf,
        message: String,
    },
    InvalidDimensions {
        path: PathBuf,
        width: u32,
        height: u32,
    },
    InvalidPixelBuffer {
        path: PathBuf,
        message: String,
    },
    TextureTooLarge {
        path: PathBuf,
        width: usize,
        height: usize,
        maximum_side: usize,
    },
}

impl fmt::Display for ImageCacheError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDecodeWidth { width, maximum } => write!(
                formatter,
                "image decode width {width} exceeds the supported maximum {maximum}"
            ),
            Self::Canonicalize { path, message } => {
                write!(
                    formatter,
                    "cannot resolve image path {}: {message}",
                    path.display()
                )
            }
            Self::Read { path, message } => {
                write!(formatter, "cannot read image {}: {message}", path.display())
            }
            Self::UnsupportedFormat { path, format } => write!(
                formatter,
                "unsupported image format {format} for {}; expected PNG, JPEG, or WebP",
                path.display()
            ),
            Self::Decode { path, message } => {
                write!(
                    formatter,
                    "cannot decode image {}: {message}",
                    path.display()
                )
            }
            Self::InvalidDimensions {
                path,
                width,
                height,
            } => write!(
                formatter,
                "image {} has invalid dimensions {width}x{height}",
                path.display()
            ),
            Self::InvalidPixelBuffer { path, message } => {
                write!(
                    formatter,
                    "invalid pixels for {}: {message}",
                    path.display()
                )
            }
            Self::TextureTooLarge {
                path,
                width,
                height,
                maximum_side,
            } => write!(
                formatter,
                "image {} is {width}x{height}, exceeding egui's maximum texture side {maximum_side}",
                path.display()
            ),
        }
    }
}

impl Error for ImageCacheError {}

fn canonicalize(path: &Path) -> Result<PathBuf, ImageCacheError> {
    std::fs::canonicalize(path).map_err(|error| ImageCacheError::Canonicalize {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

/// Resolve the key used by the cache, returning an error for missing paths.
pub fn canonical_key(
    path: impl AsRef<Path>,
    decode_width: u32,
) -> Result<ImageCacheKey, ImageCacheError> {
    if decode_width > MAX_DECODE_WIDTH {
        return Err(ImageCacheError::InvalidDecodeWidth {
            width: decode_width,
            maximum: MAX_DECODE_WIDTH,
        });
    }
    Ok(ImageCacheKey::new(
        canonicalize(path.as_ref())?,
        decode_width,
    ))
}

fn read_error(path: &Path, error: impl fmt::Display) -> ImageCacheError {
    ImageCacheError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

fn decode_canonical(path: &Path, decode_width: u32) -> Result<ColorImage, ImageCacheError> {
    if decode_width > MAX_DECODE_WIDTH {
        return Err(ImageCacheError::InvalidDecodeWidth {
            width: decode_width,
            maximum: MAX_DECODE_WIDTH,
        });
    }

    let reader = ImageReader::open(path)
        .map_err(|error| read_error(path, error))?
        .with_guessed_format()
        .map_err(|error| read_error(path, error))?;
    let format = reader
        .format()
        .ok_or_else(|| ImageCacheError::UnsupportedFormat {
            path: path.to_path_buf(),
            format: "unknown".to_owned(),
        })?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(ImageCacheError::UnsupportedFormat {
            path: path.to_path_buf(),
            format: format!("{format:?}"),
        });
    }

    let source = reader.decode().map_err(|error| ImageCacheError::Decode {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let (source_width, source_height) = (source.width(), source.height());
    if source_width == 0 || source_height == 0 {
        return Err(ImageCacheError::InvalidDimensions {
            path: path.to_path_buf(),
            width: source_width,
            height: source_height,
        });
    }

    let decoded = if decode_width == 0 || decode_width == source_width {
        source
    } else {
        // Use u64 for the aspect-ratio calculation so even extreme u32
        // dimensions cannot overflow before the defensive width check above.
        let numerator = u64::from(source_height) * u64::from(decode_width);
        let denominator = u64::from(source_width);
        let target_height = ((numerator + denominator / 2) / denominator).max(1);
        let target_height = target_height.min(u64::from(u32::MAX)) as u32;
        if target_height == 0 {
            return Err(ImageCacheError::InvalidDimensions {
                path: path.to_path_buf(),
                width: decode_width,
                height: target_height,
            });
        }
        source.resize_exact(
            decode_width,
            target_height,
            image::imageops::FilterType::Lanczos3,
        )
    };

    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err(ImageCacheError::InvalidDimensions {
            path: path.to_path_buf(),
            width,
            height,
        });
    }
    let width_usize = usize::try_from(width).map_err(|_| ImageCacheError::InvalidDimensions {
        path: path.to_path_buf(),
        width,
        height,
    })?;
    let height_usize = usize::try_from(height).map_err(|_| ImageCacheError::InvalidDimensions {
        path: path.to_path_buf(),
        width,
        height,
    })?;
    let rgba = decoded.to_rgba8();
    let expected_len = width_usize
        .checked_mul(height_usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| ImageCacheError::InvalidPixelBuffer {
            path: path.to_path_buf(),
            message: "dimensions overflow the addressable pixel buffer".to_owned(),
        })?;
    if expected_len != rgba.len() {
        return Err(ImageCacheError::InvalidPixelBuffer {
            path: path.to_path_buf(),
            message: format!("expected {expected_len} bytes, got {}", rgba.len()),
        });
    }

    // The length and dimension checks above make this constructor's assertion
    // unreachable for decoder-produced buffers, while still returning a normal
    // error for any inconsistent buffer.
    Ok(ColorImage::from_rgba_unmultiplied(
        [width_usize, height_usize],
        rgba.as_raw(),
    ))
}

/// Decode one supported image without creating a texture.
///
/// This is useful for previews and tests. Like the cache, it canonicalizes the
/// path and accepts only PNG, JPEG, and WebP input.
pub fn decode_image(
    path: impl AsRef<Path>,
    decode_width: u32,
) -> Result<ColorImage, ImageCacheError> {
    let key = canonical_key(path.as_ref(), decode_width)?;
    decode_canonical(&key.canonical_path, decode_width)
}

/// An owned cache of successfully decoded textures and recoverable failures.
///
/// The cache deliberately has no Pokémon naming or path-resolution policy.
/// Core integration can resolve a species to a path and then call [`get`](Self::get).
#[derive(Default)]
pub struct ImageTextureCache {
    entries: HashMap<ImageCacheKey, Result<TextureHandle, ImageCacheError>>,
    /// Memoized canonical keys per requested path. Canonicalizing is a
    /// filesystem syscall, so without this memo every cache hit would still
    /// touch the disk; with thousands of sprites on screen that dominated
    /// frame time. Only successful resolutions are memoized, so a file that
    /// appears later still resolves without waiting for [`clear`](Self::clear).
    canonical_keys: HashMap<(PathBuf, u32), ImageCacheKey>,
}

impl ImageTextureCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Get a texture, decoding and uploading it on the first request for a key.
    ///
    /// Both successful textures and decoding errors are cached. Call [`clear`](Self::clear)
    /// after replacing an image on disk or when a renderer changes its texture limit.
    /// Cache hits never touch the filesystem: the canonical key of a requested
    /// path is memoized on first use and dropped by [`clear`](Self::clear).
    pub fn get(
        &mut self,
        ctx: &Context,
        path: impl AsRef<Path>,
        decode_width: u32,
    ) -> Result<TextureHandle, ImageCacheError> {
        let lookup = (path.as_ref().to_path_buf(), decode_width);
        let key = match self.canonical_keys.get(&lookup) {
            Some(key) => key.clone(),
            None => {
                let key = canonical_key(path.as_ref(), decode_width)?;
                self.canonical_keys.insert(lookup, key.clone());
                key
            }
        };
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }

        let result = decode_canonical(&key.canonical_path, decode_width).and_then(|image| {
            let maximum_side = ctx.input(|input| input.max_texture_side);
            if image.width() > maximum_side || image.height() > maximum_side {
                return Err(ImageCacheError::TextureTooLarge {
                    path: key.canonical_path.clone(),
                    width: image.width(),
                    height: image.height(),
                    maximum_side,
                });
            }
            let name = format!(
                "studio-image:{}:{}",
                key.canonical_path.to_string_lossy(),
                key.decode_width
            );
            Ok(ctx.load_texture(name, image, TextureOptions::LINEAR))
        });
        self.entries.insert(key, result.clone());
        result
    }

    /// Get a texture using [`DEFAULT_DECODE_WIDTH`].
    pub fn get_default(
        &mut self,
        ctx: &Context,
        path: impl AsRef<Path>,
    ) -> Result<TextureHandle, ImageCacheError> {
        self.get(ctx, path, DEFAULT_DECODE_WIDTH)
    }

    /// Convenience variant for placeholder UI that only needs an optional texture.
    /// Use [`get`](Self::get) when the error should be shown to the user.
    pub fn get_or_none(
        &mut self,
        ctx: &Context,
        path: impl AsRef<Path>,
        decode_width: u32,
    ) -> Option<TextureHandle> {
        self.get(ctx, path, decode_width).ok()
    }

    /// Drop all CPU/GPU cache entries, memoized canonical keys, and forget
    /// cached failures.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.canonical_keys.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: &ImageCacheKey) -> bool {
        self.entries.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_test_png(path: &Path, width: u32, height: u32) {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([20, 40, 60, 255]));
        image.save(path).expect("test PNG should be written");
    }

    #[test]
    fn decode_width_preserves_aspect_ratio_and_zero_keeps_source_size() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("sprite.png");
        write_test_png(&path, 4, 2);

        let original = decode_image(&path, 0).expect("original image");
        assert_eq!(original.resolution(), [4, 2]);
        let scaled = decode_image(&path, 2).expect("scaled image");
        assert_eq!(scaled.resolution(), [2, 1]);
    }

    #[test]
    fn missing_and_bad_images_are_errors_not_panics() {
        let directory = tempfile::tempdir().expect("tempdir");
        let missing = directory.path().join("missing.png");
        assert!(decode_image(&missing, DEFAULT_DECODE_WIDTH).is_err());

        let bad = directory.path().join("bad.png");
        let mut file = std::fs::File::create(&bad).expect("bad image file");
        file.write_all(b"this is not a png")
            .expect("write bad image");
        assert!(decode_image(&bad, DEFAULT_DECODE_WIDTH).is_err());
        assert!(decode_image(&bad, MAX_DECODE_WIDTH + 1).is_err());
    }

    #[test]
    fn cache_key_uses_canonical_path_and_width() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("sprite.png");
        write_test_png(&path, 2, 2);
        let first = canonical_key(&path, 64).expect("key");
        let second = canonical_key(directory.path().join(".").join("sprite.png"), 64).expect("key");
        let other_width = canonical_key(&path, 128).expect("key");
        assert_eq!(first, second);
        assert_ne!(first, other_width);
        assert!(first.canonical_path.is_absolute());
    }

    #[test]
    fn texture_cache_can_be_cleared_after_a_failure() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("bad.png");
        std::fs::write(&path, b"bad").expect("bad image");
        let context = Context::default();
        let mut cache = ImageTextureCache::new();
        assert!(cache.get(&context, &path, 32).is_err());
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn successful_textures_are_reused_per_width_and_cleared() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("sprite.png");
        write_test_png(&path, 4, 2);
        let context = Context::default();
        let mut cache = ImageTextureCache::new();

        let first = cache.get(&context, &path, 4).expect("first texture");
        let first_again = cache.get(&context, &path, 4).expect("cached texture");
        assert_eq!(first.id(), first_again.id());
        let other_width = cache.get(&context, &path, 2).expect("other width");
        assert_ne!(first.id(), other_width.id());
        assert_eq!(cache.len(), 2);

        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn cache_hits_memoize_canonical_keys_without_touching_the_filesystem() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("sprite.png");
        write_test_png(&path, 4, 2);
        let context = Context::default();
        let mut cache = ImageTextureCache::new();

        let _ = cache.get(&context, &path, 4).expect("first texture");
        let _ = cache.get(&context, &path, 4).expect("cached texture");
        assert_eq!(cache.canonical_keys.len(), 1, "one memoized key");

        // An equivalent but differently-spelled path canonicalizes to the same
        // key, so it shares the texture while keeping its own memo entry.
        // (`Path` equality already ignores interior `.` components, so `..`
        // is used to get a genuinely different lookup key.)
        let sub = directory.path().join("sub");
        std::fs::create_dir(&sub).expect("sub dir");
        let spelled = sub.join("..").join("sprite.png");
        assert_ne!(spelled, path);
        let via_spelled = cache.get(&context, &spelled, 4).expect("spelled texture");
        assert_eq!(
            via_spelled.id(),
            cache.get(&context, &path, 4).unwrap().id()
        );
        assert_eq!(cache.canonical_keys.len(), 2);
        assert_eq!(cache.len(), 1, "same canonical key, one texture");

        cache.clear();
        assert!(cache.canonical_keys.is_empty(), "clear drops the memo");
    }

    #[test]
    fn missing_files_are_not_memoized_so_late_sprites_still_resolve() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("late.png");
        let context = Context::default();
        let mut cache = ImageTextureCache::new();

        assert!(cache.get(&context, &path, 4).is_err());
        assert!(
            cache.canonical_keys.is_empty(),
            "failed canonicalizations must not be memoized"
        );

        write_test_png(&path, 4, 2);
        assert!(
            cache.get(&context, &path, 4).is_ok(),
            "a sprite installed after a miss resolves without a clear"
        );
    }
}
