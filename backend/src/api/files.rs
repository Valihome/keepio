use std::io::Cursor;
use std::path::{Path, PathBuf};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use serde::Deserialize;
use uuid::Uuid;

use crate::db::dedup::FileLookupRecord;
use crate::error::AppError;
use crate::AppState;

const THUMB_MAX_DIMENSION: u32 = 256;
const PREVIEW_MAX_DIMENSION: u32 = 1280;
const THUMB_JPEG_QUALITY: u8 = 82;
const PREVIEW_JPEG_QUALITY: u8 = 86;
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
const CACHE_CONTROL_VALUE: &str = "public, max-age=86400";

static HEADER_KEEPIO_CACHE: HeaderName = HeaderName::from_static("x-keepio-cache");

#[derive(Debug, Default, Deserialize)]
pub struct ThumbnailQuery {
    pub size: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThumbnailSize {
    Thumb,
    Preview,
}

impl ThumbnailSize {
    fn parse(raw: Option<&str>) -> Result<Self, AppError> {
        match raw.map(str::trim) {
            None | Some("") | Some("thumb") => Ok(Self::Thumb),
            Some("preview") => Ok(Self::Preview),
            Some(other) => Err(AppError::BadRequest(format!(
                "Invalid 'size' parameter '{other}': expected 'thumb' or 'preview'"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Thumb => "thumb",
            Self::Preview => "preview",
        }
    }

    fn max_dimension(self) -> u32 {
        match self {
            Self::Thumb => THUMB_MAX_DIMENSION,
            Self::Preview => PREVIEW_MAX_DIMENSION,
        }
    }

    fn jpeg_quality(self) -> u8 {
        match self {
            Self::Thumb => THUMB_JPEG_QUALITY,
            Self::Preview => PREVIEW_JPEG_QUALITY,
        }
    }
}

enum ThumbnailOutcome {
    Ready { bytes: Vec<u8>, cache_hit: bool },
    NotFoundOnDisk,
    UnsupportedMedia,
}

/// `GET /api/v1/files/{id}/thumbnail?size=thumb|preview`
///
/// Security: resolves the target file path exclusively by numeric `id` in SQLite
/// (never accepts arbitrary filesystem paths from query parameters).
/// Image decoding, resizing, and disk cache I/O execute in `spawn_blocking`.
pub async fn get_file_thumbnail(
    State(state): State<AppState>,
    AxumPath(file_id): AxumPath<i64>,
    Query(query): Query<ThumbnailQuery>,
) -> Result<Response, AppError> {
    let size = ThumbnailSize::parse(query.size.as_deref())?;

    let db = state.db.clone();
    let record = tokio::task::spawn_blocking(move || db.get_file_by_id(file_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("File {file_id} not found")))?;

    let cache_dir = state.thumbnail_cache_dir.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        load_or_generate_thumbnail(&record, size, &cache_dir)
    })
    .await;

    match outcome {
        Ok(ThumbnailOutcome::Ready { bytes, cache_hit }) => {
            let mut resp = (StatusCode::OK, bytes).into_response();
            let headers = resp.headers_mut();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            headers.insert(CACHE_CONTROL, HeaderValue::from_static(CACHE_CONTROL_VALUE));
            headers.insert(
                HEADER_KEEPIO_CACHE.clone(),
                HeaderValue::from_static(if cache_hit { "HIT" } else { "MISS" }),
            );
            Ok(resp)
        }
        Ok(ThumbnailOutcome::NotFoundOnDisk) => Err(AppError::NotFound(format!(
            "Source file for id {file_id} no longer exists on disk"
        ))),
        Ok(ThumbnailOutcome::UnsupportedMedia) => Ok(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response()),
        Err(join_err) => {
            tracing::warn!(
                file_id,
                error = %join_err,
                "Thumbnail worker task terminated unexpectedly; returning 415"
            );
            Ok(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response())
        }
    }
}

fn build_cache_filename(record: &FileLookupRecord, size: ThumbnailSize) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&record.id.to_le_bytes());
    hasher.update(&record.mtime.to_le_bytes());
    if let Some(ref full_hash) = record.full_hash {
        hasher.update(full_hash.as_bytes());
    } else {
        hasher.update(record.path.as_bytes());
    }
    let digest = hasher.finalize().to_hex();
    let short_digest = &digest[..16];
    format!(
        "f{}_{}_{}_{}.jpg",
        record.id,
        record.mtime,
        short_digest,
        size.as_str()
    )
}

fn load_or_generate_thumbnail(
    record: &FileLookupRecord,
    size: ThumbnailSize,
    cache_dir: &Path,
) -> ThumbnailOutcome {
    let cache_filename = build_cache_filename(record, size);
    let cache_path = cache_dir.join(&cache_filename);

    // 1. Fast path: serve directly from on-disk cache if already generated.
    if let Ok(cached_bytes) = std::fs::read(&cache_path) {
        if !cached_bytes.is_empty() {
            return ThumbnailOutcome::Ready {
                bytes: cached_bytes,
                cache_hit: true,
            };
        }
    }

    // 2. Verify the source file exists on disk.
    let src_path = PathBuf::from(&record.path);
    if !src_path.is_file() {
        return ThumbnailOutcome::NotFoundOnDisk;
    }

    // 3. Open and inspect header magic bytes without reading whole non-image files.
    let reader = match ImageReader::open(&src_path) {
        Ok(r) => r,
        Err(err) => {
            tracing::debug!(
                file_id = record.id,
                path = %record.path,
                error = %err,
                "Could not open source file for thumbnail"
            );
            return ThumbnailOutcome::UnsupportedMedia;
        }
    };

    let mut reader = match reader.with_guessed_format() {
        Ok(r) => r,
        Err(err) => {
            tracing::debug!(
                file_id = record.id,
                path = %record.path,
                error = %err,
                "Could not guess image format for thumbnail"
            );
            return ThumbnailOutcome::UnsupportedMedia;
        }
    };

    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Jpeg
                | ImageFormat::Png
                | ImageFormat::WebP
                | ImageFormat::Gif
                | ImageFormat::Bmp
        )
    ) {
        return ThumbnailOutcome::UnsupportedMedia;
    }

    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);

    let decoded = match reader.decode() {
        Ok(img) => img,
        Err(err) => {
            tracing::debug!(
                file_id = record.id,
                path = %record.path,
                error = %err,
                "Image decoding failed (corrupt or unsupported variant)"
            );
            return ThumbnailOutcome::UnsupportedMedia;
        }
    };

    let resized = resize_preserving_aspect(decoded, size);
    let rgb = flatten_to_rgb(&resized);

    let mut encoded = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut encoded), size.jpeg_quality());
    if let Err(err) = encoder.encode_image(&rgb) {
        tracing::warn!(
            file_id = record.id,
            path = %record.path,
            error = %err,
            "Failed to encode thumbnail JPEG"
        );
        return ThumbnailOutcome::UnsupportedMedia;
    }

    // 4. Persist atomically in the disk cache folder (best-effort; never fails the response).
    persist_cache_atomic(cache_dir, &cache_path, &cache_filename, &encoded);

    ThumbnailOutcome::Ready {
        bytes: encoded,
        cache_hit: false,
    }
}

fn resize_preserving_aspect(img: DynamicImage, size: ThumbnailSize) -> DynamicImage {
    let max_dim = size.max_dimension();
    if img.width() <= max_dim && img.height() <= max_dim {
        return img;
    }

    match size {
        ThumbnailSize::Thumb => img.thumbnail(max_dim, max_dim),
        ThumbnailSize::Preview => img.resize(max_dim, max_dim, FilterType::Triangle),
    }
}

/// Converts any decoded image to `RgbImage`, compositing alpha channels onto clean white
/// so transparent PNG/WebP/GIF assets look crisp in JPEG thumbnails.
fn flatten_to_rgb(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }

    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);

    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let alpha = u16::from(a);
        let inv_alpha = 255u16 - alpha;
        let blend = |c: u8| -> u8 { ((u16::from(c) * alpha + 255u16 * inv_alpha) / 255u16) as u8 };
        out.put_pixel(x, y, Rgb([blend(r), blend(g), blend(b)]));
    }

    out
}

fn persist_cache_atomic(cache_dir: &Path, cache_path: &Path, cache_filename: &str, bytes: &[u8]) {
    if let Err(err) = std::fs::create_dir_all(cache_dir) {
        tracing::warn!(
            dir = %cache_dir.display(),
            error = %err,
            "Could not create thumbnail cache directory"
        );
        return;
    }

    let tmp_path = cache_dir.join(format!(".{cache_filename}.{}.tmp", Uuid::new_v4()));
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        tracing::warn!(
            path = %tmp_path.display(),
            error = %err,
            "Could not write temporary thumbnail cache file"
        );
        return;
    }

    if let Err(err) = std::fs::rename(&tmp_path, cache_path) {
        // Another concurrent request may have populated the same deterministic cache path.
        if !cache_path.is_file() {
            tracing::warn!(
                from = %tmp_path.display(),
                to = %cache_path.display(),
                error = %err,
                "Could not finalize thumbnail cache file"
            );
        }
        let _ = std::fs::remove_file(&tmp_path);
    }
}
